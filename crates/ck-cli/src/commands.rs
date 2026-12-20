use crate::cli::{
    ApkCmd, BootCmd, Cli, Command, CompressCmd, CpioCmd, DecompressAlgoArg, DtboCmd,
    ErofsCompressionArg, FsCmd, GptCmd, LogoCmd, LogoFormatArg, OemCmd, PayloadCmd, ProjectCmd,
    SdatCmd, SparseCmd, SuperCmd, UtilCmd,
};
use ck_common::{
    compress_file, decompress_file, detect_file_format, human_bytes, write_file_atomic, CkError,
    CkResult, CompressionAlgo, ImageFormat, ProgressSink,
};
use ck_engine::{
    inspect_file_full, ConvertRequest, ImportRequest, KitchenEngine, KitchenSettings, PackRequest,
    PackSuperRequest, PackZipRequest, PatchMetadataRequest, UnpackRequest,
};
use ck_fs::{
    extract_erofs, extract_ext4, extract_f2fs, pack_erofs_builtin, pack_ext4_builtin,
    patch_file_contexts, patch_fs_config, repair_windows_symlinks, resize_ext4, ErofsCompression,
    ErofsCompressionOptions, ErofsPackOptions, Ext4PackOptions,
};
use ck_media::{
    create_dtbo, dump_dtbo, extract_cpio, inspect_apk, pack_cpio, repack_boot, repack_guoke_logo,
    repack_splash, repack_xiaomi_logo, scan_project_apks, unpack_boot, unpack_guoke_logo,
    unpack_splash, unpack_xiaomi_logo,
};
use ck_oem::{
    avc_log_to_rules, calculate_bytes, edit_fstab_file, extract_allwinner, extract_amlogic,
    extract_dz, extract_kdz, extract_mpk, extract_nb0, extract_pac, extract_rk_firmware,
    extract_romfs, extract_tar_safe, extract_update_app, inspect_mpk, inspect_vbmeta,
    merge_qcom_rawprogram, pack_mpk, pack_rkaf, patch_vbmeta_flags, te_to_cil, trim_raw_image,
    unpack_rsce, FstabEditMode, ToolchainManager,
};
use ck_ota::{
    extract_payload_partitions, img2sdat, img_to_sdat_br, inspect_payload, sdat2img, sdat_br_to_img,
};
use ck_storage::{
    extract_gpt_partitions, img2simg, inspect_gpt, inspect_super, merge_sparse_images_with_sort,
    pack_super, simg2img, unpack_super, SuperPackConfig,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

fn print_json<T: Serialize>(value: &T) -> CkResult<()> {
    let text = serde_json::to_string_pretty(value)?;
    println!("{text}");
    Ok(())
}

fn require_file(path: &Path, label: &str) -> CkResult<()> {
    if !path.is_file() {
        return Err(CkError::NotFound(format!(
            "{label} not found: {}",
            path.display()
        )));
    }
    Ok(())
}

fn read_text_file(path: &Path, label: &str) -> CkResult<String> {
    require_file(path, label)?;
    Ok(fs::read_to_string(path)?)
}

fn engine_for_work_root(work_root: Option<PathBuf>) -> KitchenEngine {
    match work_root {
        Some(dir) => KitchenEngine::with_work_root(dir),
        None => KitchenEngine::new(KitchenSettings::default(), None),
    }
}

fn truncate_volume_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if out.len() + ch.len_utf8() > 16 {
            break;
        }
        out.push(ch);
    }
    out
}

fn parse_part_spec(spec: &str) -> CkResult<(String, PathBuf)> {
    let Some((name, path)) = spec.split_once('=') else {
        return Err(CkError::InvalidArgument(format!(
            "invalid --part '{spec}': expected '<name>=<path>'"
        )));
    };
    let name = name.trim();
    let path = path.trim();
    if name.is_empty() || path.is_empty() {
        return Err(CkError::InvalidArgument(format!(
            "invalid --part '{spec}': name and path must be non-empty"
        )));
    }
    Ok((name.to_string(), PathBuf::from(path)))
}

fn parse_rkaf_entry(spec: &str) -> CkResult<(String, String, PathBuf)> {
    let Some((left, src)) = spec.split_once('=') else {
        return Err(CkError::InvalidArgument(format!(
            "invalid --entry '{spec}': expected '<name>:<relpath>=<src>'"
        )));
    };
    let Some((name, relpath)) = left.split_once(':') else {
        return Err(CkError::InvalidArgument(format!(
            "invalid --entry '{spec}': expected '<name>:<relpath>=<src>'"
        )));
    };
    let name = name.trim();
    let relpath = relpath.trim();
    let src = src.trim();
    if name.is_empty() || relpath.is_empty() || src.is_empty() {
        return Err(CkError::InvalidArgument(format!(
            "invalid --entry '{spec}': name, relpath, and src must all be non-empty"
        )));
    }
    Ok((name.to_string(), relpath.to_string(), PathBuf::from(src)))
}

fn looks_like_nb0(path: &Path) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    let file_len = meta.len();
    if file_len < 68 {
        return false;
    }
    let mut hdr = [0u8; 68];
    if file.read_exact(&mut hdr).is_err() {
        return false;
    }
    let count = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
    let Some(data_base) = count.checked_mul(64).and_then(|v| v.checked_add(4)) else {
        return false;
    };
    if count == 0 || count > 256 || data_base > file_len {
        return false;
    }
    // Entry layout: [offset: u32][size: u32][reserved: u64][filename: 48 bytes NUL-padded ASCII]
    let offset = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as u64;
    let size = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as u64;
    let Some(end) = data_base
        .checked_add(offset)
        .and_then(|v| v.checked_add(size))
    else {
        return false;
    };
    if end > file_len {
        return false;
    }
    let name_field = &hdr[20..68];
    let nul_pos = name_field
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(name_field.len());
    if nul_pos == 0 {
        return false;
    }
    name_field[..nul_pos]
        .iter()
        .all(|&b| b.is_ascii_graphic() || b == b' ')
}

fn is_tar_filename(lower: &str) -> bool {
    lower.ends_with(".tar")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tzst")
}

fn starts_with_magic(path: &Path, magic: &[u8]) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut buf = vec![0u8; magic.len()];
    file.read_exact(&mut buf).is_ok() && buf == magic
}

fn resolve_decompress_algo(src: &Path, arg: DecompressAlgoArg) -> CkResult<CompressionAlgo> {
    match arg {
        DecompressAlgoArg::Brotli => Ok(CompressionAlgo::Brotli),
        DecompressAlgoArg::Zstd => Ok(CompressionAlgo::Zstd),
        DecompressAlgoArg::Gzip => Ok(CompressionAlgo::Gzip),
        DecompressAlgoArg::Bzip2 => Ok(CompressionAlgo::Bzip2),
        DecompressAlgoArg::Xz => Ok(CompressionAlgo::Xz),
        DecompressAlgoArg::Lz4 => Ok(CompressionAlgo::Lz4Frame),
        DecompressAlgoArg::Lz4Legacy => Ok(CompressionAlgo::Lz4Legacy),
        DecompressAlgoArg::Auto => {
            let fmt = detect_file_format(src)?;
            match fmt {
                ImageFormat::Brotli => Ok(CompressionAlgo::Brotli),
                ImageFormat::Zstd => Ok(CompressionAlgo::Zstd),
                ImageFormat::Gzip => Ok(CompressionAlgo::Gzip),
                ImageFormat::Bzip2 => Ok(CompressionAlgo::Bzip2),
                ImageFormat::Xz => Ok(CompressionAlgo::Xz),
                ImageFormat::Lz4 => Ok(CompressionAlgo::Lz4Frame),
                ImageFormat::Lz4Legacy => Ok(CompressionAlgo::Lz4Legacy),
                other => {
                    if let Some(ext) = src.extension().and_then(|s| s.to_str()) {
                        match ext.to_ascii_lowercase().as_str() {
                            "br" => return Ok(CompressionAlgo::Brotli),
                            "zst" | "zstd" => return Ok(CompressionAlgo::Zstd),
                            "gz" => return Ok(CompressionAlgo::Gzip),
                            "bz2" => return Ok(CompressionAlgo::Bzip2),
                            "xz" => return Ok(CompressionAlgo::Xz),
                            "lz4" => return Ok(CompressionAlgo::Lz4Frame),
                            _ => {}
                        }
                    }
                    Err(CkError::Unsupported(format!(
                        "could not auto-detect compression format '{}' for '{}'; specify --algo explicitly",
                        other.as_str(),
                        src.display()
                    )))
                }
            }
        }
    }
}

pub fn run(cli: Cli, sink: &dyn ProgressSink) -> CkResult<()> {
    let as_json = cli.json;
    match cli.command {
        Command::Project { work_root, action } => cmd_project(work_root, action, as_json, sink),
        Command::Inspect { file, sha256 } => cmd_inspect(&file, sha256, as_json),
        Command::Sparse { action } => cmd_sparse(action, as_json, sink),
        Command::Super { action } => cmd_super(action, as_json, sink),
        Command::Gpt { action } => cmd_gpt(action, as_json, sink),
        Command::Payload { action } => cmd_payload(action, as_json, sink),
        Command::Sdat { action } => cmd_sdat(action, as_json, sink),
        Command::Fs { action } => cmd_fs(action, as_json, sink),
        Command::Boot { action } => cmd_boot(action, as_json, sink),
        Command::Cpio { action } => cmd_cpio(action, as_json),
        Command::Logo { action } => cmd_logo(action, as_json, sink),
        Command::Dtbo { action } => cmd_dtbo(action, as_json, sink),
        Command::Compress { action } => cmd_compress(action, as_json, sink),
        Command::Apk { action } => cmd_apk(action, as_json, sink),
        Command::Oem { action } => cmd_oem(action, as_json, sink),
        Command::Util { action } => cmd_util(action, as_json, sink),
        Command::Toolchains { ext_dir } => cmd_toolchains(ext_dir, as_json),
        Command::Mcp { work_root } => cmd_mcp(work_root),
    }
}

// ============================================================================
// Project Workspace Commands
// ============================================================================

fn cmd_project(
    work_root: Option<PathBuf>,
    action: ProjectCmd,
    as_json: bool,
    sink: &dyn ProgressSink,
) -> CkResult<()> {
    let engine = engine_for_work_root(work_root);
    match action {
        ProjectCmd::List => {
            let projects = engine.list_projects()?;
            if as_json {
                return print_json(&projects);
            }
            if projects.is_empty() {
                println!(
                    "No projects found under {}",
                    engine.settings().work_root_path().display()
                );
                return Ok(());
            }
            println!(
                "{:<24} {:>8} {:>8} {:>12}  PATH",
                "PROJECT", "PARTS", "UNPACKED", "SIZE"
            );
            for p in &projects {
                println!(
                    "{:<24} {:>8} {:>8} {:>12}  {}",
                    p.name,
                    p.partition_count,
                    p.unpacked_count,
                    human_bytes(p.total_bytes),
                    p.path
                );
            }
            println!("\nTotal: {} project(s)", projects.len());
            Ok(())
        }
        ProjectCmd::Create { name } => {
            let summary = engine.create_project(&name)?;
            if as_json {
                print_json(&summary)
            } else {
                println!("Created project '{}' at {}", summary.name, summary.path);
                Ok(())
            }
        }
        ProjectCmd::Rename { name, new_name } => {
            let summary = engine.rename_project(&name, &new_name)?;
            if as_json {
                print_json(&summary)
            } else {
                println!(
                    "Renamed project '{}' -> '{}' ({})",
                    name, summary.name, summary.path
                );
                Ok(())
            }
        }
        ProjectCmd::Delete { name } => {
            engine.delete_project(&name)?;
            if as_json {
                print_json(&json!({
                    "deleted": true,
                    "project": name,
                }))
            } else {
                println!("Deleted project '{name}'");
                Ok(())
            }
        }
        ProjectCmd::Summary { name } => {
            let summary = engine.project_summary(&name)?;
            if as_json {
                return print_json(&summary);
            }
            println!("Project:    {}", summary.project);
            println!("Work Path:  {}", summary.work_path);
            println!("Output:     {}", summary.output_path);
            println!(
                "Total Size: {} ({} files, {} dirs)",
                human_bytes(summary.total_bytes),
                summary.file_count,
                summary.dir_count
            );
            let dev = &summary.device;
            if dev.brand.is_some()
                || dev.model.is_some()
                || dev.device.is_some()
                || dev.android_version.is_some()
            {
                println!("\nDevice Info:");
                if let Some(v) = &dev.brand {
                    println!("  Brand:          {v}");
                }
                if let Some(v) = &dev.model {
                    println!("  Model:          {v}");
                }
                if let Some(v) = &dev.device {
                    println!("  Device:         {v}");
                }
                if let Some(v) = &dev.android_version {
                    println!("  Android:        {v}");
                }
                if let Some(v) = &dev.os_version {
                    println!("  OS Version:     {v}");
                }
                if let Some(v) = &dev.security_patch {
                    println!("  Security Patch: {v}");
                }
            }
            println!("\nPartitions ({}):", summary.partitions.len());
            for p in &summary.partitions {
                println!(
                    "  {:<22} {:<10} {:<10} {:>12}  {}",
                    p.name,
                    p.kind,
                    p.format,
                    human_bytes(p.size_bytes),
                    if p.in_output { "[out]" } else { "" }
                );
            }
            Ok(())
        }
        ProjectCmd::Partitions { name } => {
            let parts = engine.scan_partitions(&name)?;
            if as_json {
                return print_json(&parts);
            }
            if parts.is_empty() {
                println!("No partitions or image files found in project '{name}'");
                return Ok(());
            }
            println!(
                "{:<22} {:<10} {:<10} {:>12} {:<6} FILE",
                "PARTITION", "KIND", "FORMAT", "SIZE", "LOC"
            );
            for p in &parts {
                let loc = if p.in_output { "out" } else { "work" };
                println!(
                    "{:<22} {:<10} {:<10} {:>12} {:<6} {}",
                    p.name,
                    p.kind,
                    p.format,
                    human_bytes(p.size_bytes),
                    loc,
                    p.file_name
                );
            }
            println!("\nTotal: {} item(s)", parts.len());
            Ok(())
        }
        ProjectCmd::Import {
            name,
            source_path,
            auto_unpack,
        } => {
            let req = ImportRequest {
                source_path: source_path.to_string_lossy().to_string(),
                source_name: None,
                auto_unpack: Some(auto_unpack),
            };
            let files = engine.import_source_sync(&name, &req, sink)?;
            if as_json {
                print_json(&json!({
                    "project": name,
                    "sourcePath": source_path,
                    "autoUnpack": auto_unpack,
                    "count": files.len(),
                    "files": files,
                }))
            } else {
                println!(
                    "Imported {} artifact(s) into project '{name}':",
                    files.len()
                );
                for f in &files {
                    println!("  {}", f.display());
                }
                Ok(())
            }
        }
        ProjectCmd::Unpack {
            name,
            partitions,
            source_kind,
            delete_source,
        } => {
            let req = UnpackRequest {
                partitions: partitions.unwrap_or_default(),
                source_kind: source_kind.map(|k| k.as_str().to_string()),
                delete_source,
            };
            let produced = engine.unpack_partitions_sync(&name, &req, sink)?;
            if as_json {
                print_json(&json!({
                    "project": name,
                    "count": produced.len(),
                    "outputs": produced,
                }))
            } else {
                println!("Unpacked {} item(s) in project '{name}':", produced.len());
                for p in &produced {
                    println!("  {}", p.display());
                }
                Ok(())
            }
        }
        ProjectCmd::Pack {
            name,
            partitions,
            output_format,
            fs_convert,
            origin_fs,
            target_fs,
            erofs_compression,
            erofs_level,
            erofs_legacy,
            ext4_packer,
            ext4_keep_origin_size,
            f2fs_readonly,
            f2fs_compress,
            brotli_quality,
            dat_version,
            utc,
            no_patch_fs_config,
            no_patch_file_contexts,
            remove_source_dir,
        } => {
            let req = PackRequest {
                partitions,
                output_format: output_format.as_str().to_string(),
                fs_convert,
                origin_fs,
                target_fs: target_fs.map(|t| t.as_str().to_string()),
                erofs_compression: erofs_compression.as_str().to_string(),
                erofs_level,
                erofs_legacy_compress: erofs_legacy,
                ext4_packer: ext4_packer.as_str().to_string(),
                ext4_keep_origin_size,
                f2fs_read_only: f2fs_readonly,
                f2fs_compress,
                brotli_quality,
                dat_version,
                utc_timestamp: utc,
                patch_fs_config: !no_patch_fs_config,
                patch_file_contexts: !no_patch_file_contexts,
                remove_source_dir,
            };
            let outputs = engine.pack_partitions_sync(&name, &req, sink)?;
            if as_json {
                print_json(&json!({
                    "project": name,
                    "count": outputs.len(),
                    "outputs": outputs,
                }))
            } else {
                println!("Packed {} partition(s) in project '{name}':", outputs.len());
                for p in &outputs {
                    println!("  {}", p.display());
                }
                Ok(())
            }
        }
        ProjectCmd::Convert {
            name,
            files,
            dst,
            src,
            brotli_quality,
            zstd_level,
            dat_version,
            delete_source,
        } => {
            let req = ConvertRequest {
                files,
                src_format: src,
                dst_format: dst.as_str().to_string(),
                brotli_quality,
                zstd_level,
                dat_version,
                delete_source,
            };
            let outputs = engine.convert_images_sync(&name, &req, sink)?;
            if as_json {
                print_json(&json!({
                    "project": name,
                    "dstFormat": req.dst_format,
                    "count": outputs.len(),
                    "outputs": outputs,
                }))
            } else {
                println!(
                    "Converted {} file(s) to '{}' in project '{name}':",
                    outputs.len(),
                    req.dst_format
                );
                for p in &outputs {
                    println!("  {}", p.display());
                }
                Ok(())
            }
        }
        ProjectCmd::PackSuper {
            name,
            partitions,
            group,
            block_device,
            size,
            slot_mode,
            sparse,
            readonly,
            delete_source,
        } => {
            let req = PackSuperRequest {
                partitions,
                group_name: group,
                block_device_name: block_device,
                super_size_bytes: size,
                slot_mode: slot_mode.as_str().to_string(),
                sparse,
                readonly,
                delete_source,
            };
            let info = engine.pack_super_sync(&name, &req, sink)?;
            if as_json {
                print_json(&info)
            } else {
                let total = info.block_devices.first().map(|d| d.size).unwrap_or(0);
                println!(
                    "Packed super.img for project '{name}' ({}, {} partitions, sparse={}, slot_mode={:?})",
                    human_bytes(total),
                    info.partitions.len(),
                    info.sparse,
                    info.slot_mode
                );
                Ok(())
            }
        }
        ProjectCmd::PackZip {
            name,
            output,
            hybrid,
            device_code,
            zstd_threshold_mb,
        } => {
            let req = PackZipRequest {
                output_path: output.map(|p| p.to_string_lossy().to_string()),
                hybrid_mode: hybrid,
                device_code,
                zstd_threshold_mb: Some(zstd_threshold_mb),
            };
            let zip_path = engine.pack_rom_zip_sync(&name, &req, sink)?;
            let size_bytes = fs::metadata(&zip_path).map(|m| m.len()).unwrap_or(0);
            if as_json {
                print_json(&json!({
                    "project": name,
                    "zipPath": zip_path,
                    "hybrid": hybrid,
                    "sizeBytes": size_bytes,
                }))
            } else {
                println!(
                    "Created ROM ZIP {} ({}, hybrid={})",
                    zip_path.display(),
                    human_bytes(size_bytes),
                    hybrid
                );
                Ok(())
            }
        }
        ProjectCmd::PatchMeta {
            name,
            partitions,
            no_fs_config,
            no_file_contexts,
        } => {
            let req = PatchMetadataRequest {
                partitions,
                patch_fs_config: !no_fs_config,
                patch_file_contexts: !no_file_contexts,
            };
            let reports = engine.patch_metadata_sync(&name, &req, sink)?;
            if as_json {
                let items: Vec<Value> = reports
                    .into_iter()
                    .map(|(part, fs_cfg, fc)| {
                        json!({
                            "partition": part,
                            "fsConfig": fs_cfg,
                            "fileContexts": fc,
                        })
                    })
                    .collect();
                print_json(&json!({
                    "project": name,
                    "results": items,
                }))
            } else {
                for (part, fs_cfg, fc) in &reports {
                    println!("Partition: {part}");
                    if let Some(r) = fs_cfg {
                        println!(
                            "  fs_config:     +{} added, {} kept, {} duplicates removed",
                            r.added, r.kept, r.duplicates_removed
                        );
                    }
                    if let Some(r) = fc {
                        println!(
                            "  file_contexts: +{} added, {} kept, {} duplicates removed",
                            r.added, r.kept, r.duplicates_removed
                        );
                    }
                }
                Ok(())
            }
        }
        ProjectCmd::ApkList { name } => {
            let apks = engine.scan_apks(&name, sink)?;
            if as_json {
                return print_json(&apks);
            }
            if apks.is_empty() {
                println!("No APK files found in project '{name}'");
                return Ok(());
            }
            println!(
                "{:<36} {:<14} {:<10} {:>10}  PATH",
                "PACKAGE", "VERSION", "PARTITION", "SIZE"
            );
            for apk in &apks {
                println!(
                    "{:<36} {:<14} {:<10} {:>10}  {}",
                    apk.package_name,
                    apk.version_name,
                    apk.partition,
                    human_bytes(apk.size_bytes),
                    apk.rel_path
                );
            }
            println!("\nTotal: {} APK(s)", apks.len());
            Ok(())
        }
        ProjectCmd::ApkRemove {
            name,
            rel_paths,
            no_backup,
        } => {
            let (removed, remaining_backups) = engine.remove_apks(&name, &rel_paths, !no_backup)?;
            if as_json {
                print_json(&json!({
                    "project": name,
                    "removed": removed,
                    "backedUp": !no_backup,
                    "backupCount": remaining_backups,
                }))
            } else {
                println!(
                    "Removed {removed} APK(s) from project '{name}' (backup={}, total backups={remaining_backups})",
                    !no_backup
                );
                Ok(())
            }
        }
        ProjectCmd::ApkRestore { name, rel_paths } => {
            let (restored, remaining_backups) = engine.restore_apks(&name, rel_paths.as_deref())?;
            if as_json {
                print_json(&json!({
                    "project": name,
                    "restored": restored,
                    "backupCount": remaining_backups,
                }))
            } else {
                println!(
                    "Restored {restored} APK(s) in project '{name}' (remaining backups={remaining_backups})"
                );
                Ok(())
            }
        }
    }
}

// ============================================================================
// Standalone Commands
// ============================================================================

fn cmd_inspect(file: &Path, sha256: bool, as_json: bool) -> CkResult<()> {
    let info = inspect_file_full(file, sha256)?;
    if as_json {
        return print_json(&info);
    }
    println!("File:    {}", info.path);
    println!("Format:  {}", info.format);
    println!(
        "Size:    {} ({} bytes)",
        human_bytes(info.size_bytes),
        info.size_bytes
    );
    if let Some(digest) = &info.sha256 {
        println!("SHA-256: {digest}");
    }
    if !info.details.is_empty() {
        println!();
        for row in &info.details {
            println!("{:<22} {}", format!("{}:", row.key), row.value);
        }
    }
    Ok(())
}

fn cmd_sparse(action: SparseCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        SparseCmd::Simg2img { src, dst } => {
            let raw_bytes = simg2img(&src, &dst, sink)?;
            if as_json {
                print_json(&json!({
                    "src": src,
                    "dst": dst,
                    "rawBytes": raw_bytes,
                }))
            } else {
                println!(
                    "Converted sparse image to {} ({}, {} bytes)",
                    dst.display(),
                    human_bytes(raw_bytes),
                    raw_bytes
                );
                Ok(())
            }
        }
        SparseCmd::Img2simg {
            src,
            dst,
            block_size,
            max_chunk_bytes,
        } => {
            let info = img2simg(&src, &dst, block_size, max_chunk_bytes, sink)?;
            if as_json {
                print_json(&info)
            } else {
                println!(
                    "Created sparse image {} ({} -> {}, {} chunks, block_size={})",
                    dst.display(),
                    human_bytes(info.raw_size),
                    human_bytes(info.sparse_size),
                    info.header.total_chunks,
                    info.header.block_size
                );
                Ok(())
            }
        }
        SparseCmd::Merge {
            output,
            inputs,
            no_sort,
        } => {
            let raw_bytes = merge_sparse_images_with_sort(&inputs, &output, !no_sort, sink)?;
            if as_json {
                print_json(&json!({
                    "output": output,
                    "inputCount": inputs.len(),
                    "rawBytes": raw_bytes,
                }))
            } else {
                println!(
                    "Merged {} sparse image(s) into {} ({}, {} bytes)",
                    inputs.len(),
                    output.display(),
                    human_bytes(raw_bytes),
                    raw_bytes
                );
                Ok(())
            }
        }
    }
}

fn cmd_super(action: SuperCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        SuperCmd::Inspect { file } => {
            let info = inspect_super(&file)?;
            if as_json {
                return print_json(&info);
            }
            println!("Sparse:     {}", info.sparse);
            println!("Slot Mode:  {:?}", info.slot_mode);
            println!(
                "Metadata:   v{}.{} (slots={}, max_size={})",
                info.header.major_version,
                info.header.minor_version,
                info.geometry.metadata_slot_count,
                info.geometry.metadata_max_size
            );
            println!("\nBlock Devices ({}):", info.block_devices.len());
            for dev in &info.block_devices {
                println!(
                    "  {:<16} size={} ({} bytes) first_sector={}",
                    dev.partition_name,
                    human_bytes(dev.size),
                    dev.size,
                    dev.first_logical_sector
                );
            }
            println!("\nGroups ({}):", info.groups.len());
            for g in &info.groups {
                println!(
                    "  {:<28} used={} max={}",
                    g.name,
                    human_bytes(g.used_bytes),
                    human_bytes(g.maximum_size)
                );
            }
            println!("\nPartitions ({}):", info.partitions.len());
            for p in &info.partitions {
                println!(
                    "  {:<24} {:>12}  group={} extents={}",
                    p.name,
                    human_bytes(p.size_bytes),
                    p.group_name,
                    p.num_extents
                );
            }
            Ok(())
        }
        SuperCmd::Unpack {
            src,
            out_dir,
            partitions,
        } => {
            let paths = unpack_super(&src, &out_dir, partitions.as_deref(), sink)?;
            if as_json {
                print_json(&json!({
                    "outDir": out_dir,
                    "count": paths.len(),
                    "files": paths,
                }))
            } else {
                println!(
                    "Extracted {} partition(s) to {}:",
                    paths.len(),
                    out_dir.display()
                );
                for p in &paths {
                    println!("  {}", p.display());
                }
                Ok(())
            }
        }
        SuperCmd::Pack {
            out_img,
            group,
            size,
            slot_mode,
            sparse,
            readonly,
            block_device,
            parts,
        } => {
            let parsed_parts = parts
                .iter()
                .map(|s| parse_part_spec(s))
                .collect::<CkResult<Vec<_>>>()?;
            let cfg = SuperPackConfig {
                output_path: out_img.clone(),
                partitions: parsed_parts,
                group_name: group,
                block_device_name: block_device,
                super_size_bytes: size,
                slot_mode: slot_mode.into(),
                sparse,
                readonly,
            };
            let info = pack_super(&cfg, sink)?;
            if as_json {
                print_json(&info)
            } else {
                let total = info.block_devices.first().map(|d| d.size).unwrap_or(0);
                println!(
                    "Packed super image {} ({}, {} partitions, sparse={}, slot_mode={:?})",
                    out_img.display(),
                    human_bytes(total),
                    info.partitions.len(),
                    info.sparse,
                    info.slot_mode
                );
                Ok(())
            }
        }
    }
}

fn cmd_gpt(action: GptCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        GptCmd::Inspect { file } => {
            require_file(&file, "GPT image")?;
            let info = inspect_gpt(&file)?;
            if as_json {
                return print_json(&info);
            }
            println!("Sector Size:  {} bytes", info.sector_size);
            println!("Disk GUID:    {}", info.header.disk_guid);
            println!(
                "Usable LBAs:  {}..={}",
                info.header.first_usable_lba, info.header.last_usable_lba
            );
            println!("\nPartitions ({}):", info.partitions.len());
            for p in &info.partitions {
                println!(
                    "  #{:<3} {:<24} {:>12}  LBA {}..={}",
                    p.index,
                    p.name,
                    human_bytes(p.size_bytes),
                    p.first_lba,
                    p.last_lba
                );
            }
            Ok(())
        }
        GptCmd::Extract {
            src,
            out_dir,
            partitions,
        } => {
            require_file(&src, "GPT image")?;
            let paths = extract_gpt_partitions(&src, &out_dir, partitions.as_deref(), sink)?;
            if as_json {
                print_json(&json!({
                    "outDir": out_dir,
                    "count": paths.len(),
                    "files": paths,
                }))
            } else {
                println!(
                    "Extracted {} GPT partition(s) to {}:",
                    paths.len(),
                    out_dir.display()
                );
                for p in &paths {
                    println!("  {}", p.display());
                }
                Ok(())
            }
        }
    }
}

fn cmd_payload(action: PayloadCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        PayloadCmd::Inspect { file } => {
            let info = inspect_payload(&file)?;
            if as_json {
                return print_json(&info);
            }
            println!("Version:     {}", info.version);
            println!("Minor:       {}", info.minor_version);
            println!("Block Size:  {} bytes", info.block_size);
            if let Some(patch) = &info.security_patch_level {
                println!("Sec Patch:   {patch}");
            }
            println!("\nPartitions ({}):", info.partitions.len());
            for p in &info.partitions {
                println!(
                    "  {:<24} {:>12}  ops={}",
                    p.name,
                    human_bytes(p.size),
                    p.operation_count
                );
            }
            Ok(())
        }
        PayloadCmd::Unpack {
            src,
            out_dir,
            partitions,
            no_verify,
        } => {
            let paths = extract_payload_partitions(
                &src,
                &out_dir,
                partitions.as_deref(),
                !no_verify,
                sink,
            )?;
            if as_json {
                print_json(&json!({
                    "outDir": out_dir,
                    "verified": !no_verify,
                    "count": paths.len(),
                    "files": paths,
                }))
            } else {
                println!(
                    "Extracted {} partition(s) from payload to {}:",
                    paths.len(),
                    out_dir.display()
                );
                for p in &paths {
                    println!("  {}", p.display());
                }
                Ok(())
            }
        }
    }
}

fn cmd_sdat(action: SdatCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        SdatCmd::ToImg {
            transfer_list,
            new_dat,
            out_img,
        } => {
            let is_brotli = detect_file_format(&new_dat)? == ImageFormat::Brotli;
            let version = if is_brotli {
                sdat_br_to_img(&transfer_list, &new_dat, &out_img, sink)?
            } else {
                sdat2img(&transfer_list, &new_dat, &out_img, sink)?
            };
            if as_json {
                print_json(&json!({
                    "transferList": transfer_list,
                    "newDat": new_dat,
                    "outImg": out_img,
                    "version": version,
                    "brotli": is_brotli,
                }))
            } else {
                println!(
                    "Reconstructed {} (transfer list v{}, brotli={})",
                    out_img.display(),
                    version,
                    is_brotli
                );
                Ok(())
            }
        }
        SdatCmd::FromImg {
            src_img,
            out_dir,
            name,
            version,
            brotli_quality,
            no_brotli,
        } => {
            let out = if no_brotli {
                img2sdat(&src_img, &out_dir, &name, version, sink)?
            } else {
                img_to_sdat_br(&src_img, &out_dir, &name, version, brotli_quality, sink)?
            };
            if as_json {
                print_json(&out)
            } else {
                println!(
                    "Generated block OTA files (v{}, {} blocks):",
                    out.version, out.total_blocks
                );
                println!("  transfer_list: {}", out.transfer_list.display());
                println!("  new_dat:       {}", out.new_dat.display());
                println!("  patch_dat:     {}", out.patch_dat.display());
                Ok(())
            }
        }
    }
}

fn cmd_fs(action: FsCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        FsCmd::Extract {
            img,
            out_dir,
            config_dir,
            name,
        } => {
            let fmt = detect_file_format(&img)?;
            let summary = match fmt {
                ImageFormat::Ext4 => extract_ext4(&img, &out_dir, &config_dir, &name, sink)?,
                ImageFormat::Erofs => extract_erofs(&img, &out_dir, &config_dir, &name, sink)?,
                ImageFormat::F2fs => extract_f2fs(&img, &out_dir, &config_dir, &name, sink)?,
                ImageFormat::Sparse => {
                    return Err(CkError::Unsupported(
                        "image is Android sparse; convert with 'sparse simg2img' before 'fs extract'"
                            .into(),
                    ));
                }
                other => {
                    return Err(CkError::Unsupported(format!(
                        "unsupported filesystem format '{}' for '{}' (expected ext4, erofs, or f2fs)",
                        other.as_str(),
                        img.display()
                    )));
                }
            };
            if as_json {
                print_json(&json!({
                    "format": fmt.as_str(),
                    "partition": name,
                    "outDir": out_dir,
                    "configDir": config_dir,
                    "summary": summary,
                }))
            } else {
                println!(
                    "Extracted {} image '{}' to {} ({} files, {} dirs, {} symlinks, {})",
                    fmt.as_str().to_uppercase(),
                    name,
                    out_dir.display(),
                    summary.files,
                    summary.dirs,
                    summary.symlinks,
                    human_bytes(summary.total_bytes)
                );
                Ok(())
            }
        }
        FsCmd::PackErofs {
            src_dir,
            out_img,
            config_dir,
            name,
            compression,
            level,
            lz4,
            block_size,
            volume_name,
        } => {
            let chosen_arg = match compression {
                Some(c) => c,
                None if lz4 => ErofsCompressionArg::Lz4,
                None => ErofsCompressionArg::None,
            };
            let chosen_comp: ErofsCompression = chosen_arg.into();
            let vol = truncate_volume_name(volume_name.as_deref().unwrap_or(&name));
            let base = ErofsPackOptions {
                block_size,
                volume_name: vol,
                uuid: [0; 16],
                build_time: 0,
                lz4: chosen_comp == ErofsCompression::Lz4,
            };
            let opts = ErofsCompressionOptions {
                base,
                compression: chosen_comp,
                lz4hc_level: level,
            };
            let info = pack_erofs_builtin(&src_dir, &out_img, &config_dir, &name, &opts, sink)?;
            if as_json {
                print_json(&info)
            } else {
                let bytes = info.blocks as u64 * info.block_size as u64;
                println!(
                    "Packed EROFS image {} ({} blocks x {} B = {}, compression={}, level={})",
                    out_img.display(),
                    info.blocks,
                    info.block_size,
                    human_bytes(bytes),
                    chosen_arg.as_str(),
                    level
                );
                Ok(())
            }
        }
        FsCmd::PackExt4 {
            src_dir,
            out_img,
            config_dir,
            name,
            size,
            mount_point,
            volume_name,
            utc,
        } => {
            let mp = mount_point.unwrap_or_else(|| format!("/{name}"));
            let vol = volume_name.map(|v| truncate_volume_name(&v));
            let opts = Ext4PackOptions {
                volume_name: vol,
                mount_point: mp.clone(),
                block_size: 4096,
                size_bytes: size,
                timestamp: utc,
                uuid: None,
            };
            let info = pack_ext4_builtin(&src_dir, &out_img, &config_dir, &name, &opts, sink)?;
            if as_json {
                print_json(&info)
            } else {
                let bytes = info.blocks_count * info.block_size as u64;
                println!(
                    "Packed EXT4 image {} ({} blocks x {} B = {}, mount={})",
                    out_img.display(),
                    info.blocks_count,
                    info.block_size,
                    human_bytes(bytes),
                    mp
                );
                Ok(())
            }
        }
        FsCmd::ResizeExt4 {
            img_path,
            new_size_bytes,
        } => {
            let resulting = resize_ext4(&img_path, new_size_bytes, sink)?;
            if as_json {
                print_json(&json!({
                    "imgPath": img_path,
                    "sizeBytes": resulting,
                }))
            } else {
                println!(
                    "Resized EXT4 image {} to {} ({} bytes)",
                    img_path.display(),
                    human_bytes(resulting),
                    resulting
                );
                Ok(())
            }
        }
        FsCmd::PatchMeta {
            root_dir,
            config_dir,
            name,
        } => {
            let fs_config_path = config_dir.join(format!("{name}_fs_config"));
            let file_contexts_path = config_dir.join(format!("{name}_file_contexts"));
            let fs_report = patch_fs_config(&root_dir, &fs_config_path, &name)?;
            let fc_report = patch_file_contexts(&root_dir, &file_contexts_path, &name, None)?;
            if as_json {
                print_json(&json!({
                    "partition": name,
                    "fsConfigPath": fs_config_path,
                    "fileContextsPath": file_contexts_path,
                    "fsConfig": fs_report,
                    "fileContexts": fc_report,
                }))
            } else {
                println!(
                    "fs_config     ({}): +{} added, {} kept, {} duplicates removed",
                    fs_config_path.display(),
                    fs_report.added,
                    fs_report.kept,
                    fs_report.duplicates_removed
                );
                println!(
                    "file_contexts ({}): +{} added, {} kept, {} duplicates removed",
                    file_contexts_path.display(),
                    fc_report.added,
                    fc_report.kept,
                    fc_report.duplicates_removed
                );
                Ok(())
            }
        }
        FsCmd::RepairSymlinks { root_dir } => {
            let repaired = repair_windows_symlinks(&root_dir)?;
            if as_json {
                print_json(&json!({
                    "rootDir": root_dir,
                    "repairedCount": repaired,
                }))
            } else {
                println!(
                    "Repaired {repaired} Windows symlink(s) under {}",
                    root_dir.display()
                );
                Ok(())
            }
        }
    }
}

fn cmd_boot(action: BootCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        BootCmd::Unpack {
            img,
            out_dir,
            no_ramdisk,
        } => {
            let info = unpack_boot(&img, &out_dir, !no_ramdisk, sink)?;
            if as_json {
                print_json(&info)
            } else {
                println!(
                    "Unpacked {} (v{}, page_size={}, kernel={} B, ramdisk={} B) to {}",
                    info.magic,
                    info.header_version,
                    info.page_size,
                    info.kernel_size,
                    info.ramdisk_size,
                    out_dir.display()
                );
                Ok(())
            }
        }
        BootCmd::Repack {
            unpacked_dir,
            out_img,
        } => {
            let info = repack_boot(&unpacked_dir, &out_img, sink)?;
            if as_json {
                print_json(&info)
            } else {
                println!(
                    "Repacked {} (v{}, page_size={}, kernel={} B, ramdisk={} B) to {}",
                    info.magic,
                    info.header_version,
                    info.page_size,
                    info.kernel_size,
                    info.ramdisk_size,
                    out_img.display()
                );
                Ok(())
            }
        }
    }
}

fn cmd_cpio(action: CpioCmd, as_json: bool) -> CkResult<()> {
    match action {
        CpioCmd::Extract {
            cpio_file,
            out_dir,
            manifest,
        } => {
            require_file(&cpio_file, "CPIO archive")?;
            let data = fs::read(&cpio_file)?;
            let count = extract_cpio(&data, &out_dir, &manifest)?;
            if as_json {
                print_json(&json!({
                    "src": cpio_file,
                    "outDir": out_dir,
                    "manifest": manifest,
                    "entryCount": count,
                }))
            } else {
                println!(
                    "Extracted {count} CPIO entry(ies) to {} (manifest: {})",
                    out_dir.display(),
                    manifest.display()
                );
                Ok(())
            }
        }
        CpioCmd::Pack {
            src_dir,
            out_cpio,
            manifest,
        } => {
            let bytes = pack_cpio(&src_dir, manifest.as_deref())?;
            write_file_atomic(&out_cpio, &bytes)?;
            if as_json {
                print_json(&json!({
                    "srcDir": src_dir,
                    "outCpio": out_cpio,
                    "manifest": manifest,
                    "sizeBytes": bytes.len(),
                }))
            } else {
                println!(
                    "Packed CPIO archive {} ({}, {} bytes)",
                    out_cpio.display(),
                    human_bytes(bytes.len() as u64),
                    bytes.len()
                );
                Ok(())
            }
        }
    }
}

fn cmd_logo(action: LogoCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        LogoCmd::Unpack { img_path, out_dir } => {
            require_file(&img_path, "logo image")?;
            let fmt = detect_file_format(&img_path)?;
            let (label, count) = if fmt == ImageFormat::Logo {
                ("xiaomi", unpack_xiaomi_logo(&img_path, &out_dir, sink)?)
            } else if fmt == ImageFormat::GuokeLogo {
                unpack_guoke_logo(&img_path, &out_dir)?;
                ("guoke", 1usize)
            } else if fmt == ImageFormat::Splash || starts_with_magic(&img_path, b"SPLASH!!") {
                ("splash", unpack_splash(&img_path, &out_dir)?)
            } else {
                return Err(CkError::Unsupported(format!(
                    "unsupported or unrecognized logo format '{}' for '{}' (expected Xiaomi LOGO!!!!, GuoKeLogo, or SPLASH!!)",
                    fmt.as_str(),
                    img_path.display()
                )));
            };
            if as_json {
                print_json(&json!({
                    "format": label,
                    "src": img_path,
                    "outDir": out_dir,
                    "count": count,
                }))
            } else {
                println!(
                    "Unpacked {label} logo {} -> {} ({count} item(s))",
                    img_path.display(),
                    out_dir.display()
                );
                Ok(())
            }
        }
        LogoCmd::Repack {
            src_dir,
            out_img,
            format,
            origin_logo,
        } => {
            if !src_dir.is_dir() {
                return Err(CkError::NotFound(format!(
                    "logo source directory not found: {}",
                    src_dir.display()
                )));
            }
            let resolved = match format {
                LogoFormatArg::Xiaomi => "xiaomi",
                LogoFormatArg::Guoke => "guoke",
                LogoFormatArg::Splash => "splash",
                LogoFormatArg::Auto => {
                    if origin_logo.is_some() {
                        "xiaomi"
                    } else if src_dir.join("header").is_file()
                        && src_dir.join("image.jpg").is_file()
                    {
                        "guoke"
                    } else if src_dir.join("splash_meta.json").is_file()
                        || src_dir.join("splash1.png").is_file()
                    {
                        "splash"
                    } else if src_dir.join("0.bmp").is_file() {
                        "xiaomi"
                    } else {
                        return Err(CkError::InvalidArgument(format!(
                            "unable to auto-detect logo format in {}; specify --format xiaomi|guoke|splash",
                            src_dir.display()
                        )));
                    }
                }
            };

            let count = match resolved {
                "xiaomi" => {
                    let origin = origin_logo.as_deref().ok_or_else(|| {
                        CkError::InvalidArgument(
                            "--origin-logo <path> is required when repacking Xiaomi LOGO!!!! images"
                                .into(),
                        )
                    })?;
                    repack_xiaomi_logo(origin, &src_dir, &out_img, sink)?
                }
                "guoke" => {
                    repack_guoke_logo(&src_dir, &out_img)?;
                    1
                }
                "splash" => repack_splash(&src_dir, &out_img)?,
                _ => unreachable!(),
            };

            if as_json {
                print_json(&json!({
                    "format": resolved,
                    "srcDir": src_dir,
                    "outImg": out_img,
                    "count": count,
                }))
            } else {
                println!(
                    "Repacked {resolved} logo {} ({count} item(s))",
                    out_img.display()
                );
                Ok(())
            }
        }
    }
}

fn cmd_dtbo(action: DtboCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        DtboCmd::Dump { img, out_dir } => {
            let info = dump_dtbo(&img, &out_dir, sink)?;
            if as_json {
                print_json(&info)
            } else {
                println!(
                    "Dumped {} DTBO entries (v{}, page_size={}) to {}",
                    info.dt_entry_count,
                    info.version,
                    info.page_size,
                    out_dir.display()
                );
                Ok(())
            }
        }
        DtboCmd::Create {
            unpacked_dir,
            out_img,
        } => {
            let info = create_dtbo(&unpacked_dir, &out_img, sink)?;
            if as_json {
                print_json(&info)
            } else {
                println!(
                    "Created DTBO image {} ({} entries, {} bytes, v{})",
                    out_img.display(),
                    info.dt_entry_count,
                    info.total_size,
                    info.version
                );
                Ok(())
            }
        }
    }
}

fn cmd_compress(action: CompressCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        CompressCmd::Pack {
            src,
            dst,
            algo,
            level,
        } => {
            require_file(&src, "input file")?;
            let codec: CompressionAlgo = algo.into();
            let input_bytes = compress_file(codec, &src, &dst, level, sink)?;
            let output_bytes = fs::metadata(&dst)?.len();
            if as_json {
                print_json(&json!({
                    "algo": codec,
                    "level": level,
                    "src": src,
                    "dst": dst,
                    "inputBytes": input_bytes,
                    "outputBytes": output_bytes,
                }))
            } else {
                println!(
                    "Compressed {} -> {} ({:?}, level={}, {} -> {})",
                    src.display(),
                    dst.display(),
                    codec,
                    level,
                    human_bytes(input_bytes),
                    human_bytes(output_bytes)
                );
                Ok(())
            }
        }
        CompressCmd::Unpack { src, dst, algo } => {
            require_file(&src, "compressed file")?;
            let codec = resolve_decompress_algo(&src, algo)?;
            let output_bytes = decompress_file(codec, &src, &dst, sink)?;
            if as_json {
                print_json(&json!({
                    "algo": codec,
                    "src": src,
                    "dst": dst,
                    "outputBytes": output_bytes,
                }))
            } else {
                println!(
                    "Decompressed {} -> {} ({:?}, {})",
                    src.display(),
                    dst.display(),
                    codec,
                    human_bytes(output_bytes)
                );
                Ok(())
            }
        }
    }
}

fn cmd_apk(action: ApkCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        ApkCmd::Scan { dir } => {
            let apks = scan_project_apks(&dir, sink)?;
            if as_json {
                return print_json(&apks);
            }
            if apks.is_empty() {
                println!("No APK files found in {}", dir.display());
                return Ok(());
            }
            println!(
                "{:<36} {:<14} {:<10} {:>10}  PATH",
                "PACKAGE", "VERSION", "PARTITION", "SIZE"
            );
            for apk in &apks {
                println!(
                    "{:<36} {:<14} {:<10} {:>10}  {}",
                    apk.package_name,
                    apk.version_name,
                    apk.partition,
                    human_bytes(apk.size_bytes),
                    apk.rel_path
                );
            }
            println!("\nTotal: {} APK(s)", apks.len());
            Ok(())
        }
        ApkCmd::Inspect { apk_file } => {
            require_file(&apk_file, "APK file")?;
            let root = apk_file.parent().unwrap_or_else(|| Path::new("."));
            let entry = inspect_apk(&apk_file, root)?;
            if as_json {
                return print_json(&entry);
            }
            println!("Package:      {}", entry.package_name);
            println!("Label:        {}", entry.label);
            println!(
                "Version:      {} (code {})",
                entry.version_name, entry.version_code
            );
            if let Some(sdk) = entry.min_sdk {
                println!("Min SDK:      {sdk}");
            }
            if let Some(sdk) = entry.target_sdk {
                println!("Target SDK:   {sdk}");
            }
            println!("Partition:    {}", entry.partition);
            println!("Category:     {}", entry.category);
            println!(
                "Size:         {} ({} bytes)",
                human_bytes(entry.size_bytes),
                entry.size_bytes
            );
            println!(
                "Icon:         {}",
                if entry.icon_data_url.is_some() {
                    "embedded"
                } else {
                    "none"
                }
            );
            println!("Path:         {}", apk_file.display());
            Ok(())
        }
    }
}

fn cmd_oem(action: OemCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        OemCmd::Unpack { file, out_dir } => {
            require_file(&file, "OEM container file")?;
            let fmt = detect_file_format(&file)?;
            let lower = file
                .file_name()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();

            let (detected_label, count, files): (&str, usize, Option<Vec<PathBuf>>) = if fmt
                == ImageFormat::Tar
                || is_tar_filename(&lower)
                || matches!(fmt, ImageFormat::Gzip | ImageFormat::Zstd) && is_tar_filename(&lower)
            {
                let n = extract_tar_safe(&file, &out_dir, sink)?;
                ("tar", n, None)
            } else if fmt == ImageFormat::UpdateApp
                || lower == "update.app"
                || lower.ends_with(".app")
            {
                let list = extract_update_app(&file, &out_dir, None, sink)?;
                ("update_app", list.len(), Some(list))
            } else if fmt == ImageFormat::Pac || lower.ends_with(".pac") {
                let list = extract_pac(&file, &out_dir, sink)?;
                ("pac", list.len(), Some(list))
            } else if fmt == ImageFormat::Kdz || lower.ends_with(".kdz") {
                let list = extract_kdz(&file, &out_dir, sink)?;
                ("kdz", list.len(), Some(list))
            } else if fmt == ImageFormat::Dz || lower.ends_with(".dz") {
                let list = extract_dz(&file, &out_dir, sink)?;
                ("dz", list.len(), Some(list))
            } else if fmt == ImageFormat::Allwinner {
                let list = extract_allwinner(&file, &out_dir, sink)?;
                ("allwinner", list.len(), Some(list))
            } else if fmt == ImageFormat::Amlogic {
                let list = extract_amlogic(&file, &out_dir, sink)?;
                ("amlogic", list.len(), Some(list))
            } else if fmt == ImageFormat::Rkfw || fmt == ImageFormat::Rkaf {
                let list = extract_rk_firmware(&file, &out_dir, sink)?;
                let label = if fmt == ImageFormat::Rkfw {
                    "rkfw"
                } else {
                    "rkaf"
                };
                (label, list.len(), Some(list))
            } else if fmt == ImageFormat::Romfs || lower.ends_with(".romfs") {
                let n = extract_romfs(&file, &out_dir, sink)?;
                ("romfs", n, None)
            } else if fmt == ImageFormat::RkRsce || lower.ends_with(".rsce") {
                let names = unpack_rsce(&file, &out_dir)?;
                let paths = names
                    .into_iter()
                    .map(|n| out_dir.join(n))
                    .collect::<Vec<_>>();
                ("rk_rsce", paths.len(), Some(paths))
            } else if fmt == ImageFormat::Mpk || lower.ends_with(".mpk") {
                let list = extract_mpk(&file, &out_dir)?;
                ("mpk", list.len(), Some(list))
            } else if lower.ends_with(".nb0")
                || (fmt == ImageFormat::Unknown && looks_like_nb0(&file))
            {
                let list = extract_nb0(&file, &out_dir, sink)?;
                ("nb0", list.len(), Some(list))
            } else {
                return Err(CkError::Unsupported(format!(
                    "unsupported or unrecognized OEM container format '{}' for '{}'",
                    fmt.as_str(),
                    file.display()
                )));
            };

            if as_json {
                print_json(&json!({
                    "format": detected_label,
                    "outDir": out_dir,
                    "count": count,
                    "files": files,
                }))
            } else {
                println!(
                    "Unpacked {} ({}) -> {} ({} item(s))",
                    file.display(),
                    detected_label,
                    out_dir.display(),
                    count
                );
                if let Some(list) = files {
                    for p in list {
                        println!("  {}", p.display());
                    }
                }
                Ok(())
            }
        }
        OemCmd::PackRkaf { out_img, entries } => {
            let parsed = entries
                .iter()
                .map(|s| parse_rkaf_entry(s))
                .collect::<CkResult<Vec<_>>>()?;
            let size_bytes = pack_rkaf(&parsed, &out_img, sink)?;
            if as_json {
                print_json(&json!({
                    "outImg": out_img,
                    "entryCount": parsed.len(),
                    "sizeBytes": size_bytes,
                }))
            } else {
                println!(
                    "Packed RKAF image {} ({} entry(ies), {}, {} bytes)",
                    out_img.display(),
                    parsed.len(),
                    human_bytes(size_bytes),
                    size_bytes
                );
                Ok(())
            }
        }
        OemCmd::InspectMpk { file } => {
            require_file(&file, "MPK archive")?;
            let entries = inspect_mpk(&file)?;
            if as_json {
                return print_json(&entries);
            }
            if entries.is_empty() {
                println!("MPK archive {} contains 0 entries.", file.display());
                return Ok(());
            }
            println!(
                "{:<40} {:>8} {:>12} {:>12}",
                "PATH", "COMP", "OFFSET", "SIZE"
            );
            for e in &entries {
                println!(
                    "{:<40} {:>8} {:>12} {:>12}",
                    e.path,
                    e.compress,
                    e.offset,
                    human_bytes(e.size)
                );
            }
            println!("\nTotal: {} entry(ies)", entries.len());
            Ok(())
        }
        OemCmd::PackMpk { src_dir, out_mpk } => {
            if !src_dir.is_dir() {
                return Err(CkError::NotFound(format!(
                    "MPK source directory not found: {}",
                    src_dir.display()
                )));
            }
            let count = pack_mpk(&src_dir, &out_mpk)?;
            let size_bytes = fs::metadata(&out_mpk)?.len();
            if as_json {
                print_json(&json!({
                    "srcDir": src_dir,
                    "outMpk": out_mpk,
                    "entryCount": count,
                    "sizeBytes": size_bytes,
                }))
            } else {
                println!(
                    "Packed MPK archive {} ({count} entry(ies), {})",
                    out_mpk.display(),
                    human_bytes(size_bytes)
                );
                Ok(())
            }
        }
        OemCmd::MergeQcom {
            rawprogram_xml,
            image_dir,
            out_dir,
        } => {
            require_file(&rawprogram_xml, "rawprogram XML")?;
            let files = merge_qcom_rawprogram(&rawprogram_xml, &image_dir, &out_dir, sink)?;
            if as_json {
                print_json(&json!({
                    "rawprogramXml": rawprogram_xml,
                    "imageDir": image_dir,
                    "outDir": out_dir,
                    "count": files.len(),
                    "files": files,
                }))
            } else {
                println!(
                    "Merged {} Qualcomm partition image(s) to {}:",
                    files.len(),
                    out_dir.display()
                );
                for f in &files {
                    println!("  {}", f.display());
                }
                Ok(())
            }
        }
        OemCmd::Trim { src, output, align } => {
            let (old_size, new_size) = trim_raw_image(&src, output.as_deref(), align, sink)?;
            let saved = old_size.saturating_sub(new_size);
            let target = output.as_deref().unwrap_or(&src);
            if as_json {
                print_json(&json!({
                    "src": src,
                    "output": target,
                    "alignBytes": align,
                    "oldSizeBytes": old_size,
                    "newSizeBytes": new_size,
                    "savedBytes": saved,
                }))
            } else {
                println!(
                    "Trimmed {} -> {} ({} -> {}, saved {})",
                    src.display(),
                    target.display(),
                    human_bytes(old_size),
                    human_bytes(new_size),
                    human_bytes(saved)
                );
                Ok(())
            }
        }
    }
}

fn cmd_util(action: UtilCmd, as_json: bool, sink: &dyn ProgressSink) -> CkResult<()> {
    match action {
        UtilCmd::ByteCalc { value, unit } => {
            let result = calculate_bytes(&value, &unit)?;
            if as_json {
                print_json(&result)
            } else {
                println!("{}", result.formatted_table);
                Ok(())
            }
        }
        UtilCmd::Fstab { file, mode, write } => {
            let fstab_mode: FstabEditMode = mode.into();
            let dry_run = !write;
            let result = edit_fstab_file(&file, fstab_mode, dry_run)?;
            let written = write && fstab_mode != FstabEditMode::Inspect && result.changed_lines > 0;
            if as_json {
                print_json(&json!({
                    "file": file,
                    "mode": fstab_mode,
                    "written": written,
                    "changedLines": result.changed_lines,
                    "preview": result.preview,
                }))
            } else {
                if fstab_mode != FstabEditMode::Inspect {
                    let action_str = if written {
                        "Updated"
                    } else {
                        "Dry-run preview:"
                    };
                    sink.info(&format!(
                        "{action_str} {} line(s) changed in {}",
                        result.changed_lines,
                        file.display()
                    ));
                }
                print!("{}", result.preview);
                if !result.preview.ends_with('\n') {
                    println!();
                }
                Ok(())
            }
        }
        UtilCmd::SelinuxAudit { log_file } => {
            let content = read_text_file(&log_file, "SELinux AVC log")?;
            let result = avc_log_to_rules(&content);
            if as_json {
                print_json(&result)
            } else if result.rule_count == 0 {
                println!("No actionable AVC denial rules found.");
                Ok(())
            } else {
                println!("# TE rules ({})", result.rule_count);
                println!("{}", result.te_rules);
                println!("\n# CIL rules ({})", result.rule_count);
                println!("{}", result.cil_rules);
                Ok(())
            }
        }
        UtilCmd::Te2cil { te_file } => {
            let content = read_text_file(&te_file, "SELinux .te file")?;
            let cil = te_to_cil(&content);
            if as_json {
                print_json(&json!({ "cil": cil }))
            } else {
                println!("{cil}");
                Ok(())
            }
        }
        UtilCmd::VbmetaInspect { file } => {
            require_file(&file, "VBMeta image")?;
            let info = inspect_vbmeta(&file)?;
            if as_json {
                return print_json(&info);
            }
            println!("Magic:                 {}", info.magic);
            println!(
                "libavb Version:        {}.{}",
                info.libavb_version_major, info.libavb_version_minor
            );
            println!("Algorithm Type:        {}", info.algorithm_type);
            println!("Rollback Index:        {}", info.rollback_index);
            println!(
                "Flags:                 0x{:08x} ({})",
                info.flags, info.flags
            );
            println!("Hashtree Disabled:     {}", info.hashtree_disabled);
            println!("Verification Disabled: {}", info.verification_disabled);
            if !info.release_string.is_empty() {
                println!("Release String:        {}", info.release_string);
            }
            Ok(())
        }
        UtilCmd::VbmetaPatch { file, flags } => {
            require_file(&file, "VBMeta image")?;
            let info = patch_vbmeta_flags(&file, flags)?;
            if as_json {
                print_json(&info)
            } else {
                println!(
                    "Patched {} flags -> 0x{:08x} (hashtree_disabled={}, verification_disabled={})",
                    file.display(),
                    info.flags,
                    info.hashtree_disabled,
                    info.verification_disabled
                );
                Ok(())
            }
        }
    }
}

fn cmd_toolchains(ext_dir: Option<PathBuf>, as_json: bool) -> CkResult<()> {
    let mgr = ToolchainManager::new(ext_dir);
    let tools = mgr.list_tools();
    if as_json {
        return print_json(&tools);
    }
    println!("{:<24} {:<10} {:<10} DETAIL", "TOOL", "KIND", "STATUS");
    for t in &tools {
        let kind = if t.builtin { "builtin" } else { "external" };
        let status = if t.available { "available" } else { "missing" };
        let detail = t.path.as_deref().or(t.version.as_deref()).unwrap_or("-");
        println!("{:<24} {:<10} {:<10} {}", t.name, kind, status, detail);
    }
    Ok(())
}

fn cmd_mcp(work_root: Option<PathBuf>) -> CkResult<()> {
    let engine = engine_for_work_root(work_root);

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    let mut line = String::new();

    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let response = match serde_json::from_str::<Value>(trimmed) {
            Ok(body) => {
                // Per JSON-RPC 2.0 / MCP stdio spec, notifications without an `id` expect no reply.
                let is_notification = body.get("id").is_none()
                    && body
                        .get("method")
                        .and_then(Value::as_str)
                        .is_some_and(|m| m.starts_with("notifications/"));
                if is_notification {
                    let _ = engine.handle_mcp(&body);
                    continue;
                }
                engine.handle_mcp(&body)
            }
            Err(err) => json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32700,
                    "message": format!("Parse error: {err}"),
                }
            }),
        };

        let serialized = serde_json::to_string(&response)?;
        writeln!(writer, "{serialized}")?;
        writer.flush()?;
    }

    Ok(())
}
