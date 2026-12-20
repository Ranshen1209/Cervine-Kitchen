use crate::models::{
    ApkItem, DetailRow, DetailSection, DeviceBuildInfo, FileInspectResult, PartitionDetails,
    PartitionEntry, ProjectDetailSummary, ProjectSummary,
};
use crate::settings::{KitchenSettings, ProjectStructure};
use chrono::{DateTime, Utc};
use ck_common::{
    calc_dir_size, detect_file_format, human_bytes, remove_dir_all_safe, sanitize_rel_path,
    sha256_file, write_file_atomic, CkError, CkResult, ImageFormat, ProgressSink,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub const APK_BACKUP_DIR: &str = ".apk-backup";
pub const CONFIG_DIR_NAME: &str = "config";
pub const SOURCE_DIR_NAME: &str = "source";
pub const IMAGES_DIR_NAME: &str = "images";
pub const UNPACKED_DIR_NAME: &str = "unpacked";
pub const OUTPUT_DIR_NAME: &str = "output";
pub const DIST_DIR_NAME: &str = "dist";
pub const PARTS_INFO_FILE: &str = "parts_info.json";

pub const STAGE_SOURCE: &str = "source";
pub const STAGE_IMAGES: &str = "images";
pub const STAGE_UNPACKED: &str = "unpacked";
pub const STAGE_OUTPUT: &str = "output";
pub const STAGE_WORK: &str = "work";

pub fn is_reserved_project_dir_name(name: &str) -> bool {
    matches!(
        name,
        CONFIG_DIR_NAME
            | SOURCE_DIR_NAME
            | IMAGES_DIR_NAME
            | UNPACKED_DIR_NAME
            | OUTPUT_DIR_NAME
            | DIST_DIR_NAME
            | APK_BACKUP_DIR
            | "META-INF"
            | "fastboot_scripts"
    )
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartRecord {
    pub fs_type: Option<String>,
    pub origin_size: Option<u64>,
    pub block_size: Option<u32>,
    pub volume_name: Option<String>,
    pub mount_point: Option<String>,
    pub source_format: Option<String>,
}

pub type PartsInfoMap = BTreeMap<String, PartRecord>;

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit())
}

/// Validates a project or partition identifier, rejecting path traversal, slashes,
/// control characters, and Windows reserved device names.
pub fn validate_project_name(name: &str) -> CkResult<String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.len() > 128
        || trimmed.starts_with('.')
        || trimmed.ends_with(['.', ' '])
        || trimmed.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || trimmed.chars().any(char::is_control)
        || is_windows_reserved_name(trimmed)
    {
        return Err(CkError::InvalidPath(PathBuf::from(name)));
    }
    Ok(trimmed.to_string())
}

pub fn validate_partition_name(name: &str) -> CkResult<String> {
    validate_project_name(name)
}

pub fn project_work_dir(settings: &KitchenSettings, project: &str) -> CkResult<PathBuf> {
    let valid = validate_project_name(project)?;
    Ok(settings.work_root_path().join(valid))
}

pub fn project_config_dir(settings: &KitchenSettings, project: &str) -> CkResult<PathBuf> {
    Ok(project_work_dir(settings, project)?.join(CONFIG_DIR_NAME))
}

pub fn project_source_dir(settings: &KitchenSettings, project: &str) -> CkResult<PathBuf> {
    let work = project_work_dir(settings, project)?;
    match settings.project_structure {
        ProjectStructure::Layered => Ok(work.join(SOURCE_DIR_NAME)),
        ProjectStructure::Split | ProjectStructure::Single => Ok(work),
    }
}

pub fn project_images_dir(settings: &KitchenSettings, project: &str) -> CkResult<PathBuf> {
    let work = project_work_dir(settings, project)?;
    match settings.project_structure {
        ProjectStructure::Layered => Ok(work.join(IMAGES_DIR_NAME)),
        ProjectStructure::Split | ProjectStructure::Single => Ok(work),
    }
}

pub fn project_unpacked_dir(settings: &KitchenSettings, project: &str) -> CkResult<PathBuf> {
    let work = project_work_dir(settings, project)?;
    match settings.project_structure {
        ProjectStructure::Layered => Ok(work.join(UNPACKED_DIR_NAME)),
        ProjectStructure::Split | ProjectStructure::Single => Ok(work),
    }
}

pub fn project_output_dir(settings: &KitchenSettings, project: &str) -> CkResult<PathBuf> {
    let work = project_work_dir(settings, project)?;
    match settings.project_structure {
        ProjectStructure::Layered | ProjectStructure::Split => Ok(work.join(OUTPUT_DIR_NAME)),
        ProjectStructure::Single => Ok(work),
    }
}

pub fn project_dist_dir(settings: &KitchenSettings, project: &str) -> CkResult<PathBuf> {
    let work = project_work_dir(settings, project)?;
    Ok(work.join(DIST_DIR_NAME))
}

pub fn load_parts_info(config_dir: &Path) -> PartsInfoMap {
    let path = config_dir.join(PARTS_INFO_FILE);
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_parts_info(config_dir: &Path, map: &PartsInfoMap) -> CkResult<()> {
    fs::create_dir_all(config_dir)?;
    let path = config_dir.join(PARTS_INFO_FILE);
    let data = serde_json::to_vec_pretty(map)?;
    write_file_atomic(&path, &data)
}

fn dir_modified_rfc3339(path: &Path) -> String {
    let modified = fs::metadata(path)
        .and_then(|m| m.modified())
        .map(DateTime::<Utc>::from)
        .unwrap_or_else(|_| Utc::now());
    modified.to_rfc3339()
}

fn summarize_project_dir(settings: &KitchenSettings, name: &str) -> CkResult<ProjectSummary> {
    let work = project_work_dir(settings, name)?;
    let source = project_source_dir(settings, name)?;
    let images = project_images_dir(settings, name)?;
    let unpacked = project_unpacked_dir(settings, name)?;
    let out = project_output_dir(settings, name)?;
    let dist = project_dist_dir(settings, name)?;
    let partitions = scan_partitions(settings, name)?;
    let partition_count = partitions.len();
    let unpacked_count = partitions.iter().filter(|p| p.kind == "directory").count();
    let (total_bytes, _, _) = calc_dir_size(&work);
    Ok(ProjectSummary {
        name: name.to_string(),
        path: work.display().to_string(),
        source_path: source.display().to_string(),
        images_path: images.display().to_string(),
        unpacked_path: unpacked.display().to_string(),
        output_path: out.display().to_string(),
        dist_path: dist.display().to_string(),
        partition_count,
        unpacked_count,
        total_bytes,
        modified_at: dir_modified_rfc3339(&work),
    })
}

pub fn list_projects(settings: &KitchenSettings) -> CkResult<Vec<ProjectSummary>> {
    let root = settings.work_root_path();
    if !root.exists() {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_string();
        if fname.starts_with('.') {
            continue;
        }
        if validate_project_name(&fname).is_ok() {
            names.push(fname);
        }
    }
    names.sort();
    let mut list = Vec::with_capacity(names.len());
    for name in names {
        if let Ok(summary) = summarize_project_dir(settings, &name) {
            list.push(summary);
        }
    }
    Ok(list)
}

pub fn create_project(settings: &KitchenSettings, name: &str) -> CkResult<ProjectSummary> {
    let valid = validate_project_name(name)?;
    let work = project_work_dir(settings, &valid)?;
    if work.exists() {
        return Err(CkError::InvalidArgument(format!(
            "project '{valid}' already exists"
        )));
    }
    fs::create_dir_all(&work)?;
    fs::create_dir_all(work.join(CONFIG_DIR_NAME))?;
    match settings.project_structure {
        ProjectStructure::Layered => {
            fs::create_dir_all(work.join(SOURCE_DIR_NAME))?;
            fs::create_dir_all(work.join(IMAGES_DIR_NAME))?;
            fs::create_dir_all(work.join(UNPACKED_DIR_NAME))?;
            fs::create_dir_all(work.join(OUTPUT_DIR_NAME))?;
            fs::create_dir_all(work.join(DIST_DIR_NAME))?;
        }
        ProjectStructure::Split => {
            fs::create_dir_all(work.join(OUTPUT_DIR_NAME))?;
            fs::create_dir_all(work.join(DIST_DIR_NAME))?;
        }
        ProjectStructure::Single => {
            let out = project_output_dir(settings, &valid)?;
            if out != work {
                fs::create_dir_all(&out)?;
            }
        }
    }
    summarize_project_dir(settings, &valid)
}

pub fn rename_project(
    settings: &KitchenSettings,
    old_name: &str,
    new_name: &str,
) -> CkResult<ProjectSummary> {
    let old_valid = validate_project_name(old_name)?;
    let new_valid = validate_project_name(new_name)?;
    let old_dir = project_work_dir(settings, &old_valid)?;
    let new_dir = project_work_dir(settings, &new_valid)?;

    if !old_dir.is_dir() {
        return Err(CkError::NotFound(format!(
            "project '{old_valid}' not found"
        )));
    }
    if new_dir.exists() {
        return Err(CkError::InvalidArgument(format!(
            "target project '{new_valid}' already exists"
        )));
    }

    fs::rename(&old_dir, &new_dir)?;
    summarize_project_dir(settings, &new_valid)
}

pub fn delete_project(settings: &KitchenSettings, name: &str) -> CkResult<()> {
    let valid = validate_project_name(name)?;
    let work = project_work_dir(settings, &valid)?;
    if !work.is_dir() {
        return Err(CkError::NotFound(format!("project '{valid}' not found")));
    }
    remove_dir_all_safe(&work)?;
    Ok(())
}

/// Strips well-known multi-part image/archive suffixes to derive a logical partition name.
pub fn derive_partition_name(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    const SUFFIXES: &[&str] = &[
        ".new.dat.br",
        ".new.dat.xz",
        ".new.dat.zst",
        ".new.dat",
        ".transfer.list",
        ".patch.dat",
        ".img.zst",
        ".img.gz",
        ".img.xz",
        ".img.lz4",
        ".tar.gz",
        ".tar.zst",
        ".tar.xz",
        ".tar.bz2",
        ".img",
        ".bin",
        ".zst",
        ".br",
        ".gz",
        ".xz",
        ".zip",
        ".tar",
        ".tgz",
        ".kdz",
        ".dz",
        ".pac",
        ".nb0",
        ".app",
        ".mpk",
    ];
    for suf in SUFFIXES {
        if lower.ends_with(suf) && file_name.len() > suf.len() {
            return file_name[..file_name.len() - suf.len()].to_string();
        }
    }
    file_name.to_string()
}

pub(crate) fn infer_dir_format(
    dir: &Path,
    parts_info: &PartsInfoMap,
    name: &str,
) -> (String, Option<String>) {
    if let Some(rec) = parts_info.get(name) {
        if let Some(fs) = &rec.fs_type {
            return (fs.clone(), Some(fs.clone()));
        }
    }
    if dir.join("boot_meta.json").is_file() {
        let is_vb = fs::read(dir.join("boot_meta.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .and_then(|meta| meta["info"]["is_vendor_boot"].as_bool())
            .unwrap_or(false);
        let fmt = if is_vb { "vendor_boot" } else { "boot" };
        return (fmt.to_string(), Some(fmt.to_string()));
    }
    if dir.join("dtbo_meta.json").is_file() {
        return ("dtbo".to_string(), Some("dtbo".to_string()));
    }
    for (marker, kind) in [
        ("guoke_meta.json", "guoke_logo"),
        ("splash_meta.json", "splash"),
        ("0.bmp", "logo"),
    ] {
        if dir.join(marker).is_file() {
            return (kind.into(), Some(kind.into()));
        }
    }
    ("unknown".to_string(), None)
}

fn classify_file(path: &Path, file_name: &str, name: &str) -> (String, String, Option<String>) {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".new.dat.br") {
        return ("image".into(), "br".into(), Some("sdat_br".into()));
    }
    if lower.ends_with(".new.dat.xz") {
        return ("image".into(), "xz".into(), Some("sdat_xz".into()));
    }
    if lower.ends_with(".new.dat") {
        return ("image".into(), "dat".into(), Some("sdat".into()));
    }
    if lower.ends_with(".zst") {
        return ("image".into(), "zstd".into(), None);
    }

    let fmt = detect_file_format(path).unwrap_or(ImageFormat::Unknown);
    match fmt {
        ImageFormat::Payload => ("payload".into(), "payload".into(), None),
        ImageFormat::Super => ("super".into(), "super".into(), None),
        ImageFormat::Sparse => {
            if name.eq_ignore_ascii_case("super") && ck_storage::inspect_super(path).is_ok() {
                ("super".into(), "super".into(), Some("sparse".into()))
            } else {
                ("image".into(), "sparse".into(), None)
            }
        }
        ImageFormat::Zip
        | ImageFormat::Tar
        | ImageFormat::Gzip
        | ImageFormat::Bzip2
        | ImageFormat::Xz
        | ImageFormat::Kdz
        | ImageFormat::Dz
        | ImageFormat::Pac
        | ImageFormat::UpdateApp
        | ImageFormat::Amlogic
        | ImageFormat::Allwinner
        | ImageFormat::Mpk => ("archive".into(), fmt.as_str().into(), None),
        ImageFormat::Brotli => ("image".into(), "br".into(), None),
        ImageFormat::Zstd => ("image".into(), "zstd".into(), None),
        ImageFormat::Logo | ImageFormat::GuokeLogo | ImageFormat::Splash => {
            ("image".into(), "logo".into(), Some(fmt.as_str().into()))
        }
        ImageFormat::Unknown => {
            if lower.ends_with(".nb0") || lower.ends_with(".tgz") {
                ("archive".into(), "unknown".into(), None)
            } else {
                ("image".into(), "unknown".into(), None)
            }
        }
        other => ("image".into(), other.as_str().into(), None),
    }
}

pub(crate) fn is_non_partition_metadata_file(file_name: &str) -> bool {
    if ck_common::is_host_junk_name(file_name) {
        return true;
    }
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".transfer.list") || lower.ends_with(".patch.dat") {
        return true;
    }
    const IGNORED_NAMES: &[&str] = &[
        "otacert",
        "care_map",
        "apex_info",
        "compatibility.zip",
        "payload_properties.txt",
    ];
    if IGNORED_NAMES.contains(&lower.as_str()) {
        return true;
    }
    const IGNORED_EXTS: &[&str] = &[
        ".pb", ".txt", ".prop", ".json", ".xml", ".pem", ".x509", ".sig", ".sha256", ".md5",
        ".log", ".cfg", ".ini", ".sh", ".bat", ".py", ".md", ".html", ".htm", ".exe", ".dll",
        ".cmd", ".ps1", ".yml", ".yaml",
    ];
    IGNORED_EXTS.iter().any(|ext| lower.ends_with(ext))
}

struct StageScanOptions<'a> {
    stage: &'a str,
    in_output: bool,
    allow_dirs: bool,
    allow_files: bool,
}

fn scan_dir_entries(
    dir: &Path,
    config_dir: &Path,
    parts_info: &PartsInfoMap,
    opts: StageScanOptions<'_>,
    out: &mut Vec<PartitionEntry>,
) -> CkResult<()> {
    let StageScanOptions {
        stage,
        in_output,
        allow_dirs,
        allow_files,
    } = opts;
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with('.') || ck_common::is_host_junk_name(&file_name) {
            continue;
        }
        let path = entry.path();
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };

        if meta.is_dir() {
            if !allow_dirs {
                continue;
            }
            if stage == STAGE_WORK && is_reserved_project_dir_name(&file_name) {
                continue;
            }
            if stage == STAGE_SOURCE
                && matches!(file_name.as_str(), "META-INF" | "fastboot_scripts")
            {
                continue;
            }
            let (format, fs_hint) = infer_dir_format(&path, parts_info, &file_name);
            let (size_bytes, _, _) = calc_dir_size(&path);
            let has_fs_config = config_dir.join(format!("{file_name}_fs_config")).is_file();
            let has_file_contexts = config_dir
                .join(format!("{file_name}_file_contexts"))
                .is_file();
            out.push(PartitionEntry {
                name: file_name.clone(),
                file_name,
                path: path.display().to_string(),
                kind: "directory".to_string(),
                format,
                size_bytes,
                has_fs_config,
                has_file_contexts,
                fs_type_hint: fs_hint,
                in_output,
                stage: stage.to_string(),
            });
        } else if meta.is_file() {
            if !allow_files {
                continue;
            }
            if is_non_partition_metadata_file(&file_name) {
                continue;
            }
            if stage == STAGE_SOURCE {
                let lower = file_name.to_ascii_lowercase();
                if matches!(
                    true,
                    _ if lower.ends_with(".zip")
                        || lower.ends_with(".tgz")
                        || lower.ends_with(".tar")
                        || lower.ends_with(".tar.gz")
                        || lower.ends_with(".tar.xz")
                        || lower.ends_with(".tar.zst")
                        || lower.ends_with(".tar.bz2")
                ) {
                    continue;
                }
            }
            let part_name = derive_partition_name(&file_name);
            let (kind, format, hint_from_file) = classify_file(&path, &file_name, &part_name);
            let fs_type_hint = hint_from_file
                .or_else(|| parts_info.get(&part_name).and_then(|r| r.fs_type.clone()));
            let has_fs_config = config_dir.join(format!("{part_name}_fs_config")).is_file();
            let has_file_contexts = config_dir
                .join(format!("{part_name}_file_contexts"))
                .is_file();
            out.push(PartitionEntry {
                name: part_name,
                file_name,
                path: path.display().to_string(),
                kind,
                format,
                size_bytes: meta.len(),
                has_fs_config,
                has_file_contexts,
                fs_type_hint,
                in_output,
                stage: stage.to_string(),
            });
        }
    }
    Ok(())
}

fn stage_sort_rank(stage: &str) -> u8 {
    match stage {
        STAGE_SOURCE => 0,
        STAGE_IMAGES => 1,
        STAGE_UNPACKED => 2,
        STAGE_WORK => 3,
        STAGE_OUTPUT => 4,
        _ => 5,
    }
}

pub fn scan_partitions(settings: &KitchenSettings, project: &str) -> CkResult<Vec<PartitionEntry>> {
    let work = project_work_dir(settings, project)?;
    if !work.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    let config_dir = work.join(CONFIG_DIR_NAME);
    let output_dir = project_output_dir(settings, project)?;
    let parts_info = load_parts_info(&config_dir);

    let mut entries = Vec::new();
    let source_dir = work.join(SOURCE_DIR_NAME);
    let images_dir = work.join(IMAGES_DIR_NAME);
    let unpacked_dir = work.join(UNPACKED_DIR_NAME);
    let has_layered_dirs = settings.project_structure == ProjectStructure::Layered
        || source_dir.is_dir()
        || images_dir.is_dir()
        || unpacked_dir.is_dir();

    if has_layered_dirs {
        if source_dir.is_dir() {
            scan_dir_entries(
                &source_dir,
                &config_dir,
                &parts_info,
                StageScanOptions {
                    stage: STAGE_SOURCE,
                    in_output: false,
                    allow_dirs: false,
                    allow_files: true,
                },
                &mut entries,
            )?;
        }
        if images_dir.is_dir() {
            scan_dir_entries(
                &images_dir,
                &config_dir,
                &parts_info,
                StageScanOptions {
                    stage: STAGE_IMAGES,
                    in_output: false,
                    allow_dirs: false,
                    allow_files: true,
                },
                &mut entries,
            )?;
        }
        if unpacked_dir.is_dir() {
            scan_dir_entries(
                &unpacked_dir,
                &config_dir,
                &parts_info,
                StageScanOptions {
                    stage: STAGE_UNPACKED,
                    in_output: false,
                    allow_dirs: true,
                    allow_files: false,
                },
                &mut entries,
            )?;
        }
    }

    // Scan root work dir (for Single/Split modes and legacy projects with flat files/dirs).
    scan_dir_entries(
        &work,
        &config_dir,
        &parts_info,
        StageScanOptions {
            stage: STAGE_WORK,
            in_output: false,
            allow_dirs: true,
            allow_files: true,
        },
        &mut entries,
    )?;

    if output_dir != work && output_dir.is_dir() {
        scan_dir_entries(
            &output_dir,
            &config_dir,
            &parts_info,
            StageScanOptions {
                stage: STAGE_OUTPUT,
                in_output: true,
                allow_dirs: true,
                allow_files: true,
            },
            &mut entries,
        )?;
    }

    entries.sort_by(|a, b| {
        a.in_output
            .cmp(&b.in_output)
            .then_with(|| stage_sort_rank(&a.stage).cmp(&stage_sort_rank(&b.stage)))
            .then_with(|| a.name.cmp(&b.name))
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    Ok(entries)
}

fn is_generic_placeholder(val: &str) -> bool {
    let trimmed = val.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "missi" | "qssi" | "mssi" | "aosp" | "generic" | "alps"
    ) || lower.starts_with("mgvi_")
        || lower.starts_with("hal_mgvi")
        || lower.starts_with("ssi_")
        || lower.starts_with("gsi_")
}

fn parse_build_prop_file(path: &Path) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Ok(content) = fs::read_to_string(path) else {
        return out;
    };
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if !key.is_empty() && !val.is_empty() {
                // Later non-empty lines override earlier lines in the same file
                out.insert(key.to_string(), val.to_string());
            }
        }
    }
    out
}

fn merge_props(target: &mut HashMap<String, String>, src: &HashMap<String, String>) {
    for (k, v) in src {
        match target.get(k) {
            None => {
                target.insert(k.clone(), v.clone());
            }
            Some(existing) if is_generic_placeholder(existing) && !is_generic_placeholder(v) => {
                target.insert(k.clone(), v.clone());
            }
            _ => {}
        }
    }
}

fn first_prop_prefer_specific(props: &HashMap<String, String>, keys: &[&str]) -> Option<String> {
    let mut fallback: Option<String> = None;
    for &k in keys {
        if let Some(v) = props.get(k) {
            if v.is_empty() {
                continue;
            }
            if !is_generic_placeholder(v) {
                return Some(v.clone());
            }
            if fallback.is_none() {
                fallback = Some(v.clone());
            }
        }
    }
    fallback
}

fn format_miui_ui_version(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed
        .strip_prefix('V')
        .or_else(|| trimmed.strip_prefix('v'))
    {
        if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
            if rest.len() == 3 {
                let major = &rest[..2];
                let minor = &rest[2..];
                return if minor == "0" {
                    format!("MIUI {major}")
                } else {
                    format!("MIUI {major}.{minor}")
                };
            }
            if rest.len() <= 2 {
                return format!("MIUI {rest}");
            }
        }
    }
    trimmed.to_string()
}

pub fn parse_device_build_info(work_dir: &Path) -> DeviceBuildInfo {
    const DEVICE_PROP_CANDIDATES: &[&str] = &[
        "mi_ext/etc/build.prop",
        "odm/etc/build.prop",
        "odm/build.prop",
        "odm_dlkm/etc/build.prop",
        "vendor_dlkm/etc/build.prop",
        "system_dlkm/etc/build.prop",
        "product/etc/build.prop",
        "product/build.prop",
        "vendor/build.prop",
        "vendor/etc/build.prop",
        "my_product/build.prop",
        "system_ext/etc/build.prop",
        "system_ext/build.prop",
        "system/system/build.prop",
        "system/build.prop",
    ];
    const OS_PROP_CANDIDATES: &[&str] = &[
        "mi_ext/etc/build.prop",
        "system/system/build.prop",
        "system/build.prop",
        "product/etc/build.prop",
        "product/build.prop",
        "system_ext/etc/build.prop",
        "system_ext/build.prop",
        "my_product/build.prop",
        "vendor/build.prop",
        "vendor/etc/build.prop",
        "odm/etc/build.prop",
        "odm/build.prop",
        "odm_dlkm/etc/build.prop",
        "vendor_dlkm/etc/build.prop",
        "system_dlkm/etc/build.prop",
    ];

    let mut parsed_files: HashMap<&str, HashMap<String, String>> = HashMap::new();
    let unpacked_root = work_dir.join(UNPACKED_DIR_NAME);
    for &rel in DEVICE_PROP_CANDIDATES {
        let layered = unpacked_root.join(rel);
        if layered.is_file() {
            parsed_files.insert(rel, parse_build_prop_file(&layered));
            continue;
        }
        let legacy = work_dir.join(rel);
        if legacy.is_file() {
            parsed_files.insert(rel, parse_build_prop_file(&legacy));
        }
    }

    let mut device_props = HashMap::new();
    for &rel in DEVICE_PROP_CANDIDATES {
        if let Some(map) = parsed_files.get(rel) {
            merge_props(&mut device_props, map);
        }
    }

    let mut os_props = HashMap::new();
    for &rel in OS_PROP_CANDIDATES {
        if let Some(map) = parsed_files.get(rel) {
            merge_props(&mut os_props, map);
        }
    }

    DeviceBuildInfo {
        brand: first_prop_prefer_specific(
            &device_props,
            &[
                "ro.product.odm.brand",
                "ro.product.vendor.brand",
                "ro.product.product.brand",
                "ro.product.odm_dlkm.brand",
                "ro.product.vendor_dlkm.brand",
                "ro.product.system_dlkm.brand",
                "ro.product.brand",
                "ro.product.system.brand",
            ],
        ),
        manufacturer: first_prop_prefer_specific(
            &device_props,
            &[
                "ro.product.odm.manufacturer",
                "ro.product.vendor.manufacturer",
                "ro.product.product.manufacturer",
                "ro.product.odm_dlkm.manufacturer",
                "ro.product.vendor_dlkm.manufacturer",
                "ro.product.system_dlkm.manufacturer",
                "ro.product.manufacturer",
                "ro.product.system.manufacturer",
            ],
        ),
        model: first_prop_prefer_specific(
            &device_props,
            &[
                "ro.product.odm.model",
                "ro.product.vendor.model",
                "ro.product.product.model",
                "ro.product.odm_dlkm.model",
                "ro.product.vendor_dlkm.model",
                "ro.product.system_dlkm.model",
                "ro.product.model",
                "ro.product.system.model",
            ],
        ),
        market_name: first_prop_prefer_specific(
            &device_props,
            &[
                "ro.product.marketname",
                "ro.product.odm.marketname",
                "ro.product.vendor.marketname",
                "ro.product.odm_dlkm.marketname",
                "ro.product.vendor_dlkm.marketname",
                "ro.product.system_dlkm.marketname",
                "ro.product.product.marketname",
                "ro.product.system.marketname",
                "ro.vendor.oplus.market.name",
                "ro.oppo.market.name",
            ],
        ),
        device: first_prop_prefer_specific(
            &device_props,
            &[
                "ro.product.odm.device",
                "ro.product.vendor.device",
                "ro.product.product.device",
                "ro.product.odm_dlkm.device",
                "ro.product.vendor_dlkm.device",
                "ro.product.system_dlkm.device",
                "ro.product.mod_device",
                "ro.product.device",
                "ro.product.system.device",
                "ro.build.product",
            ],
        ),
        android_version: first_prop_prefer_specific(
            &os_props,
            &[
                "ro.build.version.release",
                "ro.system.build.version.release",
                "ro.product.build.version.release",
                "ro.vendor.build.version.release",
                "ro.odm.build.version.release",
            ],
        ),
        sdk_version: first_prop_prefer_specific(
            &os_props,
            &[
                "ro.build.version.sdk",
                "ro.system.build.version.sdk",
                "ro.product.build.version.sdk",
                "ro.vendor.build.version.sdk",
                "ro.odm.build.version.sdk",
            ],
        ),
        os_version: first_prop_prefer_specific(
            &os_props,
            &[
                "ro.mi.os.version.incremental",
                "ro.mi.os.version.name",
                "ro.mi.os.version.code",
            ],
        )
        .or_else(|| {
            first_prop_prefer_specific(&os_props, &["ro.miui.ui.version.name"])
                .map(|v| format_miui_ui_version(&v))
        })
        .or_else(|| {
            first_prop_prefer_specific(
                &os_props,
                &[
                    "ro.build.version.oplusrom",
                    "ro.build.display.id",
                    "ro.system.build.id",
                    "ro.build.id",
                ],
            )
        }),
        incremental: first_prop_prefer_specific(
            &os_props,
            &[
                "ro.mi.os.version.incremental",
                "ro.build.version.incremental",
                "ro.system.build.version.incremental",
                "ro.product.build.version.incremental",
                "ro.vendor.build.version.incremental",
            ],
        ),
        security_patch: first_prop_prefer_specific(
            &os_props,
            &[
                "ro.build.version.security_patch",
                "ro.system.build.security_patch",
                "ro.vendor.build.security_patch",
                "ro.odm.build.security_patch",
            ],
        ),
        build_date: first_prop_prefer_specific(
            &os_props,
            &[
                "ro.build.date",
                "ro.system.build.date",
                "ro.product.build.date",
                "ro.vendor.build.date",
            ],
        ),
        abi: first_prop_prefer_specific(
            &os_props,
            &[
                "ro.product.cpu.abilist",
                "ro.vendor.product.cpu.abilist",
                "ro.odm.product.cpu.abilist",
                "ro.system.product.cpu.abilist",
                "ro.product.cpu.abi",
                "ro.system.product.cpu.abi",
                "ro.vendor.product.cpu.abi",
                "ro.odm.product.cpu.abi",
            ],
        ),
        fingerprint: first_prop_prefer_specific(
            &os_props,
            &[
                "ro.build.fingerprint",
                "ro.system.build.fingerprint",
                "ro.product.build.fingerprint",
                "ro.vendor.build.fingerprint",
                "ro.odm.build.fingerprint",
            ],
        ),
    }
}

pub fn project_summary(
    settings: &KitchenSettings,
    project: &str,
) -> CkResult<ProjectDetailSummary> {
    let valid = validate_project_name(project)?;
    let work = project_work_dir(settings, &valid)?;
    if !work.is_dir() {
        return Err(CkError::NotFound(format!("project '{valid}' not found")));
    }
    let source = project_source_dir(settings, &valid)?;
    let images = project_images_dir(settings, &valid)?;
    let unpacked = project_unpacked_dir(settings, &valid)?;
    let out = project_output_dir(settings, &valid)?;
    let dist = project_dist_dir(settings, &valid)?;
    let (total_bytes, file_count, dir_count) = calc_dir_size(&work);
    let device = parse_device_build_info(&work);
    let partitions = scan_partitions(settings, &valid)?;

    Ok(ProjectDetailSummary {
        project: valid,
        work_path: work.display().to_string(),
        source_path: source.display().to_string(),
        images_path: images.display().to_string(),
        unpacked_path: unpacked.display().to_string(),
        output_path: out.display().to_string(),
        dist_path: dist.display().to_string(),
        total_bytes,
        file_count,
        dir_count,
        device,
        partitions,
    })
}

fn format_uuid(bytes: &[u8; 16]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5],
        bytes[6], bytes[7],
        bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

fn append_super_sections(info: &ck_storage::SuperInfo, sections: &mut Vec<DetailSection>) {
    sections.push(DetailSection {
        title: "Super (liblp)".into(),
        rows: vec![
            DetailRow::new("Sparse", info.sparse.to_string()),
            DetailRow::new("Slot Mode", format!("{:?}", info.slot_mode)),
            DetailRow::new(
                "Metadata Slots",
                info.geometry.metadata_slot_count.to_string(),
            ),
            DetailRow::new(
                "Logical Block Size",
                format!("{} B", info.geometry.logical_block_size),
            ),
            DetailRow::new("Groups", info.groups.len().to_string()),
            DetailRow::new("Partitions", info.partitions.len().to_string()),
        ],
    });
    if !info.groups.is_empty() {
        let rows = info
            .groups
            .iter()
            .map(|g| {
                DetailRow::new(
                    g.name.clone(),
                    format!(
                        "{} / {} max",
                        human_bytes(g.used_bytes),
                        human_bytes(g.maximum_size)
                    ),
                )
            })
            .collect();
        sections.push(DetailSection {
            title: "Dynamic Groups".into(),
            rows,
        });
    }
    if !info.partitions.is_empty() {
        let rows = info
            .partitions
            .iter()
            .map(|p| {
                DetailRow::new(
                    p.name.clone(),
                    format!("{} ({})", human_bytes(p.size_bytes), p.group_name),
                )
            })
            .collect();
        sections.push(DetailSection {
            title: "Logical Partitions".into(),
            rows,
        });
    }
}

fn inspect_file_sections(
    path: &Path,
    file_name_hint: Option<&str>,
) -> CkResult<(String, u64, Vec<DetailSection>)> {
    let meta = fs::metadata(path)?;
    if !meta.is_file() {
        return Err(CkError::InvalidArgument(format!(
            "not a regular file: {}",
            path.display()
        )));
    }
    let size_bytes = meta.len();
    let fmt = ck_common::detect_format_with_name(path, file_name_hint)?;
    let mut format_str = fmt.as_str().to_string();
    let mut sections = Vec::new();

    match fmt {
        ImageFormat::Sparse => {
            if let Ok(info) = ck_storage::inspect_sparse(path) {
                sections.push(DetailSection {
                    title: "Android Sparse".into(),
                    rows: vec![
                        DetailRow::new(
                            "Version",
                            format!(
                                "{}.{}",
                                info.header.major_version, info.header.minor_version
                            ),
                        ),
                        DetailRow::new("Block Size", format!("{} B", info.header.block_size)),
                        DetailRow::new("Total Blocks", info.header.total_blocks.to_string()),
                        DetailRow::new(
                            "Expanded Raw Size",
                            format!("{} ({} B)", human_bytes(info.raw_size), info.raw_size),
                        ),
                        DetailRow::new("Total Chunks", info.header.total_chunks.to_string()),
                        DetailRow::new("Raw Chunks", info.raw_chunks.to_string()),
                        DetailRow::new("Fill Chunks", info.fill_chunks.to_string()),
                        DetailRow::new("DontCare Chunks", info.dont_care_chunks.to_string()),
                    ],
                });
            }
            if let Ok(super_info) = ck_storage::inspect_super(path) {
                format_str = "super".to_string();
                append_super_sections(&super_info, &mut sections);
            }
        }
        ImageFormat::Super => {
            if let Ok(info) = ck_storage::inspect_super(path) {
                append_super_sections(&info, &mut sections);
            }
        }
        ImageFormat::Payload => {
            if let Ok(info) = ck_ota::inspect_payload(path) {
                let mut rows = vec![
                    DetailRow::new("Format Version", info.version.to_string()),
                    DetailRow::new("Minor Version", info.minor_version.to_string()),
                    DetailRow::new("Block Size", format!("{} B", info.block_size)),
                    DetailRow::new("Manifest Size", human_bytes(info.manifest_size)),
                    DetailRow::new("Partitions", info.partitions.len().to_string()),
                    DetailRow::new("Partial Update", info.partial_update.to_string()),
                ];
                if let Some(patch) = &info.security_patch_level {
                    rows.push(DetailRow::new("Security Patch", patch.clone()));
                }
                sections.push(DetailSection {
                    title: "OTA Payload (CrAU)".into(),
                    rows,
                });
                let part_rows = info
                    .partitions
                    .iter()
                    .map(|p| {
                        DetailRow::new(
                            p.name.clone(),
                            format!("{} ({} ops)", human_bytes(p.size), p.operation_count),
                        )
                    })
                    .collect();
                sections.push(DetailSection {
                    title: "Payload Partitions".into(),
                    rows: part_rows,
                });
            }
        }
        ImageFormat::Ext4 => {
            if let Ok(info) = ck_fs::inspect_ext4(path) {
                sections.push(DetailSection {
                    title: "EXT4 Superblock".into(),
                    rows: vec![
                        DetailRow::new("Volume Name", info.volume_name),
                        DetailRow::new("Last Mounted", info.last_mounted),
                        DetailRow::new("Block Size", format!("{} B", info.block_size)),
                        DetailRow::new("Blocks Count", info.blocks_count.to_string()),
                        DetailRow::new("Free Blocks", info.free_blocks.to_string()),
                        DetailRow::new("Inodes Count", info.inodes_count.to_string()),
                        DetailRow::new("Inode Size", format!("{} B", info.inode_size)),
                        DetailRow::new("UUID", format_uuid(&info.uuid)),
                        DetailRow::new(
                            "Features",
                            format!(
                                "compat=0x{:x} incompat=0x{:x} ro=0x{:x}",
                                info.feature_compat, info.feature_incompat, info.feature_ro_compat
                            ),
                        ),
                    ],
                });
            }
        }
        ImageFormat::Erofs => {
            if let Ok(info) = ck_fs::inspect_erofs(path) {
                sections.push(DetailSection {
                    title: "EROFS Superblock".into(),
                    rows: vec![
                        DetailRow::new("Volume Name", info.volume_name),
                        DetailRow::new("Block Size", format!("{} B", info.block_size)),
                        DetailRow::new("Total Blocks", info.blocks.to_string()),
                        DetailRow::new("Root NID", info.root_nid.to_string()),
                        DetailRow::new("Meta Block Addr", info.meta_blkaddr.to_string()),
                        DetailRow::new("Xattr Block Addr", info.xattr_blkaddr.to_string()),
                        DetailRow::new("Build Time", info.build_time.to_string()),
                        DetailRow::new("UUID", format_uuid(&info.uuid)),
                        DetailRow::new(
                            "Features",
                            format!(
                                "compat=0x{:x} incompat=0x{:x}",
                                info.feature_compat, info.feature_incompat
                            ),
                        ),
                    ],
                });
            }
        }
        ImageFormat::F2fs => {
            if let Ok(info) = ck_fs::inspect_f2fs(path) {
                sections.push(DetailSection {
                    title: "F2FS Superblock".into(),
                    rows: vec![
                        DetailRow::new("Volume Name", info.volume_name),
                        DetailRow::new(
                            "Version",
                            format!("{}.{}", info.major_version, info.minor_version),
                        ),
                        DetailRow::new("Block Size", format!("{} B", info.block_size)),
                        DetailRow::new("Total Blocks", info.block_count.to_string()),
                        DetailRow::new("Segments", info.segment_count.to_string()),
                        DetailRow::new("Read-Only", info.readonly.to_string()),
                        DetailRow::new("UUID", format_uuid(&info.uuid)),
                        DetailRow::new("Feature Flags", format!("0x{:x}", info.feature_flags)),
                    ],
                });
            }
        }
        ImageFormat::Boot | ImageFormat::VendorBoot => {
            if let Ok(info) = ck_media::inspect_boot(path) {
                sections.push(DetailSection {
                    title: if info.is_vendor_boot {
                        "Vendor Boot Image".into()
                    } else {
                        "Android Boot Image".into()
                    },
                    rows: vec![
                        DetailRow::new("Magic", info.magic),
                        DetailRow::new("Header Version", info.header_version.to_string()),
                        DetailRow::new("Page Size", format!("{} B", info.page_size)),
                        DetailRow::new("Kernel Size", human_bytes(info.kernel_size as u64)),
                        DetailRow::new("Ramdisk Size", human_bytes(info.ramdisk_size as u64)),
                        DetailRow::new("Ramdisk Compression", info.ramdisk_compression),
                        DetailRow::new("DTB Size", human_bytes(info.dtb_size as u64)),
                        DetailRow::new("Bootconfig Size", human_bytes(info.bootconfig_size as u64)),
                        DetailRow::new("OS Version", info.os_version),
                        DetailRow::new("OS Patch Level", info.os_patch_level),
                        DetailRow::new("MTK Header", info.has_mtk_header.to_string()),
                        DetailRow::new("Cmdline", info.cmdline),
                    ],
                });
            }
        }
        ImageFormat::Dtbo => {
            if let Ok(info) = ck_media::inspect_dtbo(path) {
                let mut rows = vec![
                    DetailRow::new("Version", info.version.to_string()),
                    DetailRow::new("Page Size", format!("{} B", info.page_size)),
                    DetailRow::new("Total Size", human_bytes(info.total_size as u64)),
                    DetailRow::new("Entry Count", info.dt_entry_count.to_string()),
                ];
                for (i, e) in info.entries.iter().take(16).enumerate() {
                    rows.push(DetailRow::new(
                        format!("DTB #{i}"),
                        format!(
                            "id=0x{:x} rev=0x{:x} size={} ({})",
                            e.id,
                            e.rev,
                            human_bytes(e.dt_size as u64),
                            e.compression.as_str()
                        ),
                    ));
                }
                sections.push(DetailSection {
                    title: "DTBO Table".into(),
                    rows,
                });
            }
        }
        ImageFormat::Gpt => {
            if let Ok(info) = ck_storage::inspect_gpt(path) {
                sections.push(DetailSection {
                    title: "UEFI GPT Header".into(),
                    rows: vec![
                        DetailRow::new("Sector Size", format!("{} B", info.sector_size)),
                        DetailRow::new("Disk GUID", info.header.disk_guid),
                        DetailRow::new(
                            "Usable LBAs",
                            format!(
                                "{} .. {}",
                                info.header.first_usable_lba, info.header.last_usable_lba
                            ),
                        ),
                        DetailRow::new("Partitions", info.partitions.len().to_string()),
                    ],
                });
                let part_rows = info
                    .partitions
                    .iter()
                    .take(64)
                    .map(|p| {
                        DetailRow::new(
                            if p.name.is_empty() {
                                format!("partition_{}", p.index)
                            } else {
                                p.name.clone()
                            },
                            format!(
                                "{} (LBA {}..{})",
                                human_bytes(p.size_bytes),
                                p.first_lba,
                                p.last_lba
                            ),
                        )
                    })
                    .collect();
                sections.push(DetailSection {
                    title: "GPT Partitions".into(),
                    rows: part_rows,
                });
            }
        }
        ImageFormat::Vbmeta => {
            if let Ok(info) = ck_oem::inspect_vbmeta(path) {
                sections.push(DetailSection {
                    title: "AVB VBMeta".into(),
                    rows: vec![
                        DetailRow::new("Magic", info.magic),
                        DetailRow::new(
                            "libavb Version",
                            format!(
                                "{}.{}",
                                info.libavb_version_major, info.libavb_version_minor
                            ),
                        ),
                        DetailRow::new("Algorithm Type", info.algorithm_type.to_string()),
                        DetailRow::new("Rollback Index", info.rollback_index.to_string()),
                        DetailRow::new("Flags", format!("0x{:x}", info.flags)),
                        DetailRow::new("Hashtree Disabled", info.hashtree_disabled.to_string()),
                        DetailRow::new(
                            "Verification Disabled",
                            info.verification_disabled.to_string(),
                        ),
                        DetailRow::new("Release String", info.release_string),
                    ],
                });
            }
        }
        ImageFormat::Mpk => {
            if let Ok(entries) = ck_oem::inspect_mpk(path) {
                let mut rows = vec![DetailRow::new("Entries", entries.len().to_string())];
                for e in entries.iter().take(32) {
                    rows.push(DetailRow::new(
                        e.path.clone(),
                        format!("{} (compress={})", human_bytes(e.size), e.compress),
                    ));
                }
                sections.push(DetailSection {
                    title: "MPK Package".into(),
                    rows,
                });
            }
        }
        ImageFormat::Zip => {
            if let Ok(info) = ck_ota::inspect_payload(path) {
                let part_summary = if info.partitions.is_empty() {
                    "0".to_string()
                } else {
                    let names: Vec<&str> =
                        info.partitions.iter().map(|p| p.name.as_str()).collect();
                    format!("{} ({})", info.partitions.len(), names.join(", "))
                };
                let mut rows = vec![
                    DetailRow::new("Version", info.version.to_string()),
                    DetailRow::new("Block Size", format!("{} B", info.block_size)),
                    DetailRow::new("Partitions", part_summary),
                ];
                if let Some(patch) = &info.security_patch_level {
                    if !patch.is_empty() {
                        rows.push(DetailRow::new("Security Patch", patch.clone()));
                    }
                }
                sections.push(DetailSection {
                    title: "OTA Payload".into(),
                    rows,
                });
            }
        }
        ImageFormat::UpdateApp => {
            if let Ok(entries) = ck_oem::list_update_app(path) {
                let mut rows = vec![DetailRow::new("Entries", entries.len().to_string())];
                for (name, sz) in entries.iter().take(32) {
                    rows.push(DetailRow::new(name.clone(), human_bytes(*sz)));
                }
                sections.push(DetailSection {
                    title: "Huawei UPDATE.APP".into(),
                    rows,
                });
            }
        }
        _ => {}
    }

    Ok((format_str, size_bytes, sections))
}

pub fn inspect_file_full(path: &Path, compute_sha256: bool) -> CkResult<FileInspectResult> {
    inspect_file_full_with_name(path, None, compute_sha256)
}

pub fn inspect_file_full_with_name(
    path: &Path,
    file_name_hint: Option<&str>,
    compute_sha256: bool,
) -> CkResult<FileInspectResult> {
    if !path.is_file() {
        return Err(CkError::NotFound(format!(
            "file not found: {}",
            path.display()
        )));
    }
    let (format, size_bytes, sections) = inspect_file_sections(path, file_name_hint)?;
    let sha256 = if compute_sha256 {
        Some(sha256_file(path)?)
    } else {
        None
    };
    let file_name = file_name_hint
        .map(str::to_owned)
        .or_else(|| path.file_name().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_default();

    let mut details = vec![
        DetailRow::new("Format", format.clone()),
        DetailRow::new(
            "Size",
            format!("{} ({} B)", human_bytes(size_bytes), size_bytes),
        ),
    ];
    for sec in sections {
        for row in sec.rows {
            details.push(DetailRow::new(
                format!("{}: {}", sec.title, row.key),
                row.value,
            ));
        }
    }

    Ok(FileInspectResult {
        path: path.display().to_string(),
        file_name,
        size_bytes,
        format,
        sha256,
        details,
    })
}

pub fn inspect_partition_details(
    settings: &KitchenSettings,
    project: &str,
    part_name: &str,
) -> CkResult<PartitionDetails> {
    let entry = select_entry(settings, project, part_name, None, true)?;
    inspect_entry(settings, project, &entry)
}

pub(crate) fn parse_stage_spec(spec: &str) -> CkResult<(Option<&'static str>, String)> {
    let trimmed = spec.trim();
    let (stage, rest) = if let Some(name) = trimmed.strip_prefix("source/") {
        (Some(STAGE_SOURCE), name)
    } else if let Some(name) = trimmed.strip_prefix("images/") {
        (Some(STAGE_IMAGES), name)
    } else if let Some(name) = trimmed.strip_prefix("unpacked/") {
        (Some(STAGE_UNPACKED), name)
    } else if let Some(name) = trimmed.strip_prefix("out/") {
        (Some(STAGE_OUTPUT), name)
    } else if let Some(name) = trimmed.strip_prefix("output/") {
        (Some(STAGE_OUTPUT), name)
    } else if let Some(name) = trimmed.strip_prefix("work/") {
        (Some(STAGE_WORK), name)
    } else {
        (None, trimmed)
    };
    Ok((stage, validate_partition_name(rest)?))
}

fn select_entry(
    settings: &KitchenSettings,
    project: &str,
    file_name: &str,
    in_output: Option<bool>,
    allow_logical: bool,
) -> CkResult<PartitionEntry> {
    let (stage_filter, valid) = parse_stage_spec(file_name)?;
    let entries = scan_partitions(settings, project)?;
    let mut candidates = entries.iter().filter(|p| {
        if let Some(stage) = stage_filter {
            p.stage == stage || (stage == STAGE_OUTPUT && p.in_output)
        } else {
            in_output.is_none_or(|out| p.in_output == out)
        }
    });
    candidates
        .clone()
        .find(|p| p.file_name == valid)
        .or_else(|| candidates.find(|p| allow_logical && p.name == valid))
        .cloned()
        .ok_or_else(|| {
            CkError::NotFound(format!(
                "partition '{valid}' not found in project '{project}'"
            ))
        })
}

pub fn inspect_partition_entry_details(
    settings: &KitchenSettings,
    project: &str,
    file_name: &str,
    in_output: Option<bool>,
) -> CkResult<PartitionDetails> {
    let entry = select_entry(settings, project, file_name, in_output, false)?;
    inspect_entry(settings, project, &entry)
}

fn inspect_entry(
    settings: &KitchenSettings,
    project: &str,
    matched: &PartitionEntry,
) -> CkResult<PartitionDetails> {
    let config_dir = project_config_dir(settings, project)?;
    let parts_info = load_parts_info(&config_dir);
    let target = PathBuf::from(&matched.path);
    if target.is_dir() {
        let (size_bytes, files, dirs) = calc_dir_size(&target);
        let mut sections = vec![DetailSection {
            title: "Unpacked Directory".into(),
            rows: vec![
                DetailRow::new("Path", target.display().to_string()),
                DetailRow::new("Files", files.to_string()),
                DetailRow::new("Directories", dirs.to_string()),
                DetailRow::new("Total Size", human_bytes(size_bytes)),
            ],
        }];

        let fs_cfg = config_dir.join(format!("{}_fs_config", matched.name));
        let fc = config_dir.join(format!("{}_file_contexts", matched.name));
        let mut meta_rows = vec![
            DetailRow::new(
                "fs_config",
                if fs_cfg.is_file() {
                    let lines = fs::read_to_string(&fs_cfg)
                        .map(|s| s.lines().count())
                        .unwrap_or(0);
                    format!("present ({lines} lines)")
                } else {
                    "missing".into()
                },
            ),
            DetailRow::new(
                "file_contexts",
                if fc.is_file() {
                    let lines = fs::read_to_string(&fc)
                        .map(|s| s.lines().count())
                        .unwrap_or(0);
                    format!("present ({lines} lines)")
                } else {
                    "missing".into()
                },
            ),
        ];
        if let Some(rec) = parts_info.get(&matched.name) {
            if let Some(fs_type) = &rec.fs_type {
                meta_rows.push(DetailRow::new("Original FS", fs_type.clone()));
            }
            if let Some(orig) = rec.origin_size {
                meta_rows.push(DetailRow::new(
                    "Original Size",
                    format!("{} ({orig} B)", human_bytes(orig)),
                ));
            }
            if let Some(vol) = &rec.volume_name {
                if !vol.is_empty() {
                    meta_rows.push(DetailRow::new("Volume Name", vol.clone()));
                }
            }
        }
        sections.push(DetailSection {
            title: "Sidecar Metadata".into(),
            rows: meta_rows,
        });

        return Ok(PartitionDetails {
            name: matched.name.clone(),
            format: matched.format.clone(),
            size_bytes,
            sections,
        });
    }

    let (format, size_bytes, mut sections) = inspect_file_sections(&target, None)?;
    sections.insert(
        0,
        DetailSection {
            title: "Overview".into(),
            rows: vec![
                DetailRow::new("File", matched.file_name.clone()),
                DetailRow::new("Path", target.display().to_string()),
                DetailRow::new(
                    "Location",
                    if !matched.stage.is_empty() {
                        matched.stage.clone()
                    } else if matched.in_output {
                        "output".into()
                    } else {
                        "work".into()
                    },
                ),
                DetailRow::new(
                    "Size",
                    format!("{} ({size_bytes} B)", human_bytes(size_bytes)),
                ),
            ],
        },
    );

    Ok(PartitionDetails {
        name: matched.name.clone(),
        format,
        size_bytes,
        sections,
    })
}

pub fn delete_partition_entry(
    settings: &KitchenSettings,
    project: &str,
    file_name: &str,
    in_output: Option<bool>,
) -> CkResult<()> {
    let entry = select_entry(settings, project, file_name, in_output, false)?;
    let path = Path::new(&entry.path);
    if entry.kind == "directory" {
        remove_dir_all_safe(path)
    } else {
        fs::remove_file(path)?;
        Ok(())
    }
}

pub fn delete_partition(
    settings: &KitchenSettings,
    project: &str,
    part_name: &str,
) -> CkResult<()> {
    let valid_part = validate_partition_name(part_name)?;
    if Path::new(&valid_part).extension().is_some() {
        return delete_partition_entry(settings, project, &valid_part, None);
    }
    let work = project_work_dir(settings, project)?;
    let out = project_output_dir(settings, project)?;
    let config_dir = work.join(CONFIG_DIR_NAME);

    if !work.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }

    let mut removed_any = false;
    let mut search_dirs: Vec<PathBuf> = vec![
        work.join(SOURCE_DIR_NAME),
        work.join(IMAGES_DIR_NAME),
        work.join(UNPACKED_DIR_NAME),
        work.clone(),
    ];
    if out != work {
        search_dirs.push(out);
    }

    for dir in search_dirs {
        if !dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let fname = entry.file_name().to_string_lossy().to_string();
            if dir == work && is_reserved_project_dir_name(&fname) {
                continue;
            }
            let derived = derive_partition_name(&fname);
            if fname == valid_part || derived == valid_part {
                let p = entry.path();
                if p.is_dir() {
                    remove_dir_all_safe(&p)?;
                } else {
                    fs::remove_file(&p)?;
                }
                removed_any = true;
            }
        }
    }

    let logical = derive_partition_name(&valid_part);
    for sidecar in [
        config_dir.join(format!("{logical}_fs_config")),
        config_dir.join(format!("{logical}_file_contexts")),
        config_dir.join(format!("{logical}_origin.img")),
    ] {
        if sidecar.is_file() {
            let _ = fs::remove_file(sidecar);
        }
    }

    let mut parts_info = load_parts_info(&config_dir);
    if parts_info.remove(&logical).is_some() {
        let _ = save_parts_info(&config_dir, &parts_info);
    }

    if !removed_any {
        return Err(CkError::NotFound(format!(
            "partition '{valid_part}' not found in project '{project}'"
        )));
    }
    Ok(())
}

// ============================================================================
// APK Manager (Scan / Remove / Backup / Restore)
// ============================================================================

pub fn scan_apks(
    settings: &KitchenSettings,
    project: &str,
    sink: &dyn ProgressSink,
) -> CkResult<Vec<ApkItem>> {
    let work = project_work_dir(settings, project)?;
    let entries = ck_media::scan_project_apks(&work, sink)?;
    Ok(entries.into_iter().map(ApkItem::from).collect())
}

pub fn backup_count(settings: &KitchenSettings, project: &str) -> CkResult<usize> {
    let work = project_work_dir(settings, project)?;
    let backup_dir = work.join(APK_BACKUP_DIR);
    if !backup_dir.is_dir() {
        return Ok(0);
    }
    let count = WalkDir::new(&backup_dir)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| {
            e.file_type().is_file()
                && e.path()
                    .extension()
                    .and_then(|s| s.to_str())
                    .map(|ext| ext.eq_ignore_ascii_case("apk"))
                    .unwrap_or(false)
        })
        .count();
    Ok(count)
}

fn move_file_preserving(src: &Path, dst: &Path) -> CkResult<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let conflict = || {
        CkError::InvalidArgument(format!(
            "APK conflict: file already exists: {}",
            dst.display()
        ))
    };
    if dst.try_exists()? {
        return Err(conflict());
    }
    // Publish without replacing a concurrent backup or a freshly unpacked APK.
    let mut staged = ck_common::io_util::temp_file_for(dst)?;
    std::io::copy(&mut fs::File::open(src)?, &mut staged)?;
    staged
        .as_file()
        .set_permissions(fs::metadata(src)?.permissions())?;
    staged.persist_noclobber(dst).map_err(|err| {
        if err.error.kind() == std::io::ErrorKind::AlreadyExists {
            conflict()
        } else {
            err.error.into()
        }
    })?;
    fs::remove_file(src)?;
    Ok(())
}

pub fn remove_apks(
    settings: &KitchenSettings,
    project: &str,
    rel_paths: &[String],
    backup: bool,
) -> CkResult<(usize, usize)> {
    let work = project_work_dir(settings, project)?;
    if !work.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    let backup_root = work.join(APK_BACKUP_DIR);
    let mut removed = 0usize;

    for rel in rel_paths {
        let trimmed = rel.trim();
        if trimmed.is_empty() {
            continue;
        }
        let target = sanitize_rel_path(&work, trimmed)?;
        if target.starts_with(&backup_root) {
            return Err(CkError::InvalidPath(PathBuf::from(rel)));
        }
        if !target.is_file() {
            continue;
        }
        if backup {
            let backup_dst = sanitize_rel_path(&backup_root, trimmed)?;
            move_file_preserving(&target, &backup_dst)?;
        } else {
            fs::remove_file(&target)?;
        }
        removed += 1;
    }

    let remaining_backups = backup_count(settings, project)?;
    Ok((removed, remaining_backups))
}

fn prune_empty_dirs(root: &Path) {
    if !root.is_dir() {
        return;
    }
    let mut dirs: Vec<PathBuf> = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_dir() && e.path() != root)
        .map(|e| e.into_path())
        .collect();
    dirs.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for d in dirs {
        let _ = fs::remove_dir(d);
    }
}

pub fn restore_apks(
    settings: &KitchenSettings,
    project: &str,
    rel_paths: Option<&[String]>,
) -> CkResult<(usize, usize)> {
    let work = project_work_dir(settings, project)?;
    if !work.is_dir() {
        return Err(CkError::NotFound(format!("project '{project}' not found")));
    }
    let backup_root = work.join(APK_BACKUP_DIR);
    if !backup_root.is_dir() {
        return Ok((0, 0));
    }

    let targets: Vec<String> = match rel_paths {
        Some(list) if !list.is_empty() => list.to_vec(),
        _ => WalkDir::new(&backup_root)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_file())
            .filter_map(|e| {
                e.path()
                    .strip_prefix(&backup_root)
                    .ok()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
            })
            .collect(),
    };

    let mut restored = 0usize;
    for rel in targets {
        let src = sanitize_rel_path(&backup_root, &rel)?;
        if !src.is_file() {
            continue;
        }
        let dst = sanitize_rel_path(&work, &rel)?;
        move_file_preserving(&src, &dst)?;
        restored += 1;
    }

    prune_empty_dirs(&backup_root);
    let remaining_backups = backup_count(settings, project)?;
    Ok((restored, remaining_backups))
}
