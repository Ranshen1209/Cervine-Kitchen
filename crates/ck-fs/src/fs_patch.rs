//! Deterministic Android sidecar updates. Existing rules have precedence.
use crate::image::{check, invalid, put32, real_dir, save, u32at, DIR, LINK, REG};
use ck_common::{
    is_host_junk_name, parse_file_contexts, parse_fs_config, to_long_path, CkError, CkResult,
    FsConfigEntry,
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PatchReport {
    pub added: usize,
    pub kept: usize,
    pub duplicates_removed: usize,
}
pub(crate) fn validate_component(s: &str) -> CkResult<()> {
    if s.is_empty()
        || s == "."
        || s == ".."
        || s.len() > 255
        || s.contains(['/', '\\', ':'])
        || s.chars().any(char::is_control)
    {
        return Err(CkError::InvalidPath(s.into()));
    }
    // Verbatim paths preserve DOS device names and trailing dots/spaces.
    #[cfg(windows)]
    if s.contains(['*', '?', '"', '<', '>', '|']) {
        return Err(CkError::InvalidPath(s.into()));
    }
    Ok(())
}
#[test]
fn validate_rejects_unsafe_components() {
    for name in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "c:ads",
        "x\0",
        "\n",
        &"x".repeat(256),
    ] {
        assert!(validate_component(name).is_err());
    }
    #[cfg(windows)]
    for name in ["*", "?", "\"", "<", ">", "|"] {
        assert!(validate_component(name).is_err());
    }
}

pub(crate) fn literal(s: &str) -> String {
    regex::escape(s).replace("\\-", "-").replace(' ', r"\x20")
}
pub(crate) fn load(path: &Path) -> CkResult<String> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        v => Ok(v?),
    }
}
const MARKER: &[u8] = b"!<symlink>";
fn marker(path: &Path) -> CkResult<Option<String>> {
    let mut f = fs::File::open(path)?;
    if f.metadata()?.len() < 10 {
        return Ok(None);
    }
    let mut header = [0; 10];
    f.read_exact(&mut header)?;
    if header != MARKER {
        return Ok(None);
    }
    let mut b = Vec::new();
    f.take(16385).read_to_end(&mut b)?;
    check(
        (6..=16384).contains(&b.len())
            && b.len() % 2 == 0
            && b.starts_with(&[255, 254])
            && b.ends_with(&[0, 0]),
        "malformed Cygwin link",
    )?;
    let chars = b[2..b.len() - 2]
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect::<Vec<_>>();
    let result = String::from_utf16(&chars).map_err(|_| invalid("malformed UTF-16 link"))?;
    check(
        !result.contains(['\0', '\n', '\r']),
        "malformed Cygwin target",
    )?;
    Ok(Some(result))
}
pub(crate) fn create_link(path: &Path, target: &str) -> CkResult<()> {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, path)?;
    #[cfg(windows)]
    {
        use std::{io::Write, os::windows::fs::OpenOptionsExt};
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .attributes(4)
            .open(path)?;
        f.write_all(MARKER)?;
        let raw = std::iter::once(0xfeff)
            .chain(target.encode_utf16())
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        f.write_all(&raw)?;
    }
    Ok(())
}
#[cfg(windows)]
pub fn repair_windows_symlinks(root_dir: &Path) -> CkResult<usize> {
    use std::io::Write;
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    let root_dir = to_long_path(root_dir);
    real_dir(&root_dir)?;
    let mut count = 0;
    for entry in WalkDir::new(root_dir).follow_links(false) {
        let entry = entry.map_err(std::io::Error::from)?;
        let p = entry.path();
        if !entry.file_type().is_file() || marker(p)?.is_none() {
            continue;
        }
        let attrs = fs::symlink_metadata(p)?.file_attributes();
        if attrs & 4 != 0 {
            continue;
        }
        // Replacing one entry leaves other hard links untouched.
        let bytes = fs::read(p)?;
        let parent = p.parent().ok_or_else(|| CkError::InvalidPath(p.into()))?;
        let mut tmp = tempfile::Builder::new()
            .prefix(".ck-link-")
            .make_in(parent, |path| {
                fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .attributes((attrs & !0x80) | 4)
                    .open(path)
            })?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        let tmp = tmp.into_temp_path();
        check(
            fs::symlink_metadata(&tmp)?.file_attributes() & 4 != 0 && fs::read(p)? == bytes,
            "link changed during repair",
        )?;
        fs::rename(&tmp, p)?;
        count += 1;
    }
    Ok(count)
}
#[cfg(not(windows))]
pub fn repair_windows_symlinks(_root_dir: &Path) -> CkResult<usize> {
    Ok(0)
}

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandleEx(
        file: *mut std::ffi::c_void,
        class: i32,
        info: *mut std::ffi::c_void,
        size: u32,
    ) -> i32;
}

#[cfg(windows)]
pub fn ensure_dir_case_sensitive(dir: &Path) -> CkResult<bool> {
    use std::ffi::c_void;
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
    #[link(name = "kernel32")]
    extern "system" {
        fn SetFileInformationByHandle(
            file: *mut c_void,
            class: i32,
            info: *const u32,
            size: u32,
        ) -> i32;
    }
    let dir = to_long_path(dir);
    real_dir(&dir)?;
    let open = |access| {
        fs::OpenOptions::new()
            .access_mode(access)
            .custom_flags(0x02000000 | 0x00200000)
            .open(&dir)
    };
    let Ok(read) = open(0x80) else {
        return Ok(false);
    };
    let mut flags = 0u32;
    // SAFETY: FileCaseSensitiveInfo (23) writes one DWORD to the live buffer.
    if unsafe { GetFileInformationByHandleEx(read.as_raw_handle(), 23, (&raw mut flags).cast(), 4) }
        == 0
    {
        return Ok(false);
    }
    if flags & 1 != 0 {
        return Ok(true);
    }
    let Ok(write) = open(0x100) else {
        return Ok(false);
    };
    flags |= 1;
    // SAFETY: the handle stays open and FILE_CASE_SENSITIVE_INFO is one DWORD.
    Ok(unsafe { SetFileInformationByHandle(write.as_raw_handle(), 23, &flags, 4) } != 0)
}
#[cfg(any(target_os = "macos", test))]
fn alternate_case_missing(stat: std::io::Result<fs::Metadata>) -> bool {
    matches!(stat, Err(e) if e.kind() == ErrorKind::NotFound)
}
#[cfg(any(target_os = "macos", test))]
pub(crate) fn probe_dir_case_sensitive(dir: &Path) -> CkResult<bool> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static PROBE_SEQ: AtomicU64 = AtomicU64::new(0);

    let dir = to_long_path(dir);
    real_dir(&dir)?;
    let pid = std::process::id();
    for _ in 0..16 {
        let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
        let lower = dir.join(format!(".ck-case-probe-{pid}-{seq}-a"));
        let upper = dir.join(format!(".ck-case-probe-{pid}-{seq}-A"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lower)
        {
            Ok(file) => {
                drop(file);
                struct ProbeCleanup(PathBuf);
                impl Drop for ProbeCleanup {
                    fn drop(&mut self) {
                        let _ = fs::remove_file(&self.0);
                    }
                }
                let _cleanup = ProbeCleanup(lower);
                return Ok(alternate_case_missing(fs::symlink_metadata(&upper)));
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return Ok(false),
        }
    }
    Ok(false)
}

#[cfg(target_os = "macos")]
pub fn ensure_dir_case_sensitive(dir: &Path) -> CkResult<bool> {
    probe_dir_case_sensitive(dir)
}

#[cfg(all(not(windows), not(target_os = "macos")))]
pub fn ensure_dir_case_sensitive(dir: &Path) -> CkResult<bool> {
    real_dir(dir)?;
    Ok(true)
}

pub(crate) struct Source {
    pub key: String,
    pub path: PathBuf,
    pub dir: bool,
    pub link: Option<String>,
}
impl Source {
    pub fn kind(&self) -> u16 {
        if self.dir {
            DIR
        } else if self.link.is_some() {
            LINK
        } else {
            REG
        }
    }

    pub fn default_rule(&self) -> FsConfigEntry {
        let bin = self
            .key
            .split('/')
            .skip(1)
            .any(|n| matches!(n, "bin" | "xbin"))
            && self.link.is_none();
        FsConfigEntry {
            path: self.key.replace(' ', "_"),
            uid: 0,
            gid: if bin { 2000 } else { 0 },
            mode: if bin || self.dir { 0o755 } else { 0o644 },
            capabilities: None,
            symlink_target: self.link.clone(),
        }
    }
}
pub(crate) fn scan(
    root: &Path,
    part: &str,
    mut cancel: impl FnMut() -> CkResult<()>,
) -> CkResult<Vec<Source>> {
    validate_component(part)?;
    let root_long = to_long_path(root);
    real_dir(&root_long)?;
    let mut result = Vec::new();
    let mut keys = HashSet::new();
    for ent in WalkDir::new(&root_long)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !is_host_junk_name(&e.file_name().to_string_lossy()))
    {
        cancel()?;
        let ent = ent.map_err(std::io::Error::from)?;
        let path = ent.path();
        let mut key = part.to_owned();
        for c in path
            .strip_prefix(&root_long)
            .map_err(|_| CkError::InvalidPath(path.into()))?
            .iter()
        {
            let s = c
                .to_str()
                .ok_or_else(|| CkError::InvalidPath(path.into()))?;
            validate_component(s)?;
            key.push('/');
            key.push_str(s);
        }
        if !keys.insert(key.replace(' ', "_")) {
            return Err(invalid(&format!("fs_config path collision at {key}")));
        }
        let ft = ent.file_type();
        let link = if ft.is_symlink() {
            let v = fs::read_link(path)?
                .into_os_string()
                .into_string()
                .map_err(|_| CkError::InvalidPath(path.into()))?;
            check(!v.contains(['\r', '\n']), "invalid link")?;
            Some(v)
        } else if ft.is_file() {
            marker(path)?
        } else {
            check(ft.is_dir(), "unsupported source file type")?;
            real_dir(path)?;
            None
        };
        result.push(Source {
            key,
            path: ent.into_path(),
            dir: ft.is_dir(),
            link,
        });
    }
    Ok(result)
}

#[cfg(unix)]
fn host_identity(path: &Path) -> CkResult<Option<[u64; 3]>> {
    use std::os::unix::fs::MetadataExt;
    let m = fs::symlink_metadata(path)?;
    Ok((m.is_file() && m.nlink() > 1).then_some([m.dev(), m.ino(), 0]))
}

#[cfg(windows)]
fn host_identity(path: &Path) -> CkResult<Option<[u64; 3]>> {
    use std::os::windows::io::AsRawHandle;
    let file = fs::File::open(path)?;
    let mut id = [0u64; 3];
    // SAFETY: FileIdInfo (18) writes a volume serial and 128-bit file ID.
    // The handle and the aligned 24-byte buffer live through the call.
    if unsafe { GetFileInformationByHandleEx(file.as_raw_handle(), 18, id.as_mut_ptr().cast(), 24) }
        == 0
    {
        let err = std::io::Error::last_os_error();
        // Some volumes do not implement FileIdInfo. Never merge on an
        // unknown identity or silently swallow a genuine I/O error.
        return match err.raw_os_error() {
            Some(1 | 50 | 87) => Ok(None),
            _ => Err(err.into()),
        };
    }
    Ok((id[1] != 0 || id[2] != 0).then_some(id))
}

#[cfg(not(any(unix, windows)))]
fn host_identity(_: &Path) -> CkResult<Option<[u64; 3]>> {
    Ok(None)
}

/// Only regular files share inode records. Count names in this tree, never
/// the host link count, which may include links outside the partition.
#[derive(Default)]
pub(crate) struct Hardlinks(HashMap<[u64; 3], usize>);

impl Hardlinks {
    pub fn index(&mut self, s: &Source, next: usize) -> CkResult<usize> {
        if s.kind() == REG {
            if let Some(id) = host_identity(&s.path)? {
                return Ok(*self.0.entry(id).or_insert(next));
            }
        }
        Ok(next)
    }
}
fn existing(path: &Path, contexts: bool) -> CkResult<(String, HashSet<String>, PatchReport)> {
    let (mut report, mut body, mut seen) = (PatchReport::default(), String::new(), HashSet::new());
    for line in load(path)?.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if !line.starts_with('#') {
            let mut tokens = line.split_whitespace();
            let mut key = tokens.next().unwrap_or_default().to_owned();
            if contexts {
                if let Some(kind) = tokens.next().filter(|s| s.starts_with('-')) {
                    key.push(' ');
                    key.push_str(kind);
                }
            }
            if !seen.insert(key) {
                report.duplicates_removed += 1;
                continue;
            }
            report.kept += 1;
        }
        body.push_str(line);
        body.push('\n');
    }
    Ok((body, seen, report))
}
pub fn patch_fs_config(
    root_dir: &Path,
    fs_config_path: &Path,
    partition_name: &str,
) -> CkResult<PatchReport> {
    let fs_config_path = to_long_path(fs_config_path);
    let (mut body, mut seen, mut report) = existing(&fs_config_path, false)?;
    for src in scan(root_dir, partition_name, || Ok(()))? {
        let entry = src.default_rule();
        if seen.insert(entry.path.clone()) {
            body.push_str(&entry.to_line());
            body.push('\n');
            report.added += 1;
        }
    }
    save(&fs_config_path, body.as_bytes())?;
    Ok(report)
}

#[derive(Clone)]
struct Label {
    kind: Option<u16>,
    context: String,
}
impl Label {
    fn matches(&self, kind: u16) -> bool {
        self.kind.is_none_or(|k| k == kind)
    }
}

pub(crate) struct Labels {
    exact: HashMap<String, Vec<Label>>,
    patterns: Vec<(Regex, Label)>,
}
impl Labels {
    pub fn new(text: &str) -> Self {
        let mut exact = HashMap::<String, Vec<Label>>::new();
        let mut patterns = Vec::new();
        for entry in parse_file_contexts(text) {
            let key = entry.regex_path;
            if entry.context.starts_with('-') {
                continue;
            }
            let kind = match entry.file_type.as_deref() {
                None => None,
                Some("--") => Some(REG),
                Some("-d") => Some(DIR),
                Some("-l") => Some(LINK),
                Some("-c") => Some(0x2000),
                Some("-b") => Some(0x6000),
                Some("-p") => Some(0x1000),
                Some("-s") => Some(0xc000),
                Some(_) => continue,
            };
            let label = Label {
                kind,
                context: entry.context,
            };
            // Avoid compiling hundreds of thousands of literal rules.
            let mut escaped = false;
            let pattern = key.chars().any(|c| {
                if escaped {
                    escaped = false;
                    false
                } else if c == '\\' {
                    escaped = true;
                    false
                } else {
                    ".*?[(|^$+{".contains(c)
                }
            });
            if pattern {
                if let Ok(re) = Regex::new(&format!("^(?:{key})$")) {
                    patterns.push((key.len(), re, label.clone()));
                }
            }
            let rules = exact.entry(key).or_default();
            if !rules.iter().any(|r| r.kind == kind) {
                rules.push(label);
                rules.sort_by_key(|r| r.kind.is_none());
            }
        }
        patterns.sort_by_key(|p| (std::cmp::Reverse(p.0), p.2.kind.is_none()));
        Self {
            exact,
            patterns: patterns.into_iter().map(|(_, r, v)| (r, v)).collect(),
        }
    }
    fn exact_label(&self, key: &str, kind: u16) -> Option<&Label> {
        self.exact.get(key)?.iter().find(|r| r.matches(kind))
    }
    pub fn lookup(&self, path: &str, kind: u16) -> Option<&str> {
        self.exact_label(&literal(path), kind)
            .or_else(|| self.exact_label(path, kind))
            .or_else(|| {
                self.patterns
                    .iter()
                    .find(|(re, label)| label.matches(kind) && re.is_match(path))
                    .map(|(_, v)| v)
            })
            .map(|label| label.context.as_str())
    }
}
pub fn patch_file_contexts(
    root_dir: &Path,
    contexts_path: &Path,
    partition_name: &str,
    extra_rules: Option<&HashMap<String, String>>,
) -> CkResult<PatchReport> {
    let contexts_path = to_long_path(contexts_path);
    let (mut body, mut seen, mut report) = existing(&contexts_path, true)?;
    let labels = Labels::new(&body);
    let mut extra = Vec::new();
    for (k, v) in extra_rules.into_iter().flatten() {
        check(
            !v.is_empty() && !v.contains(char::is_whitespace),
            "invalid extra label",
        )?;
        let re = Regex::new(k).map_err(|e| CkError::InvalidArgument(e.to_string()))?;
        extra.push((k, re, v));
    }
    extra.sort_by_key(|(k, _, _)| (std::cmp::Reverse(k.len()), *k));
    let mut siblings: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    for (key, rules) in &labels.exact {
        // A type-specific label must not leak into another kind by inference.
        if let (Some((parent, _)), Some(rule)) = (
            key.rsplit_once('/'),
            rules.iter().find(|r| r.kind.is_none()),
        ) {
            *siblings
                .entry(parent)
                .or_default()
                .entry(&rule.context)
                .or_default() += 1;
        }
    }
    let mut inferred = HashMap::new();
    for src in scan(root_dir, partition_name, || Ok(()))? {
        let path = format!("/{}", src.key);
        let escaped = literal(&path);
        let kind = src.kind();
        if labels.exact_label(&escaped, kind).is_some()
            || labels.exact_label(&path, kind).is_some()
            || seen.contains(&path)
            || !seen.insert(escaped.clone())
        {
            continue;
        }
        let parent = path.rsplit_once('/').map_or("", |p| p.0);
        let ctx = extra
            .iter()
            .find(|(_, r, _)| r.is_match(&path))
            .map(|(_, _, v)| v.as_str())
            .or_else(|| labels.lookup(&path, kind))
            .or_else(|| {
                siblings
                    .get(literal(parent).as_str())
                    .and_then(|v| v.iter().max_by_key(|(_, n)| *n).map(|(k, _)| *k))
            })
            .or_else(|| labels.lookup(parent, DIR))
            .or_else(|| inferred.get(parent).map(String::as_str))
            .or_else(|| labels.lookup("/", DIR))
            .unwrap_or("u:object_r:system_file:s0");
        body.push_str(&format!("{escaped} {ctx}\n"));
        if src.dir {
            inferred.insert(path, ctx.to_owned());
        }
        report.added += 1;
    }
    save(&contexts_path, body.as_bytes())?;
    Ok(report)
}

pub(crate) struct PackConfig {
    rules: HashMap<String, FsConfigEntry>,
    labels: Labels,
}
impl PackConfig {
    pub fn load(config_dir: &Path, partition_name: &str) -> CkResult<Self> {
        let config_dir = to_long_path(config_dir);
        let cfg = load(&config_dir.join(format!("{partition_name}_fs_config")))?;
        let labels = Labels::new(&load(
            &config_dir.join(format!("{partition_name}_file_contexts")),
        )?);
        let mut rules = HashMap::new();
        for rule in parse_fs_config(&cfg) {
            rules
                .entry(rule.path.trim_start_matches('/').to_owned())
                .or_insert(rule);
        }
        Ok(Self { rules, labels })
    }
    pub fn has_rule(&self, key: &str) -> bool {
        self.rules.contains_key(key)
    }
    pub fn rule(&self, s: &Source, root: bool) -> (FsConfigEntry, Option<&str>) {
        let rule = self
            .rules
            .get(&s.key.replace(' ', "_"))
            .or_else(|| if root { self.rules.get("") } else { None })
            .cloned()
            .unwrap_or_else(|| s.default_rule());
        let label = self
            .labels
            .lookup(&format!("/{}", s.key), s.kind())
            .or_else(|| {
                if root {
                    self.labels.lookup("/", DIR)
                } else {
                    None
                }
            });
        (rule, label)
    }
}
fn validate_capability(value: &[u8]) -> CkResult<()> {
    let revision = match value.len() {
        12 => 1,
        20 => 2,
        24 => 3,
        _ => return Err(invalid("invalid capability size")),
    };
    check(
        u32at(value, 0) & !1 == revision << 24,
        "invalid capability revision or flags",
    )
}

// Keep the Android mask syntax whenever it represents every field exactly.
// Otherwise one whitespace-free token preserves the complete Linux xattr.
pub(crate) fn capability_token(value: &[u8]) -> CkResult<String> {
    use std::fmt::Write;
    validate_capability(value)?;
    if u32at(value, 0) == 0x02000001 && u32at(value, 8) == 0 && u32at(value, 16) == 0 {
        let mask = (u64::from(u32at(value, 12)) << 32) | u64::from(u32at(value, 4));
        return Ok(format!("capabilities=0x{mask:x}"));
    }
    let mut token = String::from("capabilities=raw:");
    for byte in value {
        write!(token, "{byte:02x}").map_err(|_| invalid("capability encoding failed"))?;
    }
    Ok(token)
}

fn capability_value(token: &str) -> CkResult<Vec<u8>> {
    let s = token.strip_prefix("capabilities=").unwrap_or(token);
    if let Some(raw) = s.strip_prefix("raw:") {
        check(
            matches!(raw.len(), 24 | 40 | 48) && raw.is_ascii(),
            "bad raw capability length",
        )?;
        let value = (0..raw.len())
            .step_by(2)
            .map(|i| {
                u8::from_str_radix(&raw[i..i + 2], 16)
                    .map_err(|_| invalid("bad raw capability hex"))
            })
            .collect::<CkResult<Vec<_>>>()?;
        validate_capability(&value)?;
        return Ok(value);
    }
    let mask = if let Some(hex) = s.strip_prefix("0x") {
        u64::from_str_radix(hex, 16)
    } else {
        s.parse()
    }
    .map_err(|_| invalid("invalid capabilities mask"))?;
    let mut value = vec![0; 20];
    put32(&mut value, 0, 0x02000001);
    put32(&mut value, 4, mask as u32);
    put32(&mut value, 12, (mask >> 32) as u32);
    Ok(value)
}

pub(crate) type SecurityAttr = (&'static [u8], Vec<u8>);
pub(crate) fn security_attrs(
    rule: &FsConfigEntry,
    label: Option<&str>,
) -> CkResult<Vec<SecurityAttr>> {
    let mut values = Vec::new();
    if let Some(s) = rule.capabilities.as_deref() {
        values.push((b"capability".as_slice(), capability_value(s)?));
    }
    if let Some(label) = label {
        check(!label.contains('\0'), "bad SELinux label")?;
        values.push((b"selinux".as_slice(), format!("{label}\0").into_bytes()));
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        extract_erofs, extract_ext4, pack_erofs_builtin, pack_ext4_builtin, ErofsPackOptions,
        Ext4PackOptions,
    };
    use ck_common::{CancelToken, LogLevel, NoopSink, ProgressSink};
    use std::sync::Mutex;
    use tempfile::TempDir;

    struct CaptureSink {
        token: CancelToken,
        warnings: Mutex<Vec<String>>,
    }

    impl CaptureSink {
        fn new() -> Self {
            Self {
                token: CancelToken::new(),
                warnings: Mutex::new(Vec::new()),
            }
        }
    }

    impl ProgressSink for CaptureSink {
        fn log(&self, level: LogLevel, message: &str) {
            if level == LogLevel::Warn {
                self.warnings.lock().unwrap().push(message.to_string());
            }
        }

        fn progress(&self, _percent: Option<f32>, _message: &str) {}

        fn cancel_token(&self) -> &CancelToken {
            &self.token
        }
    }

    #[test]
    fn only_missing_alternate_case_proves_case_sensitivity() {
        let dir = TempDir::new().unwrap();
        assert!(!alternate_case_missing(fs::symlink_metadata(dir.path())));
        assert!(alternate_case_missing(Err(ErrorKind::NotFound.into())));
        for kind in [
            ErrorKind::PermissionDenied,
            ErrorKind::ReadOnlyFilesystem,
            ErrorKind::Other,
        ] {
            assert!(!alternate_case_missing(Err(kind.into())));
        }
    }

    #[test]
    fn typed_labels_match_only_the_requested_inode_type() {
        let path = "/system/bin/app";
        let labels = Labels::new("/system/bin/app -- u:object_r:app_exec:s0");
        assert_eq!(labels.lookup(path, REG), Some("u:object_r:app_exec:s0"));
        assert_eq!(labels.lookup(path, DIR), None);
        assert_eq!(labels.lookup(path, LINK), None);
        for (kind, flag) in [
            (DIR, "-d"),
            (LINK, "-l"),
            (REG, "--"),
            (0x2000, "-c"),
            (0x6000, "-b"),
            (0x1000, "-p"),
            (0xc000, "-s"),
        ] {
            let labels = Labels::new(&format!(
                "/system/bin/.* generic\n/system/bin/.* {flag} typed"
            ));
            assert_eq!(labels.lookup(path, kind), Some("typed"));
            assert_eq!(
                labels.lookup(path, if kind == DIR { REG } else { DIR }),
                Some("generic")
            );
        }
    }

    #[test]
    fn normalized_keys_must_be_unique_before_patching() -> CkResult<()> {
        let temp = TempDir::new()?;
        let src = temp.path().join("src");
        fs::create_dir(&src)?;
        fs::write(src.join("a b"), "one")?;
        fs::write(src.join("a_b"), "two")?;
        let config = temp.path().join("system_fs_config");
        fs::write(&config, "unchanged")?;
        assert!(matches!(patch_fs_config(&src, &config, "system"),
            Err(CkError::InvalidFormat { detail, .. }) if detail.contains("collision")));
        assert_eq!(fs::read(&config)?, b"unchanged");
        Ok(())
    }

    #[test]
    fn malformed_raw_capabilities_are_rejected() {
        for token in [
            "raw:01",
            "raw:0000000301000000020000000000000000000000",
            "raw:00000002010000000200000000000000000000gg",
        ] {
            assert!(capability_value(token).is_err());
        }
    }

    #[test]
    fn scan_patch_and_pack_skip_host_junk_but_preserve_normal_dotfiles() {
        let tmp = TempDir::new().unwrap();
        let src = tmp.path().join("part");
        let cfg = tmp.path().join("cfg");
        fs::create_dir_all(src.join("etc")).unwrap();
        fs::create_dir_all(src.join("__MACOSX/etc")).unwrap();
        fs::create_dir_all(&cfg).unwrap();

        fs::write(src.join(".keep"), b"keep-root").unwrap();
        fs::write(src.join("etc/.keep"), b"keep-etc").unwrap();
        fs::write(src.join("etc/hello.txt"), b"hello").unwrap();

        // Host OS junk files & directories that must be filtered out
        fs::write(src.join(".DS_Store"), b"mac-ds").unwrap();
        fs::write(src.join("._hello.txt"), b"mac-ad").unwrap();
        fs::write(src.join("etc/.DS_Store"), b"mac-ds2").unwrap();
        fs::write(src.join("etc/._keep"), b"mac-ad2").unwrap();
        fs::write(src.join("__MACOSX/etc/hello.txt"), b"mac-fork").unwrap();
        fs::write(src.join("Thumbs.db"), b"win-thumb").unwrap();
        fs::write(src.join("etc/desktop.ini"), b"win-ini").unwrap();

        let scanned = scan(&src, "vendor", || Ok(())).unwrap();
        let keys: Vec<&str> = scanned.iter().map(|s| s.key.as_str()).collect();
        assert!(keys.contains(&"vendor/.keep"), "keys={keys:?}");
        assert!(keys.contains(&"vendor/etc/.keep"), "keys={keys:?}");
        assert!(keys.contains(&"vendor/etc/hello.txt"), "keys={keys:?}");
        for forbidden in [
            ".DS_Store",
            "._hello.txt",
            "._keep",
            "__MACOSX",
            "Thumbs.db",
            "desktop.ini",
        ] {
            assert!(
                !keys.iter().any(|k| k.contains(forbidden)),
                "junk leaked into scan: {forbidden} in {keys:?}"
            );
        }

        // Verify patch_fs_config and patch_file_contexts also exclude host junk
        let fs_cfg_path = cfg.join("vendor_fs_config");
        let fc_cfg_path = cfg.join("vendor_file_contexts");
        patch_fs_config(&src, &fs_cfg_path, "vendor").unwrap();
        patch_file_contexts(&src, &fc_cfg_path, "vendor", None).unwrap();
        let fs_cfg = fs::read_to_string(&fs_cfg_path).unwrap();
        let fc_cfg = fs::read_to_string(&fc_cfg_path).unwrap();
        assert!(fs_cfg.contains("vendor/.keep"));
        assert!(fs_cfg.contains("vendor/etc/.keep"));
        assert!(fc_cfg.contains("/vendor/\\.keep"));
        for forbidden in [
            ".DS_Store",
            "._hello",
            "__MACOSX",
            "Thumbs.db",
            "desktop.ini",
        ] {
            assert!(
                !fs_cfg.contains(forbidden),
                "junk in fs_config: {forbidden}"
            );
            assert!(
                !fc_cfg.contains(forbidden),
                "junk in file_contexts: {forbidden}"
            );
        }

        // Verify builtin EROFS and EXT4 packers skip host junk and preserve .keep
        let sink = NoopSink::new();
        let erofs_img = tmp.path().join("vendor.erofs.img");
        pack_erofs_builtin(
            &src,
            &erofs_img,
            &cfg,
            "vendor",
            &ErofsPackOptions::default(),
            &sink,
        )
        .unwrap();
        let erofs_out = tmp.path().join("erofs_out");
        extract_erofs(
            &erofs_img,
            &erofs_out,
            &tmp.path().join("ecfg"),
            "vendor",
            &sink,
        )
        .unwrap();
        assert!(erofs_out.join(".keep").is_file());
        assert!(erofs_out.join("etc/.keep").is_file());
        assert!(!erofs_out.join(".DS_Store").exists());
        assert!(!erofs_out.join("._hello.txt").exists());
        assert!(!erofs_out.join("__MACOSX").exists());
        assert!(!erofs_out.join("Thumbs.db").exists());
        assert!(!erofs_out.join("etc/desktop.ini").exists());

        let ext4_img = tmp.path().join("vendor.ext4.img");
        pack_ext4_builtin(
            &src,
            &ext4_img,
            &cfg,
            "vendor",
            &Ext4PackOptions::default(),
            &sink,
        )
        .unwrap();
        let ext4_out = tmp.path().join("ext4_out");
        extract_ext4(
            &ext4_img,
            &ext4_out,
            &tmp.path().join("xcfg"),
            "vendor",
            &sink,
        )
        .unwrap();
        assert!(ext4_out.join(".keep").is_file());
        assert!(ext4_out.join("etc/.keep").is_file());
        assert!(!ext4_out.join(".DS_Store").exists());
        assert!(!ext4_out.join("._hello.txt").exists());
        assert!(!ext4_out.join("__MACOSX").exists());
        assert!(!ext4_out.join("Thumbs.db").exists());
        assert!(!ext4_out.join("etc/desktop.ini").exists());
    }

    #[test]
    fn case_sensitivity_probe_leaves_no_residue_and_matches_host_semantics() {
        let tmp = TempDir::new().unwrap();
        let probed = probe_dir_case_sensitive(tmp.path()).unwrap();
        // Ensure zero probe files were left behind
        let leftover: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .filter_map(Result::ok)
            .collect();
        assert!(leftover.is_empty(), "leftover probe files: {leftover:?}");

        // Verify extract emits warning at most once when root is case-insensitive
        let src = tmp.path().join("src");
        let cfg = tmp.path().join("cfg");
        fs::create_dir_all(&src).unwrap();
        fs::create_dir_all(&cfg).unwrap();
        fs::write(src.join("a.txt"), b"abc").unwrap();
        let img = tmp.path().join("tiny.erofs.img");
        pack_erofs_builtin(
            &src,
            &img,
            &cfg,
            "tiny",
            &ErofsPackOptions::default(),
            &NoopSink::new(),
        )
        .unwrap();

        let cap = CaptureSink::new();
        let out = tmp.path().join("out");
        extract_erofs(&img, &out, &tmp.path().join("ocfg"), "tiny", &cap).unwrap();
        let warnings = cap.warnings.lock().unwrap();
        assert!(
            warnings.len() <= 1,
            "expected at most one root warning: {warnings:?}"
        );
        if cfg!(target_os = "macos") && !probed {
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].contains("APFS"));
        }
    }
}
