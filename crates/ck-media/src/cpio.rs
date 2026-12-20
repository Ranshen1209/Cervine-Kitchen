use ck_common::{
    align_up, ensure_parent_dir, sanitize_rel_path, write_file_atomic, CkError, CkResult,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

const CPIO_HEADER_LEN: usize = 110;
const CPIO_MAGIC_NEWC: &[u8; 6] = b"070701";
const CPIO_MAGIC_CRC: &[u8; 6] = b"070702";
const CPIO_TRAILER: &str = "TRAILER!!!";

const S_IFMT: u32 = 0o170000;
const S_IFIFO: u32 = 0o010000;
const S_IFCHR: u32 = 0o020000;
const S_IFDIR: u32 = 0o040000;
const S_IFBLK: u32 = 0o060000;
const S_IFREG: u32 = 0o100000;
const S_IFLNK: u32 = 0o120000;
const S_IFSOCK: u32 = 0o140000;

/// Metadata for a single SVR4 CPIO entry, persisted to JSON for lossless repacking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CpioEntryMeta {
    pub path: String,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub mtime: u32,
    pub symlink_target: Option<String>,
    pub rdev_major: u32,
    pub rdev_minor: u32,
    /// Archive-local links are assigned a unique group across concatenated archives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardlink_group: Option<u64>,
}

fn parse_hex_u32(slice: &[u8], field: &'static str) -> CkResult<u32> {
    let s = std::str::from_utf8(slice).map_err(|e| {
        CkError::invalid_format("cpio", format!("non-UTF8 hex field '{field}': {e}"))
    })?;
    u32::from_str_radix(s, 16).map_err(|e| {
        CkError::invalid_format(
            "cpio",
            format!("invalid hex value '{s}' for '{field}': {e}"),
        )
    })
}

fn align4(v: usize) -> CkResult<usize> {
    let aligned = align_up(v as u64, 4);
    usize::try_from(aligned)
        .map_err(|_| CkError::invalid_format("cpio", "offset overflow during 4-byte alignment"))
}

fn normalize_cpio_path(raw: &str) -> String {
    let mut s = raw.replace('\\', "/");
    while let Some(stripped) = s.strip_prefix("./") {
        s = stripped.to_string();
    }
    while let Some(stripped) = s.strip_prefix('/') {
        s = stripped.to_string();
    }
    while let Some(stripped) = s.strip_suffix('/') {
        s = stripped.to_string();
    }
    s
}

fn check_output_path(root: &Path, path: &Path) -> CkResult<()> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| CkError::InvalidPath(path.into()))?;
    let mut current = root.to_owned();
    for component in std::iter::once(None).chain(rel.iter().map(Some)) {
        if let Some(component) = component {
            current.push(component);
        }
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                #[cfg(windows)]
                let is_link = {
                    use std::os::windows::fs::MetadataExt;
                    meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT, includes junctions
                };
                #[cfg(not(windows))]
                let is_link = meta.file_type().is_symlink();
                if is_link {
                    return Err(CkError::InvalidPath(current));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn try_create_symlink(target: &str, link_path: &Path) -> CkResult<()> {
    ensure_parent_dir(link_path)?;
    if link_path.symlink_metadata().is_ok() {
        return Err(CkError::InvalidPath(link_path.into()));
    }

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link_path)?;
        Ok(())
    }

    #[cfg(windows)]
    {
        // On Windows, creating symlinks requires Developer Mode or SeCreateSymbolicLinkPrivilege.
        // Fall back gracefully without failing extraction because exact symlink targets are
        // preserved in the CPIO metadata manifest for lossless repacking.
        let _ = std::os::windows::fs::symlink_file(target, link_path);
        Ok(())
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = (target, link_path);
        Ok(())
    }
}

/// Extract an SVR4 CPIO (`070701` newc or `070702` crc) archive into `out_dir`
/// and save exact entry metadata JSON to `manifest_path`.
pub fn extract_cpio(data: &[u8], out_dir: &Path, manifest_path: &Path) -> CkResult<usize> {
    check_output_path(out_dir, out_dir)?;
    fs::create_dir_all(out_dir)?;

    let mut pos: usize = 0;
    let mut entries = BTreeMap::new();
    let mut groups = BTreeMap::new();
    let mut group_data = BTreeMap::new();

    while pos < data.len() {
        // Handle trailing NUL padding after or between archives.
        if data[pos..].iter().all(|&b| b == 0) {
            break;
        }

        let hdr_end = pos
            .checked_add(CPIO_HEADER_LEN)
            .ok_or_else(|| CkError::invalid_format("cpio", "header offset overflow"))?;
        if hdr_end > data.len() {
            return Err(CkError::invalid_format(
                "cpio",
                format!(
                    "truncated CPIO header at offset {pos}: need {CPIO_HEADER_LEN} bytes, have {}",
                    data.len() - pos
                ),
            ));
        }

        let hdr = &data[pos..hdr_end];
        let magic = &hdr[0..6];
        let is_crc = if magic == CPIO_MAGIC_NEWC {
            false
        } else if magic == CPIO_MAGIC_CRC {
            true
        } else {
            return Err(CkError::invalid_format(
                "cpio",
                format!(
                    "unexpected CPIO magic at offset {pos}: {:?}",
                    String::from_utf8_lossy(magic)
                ),
            ));
        };

        let ino = parse_hex_u32(&hdr[6..14], "c_ino")?;
        let nlink = parse_hex_u32(&hdr[38..46], "c_nlink")?;
        let dev_major = parse_hex_u32(&hdr[62..70], "c_devmajor")?;
        let dev_minor = parse_hex_u32(&hdr[70..78], "c_devminor")?;
        let mode = parse_hex_u32(&hdr[14..22], "c_mode")?;
        let uid = parse_hex_u32(&hdr[22..30], "c_uid")?;
        let gid = parse_hex_u32(&hdr[30..38], "c_gid")?;
        let mtime = parse_hex_u32(&hdr[46..54], "c_mtime")?;
        let filesize = parse_hex_u32(&hdr[54..62], "c_filesize")? as usize;
        let rdev_major = parse_hex_u32(&hdr[78..86], "c_rdevmajor")?;
        let rdev_minor = parse_hex_u32(&hdr[86..94], "c_rdevminor")?;
        let namesize = parse_hex_u32(&hdr[94..102], "c_namesize")? as usize;
        let checksum = parse_hex_u32(&hdr[102..110], "c_check")?;

        if namesize == 0 {
            return Err(CkError::invalid_format(
                "cpio",
                format!("invalid zero namesize at offset {pos}"),
            ));
        }

        let name_end = hdr_end
            .checked_add(namesize)
            .ok_or_else(|| CkError::invalid_format("cpio", "name offset overflow"))?;
        if name_end > data.len() {
            return Err(CkError::invalid_format(
                "cpio",
                format!("truncated CPIO entry name at offset {pos}"),
            ));
        }

        let raw_name = &data[hdr_end..name_end];
        let name_no_nul = raw_name.strip_suffix(&[0]).unwrap_or(raw_name);
        let name_str = std::str::from_utf8(name_no_nul).map_err(|e| {
            CkError::invalid_format(
                "cpio",
                format!("invalid UTF-8 filename at offset {pos}: {e}"),
            )
        })?;

        let data_start = align4(name_end)?;

        let data_end = data_start
            .checked_add(filesize)
            .ok_or_else(|| CkError::invalid_format("cpio", "payload size overflow"))?;
        if data_end > data.len() {
            return Err(CkError::invalid_format(
                "cpio",
                format!(
                    "truncated CPIO payload for '{name_str}': need {filesize} bytes at {data_start}, archive len {}",
                    data.len()
                ),
            ));
        }

        if name_str == CPIO_TRAILER {
            groups.clear();
            pos = align4(data_end)?;
            while data
                .get(pos..)
                .is_some_and(|tail| tail.starts_with(&[0; 4]))
            {
                pos += 4;
            }
            if !data.get(pos..).is_some_and(|tail| {
                tail.starts_with(CPIO_MAGIC_NEWC) || tail.starts_with(CPIO_MAGIC_CRC)
            }) {
                break;
            }
            continue;
        }

        let payload = &data[data_start..data_end];
        let file_type = mode & S_IFMT;

        if is_crc && file_type == S_IFREG {
            let computed = payload
                .iter()
                .fold(0u32, |acc, &b| acc.wrapping_add(u32::from(b)));
            if computed != checksum {
                return Err(CkError::Integrity(format!(
                    "CPIO CRC mismatch for '{name_str}': expected 0x{checksum:08x}, computed 0x{computed:08x}"
                )));
            }
        }

        let next_pos = align4(data_end)?;
        pos = next_pos;

        let norm_path = normalize_cpio_path(name_str);
        if norm_path.is_empty() || norm_path == "." {
            continue;
        }

        let target_path = sanitize_rel_path(out_dir, &norm_path)?;
        let hardlink_group = if file_type == S_IFREG && nlink > 1 {
            // Use the first entry's end offset as a stable unique ID, even when the
            // next archive reuses this device and inode number.
            let id = *groups
                .entry((dev_major, dev_minor, ino))
                .or_insert(pos as u64);
            if !payload.is_empty() {
                group_data.insert(id, payload);
            }
            Some(id)
        } else {
            None
        };
        let symlink_target = if file_type == S_IFLNK {
            Some(
                std::str::from_utf8(payload)
                    .map_err(|e| {
                        CkError::invalid_format(
                            "cpio",
                            format!("invalid symlink target for {norm_path}: {e}"),
                        )
                    })?
                    .to_owned(),
            )
        } else {
            None
        };
        entries.insert(
            target_path,
            (
                CpioEntryMeta {
                    path: norm_path,
                    mode,
                    uid,
                    gid,
                    mtime,
                    symlink_target,
                    rdev_major,
                    rdev_minor,
                    hardlink_group,
                },
                payload,
            ),
        );
    }

    // Check archive-declared parents even on hosts where creating links is disabled.
    for path in entries.keys() {
        for parent in path.ancestors().skip(1).take_while(|p| *p != out_dir) {
            if entries
                .get(parent)
                .is_some_and(|(m, _)| m.symlink_target.is_some())
            {
                return Err(CkError::InvalidPath(parent.into()));
            }
        }
    }
    let mut symlinks = Vec::new();
    let mut linked = BTreeMap::new();
    let mut manifest = Vec::with_capacity(entries.len());
    for (path, (meta, payload)) in entries {
        check_output_path(out_dir, &path)?;
        match meta.mode & S_IFMT {
            S_IFDIR => fs::create_dir_all(&path)?,
            S_IFREG => {
                ensure_parent_dir(&path)?;
                if let Some(id) = meta.hardlink_group {
                    let bytes = group_data.get(&id).copied().unwrap_or_default();
                    if let Some(source) = linked.get(&id) {
                        if path.is_file() {
                            fs::remove_file(&path)?;
                        }
                        if fs::hard_link(source, &path).is_err() {
                            write_file_atomic(&path, bytes)?;
                        }
                    } else {
                        write_file_atomic(&path, bytes)?;
                        linked.insert(id, path);
                    }
                } else {
                    write_file_atomic(&path, payload)?;
                }
            }
            S_IFLNK => {
                if let Some(target) = &meta.symlink_target {
                    symlinks.push((path, target.clone()));
                }
            }
            S_IFCHR | S_IFBLK | S_IFIFO | S_IFSOCK => ensure_parent_dir(&path)?,
            _ => {}
        }
        manifest.push(meta);
    }
    if manifest_path.starts_with(out_dir) {
        check_output_path(out_dir, manifest_path)?;
    }
    manifest.sort_by(|a, b| a.path.cmp(&b.path));
    let manifest_json = serde_json::to_vec_pretty(&manifest)?;
    write_file_atomic(manifest_path, &manifest_json)?;

    for (path, target) in symlinks {
        check_output_path(out_dir, &path)?;
        try_create_symlink(&target, &path)?;
    }
    Ok(manifest.len())
}

#[derive(Debug)]
struct PackItem {
    meta: CpioEntryMeta,
    payload: Vec<u8>,
}

fn write_hex_u32(out: &mut Vec<u8>, val: u32) {
    let s = format!("{val:08x}");
    out.extend_from_slice(s.as_bytes());
}

fn pad_to_4(out: &mut Vec<u8>) {
    let rem = out.len() % 4;
    if rem != 0 {
        out.resize(out.len() + (4 - rem), 0);
    }
}

#[allow(clippy::too_many_arguments)]
fn write_newc_entry(
    out: &mut Vec<u8>,
    ino: u32,
    mode: u32,
    uid: u32,
    gid: u32,
    nlink: u32,
    mtime: u32,
    rdev_major: u32,
    rdev_minor: u32,
    name: &str,
    payload: &[u8],
) -> CkResult<()> {
    let name_bytes = name.as_bytes();
    let namesize = u32::try_from(name_bytes.len().saturating_add(1))
        .map_err(|_| CkError::InvalidArgument(format!("CPIO path too long: {name}")))?;
    let filesize = u32::try_from(payload.len())
        .map_err(|_| CkError::InvalidArgument(format!("CPIO payload > 4 GiB: {name}")))?;

    out.extend_from_slice(CPIO_MAGIC_NEWC);
    write_hex_u32(out, ino);
    write_hex_u32(out, mode);
    write_hex_u32(out, uid);
    write_hex_u32(out, gid);
    write_hex_u32(out, nlink);
    write_hex_u32(out, mtime);
    write_hex_u32(out, filesize);
    write_hex_u32(out, 0); // devmajor
    write_hex_u32(out, 0); // devminor
    write_hex_u32(out, rdev_major);
    write_hex_u32(out, rdev_minor);
    write_hex_u32(out, namesize);
    write_hex_u32(out, 0); // check (always 0 for 070701)

    out.extend_from_slice(name_bytes);
    out.push(0);
    pad_to_4(out);

    out.extend_from_slice(payload);
    pad_to_4(out);
    Ok(())
}

/// Pack `src_dir` into a deterministic sorted SVR4 `070701` (`newc`) CPIO archive
/// terminated with `TRAILER!!!` and 4-byte padding.
pub fn pack_cpio(src_dir: &Path, manifest_path: Option<&Path>) -> CkResult<Vec<u8>> {
    if !src_dir.is_dir() {
        return Err(CkError::NotFound(format!(
            "CPIO source directory not found: {}",
            src_dir.display()
        )));
    }

    let mut manifest_map: BTreeMap<String, CpioEntryMeta> = BTreeMap::new();
    let canonical_manifest: Option<PathBuf> = manifest_path.and_then(|p| fs::canonicalize(p).ok());

    if let Some(mpath) = manifest_path {
        if mpath.is_file() {
            let raw = fs::read(mpath)?;
            let parsed: Vec<CpioEntryMeta> = serde_json::from_slice(&raw)?;
            for mut entry in parsed {
                entry.path = normalize_cpio_path(&entry.path);
                let has_junk = entry.path.split('/').any(ck_common::is_host_junk_name);
                if !entry.path.is_empty() && entry.path != "." && !has_junk {
                    manifest_map.insert(entry.path.clone(), entry);
                }
            }
        }
    }

    let mut items: BTreeMap<String, PackItem> = BTreeMap::new();
    let mut link_sources = BTreeMap::new();

    for entry in WalkDir::new(src_dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            e.depth() == 0 || !ck_common::is_host_junk_name(&e.file_name().to_string_lossy())
        })
    {
        let entry = entry.map_err(|e| CkError::Other(format!("walkdir error: {e}")))?;
        let path = entry.path();
        if path == src_dir {
            continue;
        }
        if let Some(ref cm) = canonical_manifest {
            if let Ok(cp) = fs::canonicalize(path) {
                if &cp == cm {
                    continue;
                }
            }
        }

        let rel = path
            .strip_prefix(src_dir)
            .map_err(|_| CkError::InvalidPath(path.to_path_buf()))?;
        let rel_str = normalize_cpio_path(&rel.to_string_lossy());
        if rel_str.is_empty() || rel_str == "." {
            continue;
        }

        let fs_meta = fs::symlink_metadata(path)?;
        let ft = fs_meta.file_type();
        let existing_meta = manifest_map.get(&rel_str);

        if ft.is_symlink() {
            let link_target = fs::read_link(path)?.to_string_lossy().replace('\\', "/");
            let meta = match existing_meta {
                Some(m) => CpioEntryMeta {
                    path: rel_str.clone(),
                    mode: (m.mode & 0o7777) | S_IFLNK,
                    uid: m.uid,
                    gid: m.gid,
                    mtime: m.mtime,
                    symlink_target: Some(link_target.clone()),
                    rdev_major: m.rdev_major,
                    rdev_minor: m.rdev_minor,
                    hardlink_group: None,
                },
                None => CpioEntryMeta {
                    path: rel_str.clone(),
                    mode: S_IFLNK | 0o777,
                    uid: 0,
                    gid: 0,
                    mtime: 0,
                    symlink_target: Some(link_target.clone()),
                    rdev_major: 0,
                    rdev_minor: 0,
                    hardlink_group: None,
                },
            };
            items.insert(
                rel_str,
                PackItem {
                    meta,
                    payload: link_target.into_bytes(),
                },
            );
        } else if ft.is_dir() {
            let meta = match existing_meta {
                Some(m) => CpioEntryMeta {
                    path: rel_str.clone(),
                    mode: (m.mode & 0o7777) | S_IFDIR,
                    uid: m.uid,
                    gid: m.gid,
                    mtime: m.mtime,
                    symlink_target: None,
                    rdev_major: m.rdev_major,
                    rdev_minor: m.rdev_minor,
                    hardlink_group: None,
                },
                None => CpioEntryMeta {
                    path: rel_str.clone(),
                    mode: S_IFDIR | 0o755,
                    uid: 0,
                    gid: 0,
                    mtime: 0,
                    symlink_target: None,
                    rdev_major: 0,
                    rdev_minor: 0,
                    hardlink_group: None,
                },
            };
            items.insert(
                rel_str,
                PackItem {
                    meta,
                    payload: Vec::new(),
                },
            );
        } else if ft.is_file() {
            // Read only the last member of a hardlink group during emission.
            let payload = if let Some(id) = existing_meta.and_then(|m| m.hardlink_group) {
                link_sources.entry(id).or_insert_with(|| path.to_owned());
                Vec::new()
            } else {
                fs::read(path)?
            };
            let meta = match existing_meta {
                Some(m) => CpioEntryMeta {
                    path: rel_str.clone(),
                    mode: (m.mode & 0o7777) | S_IFREG,
                    uid: m.uid,
                    gid: m.gid,
                    mtime: m.mtime,
                    symlink_target: None,
                    rdev_major: m.rdev_major,
                    rdev_minor: m.rdev_minor,
                    hardlink_group: m.hardlink_group,
                },
                None => CpioEntryMeta {
                    path: rel_str.clone(),
                    mode: S_IFREG | 0o644,
                    uid: 0,
                    gid: 0,
                    mtime: 0,
                    symlink_target: None,
                    rdev_major: 0,
                    rdev_minor: 0,
                    hardlink_group: None,
                },
            };
            items.insert(rel_str, PackItem { meta, payload });
        }
    }

    // Re-include manifest-only symlinks (Windows fallback) and special device/IPC nodes.
    for (rel_str, m) in manifest_map {
        if items.contains_key(&rel_str) {
            continue;
        }
        let ftype = m.mode & S_IFMT;
        if ftype == S_IFLNK {
            if let Some(ref target) = m.symlink_target {
                let payload = target.as_bytes().to_vec();
                items.insert(rel_str, PackItem { meta: m, payload });
            }
        } else if matches!(ftype, S_IFCHR | S_IFBLK | S_IFIFO | S_IFSOCK) {
            items.insert(
                rel_str,
                PackItem {
                    meta: m,
                    payload: Vec::new(),
                },
            );
        }
    }

    let mut out = Vec::new();
    let mut next_ino: u32 = 300_000;

    #[derive(Default)]
    struct LinkGroup<'a> {
        ino: Option<u32>,
        count: u32,
        last: &'a str,
    }

    let mut links = BTreeMap::<u64, LinkGroup>::new();
    for item in items.values() {
        if let Some(id) = item
            .meta
            .hardlink_group
            .filter(|_| item.meta.mode & S_IFMT == S_IFREG)
        {
            let group = links.entry(id).or_default();
            group.count = group
                .count
                .checked_add(1)
                .ok_or_else(|| CkError::InvalidArgument("too many hardlinks".into()))?;
            group.last = &item.meta.path;
        }
    }
    for item in items.values() {
        let ftype = item.meta.mode & S_IFMT;
        let mut ino = next_ino;
        let mut nlink = if ftype == S_IFDIR { 2 } else { 1 };
        let mut payload = &item.payload;
        let linked_data;
        if let Some(id) = item.meta.hardlink_group.filter(|_| ftype == S_IFREG) {
            let group = links
                .get_mut(&id)
                .ok_or_else(|| CkError::invalid_format("cpio", "missing hardlink group"))?;
            ino = *group.ino.get_or_insert(next_ino);
            nlink = group.count;
            if group.last == item.meta.path {
                let source = link_sources
                    .get(&id)
                    .ok_or_else(|| CkError::invalid_format("cpio", "missing hardlink source"))?;
                linked_data = fs::read(source)?;
                payload = &linked_data;
            }
        }
        write_newc_entry(
            &mut out,
            ino,
            item.meta.mode,
            item.meta.uid,
            item.meta.gid,
            nlink,
            item.meta.mtime,
            item.meta.rdev_major,
            item.meta.rdev_minor,
            &item.meta.path,
            payload,
        )?;
        next_ino = next_ino.wrapping_add(1);
    }

    // Write TRAILER!!! sentinel and 4-byte padding.
    write_newc_entry(&mut out, 0, 0, 0, 0, 1, 0, 0, 0, CPIO_TRAILER, &[])?;

    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn roundtrip_pack_extract_repack_exact_equality() {
        let tmp = TempDir::new().expect("tempdir");
        let src_dir = tmp.path().join("src");
        fs::create_dir_all(src_dir.join("etc/init")).expect("mkdir");
        fs::create_dir_all(src_dir.join("sbin")).expect("mkdir");
        fs::write(src_dir.join("init"), b"#!/system/bin/sh\necho hi\n").expect("write init");
        fs::write(src_dir.join("etc/init/rc.conf"), b"service foo /sbin/foo\n").expect("write rc");

        // Build an initial manifest with custom permissions, a symlink, and a char device node.
        let init_manifest = tmp.path().join("init_manifest.json");
        let seed_entries = vec![
            CpioEntryMeta {
                path: "dev".to_string(),
                mode: S_IFDIR | 0o755,
                uid: 0,
                gid: 0,
                mtime: 123456,
                symlink_target: None,
                rdev_major: 0,
                rdev_minor: 0,
                hardlink_group: None,
            },
            CpioEntryMeta {
                path: "dev/console".to_string(),
                mode: S_IFCHR | 0o600,
                uid: 0,
                gid: 0,
                mtime: 0,
                symlink_target: None,
                rdev_major: 5,
                rdev_minor: 1,
                hardlink_group: None,
            },
            CpioEntryMeta {
                path: "init".to_string(),
                mode: S_IFREG | 0o750,
                uid: 0,
                gid: 2000,
                mtime: 1_700_000_000,
                symlink_target: None,
                rdev_major: 0,
                rdev_minor: 0,
                hardlink_group: None,
            },
            CpioEntryMeta {
                path: "sbin/sh".to_string(),
                mode: S_IFLNK | 0o777,
                uid: 0,
                gid: 0,
                mtime: 0,
                symlink_target: Some("/system/bin/sh".to_string()),
                rdev_major: 0,
                rdev_minor: 0,
                hardlink_group: None,
            },
        ];
        fs::create_dir_all(src_dir.join("dev")).expect("mkdir dev");
        fs::write(
            &init_manifest,
            serde_json::to_vec_pretty(&seed_entries).expect("serialize"),
        )
        .expect("write manifest");

        let packed1 = pack_cpio(&src_dir, Some(&init_manifest)).expect("pack1");
        assert_eq!(packed1.len() % 4, 0);

        let extract_dir = tmp.path().join("extracted");
        let extracted_manifest = tmp.path().join("extracted_manifest.json");
        let count = extract_cpio(&packed1, &extract_dir, &extracted_manifest).expect("extract");
        assert!(count >= 6);
        assert_eq!(
            fs::read(extract_dir.join("init")).expect("read extracted init"),
            b"#!/system/bin/sh\necho hi\n"
        );

        let packed2 = pack_cpio(&extract_dir, Some(&extracted_manifest)).expect("pack2");
        assert_eq!(
            packed1, packed2,
            "CPIO roundtrip must be byte-for-byte identical"
        );
    }

    #[test]
    fn hardlinks_use_last_payload_and_reset_at_padded_trailers() {
        let mut raw = Vec::new();
        for (i, (left, right, bytes)) in [("a", "b", b"one"), ("c", "d", b"two")]
            .into_iter()
            .enumerate()
        {
            let start = raw.len();
            write_newc_entry(&mut raw, 42, S_IFREG, 0, 0, 2, 0, 0, 0, left, &[]).unwrap();
            if i == 1 {
                raw[start..start + 6].copy_from_slice(CPIO_MAGIC_CRC);
            }
            write_newc_entry(&mut raw, 42, S_IFREG, 0, 0, 2, 0, 0, 0, right, bytes).unwrap();
            let extra = raw.len();
            write_newc_entry(
                &mut raw,
                42,
                S_IFREG,
                0,
                0,
                2,
                0,
                0,
                0,
                &format!("extra{i}"),
                b"other",
            )
            .unwrap();
            raw[extra + 69 + i * 8] = b'1';
            write_newc_entry(&mut raw, 0, 0, 0, 0, 1, 0, 0, 0, CPIO_TRAILER, &[]).unwrap();
            raw.extend([0; 512]);
        }
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("out");
        let meta = dir.path().join("meta");
        assert_eq!(extract_cpio(&raw, &root, &meta).unwrap(), 6);
        for name in ["a", "b", "c", "d", "extra0", "extra1"] {
            let expected: &[u8] = match name {
                "a" | "b" => b"one",
                "c" | "d" => b"two",
                _ => b"other",
            };
            assert_eq!(fs::read(root.join(name)).unwrap(), expected);
        }
        let packed = pack_cpio(&root, Some(&meta)).unwrap();
        let mut pos = 0;
        let mut inos = vec![];
        for len in [0, 3, 0, 3] {
            let h = &packed[pos..];
            inos.push(parse_hex_u32(&h[6..14], "ino").unwrap());
            assert_eq!(parse_hex_u32(&h[38..46], "nlink").unwrap(), 2);
            assert_eq!(parse_hex_u32(&h[54..62], "size").unwrap(), len);
            pos += 112 + align4(len as usize).unwrap();
        }
        assert_eq!(inos[0], inos[1]);
        assert_eq!(inos[2], inos[3]);
        assert_ne!(inos[0], inos[2]);
        let again = dir.path().join("again");
        extract_cpio(&packed, &again, &meta).unwrap();
        assert_eq!(fs::read(again.join("a")).unwrap(), b"one");
        assert_eq!(fs::read(again.join("d")).unwrap(), b"two");
    }

    #[test]
    fn rejects_archive_symlink_parents_in_either_order() {
        for reverse in [false, true] {
            let dir = TempDir::new().unwrap();
            let mut raw = Vec::new();
            for link in [reverse, !reverse] {
                let (mode, path, bytes): (u32, &str, &[u8]) = if link {
                    (S_IFLNK, "link", b"..")
                } else {
                    (S_IFREG, "link/escape", b"bad")
                };
                write_newc_entry(&mut raw, 1, mode, 0, 0, 1, 0, 0, 0, path, bytes).unwrap();
            }
            assert!(matches!(
                extract_cpio(&raw, &dir.path().join("out"), &dir.path().join("meta")),
                Err(CkError::InvalidPath(_))
            ));
            assert!(!dir.path().join("escape").exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn existing_symlinks_are_not_followed() {
        let dir = TempDir::new().unwrap();
        let root = dir.path().join("root");
        fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink("..", root.join("link")).unwrap();
        let mut raw = Vec::new();
        write_newc_entry(
            &mut raw,
            1,
            S_IFREG,
            0,
            0,
            1,
            0,
            0,
            0,
            "link/escape",
            b"bad",
        )
        .unwrap();
        assert!(extract_cpio(&raw, &root, &dir.path().join("meta")).is_err());
        assert!(!dir.path().join("escape").exists());
    }

    #[test]
    fn rejects_path_traversal_in_cpio() {
        let mut bad = Vec::new();
        write_newc_entry(
            &mut bad,
            1,
            S_IFREG | 0o644,
            0,
            0,
            1,
            0,
            0,
            0,
            "../../evil.txt",
            b"bad",
        )
        .expect("write");
        write_newc_entry(&mut bad, 0, 0, 0, 0, 1, 0, 0, 0, CPIO_TRAILER, &[]).expect("trailer");

        let tmp = TempDir::new().expect("tempdir");
        let err = extract_cpio(
            &bad,
            &tmp.path().join("out"),
            &tmp.path().join("manifest.json"),
        )
        .unwrap_err();
        assert!(matches!(err, CkError::InvalidPath(_)));
    }

    #[test]
    fn parses_crc_format_and_verifies_checksum() {
        let payload = b"hello cpio crc";
        let sum: u32 = payload.iter().map(|&b| u32::from(b)).sum();
        let mut archive = Vec::new();
        archive.extend_from_slice(CPIO_MAGIC_CRC);
        write_hex_u32(&mut archive, 1);
        write_hex_u32(&mut archive, S_IFREG | 0o644);
        write_hex_u32(&mut archive, 0);
        write_hex_u32(&mut archive, 0);
        write_hex_u32(&mut archive, 1);
        write_hex_u32(&mut archive, 0);
        write_hex_u32(&mut archive, payload.len() as u32);
        write_hex_u32(&mut archive, 0);
        write_hex_u32(&mut archive, 0);
        write_hex_u32(&mut archive, 0);
        write_hex_u32(&mut archive, 0);
        write_hex_u32(&mut archive, 6); // "a.txt\0"
        write_hex_u32(&mut archive, sum);
        archive.extend_from_slice(b"a.txt\0");
        pad_to_4(&mut archive);
        archive.extend_from_slice(payload);
        pad_to_4(&mut archive);
        write_newc_entry(&mut archive, 0, 0, 0, 0, 1, 0, 0, 0, CPIO_TRAILER, &[]).expect("trailer");

        let tmp = TempDir::new().expect("tempdir");
        let n = extract_cpio(
            &archive,
            &tmp.path().join("out"),
            &tmp.path().join("m.json"),
        )
        .expect("valid crc");
        assert_eq!(n, 1);

        // Corrupt checksum
        let mut corrupted = archive.clone();
        corrupted[109] = if corrupted[109] == b'0' { b'1' } else { b'0' };
        let err = extract_cpio(
            &corrupted,
            &tmp.path().join("out2"),
            &tmp.path().join("m2.json"),
        )
        .unwrap_err();
        assert!(matches!(err, CkError::Integrity(_)));
    }

    #[test]
    fn pack_cpio_skips_host_junk_and_keeps_normal_dotfiles() {
        let tmp = TempDir::new().expect("tempdir");
        let root = tmp.path().join("ramdisk");
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::create_dir_all(root.join("__MACOSX/etc")).unwrap();

        fs::write(root.join("init"), b"#!/bin/sh\n").unwrap();
        fs::write(root.join(".keep"), b"keep").unwrap();
        fs::write(root.join("etc/.keep"), b"keep2").unwrap();
        fs::write(root.join(".DS_Store"), b"ds").unwrap();
        fs::write(root.join("._init"), b"ad").unwrap();
        fs::write(root.join("__MACOSX/etc/init"), b"fork").unwrap();
        fs::write(root.join("Thumbs.db"), b"thumbs").unwrap();
        fs::write(root.join("etc/desktop.ini"), b"ini").unwrap();

        let blob = pack_cpio(&root, None).expect("pack_cpio");
        let out = tmp.path().join("unpacked");
        let manifest = tmp.path().join("manifest.json");
        extract_cpio(&blob, &out, &manifest).expect("extract_cpio");

        assert!(out.join("init").is_file());
        assert!(out.join(".keep").is_file());
        assert!(out.join("etc/.keep").is_file());
        assert!(!out.join(".DS_Store").exists());
        assert!(!out.join("._init").exists());
        assert!(!out.join("__MACOSX").exists());
        assert!(!out.join("Thumbs.db").exists());
        assert!(!out.join("etc/desktop.ini").exists());
    }
}
