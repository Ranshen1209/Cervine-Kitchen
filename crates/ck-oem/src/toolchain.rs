use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ck_common::{align_up, ensure_parent_dir, CkError, CkResult, LogLevel, ProgressSink};
use serde::{Deserialize, Serialize};

const BUILTIN_ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
const PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
const PROBE_MAX_READ_BYTES: u64 = 8 * 1024;
const PROBE_MAX_VERSION_CHARS: usize = 48;

pub const BUILTIN_ENGINES: &[&str] = &[
    // Android Sparse 编解码与分段合并
    "sparse",
    // liblp 动态分区解包与打包
    "super/lpmake",
    // OTA payload.bin 多线程提取
    "payload",
    // SDAT 与 Brotli 块差分转换
    "sdat/blockimgdiff",
    // EXT2/3/4 读取、提取、扩缩容与内置打包
    "ext4",
    // EROFS 读取、提取与压缩打包
    "erofs",
    // F2FS 文件系统读取与提取
    "f2fs-extract",
    // Boot/VendorBoot、CPIO 与 DTBO 编解码
    "boot/cpio/dtbo",
    // 小米 Logo、GuoKe 与 Splash 编解码
    "logo/splash",
    // APK AXML/ARSC 与图标扫描
    "apk-scanner",
    // 华为/展锐/LG/Nokia/全志/晶晨/瑞芯微 RKFW/MPK
    "oem-containers",
    // Brotli/Zstd/LZ4/XZ/Gzip/Bzip2 流式编解码
    "compression",
    // fstab、vbmeta、SELinux 规则与字节换算
    "rom-utils",
];

pub const EXTERNAL_TOOLS: &[&str] = &[
    // 可选外部 EROFS 高级参数打包器
    "mkfs.erofs",
    // 可选外部 EXT4 创建器
    "mke2fs",
    // 可选外部 EXT4 Android 元数据写入器
    "e2fsdroid",
    // 可选外部 F2FS 文件系统创建器
    "mkfs.f2fs",
    // 可选外部 F2FS Android 元数据写入器
    "sload.f2fs",
    // 可选外部设备树 DTS 编译器
    "dtc",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolStatus {
    pub name: String,
    pub available: bool,
    pub builtin: bool,
    pub path: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ToolchainManager {
    external_tools_dir: Option<PathBuf>,
}

impl ToolchainManager {
    pub fn new(external_tools_dir: Option<PathBuf>) -> Self {
        Self { external_tools_dir }
    }

    pub fn with_dir(dir: impl Into<PathBuf>) -> Self {
        Self {
            external_tools_dir: Some(dir.into()),
        }
    }

    pub fn external_tools_dir(&self) -> Option<&Path> {
        self.external_tools_dir.as_deref()
    }

    pub fn set_external_tools_dir(&mut self, dir: Option<PathBuf>) {
        self.external_tools_dir = dir;
    }

    /// Searches for an external native binary across:
    /// 1. `external_tools_dir` (direct and `<OS>/<Arch>` subdirectories)
    /// 2. Current executable sibling `bin/<OS>/<Arch>/`
    /// 3. System `PATH`
    pub fn find_tool(&self, tool_name: &str) -> Option<PathBuf> {
        let direct = Path::new(tool_name);
        if direct.is_absolute() && direct.is_file() {
            return Some(direct.to_path_buf());
        }

        let candidates = tool_file_candidates(tool_name);

        // 1. User-configured external tools directory
        if let Some(base) = &self.external_tools_dir {
            for dir in platform_search_dirs(base) {
                for cand in &candidates {
                    let p = dir.join(cand);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }

        // 2. Sibling `bin/<OS>/<Arch>/` next to current executable
        if let Ok(exe) = env::current_exe() {
            if let Some(exe_dir) = exe.parent() {
                let bin_dir = exe_dir.join("bin");
                for dir in platform_search_dirs(&bin_dir) {
                    for cand in &candidates {
                        let p = dir.join(cand);
                        if p.is_file() {
                            return Some(p);
                        }
                    }
                }
            }
        }

        // 3. System PATH (skipped on Android where unprivileged apps cannot execute
        // /system/bin/* binaries and stat probes emit noisy SELinux avc denials).
        #[cfg(not(target_os = "android"))]
        if let Some(path_var) = env::var_os("PATH") {
            for dir in env::split_paths(&path_var) {
                for cand in &candidates {
                    let p = dir.join(cand);
                    if p.is_file() {
                        return Some(p);
                    }
                }
            }
        }

        None
    }

    /// Returns statuses for all built-in pure-Rust engines and optional external native tools.
    pub fn list_tools(&self) -> Vec<ToolStatus> {
        let mut list = Vec::with_capacity(BUILTIN_ENGINES.len() + EXTERNAL_TOOLS.len());

        for &name in BUILTIN_ENGINES {
            list.push(ToolStatus {
                name: name.to_string(),
                available: true,
                builtin: true,
                path: None,
                version: Some(BUILTIN_ENGINE_VERSION.to_string()),
            });
        }

        for &name in EXTERNAL_TOOLS {
            let found = self.find_tool(name);
            let version = found.as_deref().and_then(probe_version);
            list.push(ToolStatus {
                name: name.to_string(),
                available: found.is_some(),
                builtin: false,
                path: found.map(|p| p.display().to_string()),
                version,
            });
        }

        list
    }

    /// Runs an external tool without spawning a Windows console window, streaming stdout and stderr
    /// line-by-line to `sink` and terminating cleanly if `sink.cancel_token()` is triggered.
    pub fn run_tool(
        &self,
        tool_name: &str,
        args: &[String],
        work_dir: Option<&Path>,
        sink: &dyn ProgressSink,
    ) -> CkResult<i32> {
        sink.check_canceled()?;

        let bin_path = self
            .find_tool(tool_name)
            .ok_or_else(|| CkError::NotFound(format!("external tool '{tool_name}' not found")))?;

        sink.info(&format!(
            "Running {} {}",
            bin_path.display(),
            args.join(" ")
        ));

        let mut cmd = Command::new(&bin_path);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if let Some(dir) = work_dir {
            cmd.current_dir(dir);
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| CkError::ExternalTool {
            tool: tool_name.to_string(),
            code: None,
            detail: format!("failed to spawn '{}': {e}", bin_path.display()),
        })?;

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let result: CkResult<i32> = thread::scope(|scope| {
            if let Some(out) = stdout {
                scope.spawn(move || {
                    let reader = BufReader::new(out);
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed = line.trim_end();
                        if !trimmed.is_empty() {
                            sink.log(LogLevel::Info, trimmed);
                        }
                    }
                });
            }

            if let Some(err) = stderr {
                scope.spawn(move || {
                    let reader = BufReader::new(err);
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed = line.trim_end();
                        if !trimmed.is_empty() {
                            sink.log(LogLevel::Warn, trimmed);
                        }
                    }
                });
            }

            loop {
                if sink.cancel_token().is_canceled() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(CkError::Canceled);
                }

                match child.try_wait() {
                    Ok(Some(status)) => {
                        return Ok(status.code().unwrap_or(-1));
                    }
                    Ok(None) => {
                        thread::sleep(Duration::from_millis(25));
                    }
                    Err(e) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return Err(CkError::ExternalTool {
                            tool: tool_name.to_string(),
                            code: None,
                            detail: format!("wait failed: {e}"),
                        });
                    }
                }
            }
        });

        result
    }

    /// Packs a directory into an EROFS image using external `mkfs.erofs`.
    #[allow(clippy::too_many_arguments)]
    pub fn run_mkfs_erofs(
        &self,
        src_dir: &Path,
        out_img: &Path,
        mount_point: &str,
        compression: Option<&str>,
        fs_config: Option<&Path>,
        file_contexts: Option<&Path>,
        timestamp: Option<u64>,
        legacy_compress: bool,
        sink: &dyn ProgressSink,
    ) -> CkResult<i32> {
        ensure_parent_dir(out_img)?;
        let ts = timestamp.unwrap_or_else(current_unix_secs);
        let mut args: Vec<String> = Vec::new();
        if legacy_compress {
            args.push("-E".to_string());
            args.push("legacy-compress".to_string());
        }
        if let Some(comp) = compression {
            if !comp.is_empty() && !comp.eq_ignore_ascii_case("none") {
                args.push(format!("-z{comp}"));
            }
        }
        args.push("-T".to_string());
        args.push(ts.to_string());
        args.push(format!(
            "--mount-point={}",
            normalize_mount_point(mount_point)
        ));
        if let Some(cfg) = fs_config {
            args.push(format!("--fs-config-file={}", cfg.display()));
        }
        if let Some(ctx) = file_contexts {
            args.push(format!("--file-contexts={}", ctx.display()));
        }
        args.push(out_img.display().to_string());
        args.push(src_dir.display().to_string());

        self.run_tool("mkfs.erofs", &args, None, sink)
    }

    /// Extracts an EROFS image using external `extract.erofs`.
    pub fn run_extract_erofs(
        &self,
        img: &Path,
        out_dir: &Path,
        sink: &dyn ProgressSink,
    ) -> CkResult<i32> {
        fs::create_dir_all(out_dir)?;
        let args = vec![
            "-i".to_string(),
            img.display().to_string(),
            "-o".to_string(),
            out_dir.display().to_string(),
            "-x".to_string(),
        ];
        self.run_tool("extract.erofs", &args, None, sink)
    }

    /// Builds an ext4 image via `mke2fs` followed by `e2fsdroid`.
    #[allow(clippy::too_many_arguments)]
    pub fn run_mke2fs_e2fsdroid(
        &self,
        src_dir: &Path,
        out_img: &Path,
        label: &str,
        mount_point: &str,
        size_bytes: u64,
        fs_config: Option<&Path>,
        file_contexts: Option<&Path>,
        timestamp: Option<u64>,
        sink: &dyn ProgressSink,
    ) -> CkResult<i32> {
        ensure_parent_dir(out_img)?;
        let ts = timestamp.unwrap_or_else(current_unix_secs);
        let blocks_4k = align_up(size_bytes.max(4096), 4096) / 4096;
        let mp = normalize_mount_point(mount_point);

        let mke2fs_args = vec![
            "-O".to_string(),
            "^has_journal,^metadata_csum,extent,huge_file,^flex_bg,^64bit,uninit_bg,dir_nlink,extra_isize".to_string(),
            "-L".to_string(),
            label.to_string(),
            "-I".to_string(),
            "256".to_string(),
            "-M".to_string(),
            mp.clone(),
            "-m".to_string(),
            "0".to_string(),
            "-t".to_string(),
            "ext4".to_string(),
            "-b".to_string(),
            "4096".to_string(),
            out_img.display().to_string(),
            blocks_4k.to_string(),
        ];

        let code = self.run_tool("mke2fs", &mke2fs_args, None, sink)?;
        if code != 0 {
            return Ok(code);
        }

        let mut e2fs_args = vec!["-e".to_string(), "-T".to_string(), ts.to_string()];
        if let Some(ctx) = file_contexts {
            e2fs_args.push("-S".to_string());
            e2fs_args.push(ctx.display().to_string());
        }
        if let Some(cfg) = fs_config {
            e2fs_args.push("-C".to_string());
            e2fs_args.push(cfg.display().to_string());
        }
        e2fs_args.push("-a".to_string());
        e2fs_args.push(mp);
        e2fs_args.push("-f".to_string());
        e2fs_args.push(src_dir.display().to_string());
        e2fs_args.push(out_img.display().to_string());

        self.run_tool("e2fsdroid", &e2fs_args, None, sink)
    }

    /// Builds an ext4 image using external `make_ext4fs`.
    #[allow(clippy::too_many_arguments)]
    pub fn run_make_ext4fs(
        &self,
        src_dir: &Path,
        out_img: &Path,
        label: &str,
        mount_point: &str,
        size_bytes: u64,
        sparse: bool,
        fs_config: Option<&Path>,
        file_contexts: Option<&Path>,
        timestamp: Option<u64>,
        sink: &dyn ProgressSink,
    ) -> CkResult<i32> {
        ensure_parent_dir(out_img)?;
        let ts = timestamp.unwrap_or_else(current_unix_secs);
        let aligned_size = align_up(size_bytes.max(4096), 4096);
        let mp = normalize_mount_point(mount_point);

        let mut args = vec!["-J".to_string(), "-T".to_string(), ts.to_string()];
        if sparse {
            args.push("-s".to_string());
        }
        if let Some(ctx) = file_contexts {
            args.push("-S".to_string());
            args.push(ctx.display().to_string());
        }
        args.push("-l".to_string());
        args.push(aligned_size.to_string());
        if let Some(cfg) = fs_config {
            args.push("-C".to_string());
            args.push(cfg.display().to_string());
        }
        args.push("-L".to_string());
        args.push(label.to_string());
        args.push("-a".to_string());
        args.push(mp);
        args.push(out_img.display().to_string());
        args.push(src_dir.display().to_string());

        self.run_tool("make_ext4fs", &args, None, sink)
    }

    /// Builds an F2FS image via `mkfs.f2fs` followed by `sload.f2fs`.
    #[allow(clippy::too_many_arguments)]
    pub fn run_make_f2fs(
        &self,
        src_dir: &Path,
        out_img: &Path,
        label: &str,
        mount_point: &str,
        size_bytes: u64,
        readonly: bool,
        compress: bool,
        fs_config: Option<&Path>,
        file_contexts: Option<&Path>,
        timestamp: Option<u64>,
        sink: &dyn ProgressSink,
    ) -> CkResult<i32> {
        ensure_parent_dir(out_img)?;
        let ts = timestamp.unwrap_or_else(current_unix_secs);
        let aligned_size = align_up(size_bytes.max(64 * 1024 * 1024), 4096);
        let mp = normalize_mount_point(mount_point);

        {
            let f = File::create(out_img)?;
            f.set_len(aligned_size)?;
        }

        let features = if readonly {
            "extra_attr,compression,ro"
        } else {
            "extra_attr,inode_checksum,sb_checksum,compression"
        };

        let mkfs_args = vec![
            "-d".to_string(),
            "0".to_string(),
            "-l".to_string(),
            label.to_string(),
            "-O".to_string(),
            features.to_string(),
            "-T".to_string(),
            ts.to_string(),
            out_img.display().to_string(),
            "-f".to_string(),
        ];

        let code = self.run_tool("mkfs.f2fs", &mkfs_args, None, sink)?;
        if code != 0 {
            return Ok(code);
        }

        let mut sload_args = vec!["-d".to_string(), "0".to_string()];
        sload_args.extend(
            sload_compression_args(compress, readonly)
                .iter()
                .map(|s| s.to_string()),
        );
        if let Some(cfg) = fs_config {
            sload_args.push("-C".to_string());
            sload_args.push(cfg.display().to_string());
        }
        sload_args.push("-f".to_string());
        sload_args.push(src_dir.display().to_string());
        if let Some(ctx) = file_contexts {
            sload_args.push("-s".to_string());
            sload_args.push(ctx.display().to_string());
        }
        sload_args.push("-t".to_string());
        sload_args.push(mp);
        sload_args.push("-T".to_string());
        sload_args.push(ts.to_string());
        sload_args.push(out_img.display().to_string());

        self.run_tool("sload.f2fs", &sload_args, None, sink)
    }
}

fn sload_compression_args(compress: bool, readonly: bool) -> &'static [&'static str] {
    match (compress, readonly) {
        (false, _) => &[],
        (true, false) => &["-c"],
        (true, true) => &["-c", "-r"],
    }
}

fn current_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_230_768_000)
}

/// Safely probes an external binary for a concise single-line version string (at most 48 chars)
/// using `--version` and `-V` without popping a console window on Windows.
pub fn probe_version(bin_path: &Path) -> Option<String> {
    let mut fallback: Option<String> = None;

    for flag in ["--version", "-V"] {
        let Some((success, stdout, stderr)) = run_version_probe(bin_path, flag) else {
            continue;
        };
        if let Some(ver) = parse_version_output(&stdout, &stderr) {
            if success {
                return Some(ver);
            }
            if fallback.is_none() && ver.bytes().any(|b| b.is_ascii_digit()) {
                fallback = Some(ver);
            }
        }
    }

    fallback
}

fn run_version_probe(bin_path: &Path, flag: &str) -> Option<(bool, String, String)> {
    let mut cmd = Command::new(bin_path);
    cmd.arg(flag)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().ok()?;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let (success, out_str, err_str) = thread::scope(|scope| {
        let out_handle = scope.spawn(move || read_bounded_string(stdout_pipe));
        let err_handle = scope.spawn(move || read_bounded_string(stderr_pipe));

        let deadline = Instant::now() + PROBE_TIMEOUT;
        let ok = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status.success()),
                Ok(None) => {
                    if Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break None;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };

        let out = out_handle.join().unwrap_or_default();
        let err = err_handle.join().unwrap_or_default();
        (ok, out, err)
    });

    success.map(|ok| (ok, out_str, err_str))
}

fn read_bounded_string<R: Read>(pipe: Option<R>) -> String {
    let Some(reader) = pipe else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = reader.take(PROBE_MAX_READ_BYTES).read_to_end(&mut buf);
    String::from_utf8_lossy(&buf).into_owned()
}

fn parse_version_output(stdout: &str, stderr: &str) -> Option<String> {
    for stream in [stdout, stderr] {
        for raw_line in stream.lines() {
            let collapsed = collapse_whitespace(raw_line);
            if collapsed.is_empty() {
                continue;
            }
            let lower = collapsed.to_ascii_lowercase();
            if lower.contains("invalid option")
                || lower.contains("unrecognized option")
                || lower.contains("unknown option")
                || lower.contains("illegal option")
                || lower.starts_with("usage:")
            {
                continue;
            }
            return Some(truncate_version(&collapsed, PROBE_MAX_VERSION_CHARS));
        }
    }
    None
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::new();
    for part in s.split_whitespace() {
        let cleaned: String = part.chars().filter(|c| !c.is_control()).collect();
        if cleaned.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&cleaned);
    }
    out
}

fn truncate_version(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_string();
    }
    let keep = max_chars.saturating_sub(3);
    let mut out: String = s.chars().take(keep).collect();
    out.push_str("...");
    out
}

fn normalize_mount_point(mp: &str) -> String {
    let trimmed = mp.trim();
    if trimmed.is_empty() || trimmed == "/" {
        "/".to_string()
    } else if trimmed.starts_with('/') {
        trimmed.to_string()
    } else {
        format!("/{trimmed}")
    }
}

fn tool_file_candidates(tool_name: &str) -> Vec<String> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        if !tool_name.to_ascii_lowercase().ends_with(".exe") {
            out.push(format!("{tool_name}.exe"));
        }
        out.push(tool_name.to_string());
    }
    #[cfg(not(windows))]
    {
        out.push(tool_name.to_string());
    }
    out
}

fn platform_search_dirs(base: &Path) -> Vec<PathBuf> {
    let os_names: &[&str] = match env::consts::OS {
        "windows" => &["Windows", "windows"],
        "macos" => &["Darwin", "macos"],
        "linux" => &["Linux", "linux"],
        other => &[other],
    };
    let arch_names: &[&str] = match env::consts::ARCH {
        "x86_64" => &["AMD64", "x86_64", "x64"],
        "aarch64" => &["arm64", "aarch64", "ARM64"],
        other => &[other],
    };

    let mut dirs = vec![base.to_path_buf()];
    for &os in os_names {
        for &arch in arch_names {
            dirs.push(base.join(os).join(arch));
        }
    }
    dirs
}

#[cfg(test)]
mod tests {
    use super::*;
    use ck_common::NoopSink;
    use tempfile::tempdir;

    #[test]
    fn sload_readonly_flag_requires_compression() {
        assert!(sload_compression_args(false, true).is_empty());
        assert!(sload_compression_args(false, false).is_empty());
        assert_eq!(sload_compression_args(true, false), ["-c"]);
        assert_eq!(sload_compression_args(true, true), ["-c", "-r"]);
    }

    #[test]
    fn list_tools_includes_builtins_and_externals() {
        let mgr = ToolchainManager::new(None);
        let tools = mgr.list_tools();

        assert_eq!(BUILTIN_ENGINES.len(), 13);
        assert_eq!(EXTERNAL_TOOLS.len(), 6);
        assert_eq!(tools.len(), BUILTIN_ENGINES.len() + EXTERNAL_TOOLS.len());

        for &builtin_name in BUILTIN_ENGINES {
            let status = tools
                .iter()
                .find(|t| t.name == builtin_name)
                .expect("builtin engine missing");
            assert!(status.builtin);
            assert!(status.available);
            assert_eq!(status.version.as_deref(), Some(env!("CARGO_PKG_VERSION")));
        }

        for &ext_name in EXTERNAL_TOOLS {
            let status = tools
                .iter()
                .find(|t| t.name == ext_name)
                .expect("external tool missing");
            assert!(!status.builtin);
        }

        for retired in ["extract.erofs", "imgkit", "afptool", "make_ext4fs"] {
            assert!(
                !tools.iter().any(|t| t.name == retired),
                "retired external tool '{retired}' should not be advertised"
            );
        }
    }

    #[test]
    fn parse_version_output_handles_common_tools_and_truncation() {
        assert_eq!(
            parse_version_output(
                "",
                "mke2fs 1.47.0 (5-Feb-2023)\n\tUsing EXT2FS Library 1.47.0"
            ),
            Some("mke2fs 1.47.0 (5-Feb-2023)".to_string())
        );
        assert_eq!(
            parse_version_output("Version: DTC 1.7.0\n", ""),
            Some("Version: DTC 1.7.0".to_string())
        );
        assert_eq!(
            parse_version_output("", "mke2fs: invalid option -- '-'\nUsage: mke2fs [opts]"),
            None
        );

        let long_ver = "mkfs.erofs 1.8.2-very-long-custom-toolchain-build-identifier-2026";
        let truncated = parse_version_output(long_ver, "").unwrap();
        assert_eq!(truncated.chars().count(), PROBE_MAX_VERSION_CHARS);
        assert!(truncated.ends_with("..."));
    }

    #[test]
    fn probe_version_runs_safely_on_real_and_invalid_binaries() {
        let dir = tempdir().unwrap();
        let bad_bin = dir.path().join("not_a_real_binary.exe");
        fs::write(&bad_bin, b"not-executable").unwrap();
        assert_eq!(probe_version(&bad_bin), None);

        if let Some(cargo_bin) = env::var_os("CARGO") {
            let ver = probe_version(Path::new(&cargo_bin))
                .expect("cargo --version should yield a version string");
            assert!(ver.starts_with("cargo "));
            assert!(ver.chars().count() <= PROBE_MAX_VERSION_CHARS);
        }
    }

    #[test]
    fn finds_tool_in_external_tools_dir() {
        let dir = tempdir().unwrap();
        let fake_name = if cfg!(windows) {
            "mkfs.erofs.exe"
        } else {
            "mkfs.erofs"
        };
        let fake_path = dir.path().join(fake_name);
        fs::write(&fake_path, b"stub").unwrap();

        let mgr = ToolchainManager::with_dir(dir.path());
        let found = mgr
            .find_tool("mkfs.erofs")
            .expect("should locate fake tool");
        assert_eq!(found, fake_path);

        let tools = mgr.list_tools();
        let status = tools.iter().find(|t| t.name == "mkfs.erofs").unwrap();
        assert!(status.available);
        assert!(!status.builtin);
        assert!(status.path.is_some());
    }

    #[test]
    fn run_tool_reports_not_found_for_missing_binary() {
        let mgr = ToolchainManager::new(None);
        let err = mgr
            .run_tool(
                "definitely_nonexistent_ck_tool_xyz",
                &[],
                None,
                &NoopSink::new(),
            )
            .unwrap_err();
        assert!(matches!(err, CkError::NotFound(_)));
    }
}
