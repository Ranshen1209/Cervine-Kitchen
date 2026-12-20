use crate::models::{
    ConvertRequest, ImportRequest, PackRequest, PackSuperRequest, PackZipRequest,
    PatchMetadataRequest, UnpackRequest,
};
use crate::project::{
    derive_partition_name, is_non_partition_metadata_file, is_reserved_project_dir_name,
    load_parts_info, parse_stage_spec, project_config_dir, project_dist_dir, project_images_dir,
    project_output_dir, project_source_dir, project_unpacked_dir, project_work_dir,
    save_parts_info, PartRecord, STAGE_IMAGES, STAGE_OUTPUT, STAGE_SOURCE, STAGE_UNPACKED,
    STAGE_WORK,
};
use crate::settings::{KitchenSettings, ProjectStructure};
use ck_common::io_util::{persist_temp_file, temp_file_for};
use ck_common::{
    align_up, calc_dir_size, compress_file, decompress_file, detect_file_format,
    detect_format_with_name, ensure_parent_dir, human_bytes, is_host_junk_name,
    remove_dir_all_safe, same_file_identity, sanitize_rel_path, to_long_path, CkError, CkResult,
    CompressionAlgo, ImageFormat, ProgressSink,
};
use ck_fs::{
    extract_erofs, extract_ext4, extract_f2fs, inspect_erofs, inspect_ext4, inspect_f2fs,
    pack_erofs_builtin, pack_ext4_builtin, patch_file_contexts, patch_fs_config,
    repair_windows_symlinks, ErofsCompression, ErofsCompressionOptions, ErofsPackOptions,
    Ext4PackOptions, PatchReport,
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
    is_reserved_project_dir_name(name) || name.starts_with('.') || is_host_junk_name(name)
}

struct ProjectDirs {
    work: PathBuf,
    source: PathBuf,
    images: PathBuf,
    unpacked: PathBuf,
    output: PathBuf,
    dist: PathBuf,
    config: PathBuf,
    layered: bool,
}

impl ProjectDirs {
    fn resolve(settings: &KitchenSettings, project: &str) -> CkResult<Self> {
        Ok(Self {
            work: project_work_dir(settings, project)?,
            source: project_source_dir(settings, project)?,
            images: project_images_dir(settings, project)?,
            unpacked: project_unpacked_dir(settings, project)?,
            output: project_output_dir(settings, project)?,
            dist: project_dist_dir(settings, project)?,
            config: project_config_dir(settings, project)?,
            layered: settings.project_structure == ProjectStructure::Layered,
        })
    }

    fn ensure_base(&self) -> CkResult<()> {
        fs::create_dir_all(&self.work)?;
        fs::create_dir_all(&self.config)?;
        if self.layered {
            fs::create_dir_all(&self.source)?;
            fs::create_dir_all(&self.images)?;
            fs::create_dir_all(&self.unpacked)?;
            fs::create_dir_all(&self.output)?;
            fs::create_dir_all(&self.dist)?;
        }
        Ok(())
    }

    fn resolve_unpacked_dir(&self, spec: &str) -> CkResult<(String, PathBuf)> {
        let (stage, valid) = parse_stage_spec(spec)?;
        let candidates: Vec<PathBuf> = match stage {
            Some(STAGE_UNPACKED) => vec![self.unpacked.join(&valid)],
            Some(STAGE_WORK) => vec![self.work.join(&valid)],
            _ if self.unpacked != self.work => {
                vec![self.unpacked.join(&valid), self.work.join(&valid)]
            }
            _ => vec![self.work.join(&valid)],
        };
        for cand in &candidates {
            if cand.is_dir() {
                return Ok((valid, cand.clone()));
            }
        }
        Err(CkError::NotFound(format!(
            "unpacked partition directory not found: {}",
            candidates[0].display()
        )))
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if self.0.exists() {
            let _ = remove_dir_all_safe(&self.0);
        }
    }
}

fn is_archive_input(lower_name: &str, fmt: ImageFormat) -> bool {
    lower_name.ends_with(".tar.gz")
        || lower_name.ends_with(".tgz")
        || lower_name.ends_with(".tar.zst")
        || lower_name.ends_with(".tar.xz")
        || lower_name.ends_with(".txz")
        || lower_name.ends_with(".tar.bz2")
        || lower_name.ends_with(".tbz2")
        || lower_name.ends_with(".tar")
        || lower_name.ends_with(".zip")
        || lower_name.ends_with(".gz")
        || lower_name.ends_with(".kdz")
        || lower_name.ends_with(".dz")
        || lower_name.ends_with(".pac")
        || lower_name.ends_with(".nb0")
        || lower_name == "update.app"
        || lower_name.ends_with(".app")
        || matches!(
            fmt,
            ImageFormat::Tar
                | ImageFormat::Zip
                | ImageFormat::Gzip
                | ImageFormat::Kdz
                | ImageFormat::Dz
                | ImageFormat::Pac
                | ImageFormat::UpdateApp
                | ImageFormat::Allwinner
                | ImageFormat::Amlogic
        )
}

fn should_route_extracted_file_to_images(path: &Path, file_name: &str) -> bool {
    if is_non_partition_metadata_file(file_name) {
        return false;
    }
    let lower = file_name.to_ascii_lowercase();
    if lower == "payload.bin" || lower == "update.app" || is_archive_like_name(&lower) {
        return false;
    }
    let fmt = detect_file_format(path).unwrap_or(ImageFormat::Unknown);
    if matches!(
        fmt,
        ImageFormat::Payload
            | ImageFormat::Zip
            | ImageFormat::Tar
            | ImageFormat::Gzip
            | ImageFormat::Bzip2
            | ImageFormat::Kdz
            | ImageFormat::Dz
            | ImageFormat::Pac
            | ImageFormat::UpdateApp
            | ImageFormat::Allwinner
            | ImageFormat::Amlogic
    ) {
        return false;
    }
    lower.ends_with(".img")
        || lower.ends_with(".new.dat")
        || lower.ends_with(".new.dat.br")
        || lower.ends_with(".new.dat.xz")
        || lower.ends_with(".new.dat.zst")
        || lower.ends_with(".img.zst")
        || lower.ends_with(".img.xz")
        || lower.ends_with(".img.gz")
        || lower.ends_with(".img.lz4")
        || lower.ends_with(".bin")
        || lower.ends_with(".elf")
        || lower.ends_with(".mbn")
        || matches!(
            fmt,
            ImageFormat::Super
                | ImageFormat::Sparse
                | ImageFormat::Erofs
                | ImageFormat::Ext4
                | ImageFormat::F2fs
                | ImageFormat::Boot
                | ImageFormat::VendorBoot
                | ImageFormat::Dtbo
                | ImageFormat::Vbmeta
                | ImageFormat::Logo
                | ImageFormat::GuokeLogo
                | ImageFormat::Splash
                | ImageFormat::Gpt
        )
}

fn is_sdat_companion_file(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.ends_with(".transfer.list") || lower.ends_with(".patch.dat")
}

fn route_staged_import(
    stage_dir: &Path,
    source_dir: &Path,
    images_dir: &Path,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    fs::create_dir_all(source_dir)?;
    fs::create_dir_all(images_dir)?;
    let mut routed = Vec::new();
    let mut source_count = 0usize;
    let mut image_count = 0usize;

    for entry in fs::read_dir(stage_dir)?.filter_map(Result::ok) {
        sink.check_canceled()?;
        let fname = entry.file_name().to_string_lossy().to_string();
        if fname.starts_with('.') || is_host_junk_name(&fname) {
            continue;
        }
        let src_path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            let dst = source_dir.join(&fname);
            move_entry_into(&src_path, &dst, true)?;
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let to_images = should_route_extracted_file_to_images(&src_path, &fname)
            || is_sdat_companion_file(&fname);
        let dst = if to_images {
            image_count += 1;
            images_dir.join(&fname)
        } else {
            source_count += 1;
            source_dir.join(&fname)
        };
        move_entry_into(&src_path, &dst, true)?;
        routed.push(dst);
    }

    if source_count > 0 || image_count > 0 {
        sink.info(&format!(
            "Organized imported files into layered workspace: {source_count} in source/, {image_count} in images/"
        ));
    }
    Ok(routed)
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

        let mut out = temp_file_for(&target)?;
        let mut copied = 0u64;
        loop {
            sink.check_canceled()?;
            let n = entry.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            copied += n as u64;
            written_bytes = written_bytes.saturating_add(n as u64);
            if total_bytes > 0 {
                let pct =
                    ((written_bytes as f64 / total_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32;
                if (pct - last_reported_pct) >= 0.5 || written_bytes >= total_bytes {
                    sink.progress(Some(pct), &format!("Extracting {raw_name}"));
                    last_reported_pct = pct;
                }
            }
        }
        if copied != entry.size() {
            return Err(CkError::Integrity(format!(
                "ZIP entry size mismatch: {raw_name}"
            )));
        }
        out.flush()?;
        sink.check_canceled()?;
        persist_temp_file(out, &target)?;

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
    let fmt = detect_format_with_name(src, Some(&file_name))?;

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
    if !same_file_identity(src, &dst) {
        copy_atomic(src, &dst, sink)?;
    }
    Ok(vec![dst])
}

fn copy_atomic(src: &Path, dst: &Path, sink: &dyn ProgressSink) -> CkResult<()> {
    let mut staged = temp_file_for(dst)?;
    copy_file_to_writer(src, &mut staged, &mut vec![0; 256 * 1024], sink)?;
    staged.flush()?;
    sink.check_canceled()?;
    persist_temp_file(staged, dst)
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
    let dirs = ProjectDirs::resolve(settings, project)?;
    dirs.ensure_base()?;

    let src = PathBuf::from(req.source_path.trim());
    if !src.is_file() {
        return Err(CkError::NotFound(format!(
            "source file not found: {}",
            src.display()
        )));
    }

    let hint_file_name = req
        .source_name
        .as_deref()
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
            .ok_or_else(|| CkError::InvalidPath(src.clone()))?,
    };
    let lower = file_name.to_ascii_lowercase();
    let fmt = detect_format_with_name(&src, Some(&file_name))?;
    let keep_archive = req
        .keep_source_archive
        .unwrap_or(settings.keep_imported_archive);
    let is_archive = is_archive_input(&lower, fmt);

    let mut archived_copy: Option<PathBuf> = None;
    if is_archive && keep_archive {
        let archive_dir = if dirs.layered {
            dirs.source.clone()
        } else {
            dirs.work.join(crate::project::SOURCE_DIR_NAME)
        };
        fs::create_dir_all(&archive_dir)?;
        let dst = sanitize_rel_path(&archive_dir, &file_name)?;
        if !same_file_identity(&src, &dst) {
            sink.info(&format!(
                "Keeping copy of original firmware archive in source/{file_name}"
            ));
            copy_atomic(&src, &dst, sink)?;
        }
        archived_copy = Some(dst);
    }

    let imported = if dirs.layered {
        if is_archive {
            let stage_path = dirs
                .work
                .join(format!(".import-stage-{}", Uuid::new_v4().simple()));
            fs::create_dir_all(&stage_path)?;
            let _guard = TempDirGuard(stage_path.clone());
            let _ = import_source_inner(&src, Some(&file_name), &stage_path, 0, sink)?;
            route_staged_import(&stage_path, &dirs.source, &dirs.images, sink)?
        } else {
            fs::create_dir_all(&dirs.source)?;
            let dst = sanitize_rel_path(&dirs.source, &file_name)?;
            sink.info(&format!(
                "Copying {file_name} into source/ (detected format: {})",
                fmt.as_str()
            ));
            if !same_file_identity(&src, &dst) {
                copy_atomic(&src, &dst, sink)?;
            }
            vec![dst]
        }
    } else {
        import_source_inner(&src, req.source_name.as_deref(), &dirs.work, 0, sink)?
    };

    let should_auto_unpack = req.auto_unpack.unwrap_or(settings.auto_unpack);
    if should_auto_unpack {
        sink.info("Auto-unpack enabled; unpacking imported artifacts...");
        let unpack_specs: Vec<String> = imported
            .iter()
            .filter_map(|p| {
                let name = p.file_name()?.to_string_lossy().to_string();
                if is_non_partition_metadata_file(&name) {
                    return None;
                }
                if let Some(ref copy) = archived_copy {
                    if same_file_identity(p, copy) {
                        return None;
                    }
                }
                let parent = p.parent()?;
                if dirs.layered && parent == dirs.source.as_path() {
                    Some(format!("{STAGE_SOURCE}/{name}"))
                } else if dirs.layered && parent == dirs.images.as_path() {
                    Some(format!("{STAGE_IMAGES}/{name}"))
                } else if parent == dirs.work.as_path() {
                    Some(name)
                } else {
                    None
                }
            })
            .collect();
        if !unpack_specs.is_empty() {
            let unpack_req = UnpackRequest {
                partitions: unpack_specs,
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

fn push_unique_dir<'a>(list: &mut Vec<&'a Path>, dir: &'a Path) {
    if !list.contains(&dir) {
        list.push(dir);
    }
}

fn resolve_file(dirs: &ProjectDirs, spec: &str, unpack: bool) -> CkResult<PathBuf> {
    let (stage, valid) = parse_stage_spec(spec)?;
    let mut search: Vec<&Path> = Vec::new();
    match stage {
        Some(STAGE_SOURCE) => push_unique_dir(&mut search, &dirs.source),
        Some(STAGE_IMAGES) => push_unique_dir(&mut search, &dirs.images),
        Some(STAGE_OUTPUT) => push_unique_dir(&mut search, &dirs.output),
        Some(STAGE_WORK) => push_unique_dir(&mut search, &dirs.work),
        Some(STAGE_UNPACKED) => {
            return Err(CkError::InvalidArgument(format!(
                "'{spec}' refers to an unpacked directory, not an image file"
            )));
        }
        None if unpack => {
            push_unique_dir(&mut search, &dirs.images);
            push_unique_dir(&mut search, &dirs.source);
            push_unique_dir(&mut search, &dirs.work);
            push_unique_dir(&mut search, &dirs.output);
        }
        None => {
            push_unique_dir(&mut search, &dirs.output);
            push_unique_dir(&mut search, &dirs.images);
            push_unique_dir(&mut search, &dirs.source);
            push_unique_dir(&mut search, &dirs.work);
        }
        _ => {}
    }

    for dir in &search {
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
        ".new.dat.zst",
        ".new.dat",
        ".img.xz",
        ".img.zst",
        ".zst",
        ".kdz",
        ".dz",
        ".pac",
        ".app",
        ".mpk",
    ];
    for dir in &search {
        for ext in if unpack { EXTS } else { &[".img"] } {
            let cand = dir.join(format!("{valid}{ext}"));
            if cand.is_file() {
                return Ok(cand);
            }
        }
    }

    Err(CkError::NotFound(format!(
        "file '{valid}' not found in project"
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
    let dirs = ProjectDirs::resolve(settings, project)?;
    if !dirs.work.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    fs::create_dir_all(&dirs.config)?;
    fs::create_dir_all(&dirs.images)?;
    fs::create_dir_all(&dirs.unpacked)?;

    let source_kind = req
        .source_kind
        .as_deref()
        .unwrap_or("auto")
        .to_ascii_lowercase();
    let container: Option<(ImageFormat, &[&str])> = match source_kind.as_str() {
        "payload" => Some((ImageFormat::Payload, &["payload.bin"])),
        "super" => Some((ImageFormat::Super, &["super.img"])),
        "update_app" => Some((ImageFormat::UpdateApp, &["UPDATE.APP", "update.app"])),
        _ => None,
    };
    if let Some((format, names)) = container {
        let mut inner = Vec::new();
        let mut stage_loc: Option<&'static str> = None;
        for spec in &req.partitions {
            let (prefix, name) = parse_stage_spec(spec)?;
            if let Some(st) = prefix {
                if stage_loc.replace(st).is_some_and(|prev| prev != st) {
                    return Err(CkError::InvalidArgument(
                        "conflicting container locations".into(),
                    ));
                }
            }
            if !name.eq_ignore_ascii_case(&source_kind)
                && !names.iter().any(|n| name.eq_ignore_ascii_case(n))
            {
                inner.push(name.strip_suffix(".img").unwrap_or(&name).to_owned());
            }
        }
        let mut search: Vec<&Path> = Vec::new();
        match stage_loc {
            Some(STAGE_SOURCE) => push_unique_dir(&mut search, &dirs.source),
            Some(STAGE_IMAGES) => push_unique_dir(&mut search, &dirs.images),
            Some(STAGE_OUTPUT) => push_unique_dir(&mut search, &dirs.output),
            Some(STAGE_WORK) => push_unique_dir(&mut search, &dirs.work),
            _ => {
                push_unique_dir(&mut search, &dirs.source);
                push_unique_dir(&mut search, &dirs.images);
                push_unique_dir(&mut search, &dirs.work);
                push_unique_dir(&mut search, &dirs.output);
            }
        }
        let src = search
            .into_iter()
            .find_map(|dir| find_file_with_format(dir, format, names))
            .ok_or_else(|| CkError::NotFound(format!("{} not found in project", names[0])))?;
        sink.info(&format!(
            "Extracting {} -> {}",
            src.display(),
            dirs.images.display()
        ));
        let filter = (!inner.is_empty()).then_some(inner.as_slice());
        let outputs = match format {
            ImageFormat::Payload => {
                extract_payload_partitions(&src, &dirs.images, filter, true, sink)?
            }
            ImageFormat::Super => unpack_super(&src, &dirs.images, filter, sink)?,
            ImageFormat::UpdateApp => extract_update_app(&src, &dirs.images, filter, sink)?,
            _ => unreachable!(),
        };
        if outputs.is_empty() {
            return Err(CkError::NotFound(format!(
                "no matching partitions in {}",
                src.display()
            )));
        }
        sink.check_canceled()?;
        if req.delete_source {
            remove_sources([src], &outputs);
        }
        return Ok(outputs);
    }

    // Auto / per-partition unpack
    let targets: Vec<CkResult<PathBuf>> = if req.partitions.is_empty() {
        let mut auto_dirs: Vec<&Path> = Vec::new();
        if dirs.layered {
            push_unique_dir(&mut auto_dirs, &dirs.images);
            push_unique_dir(&mut auto_dirs, &dirs.source);
            push_unique_dir(&mut auto_dirs, &dirs.work);
        } else {
            push_unique_dir(&mut auto_dirs, &dirs.work);
        }
        let mut found = Vec::new();
        for dir in auto_dirs {
            for p in collect_top_level_files(dir) {
                let fname = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                if fname.starts_with('.') || is_non_partition_metadata_file(&fname) {
                    continue;
                }
                // Skip kept original firmware archives (.zip/.tgz/.tar.*) in source/ during auto-unpack-all.
                if dir == dirs.source && is_archive_like_name(&fname) {
                    continue;
                }
                found.push(Ok(p));
            }
            if dirs.layered && !found.is_empty() && dir == dirs.images {
                break;
            }
        }
        found
    } else {
        req.partitions
            .iter()
            .map(|spec| resolve_file(&dirs, spec, true))
            .collect()
    };

    if targets.is_empty() {
        return Err(CkError::NotFound(
            "no unpackable files found in project".into(),
        ));
    }

    let mut parts_info = load_parts_info(&dirs.config);
    let mut produced = Vec::new();
    let total = targets.len();

    for (idx, src_path) in targets.into_iter().enumerate() {
        sink.check_canceled()?;
        let src_path = src_path?;
        let before = produced.len();
        let fname = src_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let part_name = derive_partition_name(&fname);

        sink.info(&format!(
            "[{}/{}] Unpacking {} ({})",
            idx + 1,
            total,
            part_name,
            fname
        ));

        let mut decoded = DecodedImage::open(&src_path, &dirs.images, &part_name, "auto", sink)?;
        let mut fmt = detect_file_format(&decoded.path)?;
        if fmt == ImageFormat::Sparse {
            if inspect_super(&decoded.path).is_ok() {
                fmt = ImageFormat::Super;
            } else {
                decoded.expand_sparse(&dirs.images, sink)?;
                fmt = detect_file_format(&decoded.path)?;
            }
        }
        let current = decoded.path;
        let out_part_dir = dirs.unpacked.join(&part_name);
        let raw_len = fs::metadata(&current).map(|m| m.len()).unwrap_or(0);

        // Step C: dispatch format-specific extractor
        match fmt {
            ImageFormat::Payload => {
                let outs = extract_payload_partitions(&current, &dirs.images, None, true, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Super => {
                let outs = unpack_super(&current, &dirs.images, None, sink)?;
                produced.extend(outs);
            }
            ImageFormat::UpdateApp => {
                let outs = extract_update_app(&current, &dirs.images, None, sink)?;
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
                let summary =
                    extract_ext4(&current, &out_part_dir, &dirs.config, &part_name, sink)?;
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
                match extract_erofs(&current, &out_part_dir, &dirs.config, &part_name, sink) {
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
                    Err(e) => return Err(e),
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
                let summary =
                    extract_f2fs(&current, &out_part_dir, &dirs.config, &part_name, sink)?;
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
                let origin_backup = dirs.config.join(format!("{part_name}_origin.img"));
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
                let outs = extract_gpt_partitions(&current, &dirs.images, None, sink)?;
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
                let outs = extract_amlogic(&current, &dirs.images, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Allwinner => {
                let outs = extract_allwinner(&current, &dirs.images, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Kdz => {
                let outs = extract_kdz(&current, &dirs.images, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Dz => {
                let outs = extract_dz(&current, &dirs.images, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Pac => {
                let outs = extract_pac(&current, &dirs.images, sink)?;
                produced.extend(outs);
            }
            ImageFormat::RkRsce => {
                let _ = unpack_rsce(&current, &out_part_dir)?;
                produced.push(out_part_dir);
            }
            ImageFormat::Rkfw | ImageFormat::Rkaf => {
                let outs = extract_rk_firmware(&current, &dirs.images, sink)?;
                produced.extend(outs);
            }
            ImageFormat::Mpk => {
                let outs = extract_mpk(&current, &out_part_dir)?;
                produced.extend(outs);
            }
            other => {
                // If an outer wrapper (zst/sdat/sparse) was unwrapped, keep the raw .img!
                if let Some(temp) = decoded.staged {
                    let final_raw = dirs.images.join(format!("{part_name}.img"));
                    sink.check_canceled()?;
                    temp.persist(&final_raw).map_err(|err| err.error)?;
                    sink.info(&format!(
                        "Unwrapped {fname} into raw image {}",
                        final_raw.display()
                    ));
                    produced.push(final_raw);
                } else {
                    return Err(CkError::Unsupported(format!(
                        "cannot unpack '{fname}' (detected format: {})",
                        other.as_str()
                    )));
                }
            }
        }

        if produced.len() == before {
            return Err(CkError::NotFound(format!(
                "no partitions extracted from {fname}"
            )));
        }
        save_parts_info(&dirs.config, &parts_info)?;
        sink.check_canceled()?;
        if req.delete_source {
            remove_sources(
                std::iter::once(src_path).chain(decoded.companions),
                &produced[before..],
            );
        }
    }

    sink.progress(Some(100.0), "Unpack complete");
    Ok(produced)
}

fn remove_sources(sources: impl IntoIterator<Item = PathBuf>, keep_set: &[PathBuf]) {
    for src in sources {
        if !keep_set
            .iter()
            .any(|output| src == *output || same_file_identity(&src, output))
        {
            let _ = fs::remove_file(src);
        }
    }
}

fn detect_unpacked_kind(
    src_dir: &Path,
    part_name: &str,
    parts_info: &crate::project::PartsInfoMap,
    req: &PackRequest,
) -> String {
    let (detected, _) = crate::project::infer_dir_format(src_dir, parts_info, part_name);
    let requested = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_ascii_lowercase)
    };
    let original = if detected == "unknown" {
        requested(&req.origin_fs)
            .or_else(|| requested(&req.target_fs))
            .unwrap_or_else(|| "erofs".into())
    } else {
        detected.to_ascii_lowercase()
    };
    if req.fs_convert && matches!(original.as_str(), "ext4" | "erofs" | "f2fs") {
        if let Some(target) = requested(&req.target_fs) {
            return target;
        }
    }
    original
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
    let dirs = ProjectDirs::resolve(settings, project)?;
    let work_dir = dirs.work.clone();
    let output_dir = dirs.output.clone();
    let config_dir = dirs.config.clone();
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
        let (part_name, src_dir) = dirs.resolve_unpacked_dir(raw_name)?;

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

        if kind == "f2fs" {
            for tool in ["mkfs.f2fs", "sload.f2fs"] {
                if toolchain.find_tool(tool).is_none() {
                    return Err(CkError::NotFound(format!("F2FS packing requires {tool}")));
                }
            }
        }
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
                        let mut opts = Ext4PackOptions {
                            volume_name: None,
                            mount_point: mount_point.clone(),
                            block_size: 4096,
                            size_bytes: if req.ext4_keep_origin_size {
                                origin_size.filter(|n| *n > 0 && *n % 4096 == 0)
                            } else {
                                Some(target_size)
                            },
                            timestamp: req.utc_timestamp,
                            uuid: Some(*Uuid::new_v4().as_bytes()),
                        };
                        // builtin_resize must also rebuild the edited directory. Retry with
                        // the builtin layout estimator when the original no longer fits.
                        let build = |opts: &Ext4PackOptions| {
                            pack_ext4_builtin(
                                &src_dir,
                                &raw_img,
                                &config_dir,
                                &part_name,
                                opts,
                                sink,
                            )
                        };
                        let info = match build(&opts) {
                            Err(CkError::InvalidFormat { .. })
                                if req.ext4_keep_origin_size && opts.size_bytes.is_some() =>
                            {
                                sink.check_canceled()?;
                                opts.size_bytes = None;
                                build(&opts)?
                            }
                            result => result?,
                        };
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
                let staged = temp_file_for(&raw_img)?.into_temp_path();
                let code = toolchain.run_make_f2fs(
                    &src_dir,
                    &staged,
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
                sink.check_canceled()?;
                staged.persist(&raw_img).map_err(|err| err.error)?;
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
                    dirs.images.join(format!("{part_name}.img")),
                    dirs.source.join(format!("{part_name}.img")),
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
                    let tmp_sparse = temp_file_for(&raw_img)?.into_temp_path();
                    img2simg(
                        &raw_img,
                        &tmp_sparse,
                        DEFAULT_SPARSE_BLOCK,
                        DEFAULT_SPARSE_MAX_CHUNK,
                        sink,
                    )?;
                    tmp_sparse.persist(&raw_img).map_err(|err| err.error)?;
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

        sink.check_canceled()?;
        if req.remove_source_dir {
            let _ = remove_dir_all_safe(&src_dir);
        }

        outputs.push(final_out);
    }

    sink.progress(Some(100.0), "Pack complete");
    Ok(outputs)
}

// The original name determines SDAT membership even after outer decompression.
// TempPath owns each intermediate so failures and cancellation also clean it up.
struct DecodedImage {
    path: PathBuf,
    staged: Option<tempfile::TempPath>,
    companions: Vec<PathBuf>,
}

impl DecodedImage {
    fn stage(&mut self, temp: tempfile::TempPath) {
        self.path = temp.to_path_buf();
        self.staged = Some(temp);
    }

    fn open(
        src: &Path,
        dir: &Path,
        part: &str,
        format: &str,
        sink: &dyn ProgressSink,
    ) -> CkResult<Self> {
        let mut image = Self {
            path: src.to_owned(),
            staged: None,
            companions: Vec::new(),
        };
        let format = if format == "auto" {
            detect_convert_src_format(src)?
        } else {
            format.to_owned()
        };
        let lower = src
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let temp = || tempfile::NamedTempFile::new_in(dir).map(|file| file.into_temp_path());
        let dat = match format.as_str() {
            "zstd" | "xz" => {
                let algo = if format == "xz" {
                    CompressionAlgo::Xz
                } else {
                    CompressionAlgo::Zstd
                };
                let output = temp()?;
                decompress_file(algo, src, &output, sink)?;
                image.stage(output);
                lower.ends_with(".new.dat.zst") || lower.ends_with(".new.dat.xz")
            }
            "dat" | "br" => true,
            "raw" | "sparse" => false,
            _ => {
                return Err(CkError::InvalidArgument(format!(
                    "unsupported srcFormat '{format}'"
                )))
            }
        };
        if dat {
            let parent = src.parent().unwrap_or(dir);
            let list = find_transfer_list(parent, part)?;
            let output = temp()?;
            if format == "br" {
                sdat_br_to_img(&list, &image.path, &output, sink)?;
            } else {
                sdat2img(&list, &image.path, &output, sink)?;
            }
            image.stage(output);
            image.companions.push(list);
            let patch = parent.join(format!("{part}.patch.dat"));
            if patch.is_file() {
                image.companions.push(patch);
            }
        }
        Ok(image)
    }

    fn expand_sparse(&mut self, dir: &Path, sink: &dyn ProgressSink) -> CkResult<()> {
        let output = tempfile::NamedTempFile::new_in(dir)?.into_temp_path();
        simg2img(&self.path, &output, sink)?;
        self.stage(output);
        Ok(())
    }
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
    if fname.ends_with(".xz") {
        return Ok("xz".into());
    }
    if fname.ends_with(".zst") {
        return Ok("zstd".into());
    }
    match detect_file_format(path)? {
        ImageFormat::Sparse => Ok("sparse".into()),
        ImageFormat::Zstd => Ok("zstd".into()),
        ImageFormat::Xz => Ok("xz".into()),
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
    let dirs = ProjectDirs::resolve(settings, project)?;
    let output_dir = dirs.output.clone();
    if !dirs.work.is_dir() {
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
    let mut keep_set = Vec::new();
    let mut sources = Vec::new();

    for (idx, file_spec) in req.files.iter().enumerate() {
        sink.check_canceled()?;
        let src_path = resolve_file(&dirs, file_spec, false)?;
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

        let mut decoded = DecodedImage::open(&src_path, &output_dir, &part_name, &src_fmt, sink)?;
        if src_fmt == "sparse"
            || (decoded.staged.is_some()
                && detect_file_format(&decoded.path)? == ImageFormat::Sparse)
        {
            decoded.expand_sparse(&output_dir, sink)?;
        }
        let raw_path = decoded.path;
        sink.check_canceled()?;

        // Step 2: encode raw -> dst_fmt
        let final_out = match dst_fmt.as_str() {
            "raw" => {
                let target = output_dir.join(format!("{part_name}.img"));
                if let Some(temp) = decoded.staged {
                    temp.persist(&target).map_err(|err| err.error)?;
                } else if !same_file_identity(&raw_path, &target) {
                    copy_atomic(&raw_path, &target, sink)?;
                }
                target
            }
            "sparse" => {
                let target = output_dir.join(format!("{part_name}.img"));
                let tmp_sparse = temp_file_for(&target)?.into_temp_path();
                img2simg(
                    &raw_path,
                    &tmp_sparse,
                    DEFAULT_SPARSE_BLOCK,
                    DEFAULT_SPARSE_MAX_CHUNK,
                    sink,
                )?;
                tmp_sparse.persist(&target).map_err(|err| err.error)?;
                target
            }
            "dat" => {
                let res = img2sdat(&raw_path, &output_dir, &part_name, req.dat_version, sink)?;
                keep_set.extend([res.transfer_list, res.patch_dat]);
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
                keep_set.extend([res.transfer_list, res.patch_dat]);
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

        keep_set.push(final_out.clone());
        sources.push(src_path);
        sources.extend(decoded.companions);
        outputs.push(final_out);
    }

    sink.check_canceled()?;
    if req.delete_source {
        remove_sources(sources, &keep_set);
    }
    sink.progress(Some(100.0), "Conversion complete");
    Ok(outputs)
}

pub fn pack_super(
    settings: &KitchenSettings,
    project: &str,
    req: &PackSuperRequest,
    sink: &dyn ProgressSink,
) -> CkResult<SuperInfo> {
    sink.check_canceled()?;
    let dirs = ProjectDirs::resolve(settings, project)?;
    let output_dir = dirs.output.clone();
    if !dirs.work.is_dir() {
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
        let img_path = resolve_file(&dirs, raw, false)?;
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
        for (_, src) in &part_pairs {
            if !same_file_identity(src, &out_path) {
                let _ = fs::remove_file(src);
            }
        }
    }

    Ok(info)
}

const UPDATE_BINARY: &str = "META-INF/com/google/android/update-binary";
const UPDATER_SCRIPT: &str = "META-INF/com/google/android/updater-script";
const OTA_METADATA: &str = "META-INF/com/android/metadata";

struct FlashEntry {
    part: String,
    entry: String,
    raw_size: u64,
    compressed: bool,
}

fn check_script_name(name: &str) -> CkResult<()> {
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    {
        return Err(CkError::InvalidArgument(format!(
            "unsafe flash script identifier: {name}"
        )));
    }
    Ok(())
}

fn recovery_script(device: Option<&str>, entries: &[FlashEntry]) -> String {
    let mut script = String::from(
        r#"#!/sbin/sh
OUTFD=$2
ZIPFILE=$3
ui_print() { echo "ui_print $1" >&$OUTFD; echo "ui_print" >&$OUTFD; }
abort() { ui_print "! $1"; exit 1; }
STATUS=$(mktemp -d /tmp/ck-flash.XXXXXX) || abort "Cannot create status directory"
trap 'rm -rf "$STATUS"' EXIT
trap 'exit 1' HUP INT TERM
SLOT=$(getprop ro.boot.slot_suffix)
BYNAME=/dev/block/bootdevice/by-name
[ -d "$BYNAME" ] || BYNAME=/dev/block/by-name

# POSIX pipelines report only the final command. Require success markers
# from both producers on the verification pass and on the write pass.
stream() {
    rm -f "$STATUS/unzip" "$STATUS/zstd" || return 1
    if [ "$CODEC" = zstd ]; then
        { unzip -p "$ZIPFILE" "$ENTRY" && : > "$STATUS/unzip"; } |
        { zstd -dc && : > "$STATUS/zstd"; } |
        "$@" || return 1
        [ -f "$STATUS/zstd" ] || return 1
    else
        { unzip -p "$ZIPFILE" "$ENTRY" && : > "$STATUS/unzip"; } |
        "$@" || return 1
    fi
    [ -f "$STATUS/unzip" ]
}
flash() {
    PART=$1 ENTRY=$2 CODEC=$3 SIZE=$4
    TARGET="$BYNAME/$PART$SLOT"
    [ -b "$TARGET" ] || TARGET="$BYNAME/$PART"
    [ -b "$TARGET" ] || abort "Missing block device for $PART"
    ui_print "Verifying $PART..."
    ACTUAL=$(stream wc -c) || abort "Cannot decode $PART"
    [ "$ACTUAL" -eq "$SIZE" ] || abort "Wrong image size for $PART"
    ui_print "Flashing $PART..."
    stream dd of="$TARGET" bs=4M conv=fsync || abort "Failed flashing $PART"
}
"#,
    );
    if let Some(dev) = device {
        script.push_str(&format!(
            "[ \"$(getprop ro.product.device)\" = \"{dev}\" ] || abort \"Expected {dev}\"\n"
        ));
    }
    for image in entries {
        let codec = if image.compressed { "zstd" } else { "raw" };
        script.push_str(&format!(
            "flash {} {} {codec} {}\n",
            image.part, image.entry, image.raw_size
        ));
    }
    script.push_str("ui_print \"Done!\"\nexit 0\n");
    script
}

fn fastboot_scripts(entries: &[FlashEntry]) -> (String, String) {
    let mut sh = String::from(
        r#"#!/bin/sh
set -eu
cd "$(dirname "$0")"
tmp=$(mktemp -d ./ck-flash.XXXXXX)
trap 'rm -rf "$tmp"' EXIT
trap 'exit 1' HUP INT TERM
"#,
    );
    let mut bat = String::from(
        r#"@echo off
setlocal
cd /d "%~dp0" || exit /b 1
set "stage=%TEMP%\ck-flash-%RANDOM%-%RANDOM%"
mkdir "%stage%" || exit /b 1
"#,
    );
    for image in entries {
        let FlashEntry { part, entry, .. } = image;
        if image.compressed {
            sh.push_str(&format!("zstd -dc \"{entry}\" > \"$tmp/image.img\"\nfastboot flash {part} \"$tmp/image.img\"\n"));
            bat.push_str(&format!("zstd -dc \"{entry}\" > \"%stage%\\image.img\" || goto fail\nfastboot flash {part} \"%stage%\\image.img\" || goto fail\n"));
        } else {
            sh.push_str(&format!("fastboot flash {part} \"{entry}\"\n"));
            bat.push_str(&format!("fastboot flash {part} \"{entry}\" || goto fail\n"));
        }
    }
    bat.push_str("rmdir /s /q \"%stage%\"\nexit /b 0\n:fail\nrmdir /s /q \"%stage%\"\nexit /b 1\n");
    (sh, bat.replace('\n', "\r\n"))
}

fn zip_options(method: CompressionMethod, size: u64, name: &str) -> SimpleFileOptions {
    let permissions = if name == UPDATE_BINARY || name.ends_with(".sh") {
        0o755
    } else {
        0o644
    };
    SimpleFileOptions::default()
        .compression_method(method)
        .large_file(size >= u64::from(u32::MAX))
        .unix_permissions(permissions)
}

fn zip_add_file(
    zip: &mut ZipWriter<tempfile::NamedTempFile>,
    path: &Path,
    name: &str,
    buf: &mut [u8],
    sink: &dyn ProgressSink,
) -> CkResult<()> {
    let method = if should_store_uncompressed(Path::new(name)) {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    };
    let options = zip_options(method, path.metadata()?.len(), name);
    zip.start_file(name, options)
        .map_err(|e| CkError::Other(format!("zip entry {name}: {e}")))?;
    copy_file_to_writer(path, zip, buf, sink)
}

fn zip_add_text(
    zip: &mut ZipWriter<tempfile::NamedTempFile>,
    name: &str,
    text: &str,
) -> CkResult<()> {
    let options = zip_options(CompressionMethod::Deflated, text.len() as u64, name);
    zip.start_file(name, options)
        .map_err(|e| CkError::Other(format!("zip entry {name}: {e}")))?;
    zip.write_all(text.as_bytes())?;
    Ok(())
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
    if raw_name.starts_with('.') || is_host_junk_name(&raw_name) {
        return true;
    }
    let lower = raw_name.to_ascii_lowercase();
    if lower == "payload.bin"
        || lower == "payload_properties.txt"
        || lower == "compatibility.zip"
        || lower == "otacert"
        || lower == "care_map"
        || lower == "apex_info"
        || lower.ends_with(".zip")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".tar.zst")
        || lower.ends_with(".tar")
    {
        return true;
    }
    const EXCLUDED_EXTS: &[&str] = &[".pb", ".prop", ".json", ".log"];
    if EXCLUDED_EXTS.iter().any(|ext| lower.ends_with(ext)) {
        return true;
    }
    matches!(detect_file_format(path), Ok(ImageFormat::Payload))
}

fn is_dynamic_logical_partition_name(part_name: &str) -> bool {
    let lower = part_name.to_ascii_lowercase();
    let base = lower
        .strip_suffix("_a")
        .or_else(|| lower.strip_suffix("_b"))
        .unwrap_or(&lower);
    matches!(
        base,
        "system"
            | "system_ext"
            | "product"
            | "vendor"
            | "odm"
            | "mi_ext"
            | "vendor_dlkm"
            | "odm_dlkm"
            | "system_dlkm"
            | "my_product"
            | "my_stock"
            | "my_bigball"
            | "my_carrier"
            | "my_company"
            | "my_engineering"
            | "my_heytap"
            | "my_manifest"
            | "my_preload"
            | "my_region"
    )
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

fn collect_top_level_zip_candidates(
    dir: &Path,
    zip_path: &Path,
    hybrid_mode: bool,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(dir)? {
        sink.check_canceled()?;
        let entry = entry?;
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            // Never descend into unpacked partition directories (system/, vendor/, etc.)
            continue;
        }
        let p = entry.path();
        let fname_lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if p == zip_path
            || same_file_identity(&p, zip_path)
            || should_exclude_from_rom_zip(&p)
            || (hybrid_mode && matches!(fname_lower.as_str(), "flash_all.sh" | "flash_all.bat"))
        {
            continue;
        }
        out.push(p);
    }
    out.sort();
    Ok(out)
}

pub fn pack_rom_zip(
    settings: &KitchenSettings,
    project: &str,
    req: &PackZipRequest,
    sink: &dyn ProgressSink,
) -> CkResult<PathBuf> {
    sink.check_canceled()?;
    let dirs = ProjectDirs::resolve(settings, project)?;
    if !dirs.work.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    fs::create_dir_all(&dirs.output)?;
    fs::create_dir_all(&dirs.dist)?;

    let zip_path = match req
        .output_path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => PathBuf::from(custom),
        None => dirs.dist.join(format!("{project}_rom.zip")),
    };
    ensure_parent_dir(&zip_path)?;

    let has_installer =
        |root: &Path| root.join(UPDATE_BINARY).is_file() || root.join(UPDATER_SCRIPT).is_file();
    let meta_root = if has_installer(&dirs.output) {
        &dirs.output
    } else if has_installer(&dirs.source) {
        &dirs.source
    } else if has_installer(&dirs.work) {
        &dirs.work
    } else if dirs.output.join("META-INF").is_dir() {
        &dirs.output
    } else if dirs.source.join("META-INF").is_dir() {
        &dirs.source
    } else {
        &dirs.work
    };
    let meta_dir = meta_root.join("META-INF");
    let mut meta_files = Vec::new();
    if !req.hybrid_mode && meta_dir.is_dir() {
        for entry in WalkDir::new(&meta_dir).follow_links(false) {
            sink.check_canceled()?;
            let entry = entry.map_err(|err| CkError::Other(err.to_string()))?;
            if entry.file_type().is_file()
                && !is_host_junk_name(&entry.file_name().to_string_lossy())
                && !same_file_identity(entry.path(), &zip_path)
            {
                meta_files.push(entry.into_path());
            }
        }
        meta_files.sort();
    }

    let mut raw_image_files: Vec<PathBuf> = Vec::new();
    let explicit_selection = !req.images.is_empty();
    if explicit_selection {
        let mut seen_names: HashSet<String> = HashSet::new();
        for spec in &req.images {
            sink.check_canceled()?;
            let p = resolve_file(&dirs, spec, false)?;
            if p == zip_path || same_file_identity(&p, &zip_path) || should_exclude_from_rom_zip(&p)
            {
                return Err(CkError::InvalidArgument(format!(
                    "file '{}' cannot be packaged into ROM ZIP",
                    p.file_name().unwrap_or_default().to_string_lossy()
                )));
            }
            let fname = p
                .file_name()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if seen_names.insert(fname.clone()) {
                raw_image_files.push(p.clone());
            }
            // Pull SDAT companion files from the same directory if selecting a .new.dat* file.
            if let Some(stem) = sdat_companion_partition_name(&fname) {
                if let Some(parent) = p.parent() {
                    for suffix in [".transfer.list", ".patch.dat"] {
                        let comp = parent.join(format!("{stem}{suffix}"));
                        if comp.is_file() {
                            let cname = comp
                                .file_name()
                                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                                .unwrap_or_default();
                            if seen_names.insert(cname) {
                                raw_image_files.push(comp);
                            }
                        }
                    }
                }
            }
        }
    } else if dirs.layered {
        // Layered auto-selection: output/ takes precedence over images/; fallback to source/ if both empty.
        let mut seen_parts: HashSet<String> = HashSet::new();
        for p in collect_top_level_zip_candidates(&dirs.output, &zip_path, req.hybrid_mode, sink)? {
            let fname = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            seen_parts.insert(derive_partition_name(&fname).to_ascii_lowercase());
            raw_image_files.push(p);
        }
        for p in collect_top_level_zip_candidates(&dirs.images, &zip_path, req.hybrid_mode, sink)? {
            let fname = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let part = derive_partition_name(&fname).to_ascii_lowercase();
            if seen_parts.insert(part) {
                raw_image_files.push(p);
            }
        }
        // Seamless fallback for legacy pre-Layered projects whose images sit at the project root.
        for p in collect_top_level_zip_candidates(&dirs.work, &zip_path, req.hybrid_mode, sink)? {
            let fname = p
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let part = derive_partition_name(&fname).to_ascii_lowercase();
            if seen_parts.insert(part) {
                raw_image_files.push(p);
            }
        }
        if raw_image_files.is_empty() {
            raw_image_files.extend(collect_top_level_zip_candidates(
                &dirs.source,
                &zip_path,
                req.hybrid_mode,
                sink,
            )?);
        }
    } else {
        raw_image_files.extend(collect_top_level_zip_candidates(
            &dirs.output,
            &zip_path,
            req.hybrid_mode,
            sink,
        )?);
    }

    // In auto mode, if super.img is present, omit logical dynamic partition images
    // (system/vendor/product/...) so they are not flashed twice or against missing block devices.
    if !explicit_selection {
        let has_super = raw_image_files.iter().any(|p| {
            p.file_name()
                .map(|s| s.to_string_lossy().eq_ignore_ascii_case("super.img"))
                .unwrap_or(false)
        });
        if has_super {
            let before_cnt = raw_image_files.len();
            raw_image_files.retain(|p| {
                let fname = p
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default();
                let part = derive_partition_name(&fname);
                !is_dynamic_logical_partition_name(&part)
            });
            let skipped = before_cnt.saturating_sub(raw_image_files.len());
            if skipped > 0 {
                sink.info(&format!(
                    "Detected super.img; auto-skipped {skipped} standalone dynamic logical partition file(s)"
                ));
            }
        }
    }

    // Deduplicate partition artifacts: if <part>.img is packaged, skip orphan SDAT files.
    let mut img_partitions: HashSet<String> = HashSet::new();
    for p in &raw_image_files {
        if let Some(fname) = p
            .file_name()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
        {
            if let Some(part) = fname.strip_suffix(".img") {
                if !part.is_empty() {
                    img_partitions.insert(part.to_string());
                }
            }
        }
    }

    let mut image_files: Vec<PathBuf> = raw_image_files
        .into_iter()
        .filter(|p| {
            if !req.hybrid_mode {
                return true;
            }
            let fname_lower = p
                .file_name()
                .map(|s| s.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if let Some(part) = sdat_companion_partition_name(&fname_lower) {
                if img_partitions.contains(part) {
                    return false;
                }
            }
            true
        })
        .collect();
    image_files.sort();

    let total_files = meta_files.len() + image_files.len();
    if total_files == 0 {
        return Err(CkError::NotFound(
            "no files available to pack into ZIP".into(),
        ));
    }

    let mut zip = ZipWriter::new(temp_file_for(&zip_path)?);
    let threshold_bytes = req.zstd_threshold_mb.unwrap_or(200).saturating_mul(ONE_MIB);
    let mut flash_entries = Vec::new();
    let mut buf = vec![0u8; 256 * 1024];
    let generate_installer = req.hybrid_mode || !has_installer(meta_root);
    let mut seen = HashSet::new();
    let mut processed = 0usize;

    for path in &meta_files {
        sink.check_canceled()?;
        let rel = path
            .strip_prefix(meta_root)
            .map_err(|_| CkError::InvalidPath(path.clone()))?
            .to_string_lossy()
            .replace('\\', "/");
        zip_add_file(&mut zip, path, &rel, &mut buf, sink)?;
        processed += 1;
        sink.progress(
            Some(processed as f32 / total_files as f32 * 95.0),
            &format!("Adding {rel}"),
        );
    }

    for path in &image_files {
        sink.check_canceled()?;
        let rel = path
            .file_name()
            .ok_or_else(|| CkError::InvalidPath(path.clone()))?
            .to_string_lossy()
            .to_string();
        let lower = rel.to_ascii_lowercase();
        let image = lower.ends_with(".img");
        let dat = [".new.dat", ".new.dat.br", ".new.dat.xz", ".new.dat.zst"]
            .iter()
            .any(|suffix| lower.ends_with(suffix));
        if !(req.hybrid_mode && image) {
            zip_add_file(&mut zip, path, &rel, &mut buf, sink)?;
        }

        if generate_installer && (image || (!req.hybrid_mode && dat)) {
            let part = derive_partition_name(&rel);
            check_script_name(&part)?;
            if dat && img_partitions.contains(&part.to_ascii_lowercase()) {
                processed += 1;
                sink.progress(
                    Some(processed as f32 / total_files as f32 * 95.0),
                    &format!("Adding {rel}"),
                );
                continue;
            }
            if !seen.insert(part.to_ascii_lowercase()) {
                return Err(CkError::InvalidArgument(format!(
                    "multiple flash sources for {part}"
                )));
            }
            // Keep normal ZIP inputs unchanged. Recovery needs a raw stream even
            // for sparse or block-OTA inputs, so store a separate raw entry then.
            let mut raw = DecodedImage::open(
                path,
                &dirs.output,
                &part,
                if dat { "auto" } else { "raw" },
                sink,
            )?;
            if detect_file_format(&raw.path)? == ImageFormat::Sparse {
                raw.expand_sparse(&dirs.output, sink)?;
            }
            let raw_size = raw.path.metadata()?.len();
            if raw_size == 0 {
                return Err(CkError::InvalidArgument(format!(
                    "empty partition image: {rel}"
                )));
            }
            let compressed = req.hybrid_mode && raw_size > threshold_bytes;
            let entry = if compressed {
                let entry = format!("images/{rel}.zst");
                let zst = temp_file_for(&zip_path)?.into_temp_path();
                compress_file(CompressionAlgo::Zstd, &raw.path, &zst, 5, sink)?;
                zip_add_file(&mut zip, &zst, &entry, &mut buf, sink)?;
                entry
            } else if req.hybrid_mode || raw.staged.is_some() {
                let entry = if req.hybrid_mode {
                    format!("images/{rel}")
                } else {
                    format!("images/{part}.raw.img")
                };
                zip_add_file(&mut zip, &raw.path, &entry, &mut buf, sink)?;
                entry
            } else {
                rel.clone()
            };
            flash_entries.push(FlashEntry {
                part,
                entry,
                raw_size,
                compressed,
            });
        }
        processed += 1;
        sink.progress(
            Some(processed as f32 / total_files as f32 * 95.0),
            &format!("Adding {rel}"),
        );
    }

    sink.check_canceled()?;
    if req.hybrid_mode && flash_entries.is_empty() {
        return Err(CkError::NotFound(
            "hybrid ZIP requires a flashable top-level .img partition".into(),
        ));
    }
    if !flash_entries.is_empty() {
        let device = req
            .device_code
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty());
        if let Some(name) = device {
            check_script_name(name)?;
        }
        zip_add_text(
            &mut zip,
            UPDATE_BINARY,
            &recovery_script(device, &flash_entries),
        )?;
        if req.hybrid_mode {
            zip_add_text(&mut zip, UPDATER_SCRIPT, "# Cervine Kitchen hybrid ROM\n")?;
            let (sh, bat) = fastboot_scripts(&flash_entries);
            zip_add_text(&mut zip, "flash_all.sh", &sh)?;
            zip_add_text(&mut zip, "flash_all.bat", &bat)?;
        } else {
            let mut edify = String::from("ui_print(\"Installing ROM\");\n");
            let mut metadata = String::from("ota-type=BLOCK\n");
            if let Some(name) = device {
                edify.push_str(&format!(
                    "assert(getprop(\"ro.product.device\") == \"{name}\");\n"
                ));
                metadata.push_str(&format!("pre-device={name}\n"));
            }
            for image in &flash_entries {
                edify.push_str(&format!(
                    "assert(package_extract_file(\"{}\", \"/dev/block/by-name/{}\"));\n",
                    image.entry, image.part
                ));
            }
            zip_add_text(&mut zip, UPDATER_SCRIPT, &edify)?;
            if !meta_root.join(OTA_METADATA).is_file() {
                zip_add_text(&mut zip, OTA_METADATA, &metadata)?;
            }
        }
    }

    let mut finished = zip
        .finish()
        .map_err(|e| CkError::Other(format!("failed finalizing ZIP: {e}")))?;
    finished.flush()?;
    sink.check_canceled()?;
    persist_temp_file(finished, &zip_path)?;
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
    let dirs = ProjectDirs::resolve(settings, project)?;
    let config_dir = dirs.config.clone();
    if !dirs.work.is_dir() {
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
        let (part_name, part_dir) = dirs.resolve_unpacked_dir(raw_name)?;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_propagates_producer_and_writer_failures() {
        // Only mock functions are invoked. Replace the block-device check with
        // a check for a harmless fixture, and never run a real flash command.
        let script = recovery_script(
            None,
            &[FlashEntry {
                part: "system".into(),
                entry: "images/system.img.zst".into(),
                raw_size: 4,
                compressed: true,
            }],
        );
        let script = script
            .replace("/dev/block", "./mock-block")
            .replace("[ -b \"$TARGET\" ]", "[ -f fixture ]");
        let mock = r#"
getprop() { :; }
unzip() {
    if [ "$FAIL" = short ]; then printf abc; else printf abcd; fi
    if [ "$FAIL" = late ]; then
        [ ! -f first-pass ] || return 1
        : > first-pass
    fi
    [ "$FAIL" != unzip ]
}
zstd() { cat; [ "$FAIL" != zstd ]; }
dd() { cat > written; [ "$FAIL" != dd ]; }
"#;
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("fixture"), b"").unwrap();
        for fail in ["unzip", "zstd", "short", "late", "dd", "none"] {
            let result = std::process::Command::new("sh")
                .args([
                    "-c",
                    &format!("{mock}\n{script}"),
                    "update-binary",
                    "3",
                    "1",
                    "fake.zip",
                ])
                .env("FAIL", fail)
                .current_dir(tmp.path())
                .output();
            if cfg!(windows)
                && result
                    .as_ref()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            {
                return;
            }
            let result = result.unwrap();
            assert_eq!(
                result.status.success(),
                fail == "none",
                "{fail}: {result:?}"
            );
            let written = tmp.path().join("written");
            if matches!(fail, "none" | "dd" | "late") {
                assert_eq!(fs::read(&written).unwrap(), b"abcd");
                fs::remove_file(written).unwrap();
            } else {
                assert!(!written.exists());
            }
        }
    }

    #[test]
    fn zip64_local_header_at_boundary_for_stored_and_deflated_files() {
        for method in [CompressionMethod::Stored, CompressionMethod::Deflated] {
            for (size, large) in [
                (u32::MAX as u64 - 1, false),
                (u32::MAX as u64, true),
                (1 << 32, true),
            ] {
                let mut writer = ZipWriter::new(std::io::Cursor::new(Vec::new()));
                writer
                    .start_file("a", zip_options(method, size, "a"))
                    .unwrap();
                let bytes = writer.finish().unwrap().into_inner();
                // ZIP local header extra length, followed by the ZIP64 tag after the file name.
                assert_eq!(u16::from_le_bytes([bytes[28], bytes[29]]) > 0, large);
                if large {
                    assert_eq!(&bytes[31..33], &[1, 0]);
                }
            }
        }
    }

    #[test]
    fn filesystem_conversion_respects_media_markers_and_original_kind() {
        let dir = tempfile::tempdir().unwrap();
        let req = PackRequest {
            fs_convert: true,
            target_fs: Some("erofs".into()),
            ..Default::default()
        };
        let mut info = crate::PartsInfoMap::new();
        for (file, kind) in [
            ("boot_meta.json", "boot"),
            ("dtbo_meta.json", "dtbo"),
            ("0.bmp", "logo"),
            ("guoke_meta.json", "guoke_logo"),
            ("splash_meta.json", "splash"),
        ] {
            fs::write(dir.path().join(file), "{}").unwrap();
            assert_eq!(detect_unpacked_kind(dir.path(), "test", &info, &req), kind);
            fs::remove_file(dir.path().join(file)).unwrap();
        }
        fs::write(
            dir.path().join("boot_meta.json"),
            r#"{"info":{"is_vendor_boot":true}}"#,
        )
        .unwrap();
        assert_eq!(
            detect_unpacked_kind(dir.path(), "test", &info, &req),
            "vendor_boot"
        );
        fs::remove_file(dir.path().join("boot_meta.json")).unwrap();
        for kind in [
            "boot",
            "vendor_boot",
            "dtbo",
            "logo",
            "ext4",
            "f2fs",
            "erofs",
        ] {
            info.insert(
                "test".into(),
                PartRecord {
                    fs_type: Some(kind.into()),
                    ..Default::default()
                },
            );
            let expected = if matches!(kind, "ext4" | "f2fs") {
                "erofs"
            } else {
                kind
            };
            assert_eq!(
                detect_unpacked_kind(dir.path(), "test", &info, &req),
                expected
            );
        }
    }
}
