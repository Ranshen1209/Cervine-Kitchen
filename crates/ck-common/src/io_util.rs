use crate::{CkError, CkResult};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};
use walkdir::WalkDir;

/// On Windows, converts an arbitrary path into a verbatim extended-length (`\\?\...`)
/// path with normalized backslash separators so operations beyond 260 characters or
/// containing trailing dots/spaces/reserved names succeed cleanly on NTFS without
/// following symlinks or requiring the path to exist yet. On non-Windows platforms,
/// returns `path.to_path_buf()`.
pub fn to_long_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::path::Prefix;

        let raw = path.as_os_str().to_string_lossy();
        if raw.starts_with(r"\\?\") || raw.starts_with(r"\\.\") {
            return path.to_path_buf();
        }

        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            match std::env::current_dir() {
                Ok(cwd) => cwd.join(path),
                Err(_) => return path.to_path_buf(),
            }
        };

        let mut prefix_out = OsString::new();
        let mut parts: Vec<OsString> = Vec::new();
        let mut has_root = false;

        for comp in abs.components() {
            match comp {
                Component::Prefix(p) => match p.kind() {
                    Prefix::Verbatim(_) | Prefix::VerbatimUNC(_, _) | Prefix::VerbatimDisk(_) => {
                        return abs;
                    }
                    Prefix::DeviceNS(_) => return abs,
                    Prefix::UNC(server, share) => {
                        prefix_out.push(r"\\?\UNC\");
                        prefix_out.push(server);
                        prefix_out.push(r"\");
                        prefix_out.push(share);
                    }
                    Prefix::Disk(drive) => {
                        prefix_out.push(r"\\?\");
                        prefix_out.push(format!("{}:", drive as char));
                    }
                },
                Component::RootDir => {
                    has_root = true;
                }
                Component::CurDir => {}
                Component::ParentDir => {
                    parts.pop();
                }
                Component::Normal(seg) => {
                    parts.push(seg.to_os_string());
                }
            }
        }

        if prefix_out.is_empty() {
            return abs;
        }
        if has_root || !parts.is_empty() {
            prefix_out.push(r"\");
        }
        for (idx, seg) in parts.iter().enumerate() {
            if idx > 0 {
                prefix_out.push(r"\");
            }
            prefix_out.push(seg);
        }
        PathBuf::from(prefix_out)
    }
    #[cfg(not(windows))]
    {
        path.to_path_buf()
    }
}

/// Removes a directory tree safely, handling Windows paths longer than 260 characters,
/// trailing-dot filenames, and read-only/system file attributes (such as Cygwin symlink
/// markers) without following symlinks.
pub fn remove_dir_all_safe(path: &Path) -> CkResult<()> {
    let target = to_long_path(path);
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
        Ok(meta) => {
            if !meta.is_dir() || meta.file_type().is_symlink() {
                let _ = clear_readonly(&target);
                fs::remove_file(&target)?;
                return Ok(());
            }
        }
    }

    if fs::remove_dir_all(&target).is_ok() {
        return Ok(());
    }

    // Fallback: clear read-only attributes bottom-up and remove entries individually.
    for entry in WalkDir::new(&target)
        .follow_links(false)
        .contents_first(true)
        .into_iter()
        .filter_map(Result::ok)
    {
        let p = entry.path();
        let _ = clear_readonly(p);
        if entry.file_type().is_dir() && !entry.file_type().is_symlink() {
            let _ = fs::remove_dir(p);
        } else {
            let _ = fs::remove_file(p);
        }
    }

    if fs::symlink_metadata(&target).is_ok() {
        let _ = clear_readonly(&target);
        fs::remove_dir_all(&target)?;
    }
    Ok(())
}

fn clear_readonly(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    let mut perms = meta.permissions();
    if perms.readonly() {
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        fs::set_permissions(path, perms)?;
    }
    Ok(())
}

/// Returns `true` for known desktop host OS junk entries that should never be
/// packed into Android filesystem/ramdisk images or treated as ROM partitions:
/// macOS `.DS_Store`, AppleDouble `._*`, `__MACOSX`, and Windows `Thumbs.db` / `desktop.ini`.
/// Normal dot-files (such as `.keep` or `.nomedia`) return `false`.
pub fn is_host_junk_name(name: &str) -> bool {
    name == ".DS_Store"
        || name.starts_with("._")
        || name == "__MACOSX"
        || name.eq_ignore_ascii_case("Thumbs.db")
        || name.eq_ignore_ascii_case("desktop.ini")
}

pub fn align_up(value: u64, align: u64) -> u64 {
    if align <= 1 {
        return value;
    }
    let rem = value % align;
    if rem == 0 {
        value
    } else {
        value.saturating_add(align - rem)
    }
}

pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut val = bytes as f64;
    let mut idx = 0usize;
    while val >= 1024.0 && idx + 1 < UNITS.len() {
        val /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{bytes} B")
    } else {
        format!("{val:.2} {}", UNITS[idx])
    }
}

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().into()
}

pub fn sha256_file(path: &Path) -> CkResult<String> {
    let mut reader = BufReader::with_capacity(256 * 1024, File::open(path)?);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Safely joins an archive-relative path onto `base`, rejecting `..`, root prefixes, or drive letters.
pub fn sanitize_rel_path(base: &Path, raw_rel: &str) -> CkResult<PathBuf> {
    let normalized = raw_rel.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');
    let rel = Path::new(trimmed);
    let mut out = base.to_path_buf();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(CkError::InvalidPath(PathBuf::from(raw_rel)));
            }
        }
    }
    Ok(out)
}

pub fn ensure_parent_dir(path: &Path) -> CkResult<()> {
    let long = to_long_path(path);
    if let Some(parent) = long.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}

/// Compare existing files, following symlinks (including Linux /proc/self/fd handles).
pub fn same_file_identity(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((fs::metadata(a),fs::metadata(b)), (Ok(a), Ok(b)) if (a.dev(),a.ino()) == (b.dev(),b.ino()))
    }
    #[cfg(not(unix))]
    {
        let (Ok(a), Ok(b)) = (fs::canonicalize(a), fs::canonicalize(b)) else {
            return false;
        };
        #[cfg(windows)]
        {
            a.as_os_str() == b.as_os_str()
                || matches!((a.to_str(),b.to_str()),(Some(a),Some(b)) if a.to_lowercase()==b.to_lowercase())
        }
        #[cfg(not(windows))]
        {
            a == b
        }
    }
}

/// Stage beside the destination, so persist can replace it atomically even across mounts.
/// Dropping the temporary file on any error also removes its directory entry.
pub fn temp_file_for(dst: &Path) -> CkResult<tempfile::NamedTempFile> {
    ensure_parent_dir(dst)?;
    let parent = dst
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(tempfile::NamedTempFile::new_in(parent)?)
}

pub fn persist_temp_file(temp: tempfile::NamedTempFile, dst: &Path) -> CkResult<()> {
    temp.persist(dst).map_err(|e| e.error)?;
    Ok(())
}

pub fn write_file_atomic(path: &Path, data: &[u8]) -> CkResult<()> {
    let mut temp = temp_file_for(path)?;
    temp.write_all(data)?;
    temp.as_file().sync_all()?;
    persist_temp_file(temp, path)
}

pub fn calc_dir_size(root: &Path) -> (u64, usize, usize) {
    let mut total_bytes = 0u64;
    let mut file_count = 0usize;
    let mut dir_count = 0usize;
    let root_long = to_long_path(root);
    for entry in WalkDir::new(&root_long)
        .follow_links(false)
        .into_iter()
        .filter_map(Result::ok)
    {
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                total_bytes = total_bytes.saturating_add(meta.len());
                file_count += 1;
            } else if meta.is_dir() {
                dir_count += 1;
            }
        }
    }
    (total_bytes, file_count, dir_count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_follows_existing_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample");
        let other = dir.path().join("other");
        assert!(!same_file_identity(&path, &path));
        fs::write(&path, b"a").unwrap();
        assert!(same_file_identity(&path, &dir.path().join("./sample")));
        assert!(!same_file_identity(&path, &other));
        #[cfg(windows)]
        assert!(same_file_identity(&path, &dir.path().join("SAMPLE")));
        #[cfg(unix)]
        {
            fs::hard_link(&path, &other).unwrap();
            assert!(same_file_identity(&path, &other));
        }
        #[cfg(target_os = "linux")]
        {
            use std::os::fd::AsRawFd;
            let file = File::open(&path).unwrap();
            assert!(same_file_identity(
                &path,
                Path::new(&format!("/proc/self/fd/{}", file.as_raw_fd()))
            ));
        }
    }

    #[test]
    fn rejects_path_traversal() {
        let base = Path::new("/work/proj");
        assert!(sanitize_rel_path(base, "../etc/passwd").is_err());
        assert!(sanitize_rel_path(base, "a/../../b").is_err());
        let ok = sanitize_rel_path(base, "/system/bin/sh").expect("valid");
        assert!(ok.ends_with(Path::new("system/bin/sh")));
    }

    #[test]
    fn align_and_human_size_work() {
        assert_eq!(align_up(0, 4096), 0);
        assert_eq!(align_up(1, 4096), 4096);
        assert_eq!(align_up(4096, 4096), 4096);
        assert_eq!(human_bytes(1024 * 1024), "1.00 MiB");
    }

    #[test]
    fn long_path_and_safe_remove_handle_deep_and_trailing_dot() {
        let tmp = tempfile::TempDir::new().expect("tempdir");
        let mut deep = tmp.path().to_path_buf();
        for i in 0..8 {
            deep.push(format!("segment_{i}_0123456789abcdef0123456789abcdef"));
        }
        let target_dir = to_long_path(&deep);
        fs::create_dir_all(&target_dir).expect("create deep dir");
        let dot_file = target_dir.join("com.google.android.apps.nbu.");
        fs::write(&dot_file, b"ok").expect("write trailing dot file");
        let (bytes, files, _dirs) = calc_dir_size(&deep);
        assert_eq!(files, 1);
        assert_eq!(bytes, 2);
        remove_dir_all_safe(&deep).expect("remove_dir_all_safe");
        assert!(!target_dir.exists());
    }

    #[test]
    fn host_junk_filter_matches_only_known_desktop_artifacts() {
        for junk in [
            ".DS_Store",
            "._boot.img",
            "._icon",
            "__MACOSX",
            "Thumbs.db",
            "thumbs.db",
            "desktop.ini",
            "Desktop.ini",
        ] {
            assert!(is_host_junk_name(junk), "expected junk: {junk}");
        }
        for keep in [
            ".keep",
            ".gitkeep",
            ".nomedia",
            ".bashrc",
            "build.prop",
            "com.google.android.apps.nbu.",
            "boot.img",
        ] {
            assert!(!is_host_junk_name(keep), "expected preserved: {keep}");
        }
    }
}
