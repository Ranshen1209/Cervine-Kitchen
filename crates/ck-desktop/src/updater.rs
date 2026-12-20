//! Self-contained desktop in-app updater backed by `https://cervine.cc/tools-index-v1.json`.
//!
//! Security guarantees:
//! - Enforces HTTPS for remote update index & downloads (localhost HTTP permitted for tests only).
//! - Mandatory SHA-256 digest and exact byte-size verification before marking any update ready or applying it.
//! - Never logs redirected CDN 302 target URLs.
//! - On Windows, performs atomic rename-to-`.old` binary replacement (no `.ps1`/`.bat` scripts dropped to disk).

#[cfg(target_os = "windows")]
use crate::window::WindowCommand;
use crate::window::WindowController;
use chrono::Utc;
use futures_util::StreamExt;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
#[cfg(target_os = "windows")]
use std::path::Component;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::time::Duration;
#[cfg(target_os = "windows")]
use zip::ZipArchive;

pub const DEFAULT_UPDATE_INDEX_URL: &str = "https://cervine.cc/tools-index-v1.json";
const EXPECTED_SCHEMA: &str = "cervine.tools-index/1";
const MAX_DOWNLOAD_BYTES: u64 = 2 * 1024 * 1024 * 1024; // 2 GiB safety ceiling

#[derive(Debug, Clone, Deserialize)]
struct RemoteToolsIndex {
    schema: String,
    #[serde(default)]
    tools: HashMap<String, RemoteToolEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct RemoteToolEntry {
    #[serde(default)]
    tool_id: String,
    version: String,
    #[serde(default)]
    version_code: Option<u64>,
    file_name: String,
    #[serde(alias = "size_bytes")]
    file_bytes: u64,
    #[serde(alias = "sha256")]
    file_sha256: String,
    download_path: String,
    #[serde(default)]
    release_notes: Option<String>,
    #[serde(default)]
    published_at_utc: Option<String>,
    #[serde(default)]
    min_supported_version: Option<String>,
    #[serde(default)]
    mandatory: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStateSnapshot {
    pub status: String,
    pub current_version: String,
    pub tool_id: String,
    pub latest_version: Option<String>,
    pub version_code: Option<u64>,
    pub file_name: Option<String>,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub size_bytes: Option<u64>,
    pub release_notes: Option<String>,
    pub published_at_utc: Option<String>,
    pub min_supported_version: Option<String>,
    pub mandatory: bool,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub progress_percent: Option<f32>,
    pub downloaded_path: Option<String>,
    pub last_checked_at: Option<String>,
    pub error: Option<String>,
    pub can_self_restart: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyUpdateResult {
    pub ok: bool,
    pub action: String,
    pub message: String,
    pub path: Option<String>,
}

struct InnerState {
    snapshot: UpdateStateSnapshot,
    cancel_flag: Option<Arc<AtomicBool>>,
}

/// Thread-safe update manager owned by [`crate::AppState`].
pub struct UpdateManager {
    index_url: String,
    tool_id: Option<String>,
    current_version: String,
    cache_dir: PathBuf,
    client: reqwest::Client,
    inner: Arc<Mutex<InnerState>>,
}

impl UpdateManager {
    pub fn new() -> Self {
        let index_url = std::env::var("CERVINE_UPDATE_INDEX_URL")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| DEFAULT_UPDATE_INDEX_URL.to_string());
        let tool_id = default_platform_tool_id().map(ToString::to_string);
        let cache_dir = std::env::temp_dir().join("cervine-kitchen-updates");
        Self::with_config(
            index_url,
            tool_id,
            env!("CARGO_PKG_VERSION").to_string(),
            cache_dir,
        )
    }

    pub fn with_config(
        index_url: String,
        tool_id: Option<String>,
        current_version: String,
        cache_dir: PathBuf,
    ) -> Self {
        let client = reqwest::Client::builder()
            .user_agent(format!(
                "Cervine-Kitchen/{current_version} ({}; {})",
                std::env::consts::OS,
                std::env::consts::ARCH
            ))
            .connect_timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .expect("failed to construct reqwest HTTP client");

        let status = if tool_id.is_some() {
            "idle"
        } else {
            "unsupported"
        };

        let snapshot = UpdateStateSnapshot {
            status: status.to_string(),
            current_version: current_version.clone(),
            tool_id: tool_id.clone().unwrap_or_default(),
            latest_version: None,
            version_code: None,
            file_name: None,
            download_url: None,
            sha256: None,
            size_bytes: None,
            release_notes: None,
            published_at_utc: None,
            min_supported_version: None,
            mandatory: false,
            downloaded_bytes: 0,
            total_bytes: 0,
            progress_percent: None,
            downloaded_path: None,
            last_checked_at: None,
            error: None,
            can_self_restart: cfg!(target_os = "windows"),
        };

        Self {
            index_url,
            tool_id,
            current_version,
            cache_dir,
            client,
            inner: Arc::new(Mutex::new(InnerState {
                snapshot,
                cancel_flag: None,
            })),
        }
    }

    pub fn snapshot(&self) -> UpdateStateSnapshot {
        self.inner.lock().snapshot.clone()
    }

    pub async fn check(&self) -> Result<UpdateStateSnapshot, String> {
        let Some(ref tool_id) = self.tool_id else {
            return Ok(self.snapshot());
        };
        if !is_allowed_update_url(&self.index_url) {
            return Err("更新索引地址必须使用 HTTPS".to_string());
        }

        {
            let mut guard = self.inner.lock();
            if guard.snapshot.status == "downloading" || guard.snapshot.status == "verifying" {
                return Ok(guard.snapshot.clone());
            }
            guard.snapshot.status = "checking".to_string();
            guard.snapshot.error = None;
        }

        let resp = match self
            .client
            .get(&self.index_url)
            .timeout(Duration::from_secs(15))
            .send()
            .await
        {
            Ok(r) => r,
            Err(err) => {
                let msg = format!("检查更新网络请求失败: {err}");
                self.set_error(&msg);
                return Err(msg);
            }
        };

        if !resp.status().is_success() {
            let msg = format!("更新服务返回异常状态: HTTP {}", resp.status().as_u16());
            self.set_error(&msg);
            return Err(msg);
        }

        let index: RemoteToolsIndex = match resp.json().await {
            Ok(parsed) => parsed,
            Err(err) => {
                let msg = format!("更新清单解析失败: {err}");
                self.set_error(&msg);
                return Err(msg);
            }
        };

        if index.schema != EXPECTED_SCHEMA {
            let msg = format!("不支持的更新清单协议版本: {}", index.schema);
            self.set_error(&msg);
            return Err(msg);
        }

        let Some(entry) = index
            .tools
            .get(tool_id)
            .cloned()
            .or_else(|| index.tools.into_values().find(|t| t.tool_id == *tool_id))
        else {
            let msg = format!("更新清单中未包含当前平台条目 ({tool_id})");
            self.set_error(&msg);
            return Err(msg);
        };

        if !is_valid_sha256_hex(&entry.file_sha256) {
            let msg = "更新清单中的 SHA-256 校验值格式无效".to_string();
            self.set_error(&msg);
            return Err(msg);
        }
        if entry.file_bytes == 0 || entry.file_bytes > MAX_DOWNLOAD_BYTES {
            let msg = "更新清单中的安装包大小超出允许范围".to_string();
            self.set_error(&msg);
            return Err(msg);
        }

        let download_url = resolve_download_url(&self.index_url, &entry.download_path)?;
        let safe_name = sanitize_download_file_name(&entry.file_name)?;
        let cached_path = self.cache_dir.join(&safe_name);
        let already_verified = cached_path.is_file()
            && verify_file_integrity(&cached_path, entry.file_bytes, &entry.file_sha256).is_ok();

        let has_update = compare_versions(&self.current_version, &entry.version) == Ordering::Less;
        let now = Utc::now().to_rfc3339();

        let mut guard = self.inner.lock();
        guard.snapshot.latest_version = Some(entry.version);
        guard.snapshot.version_code = entry.version_code;
        guard.snapshot.file_name = Some(safe_name);
        guard.snapshot.download_url = Some(download_url);
        guard.snapshot.sha256 = Some(entry.file_sha256.to_ascii_lowercase());
        guard.snapshot.size_bytes = Some(entry.file_bytes);
        guard.snapshot.release_notes = entry.release_notes;
        guard.snapshot.published_at_utc = entry.published_at_utc;
        guard.snapshot.min_supported_version = entry.min_supported_version;
        guard.snapshot.mandatory = entry.mandatory;
        guard.snapshot.total_bytes = entry.file_bytes;
        guard.snapshot.last_checked_at = Some(now);
        guard.snapshot.error = None;

        if !has_update {
            guard.snapshot.status = "up_to_date".to_string();
            guard.snapshot.downloaded_bytes = 0;
            guard.snapshot.progress_percent = None;
            guard.snapshot.downloaded_path = None;
        } else if already_verified {
            guard.snapshot.status = "ready".to_string();
            guard.snapshot.downloaded_bytes = entry.file_bytes;
            guard.snapshot.progress_percent = Some(100.0);
            guard.snapshot.downloaded_path = Some(cached_path.display().to_string());
        } else {
            guard.snapshot.status = "available".to_string();
            guard.snapshot.downloaded_bytes = 0;
            guard.snapshot.progress_percent = Some(0.0);
            guard.snapshot.downloaded_path = None;
        }

        let _ = entry.tool_id;
        Ok(guard.snapshot.clone())
    }

    pub fn start_download(&self) -> Result<UpdateStateSnapshot, String> {
        let (download_url, file_name, expected_sha256, expected_size) = {
            let mut guard = self.inner.lock();
            if guard.snapshot.status == "downloading" || guard.snapshot.status == "verifying" {
                return Ok(guard.snapshot.clone());
            }
            if guard.snapshot.status == "ready" {
                if let Some(ref p) = guard.snapshot.downloaded_path {
                    if Path::new(p).is_file() {
                        return Ok(guard.snapshot.clone());
                    }
                }
            }
            let url = guard
                .snapshot
                .download_url
                .clone()
                .ok_or_else(|| "请先检查更新后再下载".to_string())?;
            let fname = guard
                .snapshot
                .file_name
                .clone()
                .ok_or_else(|| "缺少更新文件名信息".to_string())?;
            let sha = guard
                .snapshot
                .sha256
                .clone()
                .ok_or_else(|| "缺少更新校验值信息".to_string())?;
            let size = guard
                .snapshot
                .size_bytes
                .filter(|&s| s > 0)
                .ok_or_else(|| "缺少更新大小信息".to_string())?;

            let cancel = Arc::new(AtomicBool::new(false));
            guard.cancel_flag = Some(Arc::clone(&cancel));
            guard.snapshot.status = "downloading".to_string();
            guard.snapshot.downloaded_bytes = 0;
            guard.snapshot.total_bytes = size;
            guard.snapshot.progress_percent = Some(0.0);
            guard.snapshot.downloaded_path = None;
            guard.snapshot.error = None;
            (url, fname, sha, size)
        };

        let cancel_flag = self
            .inner
            .lock()
            .cancel_flag
            .clone()
            .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
        let inner = Arc::clone(&self.inner);
        let client = self.client.clone();
        let cache_dir = self.cache_dir.clone();

        tokio::spawn(async move {
            let res = run_download_task(DownloadTaskSpec {
                client,
                cache_dir,
                download_url,
                file_name,
                expected_size,
                expected_sha256,
                cancel_flag: Arc::clone(&cancel_flag),
                inner: Arc::clone(&inner),
            })
            .await;

            let mut guard = inner.lock();
            guard.cancel_flag = None;
            match res {
                Ok(final_path) => {
                    guard.snapshot.status = "ready".to_string();
                    guard.snapshot.downloaded_bytes = expected_size;
                    guard.snapshot.progress_percent = Some(100.0);
                    guard.snapshot.downloaded_path = Some(final_path.display().to_string());
                    guard.snapshot.error = None;
                }
                Err(DownloadFailure::Canceled) => {
                    guard.snapshot.status = "available".to_string();
                    guard.snapshot.downloaded_bytes = 0;
                    guard.snapshot.progress_percent = Some(0.0);
                    guard.snapshot.downloaded_path = None;
                    guard.snapshot.error = None;
                }
                Err(DownloadFailure::Failed(msg)) => {
                    guard.snapshot.status = "error".to_string();
                    guard.snapshot.downloaded_path = None;
                    guard.snapshot.error = Some(msg);
                }
            }
        });

        Ok(self.snapshot())
    }

    pub fn cancel_download(&self) -> UpdateStateSnapshot {
        let guard = self.inner.lock();
        if let Some(ref flag) = guard.cancel_flag {
            flag.store(true, AtomicOrdering::SeqCst);
        }
        guard.snapshot.clone()
    }

    pub fn apply(&self, window: Option<WindowController>) -> Result<ApplyUpdateResult, String> {
        let (downloaded_path, expected_sha256, expected_size, version) = {
            let guard = self.inner.lock();
            if guard.snapshot.status != "ready" {
                return Err("更新安装包尚未下载或校验完成".to_string());
            }
            let path = guard
                .snapshot
                .downloaded_path
                .clone()
                .ok_or_else(|| "找不到已下载的更新包路径".to_string())?;
            let sha = guard
                .snapshot
                .sha256
                .clone()
                .ok_or_else(|| "缺少校验摘要".to_string())?;
            let size = guard
                .snapshot
                .size_bytes
                .ok_or_else(|| "缺少更新大小".to_string())?;
            let ver = guard
                .snapshot
                .latest_version
                .clone()
                .unwrap_or_else(|| "latest".to_string());
            (PathBuf::from(path), sha, size, ver)
        };

        // Re-verify right before applying to prevent TOCTOU tampering in temp directory.
        verify_file_integrity(&downloaded_path, expected_size, &expected_sha256)?;

        #[cfg(target_os = "windows")]
        {
            apply_windows_update(&downloaded_path, &self.cache_dir, &version, window)
        }

        #[cfg(target_os = "macos")]
        {
            let _ = (&self.cache_dir, &version, window);
            open::that(&downloaded_path).map_err(|err| format!("无法打开安装包: {err}"))?;
            Ok(ApplyUpdateResult {
                ok: true,
                action: "opened_installer".to_string(),
                message: "已通过 SHA-256 校验并打开安装包，请拖入 Applications 完成更新。"
                    .to_string(),
                path: Some(downloaded_path.display().to_string()),
            })
        }

        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let _ = (&self.cache_dir, &version, window);
            open::that(&downloaded_path).map_err(|err| format!("无法打开更新包: {err}"))?;
            Ok(ApplyUpdateResult {
                ok: true,
                action: "opened_installer".to_string(),
                message: "已打开校验通过的更新文件。".to_string(),
                path: Some(downloaded_path.display().to_string()),
            })
        }
    }

    fn set_error(&self, msg: &str) {
        let mut guard = self.inner.lock();
        guard.snapshot.status = "error".to_string();
        guard.snapshot.error = Some(msg.to_string());
    }
}

impl Default for UpdateManager {
    fn default() -> Self {
        Self::new()
    }
}

enum DownloadFailure {
    Canceled,
    Failed(String),
}

struct DownloadTaskSpec {
    client: reqwest::Client,
    cache_dir: PathBuf,
    download_url: String,
    file_name: String,
    expected_size: u64,
    expected_sha256: String,
    cancel_flag: Arc<AtomicBool>,
    inner: Arc<Mutex<InnerState>>,
}

async fn run_download_task(spec: DownloadTaskSpec) -> Result<PathBuf, DownloadFailure> {
    let DownloadTaskSpec {
        client,
        cache_dir,
        download_url,
        file_name,
        expected_size,
        expected_sha256,
        cancel_flag,
        inner,
    } = spec;
    if !is_allowed_update_url(&download_url) {
        return Err(DownloadFailure::Failed(
            "更新下载地址必须使用 HTTPS".to_string(),
        ));
    }
    fs::create_dir_all(&cache_dir)
        .map_err(|err| DownloadFailure::Failed(format!("创建更新缓存目录失败: {err}")))?;

    let final_path = cache_dir.join(&file_name);
    let part_path = cache_dir.join(format!("{file_name}.part"));
    let _ = fs::remove_file(&part_path);

    let resp = client
        .get(&download_url)
        .send()
        .await
        .map_err(|err| DownloadFailure::Failed(format!("下载请求失败: {err}")))?;

    if !resp.status().is_success() {
        return Err(DownloadFailure::Failed(format!(
            "下载服务器返回异常状态: HTTP {}",
            resp.status().as_u16()
        )));
    }

    let mut out_file = File::create(&part_path)
        .map_err(|err| DownloadFailure::Failed(format!("创建临时更新文件失败: {err}")))?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut stream = resp.bytes_stream();

    while let Some(chunk_res) = stream.next().await {
        if cancel_flag.load(AtomicOrdering::SeqCst) {
            drop(out_file);
            let _ = fs::remove_file(&part_path);
            return Err(DownloadFailure::Canceled);
        }
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(err) => {
                drop(out_file);
                let _ = fs::remove_file(&part_path);
                return Err(DownloadFailure::Failed(format!("下载数据流中断: {err}")));
            }
        };
        downloaded = downloaded.saturating_add(chunk.len() as u64);
        if downloaded > expected_size {
            drop(out_file);
            let _ = fs::remove_file(&part_path);
            return Err(DownloadFailure::Failed(
                "下载文件体积超出清单声明大小，已中止".to_string(),
            ));
        }
        if let Err(err) = out_file.write_all(&chunk) {
            drop(out_file);
            let _ = fs::remove_file(&part_path);
            return Err(DownloadFailure::Failed(format!("写入更新文件失败: {err}")));
        }
        hasher.update(&chunk);

        let pct = ((downloaded as f64 / expected_size as f64) * 100.0).clamp(0.0, 100.0) as f32;
        let mut guard = inner.lock();
        guard.snapshot.downloaded_bytes = downloaded;
        guard.snapshot.progress_percent = Some(pct);
    }

    if cancel_flag.load(AtomicOrdering::SeqCst) {
        drop(out_file);
        let _ = fs::remove_file(&part_path);
        return Err(DownloadFailure::Canceled);
    }

    {
        let mut guard = inner.lock();
        guard.snapshot.status = "verifying".to_string();
    }

    out_file
        .flush()
        .and_then(|_| out_file.sync_all())
        .map_err(|err| {
            let _ = fs::remove_file(&part_path);
            DownloadFailure::Failed(format!("刷写更新文件失败: {err}"))
        })?;
    drop(out_file);

    if downloaded != expected_size {
        let _ = fs::remove_file(&part_path);
        return Err(DownloadFailure::Failed(format!(
            "下载体积不匹配（期望 {expected_size} B，实际 {downloaded} B）"
        )));
    }

    let computed = hex::encode(hasher.finalize());
    if !computed.eq_ignore_ascii_case(&expected_sha256) {
        let _ = fs::remove_file(&part_path);
        return Err(DownloadFailure::Failed(
            "SHA-256 完整性校验失败，已删除损坏文件".to_string(),
        ));
    }

    if final_path.exists() {
        let _ = fs::remove_file(&final_path);
    }
    fs::rename(&part_path, &final_path).map_err(|err| {
        let _ = fs::remove_file(&part_path);
        DownloadFailure::Failed(format!("保存已校验更新包失败: {err}"))
    })?;

    Ok(final_path)
}

#[cfg(target_os = "windows")]
fn apply_windows_update(
    archive_path: &Path,
    cache_dir: &Path,
    version: &str,
    window: Option<WindowController>,
) -> Result<ApplyUpdateResult, String> {
    let safe_ver: String = version
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let staging_dir = cache_dir.join(format!("staging-{safe_ver}"));
    if staging_dir.exists() {
        let _ = fs::remove_dir_all(&staging_dir);
    }
    fs::create_dir_all(&staging_dir).map_err(|err| format!("创建更新解压目录失败: {err}"))?;

    extract_update_zip_safe(archive_path, &staging_dir)?;

    let new_gui = find_file_recursive(&staging_dir, "cervine-kitchen.exe")
        .ok_or_else(|| "更新压缩包内未找到 cervine-kitchen.exe".to_string())?;
    let new_cli = find_file_recursive(&staging_dir, "cervine-kitchen-cli.exe");

    let current_exe =
        std::env::current_exe().map_err(|err| format!("无法获取当前可执行文件路径: {err}"))?;
    let install_dir = current_exe
        .parent()
        .ok_or_else(|| "无法定位当前安装目录".to_string())?;

    match swap_windows_binary(&current_exe, &new_gui) {
        Ok(()) => {
            if let Some(cli_src) = new_cli {
                let cli_dst = install_dir.join("cervine-kitchen-cli.exe");
                let _ = swap_windows_binary(&cli_dst, &cli_src);
            }
            if let Err(err) = std::process::Command::new(&current_exe).spawn() {
                return Err(format!("已替换新版本，但自动重启失败，请手动启动: {err}"));
            }
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(350)).await;
                if let Some(ctrl) = window {
                    let _ = ctrl.send(WindowCommand::Close);
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
                std::process::exit(0);
            });
            Ok(ApplyUpdateResult {
                ok: true,
                action: "restarting".to_string(),
                message: "更新已校验并替换完成，正在重启 Cervine Kitchen...".to_string(),
                path: Some(current_exe.display().to_string()),
            })
        }
        Err(_) => {
            let _ = open::that(&staging_dir);
            Ok(ApplyUpdateResult {
                ok: true,
                action: "opened_folder".to_string(),
                message: "当前安装目录无写入权限，已打开解压后的新版本目录，请关闭程序后手动替换。"
                    .to_string(),
                path: Some(staging_dir.display().to_string()),
            })
        }
    }
}

#[cfg(target_os = "windows")]
fn swap_windows_binary(target_exe: &Path, new_exe: &Path) -> Result<(), String> {
    let old_exe = target_exe.with_extension("exe.old");
    if old_exe.exists() {
        let _ = fs::remove_file(&old_exe);
    }
    let existed = target_exe.exists();
    if existed {
        fs::rename(target_exe, &old_exe).map_err(|err| format!("重命名旧程序失败: {err}"))?;
    }
    if let Err(err) = fs::copy(new_exe, target_exe) {
        if existed {
            let _ = fs::rename(&old_exe, target_exe);
        }
        return Err(format!("写入新程序失败: {err}"));
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn extract_update_zip_safe(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = File::open(zip_path).map_err(|err| format!("打开更新压缩包失败: {err}"))?;
    let mut archive = ZipArchive::new(file).map_err(|err| format!("解析更新压缩包失败: {err}"))?;
    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|err| format!("读取压缩包条目失败: {err}"))?;
        let Some(rel) = entry.enclosed_name() else {
            return Err("更新压缩包包含非法路径，已拒绝解压".to_string());
        };
        for comp in rel.components() {
            if !matches!(comp, Component::Normal(_)) {
                return Err("更新压缩包包含越界路径，已拒绝解压".to_string());
            }
        }
        let target = dest_dir.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|err| format!("创建目录失败: {err}"))?;
        } else {
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|err| format!("创建父目录失败: {err}"))?;
            }
            let mut out =
                File::create(&target).map_err(|err| format!("创建解压文件失败: {err}"))?;
            std::io::copy(&mut entry, &mut out)
                .map_err(|err| format!("解压更新文件失败: {err}"))?;
        }
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn find_file_recursive(dir: &Path, expected_name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                if name.eq_ignore_ascii_case(expected_name) {
                    return Some(path);
                }
            }
        } else if path.is_dir() {
            if let Some(found) = find_file_recursive(&path, expected_name) {
                return Some(found);
            }
        }
    }
    None
}

/// Cleans leftover `.old` binaries from a prior Windows self-update.
pub fn cleanup_old_binaries() {
    #[cfg(target_os = "windows")]
    {
        if let Ok(exe) = std::env::current_exe() {
            let _ = fs::remove_file(exe.with_extension("exe.old"));
            if let Some(dir) = exe.parent() {
                let _ = fs::remove_file(dir.join("cervine-kitchen-cli.exe.old"));
            }
        }
    }
}

fn default_platform_tool_id() -> Option<&'static str> {
    #[cfg(target_os = "windows")]
    {
        Some("cervine-kitchen-windows")
    }
    #[cfg(target_os = "macos")]
    {
        Some("cervine-kitchen-macos")
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        None
    }
}

fn is_allowed_update_url(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("https://")
        || lower.starts_with("http://127.0.0.1:")
        || lower.starts_with("http://localhost:")
}

fn resolve_download_url(index_url: &str, download_path: &str) -> Result<String, String> {
    let path = download_path.trim();
    if !path.starts_with("/tools/") || path.contains("..") || path.chars().any(char::is_whitespace)
    {
        return Err("更新清单中的下载地址不合法".to_string());
    }
    let parsed =
        reqwest::Url::parse(index_url).map_err(|err| format!("无效的更新索引地址: {err}"))?;
    let mut target = parsed;
    target.set_path(path);
    target.set_query(None);
    target.set_fragment(None);
    Ok(target.to_string())
}

fn sanitize_download_file_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.starts_with('.')
    {
        return Err("更新清单中的文件名不合法".to_string());
    }
    Ok(trimmed.to_string())
}

fn is_valid_sha256_hex(raw: &str) -> bool {
    raw.len() == 64 && raw.bytes().all(|b| b.is_ascii_hexdigit())
}

fn verify_file_integrity(
    path: &Path,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|err| format!("读取更新文件失败: {err}"))?;
    if meta.len() != expected_size {
        return Err(format!(
            "更新文件大小不匹配（期望 {expected_size} B，实际 {} B）",
            meta.len()
        ));
    }
    let mut file = File::open(path).map_err(|err| format!("打开更新文件失败: {err}"))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|err| format!("读取更新文件校验失败: {err}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hex::encode(hasher.finalize());
    if !digest.eq_ignore_ascii_case(expected_sha256) {
        return Err("更新文件 SHA-256 校验不匹配".to_string());
    }
    Ok(())
}

/// Compares semantic version strings (ignoring leading `v`/`V`, treating pre-release as lower than release).
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let parse = |s: &str| -> (Vec<u64>, Option<String>) {
        let clean = s.trim().trim_start_matches(['v', 'V']);
        let (core, pre) = match clean.split_once('-') {
            Some((c, p)) => (c, Some(p.to_ascii_lowercase())),
            None => (clean, None),
        };
        let nums: Vec<u64> = core
            .split('.')
            .map(|seg| seg.parse::<u64>().unwrap_or(0))
            .collect();
        (nums, pre)
    };
    let (a_nums, a_pre) = parse(a);
    let (b_nums, b_pre) = parse(b);
    let max_len = a_nums.len().max(b_nums.len());
    for i in 0..max_len {
        let av = *a_nums.get(i).unwrap_or(&0);
        let bv = *b_nums.get(i).unwrap_or(&0);
        match av.cmp(&bv) {
            Ordering::Equal => continue,
            ord => return ord,
        }
    }
    match (a_pre, b_pre) {
        (None, None) => Ordering::Equal,
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (Some(ap), Some(bp)) => ap.cmp(&bp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compare_versions_handles_semver_and_prerelease() {
        assert_eq!(compare_versions("0.3.1", "0.3.2"), Ordering::Less);
        assert_eq!(compare_versions("v0.3.1", "0.3.1"), Ordering::Equal);
        assert_eq!(compare_versions("0.4.0", "0.3.9"), Ordering::Greater);
        assert_eq!(compare_versions("0.3.2-rc.1", "0.3.2"), Ordering::Less);
        assert_eq!(compare_versions("1.0", "1.0.0"), Ordering::Equal);
    }

    #[test]
    fn resolves_and_validates_download_urls() {
        let url = resolve_download_url(
            "https://cervine.cc/tools-index-v1.json",
            "/tools/cervine-kitchen-windows",
        )
        .unwrap();
        assert_eq!(url, "https://cervine.cc/tools/cervine-kitchen-windows");
        assert!(
            resolve_download_url("https://cervine.cc/tools-index-v1.json", "/etc/passwd").is_err()
        );
        assert!(
            resolve_download_url("https://cervine.cc/tools-index-v1.json", "/tools/../secret")
                .is_err()
        );
    }
}
