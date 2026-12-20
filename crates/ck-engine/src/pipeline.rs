use crate::models::{
    ConvertRequest, ImportRequest, PackRequest, PackSuperRequest, PackZipRequest,
    PatchMetadataRequest, UnpackRequest,
};
use crate::project::{
    derive_partition_name, is_non_partition_metadata_file, load_parts_info, project_config_dir,
    project_output_dir, project_work_dir, save_parts_info, validate_partition_name, PartRecord,
    APK_BACKUP_DIR, CONFIG_DIR_NAME, OUTPUT_DIR_NAME,
};
use crate::settings::KitchenSettings;
use ck_common::{
    align_up, calc_dir_size, compress_file, decompress_file, detect_file_format, ensure_parent_dir,
    human_bytes, is_host_junk_name, remove_dir_all_safe, sanitize_rel_path, to_long_path, CkError,
    CkResult, CompressionAlgo, ImageFormat, ProgressSink,
};
use ck_fs::{
    extract_erofs, extract_ext4, extract_f2fs, inspect_erofs, inspect_ext4, inspect_f2fs,
    pack_erofs_builtin, pack_ext4_builtin, patch_file_contexts, patch_fs_config,
    repair_windows_symlinks, resize_ext4, ErofsCompression, ErofsCompressionOptions,
    ErofsPackOptions, Ext4PackOptions, PatchReport,
};
use ck_media::{
    create_dtbo, dump_dtbo, repack_boot, repack_guoke_logo, repack_splash, repack_xiaomi_logo,
    unpack_boot, unpack_guoke_logo, unpack_splash, unpack_xiaomi_logo,
};
use ck_oem::{
    extract_allwinner, extract_amlogic, extract_dz, extract_kdz, extract_mpk, extract_nb0,
    extract_pac, extract_rk_firmware, extract_romfs, extract_tar_safe, extract_update_app,
    unpack_rsce, ToolchainManager,
};
use ck_ota::{extract_payload_partitions, img2sdat, img_to_sdat_br, sdat2img, sdat_br_to_img};
use ck_storage::{
    extract_gpt_partitions, img2simg, inspect_sparse, inspect_super,
    pack_super as storage_pack_super, simg2img, unpack_super, SuperInfo, SuperPackConfig,
    SuperSlotMode,
};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use walkdir::WalkDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const DEFAULT_SPARSE_BLOCK: u32 = 4096;
const DEFAULT_SPARSE_MAX_CHUNK: usize = 64 * 1024 * 1024;
const ONE_MIB: u64 = 1024 * 1024;

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_230_768_000)
}

fn check_tool_exit(tool: &str, code: i32) -> CkResult<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(CkError::ExternalTool {
            tool: tool.to_string(),
            code: Some(code),
            detail: format!("exited with status {code}"),
        })
    }
}

fn is_archive_like_name(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.ends_with(".zip")
        || lower.ends_with(".tar")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".txz")
        || lower.ends_with(".tar.bz2")
        || lower.ends_with(".tbz2")
        || lower.ends_with(".gz")
        || lower.ends_with(".kdz")
        || lower.ends_with(".dz")
        || lower.ends_with(".pac")
        || lower.ends_with(".nb0")
        || lower.ends_with(".app")
}

fn snapshot_top_level_entries(dir: &Path) -> (HashSet<String>, HashSet<String>) {
    let mut dirs = HashSet::new();
    let mut files = HashSet::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.filter_map(Result::ok) {
            let name = entry.file_name().to_string_lossy().to_string();
            if let Ok(ft) = entry.file_type() {
                if ft.is_dir() {
                    dirs.insert(name);
                } else if ft.is_file() {
                    files.insert(name);
                }
            }
        }
    }
    (dirs, files)
}

fn is_firmware_image_file_name(lower: &str) -> bool {
    lower == "payload.bin"
        || lower == "super.img"
        || lower == "boot.img"
        || lower == "update.app"
        || lower.ends_with(".img")
        || lower.ends_with(".bin")
        || lower.ends_with(".elf")
        || lower.ends_with(".mbn")
        || (lower.starts_with("rawprogram") && lower.ends_with(".xml"))
}

fn dir_contains_firmware_images(dir: &Path) -> bool {
    fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|e| {
            e.file_type().map(|ft| ft.is_file()).unwrap_or(false)
                && is_firmware_image_file_name(
                    &e.file_name().to_string_lossy().to_ascii_lowercase(),
                )
        })
}

fn dir_has_direct_rom_payload(dir: &Path) -> bool {
    let mut img_bin_count = 0usize;
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.filter_map(Result::ok) {
        if !entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "payload.bin" | "super.img" | "boot.img" | "update.app"
        ) {
            return true;
        }
        if lower.ends_with(".img") || lower.ends_with(".bin") {
            img_bin_count += 1;
            if img_bin_count >= 2 {
                return true;
            }
        }
    }
    false
}

fn move_entry_into(src: &Path, dst: &Path, overwrite: bool) -> CkResult<bool> {
    let src_long = to_long_path(src);
    let dst_long = to_long_path(dst);
    if dst_long.exists() {
        if !overwrite {
            return Ok(false);
        }
        if dst_long.is_dir() {
            remove_dir_all_safe(&dst_long)?;
        } else {
            let _ = fs::remove_file(&dst_long);
        }
    }
    match fs::rename(&src_long, &dst_long) {
        Ok(()) => Ok(true),
        Err(rename_err) => {
            if src_long.is_file() {
                fs::copy(&src_long, &dst_long)?;
                fs::remove_file(&src_long)?;
                Ok(true)
            } else {
                Err(rename_err.into())
            }
        }
    }
}

fn is_reserved_workspace_dir(name: &str) -> bool {
    matches!(
        name,
        CONFIG_DIR_NAME | OUTPUT_DIR_NAME | APK_BACKUP_DIR | "META-INF" | "fastboot_scripts"
    ) || name.starts_with('.')
        || is_host_junk_name(name)
}

fn maybe_flatten_extracted_wrapper(
    work_dir: &Path,
    prev_dirs: &HashSet<String>,
    prev_files: &HashSet<String>,
    sink: &dyn ProgressSink,
) -> CkResult<bool> {
    let mut new_dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut has_new_top_level_partition_file = false;

    for entry in fs::read_dir(work_dir)?.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().to_string();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if !prev_dirs.contains(&name) && !is_reserved_workspace_dir(&name) {
                new_dirs.push((name, entry.path()));
            }
        } else if ft.is_file()
            && !prev_files.contains(&name)
            && !name.starts_with('.')
            && !is_non_partition_metadata_file(&name)
        {
            has_new_top_level_partition_file = true;
        }
    }

    if has_new_top_level_partition_file || new_dirs.len() != 1 {
        return Ok(false);
    }

    let (wrapper_name, wrapper_path) = &new_dirs[0];

    // Case 1: Xiaomi / OEM Fastboot archive layout `<wrapper>/images/{super.img, boot.img, ...}`
    let images_entry = fs::read_dir(wrapper_path)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .find(|e| {
            e.file_type().map(|ft| ft.is_dir()).unwrap_or(false)
                && e.file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case("images")
        });

    if let Some(images_dir_entry) = images_entry {
        let images_path = images_dir_entry.path();
        let images_name = images_dir_entry.file_name().to_string_lossy().to_string();
        if dir_contains_firmware_images(&images_path) {
            let mut promoted = 0usize;
            for entry in fs::read_dir(&images_path)?.filter_map(Result::ok) {
                let fname = entry.file_name().to_string_lossy().to_string();
                if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false)
                    && is_reserved_workspace_dir(&fname)
                {
                    continue;
                }
                let dst = work_dir.join(&fname);
                if move_entry_into(&entry.path(), &dst, true)? {
                    promoted += 1;
                }
            }
            for entry in fs::read_dir(wrapper_path)?.filter_map(Result::ok) {
                if !entry.file_type().map(|ft| ft.is_file()).unwrap_or(false) {
                    continue;
                }
                let fname = entry.file_name().to_string_lossy().to_string();
                let dst = work_dir.join(&fname);
                if move_entry_into(&entry.path(), &dst, false)? {
                    promoted += 1;
                }
            }
            remove_dir_all_safe(wrapper_path)?;
            sink.info(&format!(
                "Flattened Fastboot archive directory '{wrapper_name}/{images_name}' ({promoted} files promoted to workspace root)"
            ));
            return Ok(true);
        }
    }

    // Case 2: Wrapper folder directly contains firmware payload/images without an `images/` subfolder
    if dir_has_direct_rom_payload(wrapper_path) {
        let mut promoted = 0usize;
        for entry in fs::read_dir(wrapper_path)?.filter_map(Result::ok) {
            let fname = entry.file_name().to_string_lossy().to_string();
            if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false)
                && is_reserved_workspace_dir(&fname)
            {
                continue;
            }
            let dst = work_dir.join(&fname);
            if move_entry_into(&entry.path(), &dst, true)? {
                promoted += 1;
            }
        }
        remove_dir_all_safe(wrapper_path)?;
        sink.info(&format!(
            "Flattened Fastboot archive directory '{wrapper_name}' ({promoted} files promoted to workspace root)"
        ));
        return Ok(true);
    }

    Ok(false)
}

fn extract_zip_safe(
    zip_path: &Path,
    dest_dir: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    let file = File::open(zip_path)?;
    let mut archive = ZipArchive::new(file)
        .map_err(|e| CkError::invalid_format("zip", format!("failed to open ZIP: {e}")))?;
    let total_entries = archive.len();

    let mut total_bytes: u64 = 0;
    for i in 0..total_entries {
        sink.check_canceled()?;
        let entry = archive
            .by_index_raw(i)
            .map_err(|e| CkError::invalid_format("zip", format!("entry #{i} error: {e}")))?;
        if !entry.is_dir() && !entry.name().ends_with('/') {
            total_bytes = total_bytes.saturating_add(entry.size());
        }
    }

    let mut extracted = Vec::new();
    let mut written_bytes: u64 = 0;
    let mut last_reported_pct: f32 = -1.0;
    let mut buf = vec![0u8; 256 * 1024];

    for i in 0..total_entries {
        sink.check_canceled()?;
        let mut entry = archive
            .by_index(i)
            .map_err(|e| CkError::invalid_format("zip", format!("entry #{i} error: {e}")))?;
        let raw_name = entry.name().to_string();
        let target = sanitize_rel_path(dest_dir, &raw_name)?;

        if entry.is_dir() || raw_name.ends_with('/') {
            fs::create_dir_all(&target)?;
            continue;
        }
        ensure_parent_dir(&target)?;

        let start_pct = if total_bytes > 0 {
            ((written_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32
        } else if total_entries > 0 {
            (i as f32 / total_entries as f32) * 100.0
        } else {
            0.0
        };
        sink.progress(Some(start_pct), &format!("Extracting {raw_name}"));
        last_reported_pct = start_pct;

        let copy_result: CkResult<()> = (|| {
            let mut out = File::create(&target)?;
            loop {
                sink.check_canceled()?;
                let n = entry.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                written_bytes = written_bytes.saturating_add(n as u64);
                if total_bytes > 0 {
                    let pct = ((written_bytes as f64 / total_bytes as f64) * 100.0)
                        .clamp(0.0, 100.0) as f32;
                    if (pct - last_reported_pct) >= 0.5 || written_bytes >= total_bytes {
                        sink.progress(Some(pct), &format!("Extracting {raw_name}"));
                        last_reported_pct = pct;
                    }
                }
            }
            out.flush()?;
            Ok(())
        })();

        if let Err(err) = copy_result {
            let _ = fs::remove_file(&target);
            return Err(err);
        }

        extracted.push(target);

        if total_bytes == 0 && total_entries > 0 {
            let pct = ((i + 1) as f32 / total_entries as f32) * 100.0;
            sink.progress(Some(pct), &format!("Extracting {raw_name}"));
            last_reported_pct = pct;
        }
    }

    if total_entries > 0 && last_reported_pct < 100.0 {
        sink.progress(Some(100.0), "ZIP extraction complete");
    }

    Ok(extracted)
}

fn import_source_inner(
    src: &Path,
    name_hint: Option<&str>,
    work_dir: &Path,
    depth: usize,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    if depth > 3 {
        return Err(CkError::Unsupported(
            "nested archive depth exceeds maximum (3)".into(),
        ));
    }
    if !src.is_file() {
        return Err(CkError::NotFound(format!(
            "source file not found: {}",
            src.display()
        )));
    }

    let hint_file_name = name_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| Path::new(s).file_name())
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.is_empty() && s != "." && s != "..");
    let file_name = match hint_file_name {
        Some(h) => h,
        None => src
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .ok_or_else(|| CkError::InvalidPath(src.to_path_buf()))?,
    };
    let lower = file_name.to_ascii_lowercase();
    let fmt = detect_file_format(src)?;

    sink.info(&format!(
        "Importing {} (detected format: {})",
        file_name,
        fmt.as_str()
    ));

    // 1. Multi-part tar archives (.tar.gz / .tgz / .tar.zst / .tar.xz / .tar.bz2 / .tar)
    if lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".txz")
        || lower.ends_with(".tar.bz2")
        || lower.ends_with(".tbz2")
        || lower.ends_with(".tar")
        || fmt == ImageFormat::Tar
    {
        let (prev_dirs, prev_files) = snapshot_top_level_entries(work_dir);
        let count = extract_tar_safe(src, work_dir, sink)?;
        sink.info(&format!("Extracted {count} entries from TAR archive"));
        maybe_flatten_extracted_wrapper(work_dir, &prev_dirs, &prev_files, sink)?;
        return Ok(collect_top_level_files(work_dir));
    }

    // 2. ZIP archives (with single-entry nested archive unwrapping)
    if fmt == ImageFormat::Zip || lower.ends_with(".zip") {
        let (prev_dirs, prev_files) = snapshot_top_level_entries(work_dir);
        let extracted = extract_zip_safe(src, work_dir, sink)?;
        if extracted.len() == 1 {
            let only = &extracted[0];
            let only_name = only
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let only_fmt = detect_file_format(only).unwrap_or(ImageFormat::Unknown);
            let is_nested = is_archive_like_name(&only_name)
                || matches!(
                    only_fmt,
                    ImageFormat::Zip
                        | ImageFormat::Tar
                        | ImageFormat::Gzip
                        | ImageFormat::Kdz
                        | ImageFormat::Dz
                        | ImageFormat::Pac
                        | ImageFormat::UpdateApp
                        | ImageFormat::Allwinner
                        | ImageFormat::Amlogic
                );
            if is_nested {
                sink.info(&format!(
                    "Detected single nested archive inside ZIP: {only_name}"
                ));
                let nested = import_source_inner(only, None, work_dir, depth + 1, sink)?;
                let _ = fs::remove_file(only);
                return Ok(nested);
            }
        }
        if maybe_flatten_extracted_wrapper(work_dir, &prev_dirs, &prev_files, sink)? {
            return Ok(collect_top_level_files(work_dir));
        }
        return Ok(extracted);
    }

    // 3. Standalone Gzip (.gz)
    if fmt == ImageFormat::Gzip || lower.ends_with(".gz") {
        let stem = file_name
            .strip_suffix(".gz")
            .or_else(|| file_name.strip_suffix(".GZ"))
            .unwrap_or("decompressed.bin");
        let dst = sanitize_rel_path(work_dir, stem)?;
        decompress_file(CompressionAlgo::Gzip, src, &dst, sink)?;
        if detect_file_format(&dst).unwrap_or(ImageFormat::Unknown) == ImageFormat::Tar
            || dst.to_string_lossy().to_ascii_lowercase().ends_with(".tar")
        {
            let (prev_dirs, prev_files) = snapshot_top_level_entries(work_dir);
            extract_tar_safe(&dst, work_dir, sink)?;
            let _ = fs::remove_file(&dst);
            maybe_flatten_extracted_wrapper(work_dir, &prev_dirs, &prev_files, sink)?;
            return Ok(collect_top_level_files(work_dir));
        }
        return Ok(vec![dst]);
    }

    // 4. OEM container formats
    if fmt == ImageFormat::Kdz || lower.ends_with(".kdz") {
        return extract_kdz(src, work_dir, sink);
    }
    if fmt == ImageFormat::Dz || lower.ends_with(".dz") {
        return extract_dz(src, work_dir, sink);
    }
    if fmt == ImageFormat::Pac || lower.ends_with(".pac") {
        return extract_pac(src, work_dir, sink);
    }
    if fmt == ImageFormat::UpdateApp || lower == "update.app" || lower.ends_with(".app") {
        return extract_update_app(src, work_dir, None, sink);
    }
    if lower.ends_with(".nb0") {
        return extract_nb0(src, work_dir, sink);
    }
    if fmt == ImageFormat::Allwinner {
        return extract_allwinner(src, work_dir, sink);
    }
    if fmt == ImageFormat::Amlogic {
        return extract_amlogic(src, work_dir, sink);
    }

    // 5. Payload, Super, or single image/bin file -> copy into project work directory
    let dst = sanitize_rel_path(work_dir, &file_name)?;
    let same_file = src
        .canonicalize()
        .ok()
        .zip(dst.canonicalize().ok())
        .is_some_and(|(a, b)| a == b);
    if !same_file {
        ensure_parent_dir(&dst)?;
        fs::copy(src, &dst)?;
    }
    Ok(vec![dst])
}

fn collect_top_level_files(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect()
}

pub fn import_source(
    settings: &KitchenSettings,
    toolchain: &ToolchainManager,
    project: &str,
    req: &ImportRequest,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let work_dir = project_work_dir(settings, project)?;
    let config_dir = project_config_dir(settings, project)?;
    fs::create_dir_all(&work_dir)?;
    fs::create_dir_all(&config_dir)?;

    let src = PathBuf::from(req.source_path.trim());
    let imported = import_source_inner(&src, req.source_name.as_deref(), &work_dir, 0, sink)?;

    let should_auto_unpack = req.auto_unpack.unwrap_or(settings.auto_unpack);
    if should_auto_unpack {
        sink.info("Auto-unpack enabled; unpacking imported artifacts...");
        let unpack_names: Vec<String> = imported
            .iter()
            .filter_map(|p| {
                if p.parent() == Some(work_dir.as_path()) {
                    let name = p.file_name()?.to_string_lossy().to_string();
                    if is_non_partition_metadata_file(&name) {
                        None
                    } else {
                        Some(name)
                    }
                } else {
                    None
                }
            })
            .collect();
        if !unpack_names.is_empty() {
            let unpack_req = UnpackRequest {
                partitions: unpack_names,
                source_kind: Some("auto".to_string()),
                delete_source: false,
            };
            let _ = unpack_partitions(settings, toolchain, project, &unpack_req, sink)?;
        }
    }

    sink.progress(Some(100.0), "Import complete");
    Ok(imported)
}

fn find_file_with_format(
    dir: &Path,
    target_fmt: ImageFormat,
    fallback_names: &[&str],
) -> Option<PathBuf> {
    for &name in fallback_names {
        let p = dir.join(name);
        if p.is_file() {
            return Some(p);
        }
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.filter_map(Result::ok) {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let fmt = detect_file_format(&p).unwrap_or(ImageFormat::Unknown);
        if fmt == target_fmt {
            return Some(p);
        }
        if target_fmt == ImageFormat::Super
            && fmt == ImageFormat::Sparse
            && inspect_super(&p).is_ok()
        {
            return Some(p);
        }
    }
    None
}

fn resolve_unpack_target(work_dir: &Path, output_dir: &Path, spec: &str) -> CkResult<PathBuf> {
    let valid = validate_partition_name(spec)?;
    let dirs: Vec<&Path> = if output_dir != work_dir {
        vec![work_dir, output_dir]
    } else {
        vec![work_dir]
    };

    for dir in &dirs {
        let exact = dir.join(&valid);
        if exact.is_file() {
            return Ok(exact);
        }
    }

    const EXTS: &[&str] = &[
        ".img",
        ".bin",
        ".new.dat.br",
        ".new.dat.xz",
        ".new.dat",
        ".img.zst",
        ".zst",
        ".kdz",
        ".dz",
        ".pac",
        ".app",
        ".mpk",
    ];
    for dir in &dirs {
        for ext in EXTS {
            let cand = dir.join(format!("{valid}{ext}"));
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }

    Err(CkError::NotFound(format!(
        "unpack target '{valid}' not found in project"
    )))
}

fn find_transfer_list(dir: &Path, part_name: &str) -> CkResult<PathBuf> {
    let p = dir.join(format!("{part_name}.transfer.list"));
    if p.is_file() {
        Ok(p)
    } else {
        Err(CkError::NotFound(format!(
            "missing transfer list: {}",
            p.display()
        )))
    }
}

pub fn unpack_partitions(
    settings: &KitchenSettings,
    toolchain: &ToolchainManager,
    project: &str,
    req: &UnpackRequest,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let work_dir = project_work_dir(settings, project)?;
    let output_dir = project_output_dir(settings, project)?;
    let config_dir = project_config_dir(settings, project)?;
    if !work_dir.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    fs::create_dir_all(&config_dir)?;

    let source_kind = req
        .source_kind
        .as_deref()
        .unwrap_or("auto")
        .to_ascii_lowercase();
    let filter: Option<&[String]> = if req.partitions.is_empty() {
        None
    } else {
        Some(req.partitions.as_slice())
    };

    match source_kind.as_str() {
        "payload" => {
            let payload_path =
                find_file_with_format(&work_dir, ImageFormat::Payload, &["payload.bin"])
                    .ok_or_else(|| CkError::NotFound("payload.bin not found in project".into()))?;
            sink.info(&format!("Extracting payload: {}", payload_path.display()));
            let outputs = extract_payload_partitions(&payload_path, &work_dir, filter, true, sink)?;
            if req.delete_source {
                let _ = fs::remove_file(&payload_path);
            }
            return Ok(outputs);
        }
        "super" => {
            let super_path = find_file_with_format(&work_dir, ImageFormat::Super, &["super.img"])
                .or_else(|| {
                    if output_dir != work_dir {
                        find_file_with_format(&output_dir, ImageFormat::Super, &["super.img"])
                    } else {
                        None
                    }
                })
                .ok_or_else(|| CkError::NotFound("super.img not found in project".into()))?;
            sink.info(&format!("Unpacking super image: {}", super_path.display()));
            let outputs = unpack_super(&super_path, &work_dir, filter, sink)?;
            if req.delete_source {
                let _ = fs::remove_file(&super_path);
            }
            return Ok(outputs);
        }
        "update_app" => {
            let app_path = find_file_with_format(
                &work_dir,
                ImageFormat::UpdateApp,
                &["UPDATE.APP", "update.app"],
            )
            .ok_or_else(|| CkError::NotFound("UPDATE.APP not found in project".into()))?;
            sink.info(&format!("Extracting UPDATE.APP: {}", app_path.display()));
            let outputs = extract_update_app(&app_path, &work_dir, filter, sink)?;
            if req.delete_source {
                let _ = fs::remove_file(&app_path);
            }
            return Ok(outputs);
        }
        _ => {}
    }

    // Auto / per-partition unpack
    let targets: Vec<PathBuf> = if req.partitions.is_empty() {
        collect_top_level_files(&work_dir)
            .into_iter()
            .filter(|p| {
                let fname = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                !fname.starts_with('.') && !is_non_partition_metadata_file(&fname)
            })
            .collect()
    } else {
        let mut resolved = Vec::with_capacity(req.partitions.len());
        for spec in &req.partitions {
            resolved.push(resolve_unpack_target(&work_dir, &output_dir, spec)?);
        }
        resolved
    };

    if targets.is_empty() {
        return Err(CkError::NotFound(
            "no unpackable files found in project".into(),
        ));
    }

    let mut parts_info = load_parts_info(&config_dir);
    let mut produced = Vec::new();
    let total = targets.len();

    for (idx, src_path) in targets.into_iter().enumerate() {
        sink.check_canceled()?;
        let fname = src_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let part_name = derive_partition_name(&fname);
        let lower = fname.to_ascii_lowercase();
        let src_dir_parent = src_path.parent().unwrap_or(&work_dir);

        sink.info(&format!(
            "[{}/{}] Unpacking {} ({})",
            idx + 1,
            total,
            part_name,
            fname
        ));

        let mut current = src_path.clone();
        let mut temp_files: Vec<PathBuf> = Vec::new();
        let mut companion_to_delete: Vec<PathBuf> = Vec::new();

        // Step A: unwrap outer compression / block-OTA / sparse layers
        if lower.ends_with(".zst") || detect_file_format(&current)? == ImageFormat::Zstd {
            let tmp_out = work_dir.join(format!(".{part_name}.zst_raw.tmp"));
            decompress_file(CompressionAlgo::Zstd, &current, &tmp_out, sink)?;
            temp_files.push(tmp_out.clone());
            current = tmp_out;
        }

        let cur_lower = current
            .file_name()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();

        if cur_lower.ends_with(".new.dat.xz") {
            let tl = find_transfer_list(src_dir_parent, &part_name)?;
            let tmp_dat = work_dir.join(format!(".{part_name}.new.dat.tmp"));
            let tmp_img = work_dir.join(format!(".{part_name}.sdat_raw.tmp"));
            decompress_file(CompressionAlgo::Xz, &current, &tmp_dat, sink)?;
            sdat2img(&tl, &tmp_dat, &tmp_img, sink)?;
            let _ = fs::remove_file(&tmp_dat);
            temp_files.push(tmp_img.clone());
            companion_to_delete.push(tl);
            let patch = src_dir_parent.join(format!("{part_name}.patch.dat"));
            if patch.is_file() {
                companion_to_delete.push(patch);
            }
            current = tmp_img;
        } else if cur_lower.ends_with(".new.dat.br") {
            let tl = find_transfer_list(src_dir_parent, &part_name)?;
            let tmp_img = work_dir.join(format!(".{part_name}.sdat_raw.tmp"));
            sdat_br_to_img(&tl, &current, &tmp_img, sink)?;
            temp_files.push(tmp_img.clone());
            companion_to_delete.push(tl);
            let patch = src_dir_parent.join(format!("{part_name}.patch.dat"));
            if patch.is_file() {
                companion_to_delete.push(patch);
            }
            current = tmp_img;
        } else if cur_lower.ends_with(".new.dat") {
            let tl = find_transfer_list(src_dir_parent, &part_name)?;
            let tmp_img = work_dir.join(format!(".{part_name}.sdat_raw.tmp"));
            sdat2img(&tl, &current, &tmp_img, sink)?;
            temp_files.push(tmp_img.clone());
            companion_to_delete.push(tl);
            let patch = src_dir_parent.join(format!("{part_name}.patch.dat"));
            if patch.is_file() {
                companion_to_delete.push(patch);
            }
            current = tmp_img;
        }

        // Step B: detect inner format (handling sparse super directly without full expansion!)
        let mut fmt = detect_file_format(&current)?;
        if fmt == ImageFormat::Sparse {
            if inspect_super(&current).is_ok() {
                let super_outs = unpack_super(&current, &work_dir, None, sink)?;
                produced.extend(super_outs);
                cleanup_temps(&temp_files);
                if req.delete_source {
                    let _ = fs::remove_file(&src_path);
                }
                continue;
            }
            let tmp_raw = work_dir.join(format!(".{part_name}.unsparse.tmp"));
            simg2img(&current, &tmp_raw, sink)?;
            temp_files.push(tmp_raw.clone());
            current = tmp_raw;
            fmt = detect_file_format(&current)?;
        }

        let out_part_dir = work_dir.join(&part_name);
        let raw_len = fs::metadata(&current).map(|m| m.len()).unwrap_or(0);

        // Step C: dispatch format-specific extractor
        match fmt {
            ImageFormat::Payload => {
                let outs = extract_payload_partitions(&current, &work_dir, None, true, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Super => {
                let outs = unpack_super(&current, &work_dir, None, sink)?;
                produced.extend(outs);
            }
            ImageFormat::UpdateApp => {
                let outs = extract_update_app(&current, &work_dir, None, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Ext4 => {
                let sb = inspect_ext4(&current)?;
                parts_info.insert(
                    part_name.clone(),
                    PartRecord {
                        fs_type: Some("ext4".into()),
                        origin_size: Some(raw_len),
                        block_size: Some(sb.block_size),
                        volume_name: if sb.volume_name.is_empty() {
                            None
                        } else {
                            Some(sb.volume_name)
                        },
                        mount_point: Some(format!("/{part_name}")),
                        source_format: Some("ext4".into()),
                    },
                );
                let summary = extract_ext4(&current, &out_part_dir, &config_dir, &part_name, sink)?;
                sink.info(&format!(
                    "Extracted EXT4 {part_name}: {} files, {} dirs, {} symlinks",
                    summary.files, summary.dirs, summary.symlinks
                ));
                produced.push(out_part_dir);
            }
            ImageFormat::Erofs => {
                let sb = inspect_erofs(&current)?;
                parts_info.insert(
                    part_name.clone(),
                    PartRecord {
                        fs_type: Some("erofs".into()),
                        origin_size: Some(raw_len),
                        block_size: Some(sb.block_size),
                        volume_name: if sb.volume_name.is_empty() {
                            None
                        } else {
                            Some(sb.volume_name)
                        },
                        mount_point: Some(format!("/{part_name}")),
                        source_format: Some("erofs".into()),
                    },
                );
                match extract_erofs(&current, &out_part_dir, &config_dir, &part_name, sink) {
                    Ok(summary) => {
                        sink.info(&format!(
                            "Extracted EROFS {part_name} (builtin): {} files, {} dirs, {} symlinks",
                            summary.files, summary.dirs, summary.symlinks
                        ));
                    }
                    Err(CkError::Unsupported(reason))
                        if toolchain.find_tool("extract.erofs").is_some() =>
                    {
                        sink.warn(&format!(
                            "Builtin EROFS extractor reported unsupported feature ({reason}); falling back to external extract.erofs"
                        ));
                        let code = toolchain.run_extract_erofs(&current, &out_part_dir, sink)?;
                        check_tool_exit("extract.erofs", code)?;
                    }
                    Err(e) => {
                        cleanup_temps(&temp_files);
                        return Err(e);
                    }
                }
                produced.push(out_part_dir);
            }
            ImageFormat::F2fs => {
                let sb = inspect_f2fs(&current)?;
                parts_info.insert(
                    part_name.clone(),
                    PartRecord {
                        fs_type: Some("f2fs".into()),
                        origin_size: Some(raw_len),
                        block_size: Some(sb.block_size),
                        volume_name: if sb.volume_name.is_empty() {
                            None
                        } else {
                            Some(sb.volume_name)
                        },
                        mount_point: Some(format!("/{part_name}")),
                        source_format: Some("f2fs".into()),
                    },
                );
                let summary = extract_f2fs(&current, &out_part_dir, &config_dir, &part_name, sink)?;
                sink.info(&format!(
                    "Extracted F2FS {part_name} (builtin): {} files, {} dirs, {} symlinks",
                    summary.files, summary.dirs, summary.symlinks
                ));
                produced.push(out_part_dir);
            }
            ImageFormat::Boot | ImageFormat::VendorBoot => {
                parts_info.insert(
                    part_name.clone(),
                    PartRecord {
                        fs_type: Some(fmt.as_str().into()),
                        origin_size: Some(raw_len),
                        source_format: Some(fmt.as_str().into()),
                        ..PartRecord::default()
                    },
                );
                let info = unpack_boot(&current, &out_part_dir, true, sink)?;
                sink.info(&format!(
                    "Unpacked {} v{} (ramdisk: {})",
                    info.magic, info.header_version, info.ramdisk_compression
                ));
                produced.push(out_part_dir);
            }
            ImageFormat::Dtbo => {
                parts_info.insert(
                    part_name.clone(),
                    PartRecord {
                        fs_type: Some("dtbo".into()),
                        origin_size: Some(raw_len),
                        source_format: Some("dtbo".into()),
                        ..PartRecord::default()
                    },
                );
                let info = dump_dtbo(&current, &out_part_dir, sink)?;
                sink.info(&format!(
                    "Unpacked DTBO {part_name}: {} DTB entries",
                    info.dt_entry_count
                ));
                produced.push(out_part_dir);
            }
            ImageFormat::Logo => {
                let origin_backup = config_dir.join(format!("{part_name}_origin.img"));
                let _ = fs::copy(&current, &origin_backup);
                parts_info.insert(
                    part_name.clone(),
                    PartRecord {
                        fs_type: Some("logo".into()),
                        origin_size: Some(raw_len),
                        source_format: Some("logo".into()),
                        ..PartRecord::default()
                    },
                );
                let cnt = unpack_xiaomi_logo(&current, &out_part_dir, sink)?;
                sink.info(&format!("Unpacked Xiaomi logo {part_name}: {cnt} BMPs"));
                produced.push(out_part_dir);
            }
            ImageFormat::GuokeLogo => {
                parts_info.insert(
                    part_name.clone(),
                    PartRecord {
                        fs_type: Some("guoke_logo".into()),
                        origin_size: Some(raw_len),
                        source_format: Some("guoke_logo".into()),
                        ..PartRecord::default()
                    },
                );
                unpack_guoke_logo(&current, &out_part_dir)?;
                produced.push(out_part_dir);
            }
            ImageFormat::Splash => {
                parts_info.insert(
                    part_name.clone(),
                    PartRecord {
                        fs_type: Some("splash".into()),
                        origin_size: Some(raw_len),
                        source_format: Some("splash".into()),
                        ..PartRecord::default()
                    },
                );
                let cnt = unpack_splash(&current, &out_part_dir)?;
                sink.info(&format!("Unpacked splash {part_name}: {cnt} frames"));
                produced.push(out_part_dir);
            }
            ImageFormat::Gpt => {
                let outs = extract_gpt_partitions(&current, &work_dir, None, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Romfs => {
                parts_info.insert(
                    part_name.clone(),
                    PartRecord {
                        fs_type: Some("romfs".into()),
                        origin_size: Some(raw_len),
                        source_format: Some("romfs".into()),
                        ..PartRecord::default()
                    },
                );
                let cnt = extract_romfs(&current, &out_part_dir, sink)?;
                sink.info(&format!("Extracted romfs {part_name}: {cnt} entries"));
                produced.push(out_part_dir);
            }
            ImageFormat::Amlogic => {
                let outs = extract_amlogic(&current, &work_dir, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Allwinner => {
                let outs = extract_allwinner(&current, &work_dir, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Kdz => {
                let outs = extract_kdz(&current, &work_dir, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Dz => {
                let outs = extract_dz(&current, &work_dir, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Pac => {
                let outs = extract_pac(&current, &work_dir, sink)?;
                produced.extend(outs);
            }
            ImageFormat::RkRsce => {
                let _ = unpack_rsce(&current, &out_part_dir)?;
                produced.push(out_part_dir);
            }
            ImageFormat::Rkfw | ImageFormat::Rkaf => {
                let outs = extract_rk_firmware(&current, &work_dir, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Mpk => {
                let outs = extract_mpk(&current, &out_part_dir)?;
                produced.extend(outs);
            }
            other => {
                // If an outer wrapper (zst/sdat/sparse) was unwrapped, keep the raw .img!
                if current != src_path {
                    let final_raw = work_dir.join(format!("{part_name}.img"));
                    fs::rename(&current, &final_raw)?;
                    temp_files.retain(|p| p != &current);
                    sink.info(&format!(
                        "Unwrapped {fname} into raw image {}",
                        final_raw.display()
                    ));
                    produced.push(final_raw);
                } else {
                    cleanup_temps(&temp_files);
                    return Err(CkError::Unsupported(format!(
                        "cannot unpack '{fname}' (detected format: {})",
                        other.as_str()
                    )));
                }
            }
        }

        cleanup_temps(&temp_files);
        if req.delete_source {
            let _ = fs::remove_file(&src_path);
            for comp in companion_to_delete {
                let _ = fs::remove_file(comp);
            }
        }
    }

    save_parts_info(&config_dir, &parts_info)?;
    sink.progress(Some(100.0), "Unpack complete");
    Ok(produced)
}

fn cleanup_temps(paths: &[PathBuf]) {
    for p in paths {
        if p.exists() {
            let _ = fs::remove_file(p);
        }
    }
}

fn detect_unpacked_kind(
    src_dir: &Path,
    part_name: &str,
    parts_info: &crate::project::PartsInfoMap,
    req: &PackRequest,
) -> String {
    if req.fs_convert {
        if let Some(target) = &req.target_fs {
            if !target.trim().is_empty() {
                return target.trim().to_ascii_lowercase();
            }
        }
    }
    if let Some(rec) = parts_info.get(part_name) {
        if let Some(fs_type) = &rec.fs_type {
            return fs_type.to_ascii_lowercase();
        }
    }
    if src_dir.join("boot_info.json").is_file() {
        return "boot".to_string();
    }
    if src_dir.join("dtbo_info.json").is_file() {
        return "dtbo".to_string();
    }
    if src_dir.join("guoke_meta.json").is_file() {
        return "guoke_logo".to_string();
    }
    if src_dir.join("splash_meta.json").is_file() {
        return "splash".to_string();
    }
    if src_dir.join("0.bmp").is_file() {
        return "logo".to_string();
    }
    if let Some(target) = &req.target_fs {
        if !target.trim().is_empty() {
            return target.trim().to_ascii_lowercase();
        }
    }
    if let Some(origin) = &req.origin_fs {
        if !origin.trim().is_empty() {
            return origin.trim().to_ascii_lowercase();
        }
    }
    "erofs".to_string()
}

fn truncate_erofs_volume_name(name: &str) -> String {
    let mut out = String::new();
    for ch in name.chars() {
        if out.len() + ch.len_utf8() > 16 {
            break;
        }
        out.push(ch);
    }
    out
}

fn estimate_fs_image_size(
    src_dir: &Path,
    origin_size: Option<u64>,
    keep_origin: bool,
    min_bytes: u64,
) -> u64 {
    if keep_origin {
        if let Some(orig) = origin_size.filter(|&v| v > 0) {
            return align_up(orig, 4096);
        }
    }
    let (dir_bytes, _, _) = calc_dir_size(src_dir);
    let with_headroom = ((dir_bytes as f64) * 1.18) as u64 + 16 * ONE_MIB;
    align_up(with_headroom.max(min_bytes), 4096)
}

pub fn pack_partitions(
    settings: &KitchenSettings,
    toolchain: &ToolchainManager,
    project: &str,
    req: &PackRequest,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let work_dir = project_work_dir(settings, project)?;
    let output_dir = project_output_dir(settings, project)?;
    let config_dir = project_config_dir(settings, project)?;
    if !work_dir.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    fs::create_dir_all(&output_dir)?;
    fs::create_dir_all(&config_dir)?;

    if req.partitions.is_empty() {
        return Err(CkError::InvalidArgument(
            "no partitions specified for packing".into(),
        ));
    }

    let parts_info = load_parts_info(&config_dir);
    let out_fmt = req.output_format.trim().to_ascii_lowercase();
    let mut outputs = Vec::with_capacity(req.partitions.len());
    let total = req.partitions.len();

    for (idx, raw_name) in req.partitions.iter().enumerate() {
        sink.check_canceled()?;
        let part_name = validate_partition_name(raw_name)?;
        let src_dir = work_dir.join(&part_name);
        if !src_dir.is_dir() {
            return Err(CkError::NotFound(format!(
                "unpacked partition directory not found: {}",
                src_dir.display()
            )));
        }

        let kind = detect_unpacked_kind(&src_dir, &part_name, &parts_info, req);
        sink.info(&format!(
            "[{}/{}] Packing {} as {} (output={})",
            idx + 1,
            total,
            part_name,
            kind,
            out_fmt
        ));

        let fs_config_path = config_dir.join(format!("{part_name}_fs_config"));
        let file_contexts_path = config_dir.join(format!("{part_name}_file_contexts"));
        let is_fs_kind = matches!(kind.as_str(), "erofs" | "ext4" | "f2fs");

        if is_fs_kind {
            if req.patch_fs_config {
                let rep = patch_fs_config(&src_dir, &fs_config_path, &part_name)?;
                sink.info(&format!(
                    "Patched fs_config for {part_name}: +{} added, {} kept, {} deduped",
                    rep.added, rep.kept, rep.duplicates_removed
                ));
            }
            if req.patch_file_contexts {
                let rep = patch_file_contexts(&src_dir, &file_contexts_path, &part_name, None)?;
                sink.info(&format!(
                    "Patched file_contexts for {part_name}: +{} added, {} kept, {} deduped",
                    rep.added, rep.kept, rep.duplicates_removed
                ));
            }
        }

        let raw_img = output_dir.join(format!("{part_name}.img"));
        let mount_point = parts_info
            .get(&part_name)
            .and_then(|r| r.mount_point.clone())
            .unwrap_or_else(|| format!("/{part_name}"));
        let origin_size = parts_info.get(&part_name).and_then(|r| r.origin_size);
        let mut already_sparse = false;

        match kind.as_str() {
            "erofs" => {
                let repaired = repair_windows_symlinks(&src_dir)?;
                if repaired > 0 {
                    sink.info(&format!(
                        "Repaired {repaired} Windows symlink(s) before EROFS packing"
                    ));
                }

                let comp = req.erofs_compression.trim().to_ascii_lowercase();
                let builtin_comp = match comp.as_str() {
                    "none" | "" => Some(ErofsCompression::None),
                    "lz4" => Some(ErofsCompression::Lz4),
                    "lz4hc" => Some(ErofsCompression::Lz4hc),
                    "deflate" => Some(ErofsCompression::Deflate),
                    "zstd" => Some(ErofsCompression::Zstd),
                    _ => None,
                };
                let prefer_external = (builtin_comp.is_none() || req.erofs_legacy_compress)
                    && toolchain.find_tool("mkfs.erofs").is_some();
                if prefer_external {
                    let comp_arg = if req.erofs_level > 0 {
                        format!("{comp},{}", req.erofs_level)
                    } else {
                        comp.clone()
                    };
                    let fs_cfg_opt = fs_config_path.is_file().then_some(fs_config_path.as_path());
                    let fc_opt = file_contexts_path
                        .is_file()
                        .then_some(file_contexts_path.as_path());
                    let code = toolchain.run_mkfs_erofs(
                        &src_dir,
                        &raw_img,
                        &mount_point,
                        Some(&comp_arg),
                        fs_cfg_opt,
                        fc_opt,
                        req.utc_timestamp,
                        req.erofs_legacy_compress,
                        sink,
                    )?;
                    check_tool_exit("mkfs.erofs", code)?;
                } else {
                    let chosen_comp = match builtin_comp {
                        Some(c) => c,
                        None => {
                            sink.warn(&format!(
                                "External mkfs.erofs not found for '{comp}'; falling back to built-in pure-Rust EROFS lz4hc"
                            ));
                            ErofsCompression::Lz4hc
                        }
                    };
                    let base = ErofsPackOptions {
                        block_size: 4096,
                        volume_name: truncate_erofs_volume_name(&part_name),
                        uuid: *Uuid::new_v4().as_bytes(),
                        build_time: req.utc_timestamp.unwrap_or_else(now_unix_secs),
                        lz4: chosen_comp == ErofsCompression::Lz4,
                    };
                    let opts = ErofsCompressionOptions {
                        base,
                        compression: chosen_comp,
                        lz4hc_level: req.erofs_level.clamp(1, 12) as u8,
                    };
                    let info = pack_erofs_builtin(
                        &src_dir,
                        &raw_img,
                        &config_dir,
                        &part_name,
                        &opts,
                        sink,
                    )?;
                    sink.info(&format!(
                        "Packed EROFS {part_name} (builtin {chosen_comp:?}): {} blocks ({})",
                        info.blocks,
                        human_bytes(info.blocks as u64 * info.block_size as u64)
                    ));
                }
            }
            "ext4" => {
                let target_size = estimate_fs_image_size(
                    &src_dir,
                    origin_size,
                    req.ext4_keep_origin_size,
                    8 * ONE_MIB,
                );
                let fs_cfg_opt = fs_config_path.is_file().then_some(fs_config_path.as_path());
                let fc_opt = file_contexts_path
                    .is_file()
                    .then_some(file_contexts_path.as_path());
                let packer = req.ext4_packer.trim().to_ascii_lowercase();
                let has_external_mke2fs = toolchain.find_tool("mke2fs").is_some()
                    && toolchain.find_tool("e2fsdroid").is_some();
                match packer.as_str() {
                    "make_ext4fs" if toolchain.find_tool("make_ext4fs").is_some() => {
                        let sparse = out_fmt == "sparse";
                        let code = toolchain.run_make_ext4fs(
                            &src_dir,
                            &raw_img,
                            &part_name,
                            &mount_point,
                            target_size,
                            sparse,
                            fs_cfg_opt,
                            fc_opt,
                            req.utc_timestamp,
                            sink,
                        )?;
                        check_tool_exit("make_ext4fs", code)?;
                        already_sparse = sparse;
                    }
                    "builtin_resize" => {
                        let existing = if raw_img.is_file() {
                            raw_img.clone()
                        } else {
                            let cand = work_dir.join(format!("{part_name}.img"));
                            if cand.is_file() {
                                fs::copy(&cand, &raw_img)?;
                                raw_img.clone()
                            } else {
                                return Err(CkError::NotFound(format!(
                                    "builtin_resize requires an existing {part_name}.img"
                                )));
                            }
                        };
                        resize_ext4(&existing, target_size, sink)?;
                    }
                    "mke2fs" if has_external_mke2fs => {
                        let code = toolchain.run_mke2fs_e2fsdroid(
                            &src_dir,
                            &raw_img,
                            &part_name,
                            &mount_point,
                            target_size,
                            fs_cfg_opt,
                            fc_opt,
                            req.utc_timestamp,
                            sink,
                        )?;
                        check_tool_exit("mke2fs/e2fsdroid", code)?;
                    }
                    _ => {
                        let opts = Ext4PackOptions {
                            volume_name: Some(part_name.clone()),
                            mount_point: mount_point.clone(),
                            block_size: 4096,
                            size_bytes: if req.ext4_keep_origin_size {
                                origin_size
                            } else {
                                Some(target_size)
                            },
                            timestamp: req.utc_timestamp,
                            uuid: Some(*Uuid::new_v4().as_bytes()),
                        };
                        let info = pack_ext4_builtin(
                            &src_dir,
                            &raw_img,
                            &config_dir,
                            &part_name,
                            &opts,
                            sink,
                        )?;
                        sink.info(&format!(
                            "Packed EXT4 {part_name} (builtin): {} blocks ({})",
                            info.blocks_count,
                            human_bytes(info.blocks_count * info.block_size as u64)
                        ));
                    }
                }
            }
            "f2fs" => {
                let target_size =
                    estimate_fs_image_size(&src_dir, origin_size, false, 64 * ONE_MIB);
                let fs_cfg_opt = fs_config_path.is_file().then_some(fs_config_path.as_path());
                let fc_opt = file_contexts_path
                    .is_file()
                    .then_some(file_contexts_path.as_path());
                let code = toolchain.run_make_f2fs(
                    &src_dir,
                    &raw_img,
                    &part_name,
                    &mount_point,
                    target_size,
                    req.f2fs_read_only,
                    req.f2fs_compress,
                    fs_cfg_opt,
                    fc_opt,
                    req.utc_timestamp,
                    sink,
                )?;
                check_tool_exit("mkfs.f2fs/sload.f2fs", code)?;
            }
            "boot" | "vendor_boot" => {
                let info = repack_boot(&src_dir, &raw_img, sink)?;
                sink.info(&format!(
                    "Repacked {} v{} -> {}",
                    info.magic,
                    info.header_version,
                    raw_img.display()
                ));
            }
            "dtbo" => {
                let info = create_dtbo(&src_dir, &raw_img, sink)?;
                sink.info(&format!(
                    "Packed DTBO ({} entries) -> {}",
                    info.dt_entry_count,
                    raw_img.display()
                ));
            }
            "logo" => {
                let origin = [
                    config_dir.join(format!("{part_name}_origin.img")),
                    work_dir.join(format!("{part_name}.img")),
                ]
                .into_iter()
                .find(|p| p.is_file())
                .ok_or_else(|| {
                    CkError::NotFound(format!(
                        "original Xiaomi logo image required to repack {part_name}"
                    ))
                })?;
                let cnt = repack_xiaomi_logo(&origin, &src_dir, &raw_img, sink)?;
                sink.info(&format!("Repacked Xiaomi logo ({cnt} BMPs)"));
            }
            "guoke_logo" => {
                repack_guoke_logo(&src_dir, &raw_img)?;
            }
            "splash" => {
                let cnt = repack_splash(&src_dir, &raw_img)?;
                sink.info(&format!("Repacked splash ({cnt} frames)"));
            }
            other => {
                return Err(CkError::Unsupported(format!(
                    "unsupported partition pack kind '{other}' for '{part_name}'"
                )));
            }
        }

        // Post-conversion of output format
        let final_out = match out_fmt.as_str() {
            "" | "raw" => raw_img,
            "sparse" => {
                if !already_sparse {
                    let tmp_sparse = output_dir.join(format!(".{part_name}.sparse.tmp"));
                    img2simg(
                        &raw_img,
                        &tmp_sparse,
                        DEFAULT_SPARSE_BLOCK,
                        DEFAULT_SPARSE_MAX_CHUNK,
                        sink,
                    )?;
                    replace_file(&tmp_sparse, &raw_img)?;
                }
                raw_img
            }
            "dat" => {
                let res = img2sdat(&raw_img, &output_dir, &part_name, req.dat_version, sink)?;
                let _ = fs::remove_file(&raw_img);
                res.new_dat
            }
            "br" => {
                let res = img_to_sdat_br(
                    &raw_img,
                    &output_dir,
                    &part_name,
                    req.dat_version,
                    req.brotli_quality,
                    sink,
                )?;
                let _ = fs::remove_file(&raw_img);
                res.new_dat
            }
            other => {
                return Err(CkError::InvalidArgument(format!(
                    "unsupported pack outputFormat '{other}'"
                )));
            }
        };

        if req.remove_source_dir {
            let _ = remove_dir_all_safe(&src_dir);
        }

        outputs.push(final_out);
    }

    sink.progress(Some(100.0), "Pack complete");
    Ok(outputs)
}

fn replace_file(src_tmp: &Path, dst: &Path) -> CkResult<()> {
    if dst.exists() {
        let _ = fs::remove_file(dst);
    }
    fs::rename(src_tmp, dst)?;
    Ok(())
}

fn detect_convert_src_format(path: &Path) -> CkResult<String> {
    let fname = path
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if fname.ends_with(".new.dat.br") {
        return Ok("br".into());
    }
    if fname.ends_with(".new.dat") {
        return Ok("dat".into());
    }
    if fname.ends_with(".zst") {
        return Ok("zstd".into());
    }
    match detect_file_format(path)? {
        ImageFormat::Sparse => Ok("sparse".into()),
        ImageFormat::Zstd => Ok("zstd".into()),
        _ => Ok("raw".into()),
    }
}

pub fn convert_images(
    settings: &KitchenSettings,
    project: &str,
    req: &ConvertRequest,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    sink.check_canceled()?;
    let work_dir = project_work_dir(settings, project)?;
    let output_dir = project_output_dir(settings, project)?;
    if !work_dir.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    fs::create_dir_all(&output_dir)?;

    if req.files.is_empty() {
        return Err(CkError::InvalidArgument(
            "no files specified for conversion".into(),
        ));
    }

    let dst_fmt = req.dst_format.trim().to_ascii_lowercase();
    if !matches!(dst_fmt.as_str(), "raw" | "sparse" | "dat" | "br" | "zstd") {
        return Err(CkError::InvalidArgument(format!(
            "unsupported dstFormat '{dst_fmt}'"
        )));
    }

    let mut outputs = Vec::with_capacity(req.files.len());
    let total = req.files.len();

    for (idx, file_spec) in req.files.iter().enumerate() {
        sink.check_canceled()?;
        let src_path = resolve_project_file(&work_dir, &output_dir, file_spec)?;
        let src_parent = src_path.parent().unwrap_or(&work_dir);
        let fname = src_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let part_name = derive_partition_name(&fname);

        let src_fmt = if req.src_format.trim().eq_ignore_ascii_case("auto")
            || req.src_format.trim().is_empty()
        {
            detect_convert_src_format(&src_path)?
        } else {
            req.src_format.trim().to_ascii_lowercase()
        };

        sink.info(&format!(
            "[{}/{}] Converting {} ({} -> {})",
            idx + 1,
            total,
            fname,
            src_fmt,
            dst_fmt
        ));

        let mut temp_files: Vec<PathBuf> = Vec::new();
        let mut companion_sources: Vec<PathBuf> = Vec::new();

        // Step 1: obtain raw image path
        let raw_path = match src_fmt.as_str() {
            "raw" => src_path.clone(),
            "sparse" => {
                let tmp = output_dir.join(format!(".{part_name}.conv_raw.tmp"));
                simg2img(&src_path, &tmp, sink)?;
                temp_files.push(tmp.clone());
                tmp
            }
            "dat" => {
                let tl = find_transfer_list(src_parent, &part_name)?;
                let tmp = output_dir.join(format!(".{part_name}.conv_raw.tmp"));
                sdat2img(&tl, &src_path, &tmp, sink)?;
                temp_files.push(tmp.clone());
                companion_sources.push(tl);
                let patch = src_parent.join(format!("{part_name}.patch.dat"));
                if patch.is_file() {
                    companion_sources.push(patch);
                }
                tmp
            }
            "br" => {
                let tl = find_transfer_list(src_parent, &part_name)?;
                let tmp = output_dir.join(format!(".{part_name}.conv_raw.tmp"));
                sdat_br_to_img(&tl, &src_path, &tmp, sink)?;
                temp_files.push(tmp.clone());
                companion_sources.push(tl);
                let patch = src_parent.join(format!("{part_name}.patch.dat"));
                if patch.is_file() {
                    companion_sources.push(patch);
                }
                tmp
            }
            "zstd" => {
                let tmp = output_dir.join(format!(".{part_name}.conv_raw.tmp"));
                decompress_file(CompressionAlgo::Zstd, &src_path, &tmp, sink)?;
                temp_files.push(tmp.clone());
                tmp
            }
            other => {
                return Err(CkError::InvalidArgument(format!(
                    "unsupported srcFormat '{other}'"
                )));
            }
        };

        // Step 2: encode raw -> dst_fmt
        let final_out = match dst_fmt.as_str() {
            "raw" => {
                let target = output_dir.join(format!("{part_name}.img"));
                if raw_path != src_path {
                    replace_file(&raw_path, &target)?;
                    temp_files.retain(|p| p != &raw_path);
                } else if target != src_path {
                    fs::copy(&raw_path, &target)?;
                }
                target
            }
            "sparse" => {
                let target = output_dir.join(format!("{part_name}.img"));
                let tmp_sparse = output_dir.join(format!(".{part_name}.conv_sparse.tmp"));
                img2simg(
                    &raw_path,
                    &tmp_sparse,
                    DEFAULT_SPARSE_BLOCK,
                    DEFAULT_SPARSE_MAX_CHUNK,
                    sink,
                )?;
                replace_file(&tmp_sparse, &target)?;
                target
            }
            "dat" => {
                let res = img2sdat(&raw_path, &output_dir, &part_name, req.dat_version, sink)?;
                res.new_dat
            }
            "br" => {
                let res = img_to_sdat_br(
                    &raw_path,
                    &output_dir,
                    &part_name,
                    req.dat_version,
                    req.brotli_quality,
                    sink,
                )?;
                res.new_dat
            }
            "zstd" => {
                let target = output_dir.join(format!("{part_name}.img.zst"));
                compress_file(
                    CompressionAlgo::Zstd,
                    &raw_path,
                    &target,
                    req.zstd_level,
                    sink,
                )?;
                target
            }
            _ => unreachable!(),
        };

        cleanup_temps(&temp_files);

        if req.delete_source {
            let same_dest = src_path
                .canonicalize()
                .ok()
                .zip(final_out.canonicalize().ok())
                .is_some_and(|(a, b)| a == b);
            if !same_dest {
                let _ = fs::remove_file(&src_path);
                for comp in companion_sources {
                    let _ = fs::remove_file(comp);
                }
            }
        }

        outputs.push(final_out);
    }

    sink.progress(Some(100.0), "Conversion complete");
    Ok(outputs)
}

fn resolve_project_file(work_dir: &Path, output_dir: &Path, spec: &str) -> CkResult<PathBuf> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(CkError::InvalidArgument("empty file path".into()));
    }
    let valid = validate_partition_name(trimmed)?;
    let dirs: Vec<&Path> = if output_dir != work_dir {
        vec![output_dir, work_dir]
    } else {
        vec![work_dir]
    };
    for dir in &dirs {
        let p = dir.join(&valid);
        if p.is_file() {
            return Ok(p);
        }
    }
    for dir in &dirs {
        let p = dir.join(format!("{valid}.img"));
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(CkError::NotFound(format!(
        "file '{valid}' not found in project"
    )))
}

pub fn pack_super(
    settings: &KitchenSettings,
    project: &str,
    req: &PackSuperRequest,
    sink: &dyn ProgressSink,
) -> CkResult<SuperInfo> {
    sink.check_canceled()?;
    let work_dir = project_work_dir(settings, project)?;
    let output_dir = project_output_dir(settings, project)?;
    if !work_dir.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    fs::create_dir_all(&output_dir)?;

    if req.partitions.is_empty() {
        return Err(CkError::InvalidArgument(
            "at least one partition is required for super packing".into(),
        ));
    }

    let slot_mode = match req.slot_mode.trim().to_ascii_lowercase().as_str() {
        "a_only" => SuperSlotMode::AOnly,
        "ab" => SuperSlotMode::Ab,
        "virtual_ab" | "" => SuperSlotMode::VirtualAb,
        other => {
            return Err(CkError::InvalidArgument(format!(
                "unsupported slotMode '{other}' (expected a_only, ab, or virtual_ab)"
            )));
        }
    };

    let mut part_pairs: Vec<(String, PathBuf)> = Vec::with_capacity(req.partitions.len());
    let mut min_required = ONE_MIB; // 1 MiB metadata prefix

    for raw in &req.partitions {
        let img_path = resolve_project_file(&work_dir, &output_dir, raw)?;
        let fname = img_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let logical_name = derive_partition_name(&fname);

        let logical_len = match detect_file_format(&img_path)? {
            ImageFormat::Sparse => inspect_sparse(&img_path)?.raw_size,
            _ => fs::metadata(&img_path)?.len(),
        };
        let aligned_part = align_up(logical_len, 4096);
        let offset = align_up(min_required, ONE_MIB);
        if aligned_part > 0 {
            min_required = offset.saturating_add(aligned_part);
        }

        part_pairs.push((logical_name, img_path));
    }

    let safe_min_size = align_up(min_required, ONE_MIB);
    let super_size_bytes = if req.super_size_bytes == 0 {
        safe_min_size
    } else if req.super_size_bytes < safe_min_size {
        sink.warn(&format!(
            "Requested super size ({}) is smaller than required minimum ({}); auto-adjusting to safe aligned size",
            human_bytes(req.super_size_bytes),
            human_bytes(safe_min_size)
        ));
        safe_min_size
    } else {
        align_up(req.super_size_bytes, 4096)
    };

    let out_path = output_dir.join("super.img");
    let config = SuperPackConfig {
        output_path: out_path.clone(),
        partitions: part_pairs.clone(),
        group_name: req.group_name.clone(),
        block_device_name: req.block_device_name.clone(),
        super_size_bytes,
        slot_mode,
        sparse: req.sparse,
        readonly: req.readonly,
    };

    sink.info(&format!(
        "Packing super.img ({} partitions, size={}, sparse={})",
        part_pairs.len(),
        human_bytes(super_size_bytes),
        req.sparse
    ));

    let info = storage_pack_super(&config, sink)?;

    if req.delete_source {
        let out_canon = out_path.canonicalize().ok();
        for (_, src) in &part_pairs {
            if src.canonicalize().ok() != out_canon {
                let _ = fs::remove_file(src);
            }
        }
    }

    Ok(info)
}

fn generate_hybrid_update_binary(
    device_code: Option<&str>,
    flash_entries: &[(String, String, bool)], // (part_name, zip_entry, is_zstd)
) -> String {
    let mut script = String::from(
        "#!/sbin/sh\n\
         # Generated by Cervine Kitchen (Hybrid ROM Flasher)\n\
         OUTFD=$2\n\
         ZIPFILE=$3\n\
         ui_print() { echo \"ui_print $1\" >&$OUTFD; echo \"ui_print\" >&$OUTFD; }\n\
         abort() { ui_print \"! $1\"; exit 1; }\n\n",
    );

    if let Some(dev) = device_code.map(str::trim).filter(|s| !s.is_empty()) {
        script.push_str(&format!(
            "DEVICE=$(getprop ro.product.device)\n\
             [ \"$DEVICE\" = \"{dev}\" ] || abort \"Device mismatch: expected {dev}, got $DEVICE\"\n\n"
        ));
    }

    script.push_str(
        "SLOT=$(getprop ro.boot.slot_suffix)\n\
         BYNAME=\"/dev/block/bootdevice/by-name\"\n\
         [ -d \"$BYNAME\" ] || BYNAME=\"/dev/block/by-name\"\n\
         ui_print \"Flashing Cervine Kitchen Hybrid ROM...\"\n\n",
    );

    for (part, entry, is_zstd) in flash_entries {
        script.push_str(&format!(
            "TARGET=\"$BYNAME/{part}$SLOT\"\n\
             [ -e \"$TARGET\" ] || TARGET=\"$BYNAME/{part}\"\n\
             ui_print \"Flashing {part}...\"\n"
        ));
        if *is_zstd {
            script.push_str(&format!(
                "unzip -p \"$ZIPFILE\" \"{entry}\" | zstd -dc | dd of=\"$TARGET\" bs=4M || abort \"Failed flashing {part}\"\n\n"
            ));
        } else {
            script.push_str(&format!(
                "unzip -p \"$ZIPFILE\" \"{entry}\" | dd of=\"$TARGET\" bs=4M || abort \"Failed flashing {part}\"\n\n"
            ));
        }
    }

    script.push_str("ui_print \"Done!\"\nexit 0\n");
    script
}

fn should_store_uncompressed(path: &Path) -> bool {
    let lower = path
        .file_name()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    lower.ends_with(".br")
        || lower.ends_with(".zst")
        || lower.ends_with(".gz")
        || lower.ends_with(".xz")
        || lower.ends_with(".zip")
        || lower.ends_with(".lz4")
}

fn should_exclude_from_rom_zip(path: &Path) -> bool {
    let raw_name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if is_host_junk_name(&raw_name) {
        return true;
    }
    let lower = raw_name.to_ascii_lowercase();
    if lower == "payload.bin"
        || lower == "payload_properties.txt"
        || lower == "compatibility.zip"
        || lower == "otacert"
        || lower == "care_map"
        || lower == "apex_info"
    {
        return true;
    }
    const EXCLUDED_EXTS: &[&str] = &[".pb", ".prop", ".json", ".log"];
    if EXCLUDED_EXTS.iter().any(|ext| lower.ends_with(ext)) {
        return true;
    }
    matches!(detect_file_format(path), Ok(ImageFormat::Payload))
}

fn sdat_companion_partition_name(file_name_lower: &str) -> Option<&str> {
    const SDAT_SUFFIXES: &[&str] = &[
        ".new.dat.br",
        ".new.dat.xz",
        ".new.dat.zst",
        ".new.dat",
        ".transfer.list",
        ".patch.dat",
    ];
    for suf in SDAT_SUFFIXES {
        if let Some(stem) = file_name_lower.strip_suffix(suf) {
            if !stem.is_empty() {
                return Some(stem);
            }
        }
    }
    None
}

pub fn pack_rom_zip(
    settings: &KitchenSettings,
    project: &str,
    req: &PackZipRequest,
    sink: &dyn ProgressSink,
) -> CkResult<PathBuf> {
    sink.check_canceled()?;
    let work_dir = project_work_dir(settings, project)?;
    let output_dir = project_output_dir(settings, project)?;
    if !work_dir.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    fs::create_dir_all(&output_dir)?;

    let zip_path = match req
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => PathBuf::from(custom),
        None => output_dir.join(format!("{project}_rom.zip")),
    };
    ensure_parent_dir(&zip_path)?;

    let mut raw_files = Vec::new();
    for entry in WalkDir::new(&output_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            if name.starts_with('.') || is_host_junk_name(&name) {
                return false;
            }
            if e.file_type().is_dir() && name.eq_ignore_ascii_case("META-INF") {
                return false;
            }
            if e.depth() == 1
                && e.file_type().is_dir()
                && matches!(
                    name.as_ref(),
                    CONFIG_DIR_NAME | OUTPUT_DIR_NAME | APK_BACKUP_DIR | "fastboot_scripts"
                )
            {
                return false;
            }
            true
        })
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_file() {
            continue;
        }
        let p = entry.path();
        if p == zip_path || should_exclude_from_rom_zip(p) {
            continue;
        }
        raw_files.push(p.to_path_buf());
    }

    // Deduplicate partition artifacts: if <part>.img is packaged in the same directory,
    // skip orphan <part>.new.dat*, <part>.transfer.list, and <part>.patch.dat.
    let mut img_partitions: HashSet<(Option<PathBuf>, String)> = HashSet::new();
    for p in &raw_files {
        if let Some(fname) = p
            .file_name()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
        {
            if let Some(part) = fname.strip_suffix(".img") {
                if !part.is_empty() {
                    img_partitions.insert((p.parent().map(Path::to_path_buf), part.to_string()));
                }
            }
        }
    }

    let mut files: Vec<PathBuf> = raw_files
        .into_iter()
        .filter(|p| {
            let fname_lower = p
                .file_name()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if let Some(part) = sdat_companion_partition_name(&fname_lower) {
                let key = (p.parent().map(Path::to_path_buf), part.to_string());
                if img_partitions.contains(&key) {
                    return false;
                }
            }
            true
        })
        .collect();

    if files.is_empty() {
        return Err(CkError::NotFound(
            "no files available in output directory to pack into ZIP".into(),
        ));
    }
    files.sort();

    let out_file = File::create(&zip_path)?;
    let mut zip = ZipWriter::new(out_file);
    let threshold_bytes = req.zstd_threshold_mb.unwrap_or(200) * ONE_MIB;
    let total = files.len();
    let mut hybrid_flash_entries: Vec<(String, String, bool)> = Vec::new();
    let mut buf = vec![0u8; 256 * 1024];

    for (idx, file_path) in files.iter().enumerate() {
        sink.check_canceled()?;
        let rel = file_path
            .strip_prefix(&output_dir)
            .unwrap_or(file_path)
            .to_string_lossy()
            .replace('\\', "/");
        let file_size = fs::metadata(file_path)?.len();
        let lower_rel = rel.to_ascii_lowercase();

        if req.hybrid_mode && lower_rel.ends_with(".img") && !rel.contains('/') {
            let fname = file_path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| rel.clone());
            let part_name = derive_partition_name(&fname);
            if file_size > threshold_bytes {
                let entry_name = format!("images/{fname}.zst");
                sink.info(&format!(
                    "Hybrid Zstd staging: {fname} ({}) -> {entry_name}",
                    human_bytes(file_size)
                ));
                let tmp_zst = output_dir.join(format!(".{part_name}.hybrid_zst.tmp"));
                compress_file(CompressionAlgo::Zstd, file_path, &tmp_zst, 5, sink)?;
                let opts =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
                zip.start_file(&entry_name, opts)
                    .map_err(|e| CkError::Other(format!("zip write error: {e}")))?;
                copy_file_to_writer(&tmp_zst, &mut zip, &mut buf, sink)?;
                let _ = fs::remove_file(&tmp_zst);
                hybrid_flash_entries.push((part_name, entry_name, true));
            } else {
                let entry_name = format!("images/{fname}");
                let opts =
                    SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
                zip.start_file(&entry_name, opts)
                    .map_err(|e| CkError::Other(format!("zip write error: {e}")))?;
                copy_file_to_writer(file_path, &mut zip, &mut buf, sink)?;
                hybrid_flash_entries.push((part_name, entry_name, false));
            }
        } else {
            let method = if should_store_uncompressed(file_path) {
                CompressionMethod::Stored
            } else {
                CompressionMethod::Deflated
            };
            let opts = SimpleFileOptions::default().compression_method(method);
            zip.start_file(&rel, opts)
                .map_err(|e| CkError::Other(format!("zip write error: {e}")))?;
            copy_file_to_writer(file_path, &mut zip, &mut buf, sink)?;
        }

        let pct = ((idx + 1) as f32 / total as f32) * 95.0;
        sink.progress(Some(pct), &format!("Adding {rel}"));
    }

    if req.hybrid_mode {
        let script =
            generate_hybrid_update_binary(req.device_code.as_deref(), &hybrid_flash_entries);
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(0o755);
        zip.start_file("META-INF/com/google/android/update-binary", opts)
            .map_err(|e| CkError::Other(format!("zip write error: {e}")))?;
        zip.write_all(script.as_bytes())?;

        let script_opts =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("META-INF/com/google/android/updater-script", script_opts)
            .map_err(|e| CkError::Other(format!("zip write error: {e}")))?;
        zip.write_all(b"# Cervine Kitchen hybrid ROM\n")?;
    }

    zip.finish()
        .map_err(|e| CkError::Other(format!("failed finalizing ZIP: {e}")))?;
    sink.progress(Some(100.0), "ROM ZIP complete");
    Ok(zip_path)
}

fn copy_file_to_writer<W: Write>(
    src: &Path,
    writer: &mut W,
    buf: &mut [u8],
    sink: &dyn ProgressSink,
) -> CkResult<()> {
    let mut f = File::open(src)?;
    loop {
        sink.check_canceled()?;
        let n = f.read(buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
    }
    Ok(())
}

pub type PartitionPatchOutcome = (String, Option<PatchReport>, Option<PatchReport>);

pub fn patch_metadata(
    settings: &KitchenSettings,
    project: &str,
    req: &PatchMetadataRequest,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PartitionPatchOutcome>> {
    sink.check_canceled()?;
    let work_dir = project_work_dir(settings, project)?;
    let config_dir = project_config_dir(settings, project)?;
    if !work_dir.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    fs::create_dir_all(&config_dir)?;

    if req.partitions.is_empty() {
        return Err(CkError::InvalidArgument(
            "no partitions specified for metadata patching".into(),
        ));
    }

    let mut reports = Vec::with_capacity(req.partitions.len());
    let total = req.partitions.len();

    for (idx, raw_name) in req.partitions.iter().enumerate() {
        sink.check_canceled()?;
        let part_name = validate_partition_name(raw_name)?;
        let part_dir = work_dir.join(&part_name);
        if !part_dir.is_dir() {
            return Err(CkError::NotFound(format!(
                "unpacked partition directory not found: {}",
                part_dir.display()
            )));
        }

        let fs_rep = if req.patch_fs_config {
            let p = config_dir.join(format!("{part_name}_fs_config"));
            let rep = patch_fs_config(&part_dir, &p, &part_name)?;
            sink.info(&format!(
                "fs_config [{part_name}]: +{} added, {} kept, {} deduped",
                rep.added, rep.kept, rep.duplicates_removed
            ));
            Some(rep)
        } else {
            None
        };

        let fc_rep = if req.patch_file_contexts {
            let p = config_dir.join(format!("{part_name}_file_contexts"));
            let rep = patch_file_contexts(&part_dir, &p, &part_name, None)?;
            sink.info(&format!(
                "file_contexts [{part_name}]: +{} added, {} kept, {} deduped",
                rep.added, rep.kept, rep.duplicates_removed
            ));
            Some(rep)
        } else {
            None
        };

        let pct = ((idx + 1) as f32 / total as f32) * 100.0;
        sink.progress(Some(pct), &format!("Patched metadata for {part_name}"));
        reports.push((part_name, fs_rep, fc_rep));
    }

    Ok(reports)
}
