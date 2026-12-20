use crate::fs_patch::{
    capability_token, create_link, ensure_dir_case_sensitive, literal, validate_component,
};
use byteorder::{ByteOrder, LittleEndian as Le};
use ck_common::{ensure_parent_dir, to_long_path, CkError, CkResult, FsConfigEntry, ProgressSink};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(crate) const DIR: u16 = 0x4000;
pub(crate) const REG: u16 = 0x8000;
pub(crate) const LINK: u16 = 0xa000;
pub(crate) fn invalid(msg: &str) -> CkError {
    CkError::invalid_format("filesystem", msg)
}
pub(crate) fn unsupported(msg: &str) -> CkError {
    CkError::Unsupported(msg.into())
}
pub(crate) fn check(cond: bool, msg: &str) -> CkResult<()> {
    if !cond {
        return Err(invalid(msg));
    }
    Ok(())
}
pub(crate) fn add(a: u64, b: u64) -> CkResult<u64> {
    a.checked_add(b).ok_or_else(|| invalid("offset overflow"))
}
pub(crate) fn mul(a: u64, b: u64) -> CkResult<u64> {
    a.checked_mul(b).ok_or_else(|| invalid("length overflow"))
}
pub(crate) fn field(data: &[u8], offset: usize, len: usize) -> CkResult<&[u8]> {
    data.get(offset..)
        .and_then(|b| b.get(..len))
        .ok_or_else(|| invalid("truncated field"))
}
// These accessors operate on already length-checked fixed-size records.
pub(crate) fn u16at(b: &[u8], i: usize) -> u16 {
    Le::read_u16(&b[i..])
}
pub(crate) fn u32at(b: &[u8], i: usize) -> u32 {
    Le::read_u32(&b[i..])
}
pub(crate) fn u64at(b: &[u8], i: usize) -> u64 {
    Le::read_u64(&b[i..])
}
pub(crate) fn put16(b: &mut [u8], i: usize, v: u16) {
    Le::write_u16(&mut b[i..], v)
}
pub(crate) fn put32(b: &mut [u8], i: usize, v: u32) {
    Le::write_u32(&mut b[i..], v)
}
pub(crate) fn put64(b: &mut [u8], i: usize, v: u64) {
    Le::write_u64(&mut b[i..], v)
}
pub(crate) fn cstr(b: &[u8]) -> String {
    String::from_utf8_lossy(b.split(|&x| x == 0).next().unwrap_or_default()).into_owned()
}
pub(crate) fn utf8(b: &[u8]) -> CkResult<&str> {
    std::str::from_utf8(b).map_err(|_| invalid("invalid UTF-8 in filesystem metadata"))
}
pub(crate) fn atomic_file(path: &Path) -> CkResult<NamedTempFile> {
    ensure_parent_dir(path)?;
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    Ok(NamedTempFile::new_in(dir)?)
}
pub(crate) fn commit(file: NamedTempFile, path: &Path) -> CkResult<()> {
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}
pub(crate) fn save(path: &Path, bytes: &[u8]) -> CkResult<()> {
    let mut file = atomic_file(path)?;
    file.write_all(bytes)?;
    commit(file, path)
}
pub(crate) struct Image {
    pub file: File,
    pub len: u64,
}
impl Image {
    pub fn open(path: &Path) -> CkResult<Self> {
        let file = File::open(to_long_path(path))?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }
    pub fn read(&mut self, pos: u64, len: usize) -> CkResult<Vec<u8>> {
        check(
            len <= 16 * 1024 * 1024 && add(pos, len as u64)? <= self.len,
            "read outside image",
        )?;
        self.file.seek(SeekFrom::Start(pos))?;
        let mut b = vec![0; len];
        self.file.read_exact(&mut b)?;
        Ok(b)
    }
    pub fn copy(
        &mut self,
        pos: u64,
        len: u64,
        out: &mut dyn Output,
        sink: &dyn ProgressSink,
    ) -> CkResult<()> {
        check(add(pos, len)? <= self.len, "data outside image")?;
        self.file.seek(SeekFrom::Start(pos))?;
        let mut buf = vec![0; len.min(256 * 1024) as usize];
        let mut rem = len;
        while rem > 0 {
            sink.check_canceled()?;
            let n = rem.min(buf.len() as u64) as usize;
            self.file.read_exact(&mut buf[..n])?;
            out.write_all(&buf[..n])?;
            rem -= n as u64;
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
pub(crate) struct Meta {
    pub mode: u16,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub context: Option<String>,
    pub capabilities: Option<String>,
}
impl Meta {
    pub fn security(&mut self, key: &[u8], value: &[u8]) -> CkResult<()> {
        match key {
            b"selinux" => {
                let s = utf8(value)?.trim_end_matches('\0');
                check(
                    !s.is_empty() && !s.contains(['\0', '\r', '\n', ' ', '\t']),
                    "invalid SELinux label",
                )?;
                self.context = Some(s.into());
            }
            b"capability" => {
                self.capabilities = Some(capability_token(value)?);
            }
            _ => (),
        }
        Ok(())
    }
}
/// File extraction preserves holes. Directory buffers and symlinks have
/// already passed their separate size checks when this method is called.
pub(crate) trait Output: Write {
    fn hole(&mut self, len: u64) -> CkResult<()>;
}
impl Output for File {
    fn hole(&mut self, len: u64) -> CkResult<()> {
        let delta = i64::try_from(len).map_err(|_| invalid("oversized hole"))?;
        self.seek(SeekFrom::Current(delta))?;
        Ok(())
    }
}
impl Output for Vec<u8> {
    fn hole(&mut self, len: u64) -> CkResult<()> {
        let end = add(self.len() as u64, len)?;
        check(end <= 64 * 1024 * 1024, "oversized buffer")?;
        self.resize(end as usize, 0);
        Ok(())
    }
}
pub(crate) trait Filesystem {
    type Inode;
    fn inode(&mut self, id: u64) -> CkResult<(Meta, Self::Inode)>;
    fn data(
        &mut self,
        inode: &Self::Inode,
        meta: &Meta,
        out: &mut dyn Output,
        sink: &dyn ProgressSink,
    ) -> CkResult<()>;
    fn entries(&self, dir: &[u8]) -> CkResult<Vec<(String, u64)>>;
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExtractSummary {
    pub files: usize,
    /// Includes the partition root.
    pub dirs: usize,
    pub symlinks: usize,
    pub total_bytes: u64,
}
pub(crate) fn real_dir(dir: &Path) -> CkResult<()> {
    let meta = fs::symlink_metadata(dir)?;
    check(
        meta.is_dir() && !meta.is_symlink(),
        "expected a real directory",
    )?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        check(
            meta.file_attributes() & 0x400 == 0,
            "directory is a reparse point",
        )?;
    }
    Ok(())
}

// Verbatim Windows paths require native separators. Each name in rel has
// already passed validate_component when the parent directory was read.
fn join_rel(base_long: &Path, rel: &str) -> PathBuf {
    let mut path = base_long.to_path_buf();
    for name in rel.split('/').filter(|s| !s.is_empty()) {
        path.push(name);
    }
    path
}

pub(crate) fn extract<F: Filesystem>(
    fsys: &mut F,
    root: u64,
    size: u64,
    out: &Path,
    config: &Path,
    part: &str,
    sink: &dyn ProgressSink,
) -> CkResult<ExtractSummary> {
    validate_component(part)?;
    sink.check_canceled()?;
    let out_long = to_long_path(out);
    let config = to_long_path(config);
    fs::create_dir_all(&out_long)?;
    fs::create_dir_all(&config)?;
    real_dir(&out_long)?;
    real_dir(&config)?;
    let mut todo = vec![(String::new(), root)];
    let mut seen = HashSet::new();
    let mut summary = ExtractSummary::default();
    let mut rules = BTreeMap::new();
    let mut labels = BTreeMap::new();
    let mut links = Vec::new();
    let mut regular = HashMap::<u64, PathBuf>::new();
    while let Some((rel, id)) = todo.pop() {
        sink.check_canceled()?;
        let path = join_rel(&out_long, &rel);
        let key = if rel.is_empty() {
            part.into()
        } else {
            format!("{part}/{rel}")
        };
        let (meta, inode) = fsys.inode(id)?;
        let kind = meta.mode & 0xf000;
        check(!rel.is_empty() || kind == DIR, "root is not a directory")?;
        let mut target = None;
        match kind {
            DIR => {
                check(seen.insert(id), "cycle or hard-linked directory")?;
                check(meta.size <= 64 * 1024 * 1024, "directory exceeds 64 MiB")?;
                if !rel.is_empty() {
                    fs::create_dir(&path)?;
                }
                real_dir(&path)?;
                if rel.is_empty() {
                    if !ensure_dir_case_sensitive(&path)? {
                        sink.warn(
                            "Working directory is on a case-insensitive filesystem; files differing only by letter case may collide (on macOS, use a Case-Sensitive APFS volume)",
                        );
                    }
                } else if cfg!(windows) {
                    let _ = ensure_dir_case_sensitive(&path)?;
                }
                let mut dir = Vec::new();
                fsys.data(&inode, &meta, &mut dir, sink)?;
                check(dir.len() as u64 == meta.size, "short directory")?;
                let mut names = HashSet::new();
                for (name, child) in fsys.entries(&dir)? {
                    if name == "." || name == ".." {
                        continue;
                    }
                    validate_component(&name)?;
                    check(names.insert(name.clone()), "duplicate directory entry")?;
                    let next = if rel.is_empty() {
                        name
                    } else {
                        format!("{rel}/{name}")
                    };
                    check(next.len() <= 4096, "path too long")?;
                    todo.push((next, child));
                }
                summary.dirs += 1;
            }
            REG => {
                let linked = match regular.get(&id) {
                    Some(first) => match fs::hard_link(first, &path) {
                        Ok(()) => true,
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::Unsupported
                                    | ErrorKind::PermissionDenied
                                    | ErrorKind::CrossesDevices
                                    | ErrorKind::TooManyLinks
                            ) || (cfg!(windows) && matches!(e.raw_os_error(), Some(1 | 50))) =>
                        {
                            sink.warn(&format!(
                                "Cannot hardlink {key}, extracting a separate copy: {e}"
                            ));
                            false
                        }
                        Err(e) => return Err(e.into()),
                    },
                    None => false,
                };
                if !linked {
                    let mut file = atomic_file(&path)?;
                    fsys.data(&inode, &meta, file.as_file_mut(), sink)?;
                    check(
                        file.as_file_mut().stream_position()? == meta.size,
                        "short file",
                    )?;
                    file.as_file().set_len(meta.size)?;
                    file.persist_noclobber(&path).map_err(|e| e.error)?;
                    regular.entry(id).or_insert(path);
                }
                summary.files += 1;
                summary.total_bytes = add(summary.total_bytes, meta.size)?;
            }
            LINK => {
                check((1..=8191).contains(&meta.size), "bad symlink length")?;
                let mut b = Vec::new();
                fsys.data(&inode, &meta, &mut b, sink)?;
                let s = utf8(&b)?;
                check(
                    b.len() as u64 == meta.size && !s.contains(['\0', '\r', '\n']),
                    "bad symlink target",
                )?;
                target = Some(s.to_owned());
                links.push((path, s.to_owned()));
                summary.symlinks += 1;
            }
            _ => sink.warn(&format!("Skipped special inode {key}")),
        }
        if let Some(ctx) = meta.context {
            labels.insert(literal(&format!("/{key}")), ctx);
        }
        let rule = FsConfigEntry {
            path: key.replace(' ', "_"),
            uid: meta.uid,
            gid: meta.gid,
            mode: (meta.mode & 0xfff) as u32,
            capabilities: meta.capabilities,
            symlink_target: target,
        };
        check(
            rules.insert(rule.path.clone(), rule.to_line()).is_none(),
            "fs_config path collision",
        )?;
        if rules.len() % 128 == 0 {
            sink.progress(None, &key);
        }
    }
    // Never traverse a link supplied by the image while populating the tree.
    for (path, target) in links {
        sink.check_canceled()?;
        create_link(&path, &target)?;
    }
    sink.check_canceled()?;
    let mut cfg = String::new();
    for line in rules.values() {
        cfg.push_str(line);
        cfg.push('\n');
    }
    let ctx = labels
        .into_iter()
        .map(|(k, v)| format!("{k} {v}\n"))
        .collect::<String>();
    for (suffix, text) in [
        ("fs_config", cfg),
        ("file_contexts", ctx),
        ("size.txt", size.to_string()),
    ] {
        save(&config.join(format!("{part}_{suffix}")), text.as_bytes())?;
    }
    sink.progress(Some(100.0), "Extracted filesystem");
    Ok(summary)
}
