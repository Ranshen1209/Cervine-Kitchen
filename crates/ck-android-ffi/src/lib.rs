//! Synchronous Android bindings. Run long calls on a worker and cancel by ID from another thread.

use ck_common::{sanitize_rel_path, CancelToken, CkError, CkResult, LogLevel, ProgressSink};
use ck_engine::{
    project_dist_dir, project_output_dir, project_work_dir, KitchenEngine, KitchenSettings,
    ProjectStructure, SettingsPatch,
};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

uniffi::setup_scaffolding!();

// Use Throwable.message in Kotlin. A rich field named message would shadow it.
#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum FfiError {
    #[error("{message}")]
    InvalidInput { message: String },
    #[error("{message}")]
    NotFound { message: String },
    #[error("{message}")]
    Canceled { message: String },
    #[error("{message}")]
    Engine { message: String },
}

impl From<CkError> for FfiError {
    fn from(error: CkError) -> Self {
        let message = error.to_string();
        match error {
            CkError::Canceled => Self::Canceled { message },
            CkError::NotFound(_) => Self::NotFound { message },
            CkError::Io(e) if e.kind() == io::ErrorKind::NotFound => Self::NotFound { message },
            CkError::InvalidArgument(_)
            | CkError::InvalidPath(_)
            | CkError::InvalidFormat { .. }
            | CkError::Serde(_) => Self::InvalidInput { message },
            _ => Self::Engine { message },
        }
    }
}

impl From<io::Error> for FfiError {
    fn from(error: io::Error) -> Self {
        CkError::Io(error).into()
    }
}

fn encode(value: impl Serialize) -> Result<String, FfiError> {
    serde_json::to_string(&value).map_err(|e| FfiError::Engine {
        message: e.to_string(),
    })
}

#[uniffi::export(with_foreign)]
pub trait FfiProgressCallback: Send + Sync {
    fn on_progress(&self, stage: String, current: u64, total: u64, message: String);
    fn on_log(&self, level: String, message: String);
}

struct FfiProgressSink {
    callback: Arc<dyn FfiProgressCallback>,
    token: CancelToken,
    stage: String,
}

impl ProgressSink for FfiProgressSink {
    fn log(&self, level: LogLevel, message: &str) {
        let level = match level {
            LogLevel::Debug => "debug",
            LogLevel::Info => "info",
            LogLevel::Warn => "warn",
            LogLevel::Error => "error",
        };
        self.callback.on_log(level.into(), message.into());
    }

    fn progress(&self, percent: Option<f32>, message: &str) {
        let current = percent.unwrap_or_default().clamp(0.0, 100.0).round() as u64;
        self.callback
            .on_progress(self.stage.clone(), current, 100, message.into());
    }

    fn cancel_token(&self) -> &CancelToken {
        &self.token
    }
}

const MAX_EARLY_CANCELS: usize = 128;
const MAX_TEXT_BYTES: u64 = 512 * 1024;

fn validate_text(content: &str) -> CkResult<()> {
    if content.len() as u64 > MAX_TEXT_BYTES {
        return Err(CkError::InvalidArgument("text exceeds 512 KiB".into()));
    }
    if content
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
    {
        return Err(CkError::InvalidArgument(
            "binary control character in text".into(),
        ));
    }
    Ok(())
}

#[derive(Default)]
struct Tasks {
    active: HashMap<String, CancelToken>,
    // Kotlin uses one-shot UUIDs. Cancellations for tasks that never enter Rust expire FIFO.
    early: VecDeque<String>,
    // A late cancel for a completed call must not poison a retry with the same ID.
    completed: VecDeque<String>,
}

struct TaskGuard<'a> {
    tasks: &'a Mutex<Tasks>,
    id: &'a str,
}

impl Drop for TaskGuard<'_> {
    fn drop(&mut self) {
        let mut tasks = self.tasks.lock();
        tasks.active.remove(self.id);
        if tasks.completed.len() == MAX_EARLY_CANCELS {
            tasks.completed.pop_front();
        }
        tasks.completed.push_back(self.id.to_owned());
    }
}

fn thread_count(max_threads: u32) -> usize {
    if max_threads == 0 {
        (std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            / 2)
        .clamp(2, 4)
    } else {
        (max_threads as usize).clamp(1, 16)
    }
}

// Payload extraction uses Rayon in both import and unpack. Each task keeps its
// pool until completion, so changing the limit only affects subsequent tasks.
fn payload_pool(threads: usize) -> Result<Arc<rayon::ThreadPool>, FfiError> {
    rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .map(Arc::new)
        .map_err(|e| FfiError::Engine {
            message: e.to_string(),
        })
}

#[derive(uniffi::Object)]
pub struct KitchenBridge {
    engine: KitchenEngine,
    active_tasks: Mutex<Tasks>,
    payload_pool: Mutex<Arc<rayon::ThreadPool>>,
    // Settings and project selection share the same on-disk configuration file.
    config_lock: Mutex<()>,
}

impl KitchenBridge {
    fn with_task<T>(
        &self,
        task_id: &str,
        cb: Arc<dyn FfiProgressCallback>,
        f: impl FnOnce(&FfiProgressSink) -> CkResult<T>,
    ) -> Result<T, FfiError> {
        let token = CancelToken::new();
        {
            let mut tasks = self.active_tasks.lock();
            if task_id.trim().is_empty() || tasks.active.contains_key(task_id) {
                return Err(
                    CkError::InvalidArgument("empty or already active task ID".into()).into(),
                );
            }
            if let Some(pos) = tasks.early.iter().position(|id| id == task_id) {
                tasks.early.remove(pos);
                token.cancel();
            }
            tasks.active.insert(task_id.into(), token.clone());
        }
        let _guard = TaskGuard {
            tasks: &self.active_tasks,
            id: task_id,
        };
        let sink = FfiProgressSink {
            callback: cb,
            token,
            stage: task_id.into(),
        };
        // Callbacks may reenter cancel_task. Never hold the task map while calling them.
        sink.check_canceled()?;
        sink.progress(Some(0.0), "Starting");
        sink.check_canceled()?;
        Ok(f(&sink)?)
    }

    fn apply_settings(&self, mut patch: SettingsPatch) -> Result<KitchenSettings, FfiError> {
        let _lock = self.config_lock.lock();
        if patch
            .work_root
            .as_ref()
            .is_some_and(|root| root != &self.engine.settings().work_root)
        {
            return Err(
                CkError::InvalidArgument("workRoot is fixed by the application".into()).into(),
            );
        }
        if let Some(Some(name)) = &patch.active_project {
            project_root(&self.engine.settings(), name)?;
        }
        patch.threads = patch.threads.map(|n| thread_count(n.min(16) as u32));
        let pool = patch.threads.map(payload_pool).transpose()?;
        let updated = self.engine.update_settings(patch)?;
        if let Some(pool) = pool {
            ck_common::set_compression_thread_limit(updated.threads);
            *self.payload_pool.lock() = pool;
        }
        Ok(updated)
    }
}

#[uniffi::export]
impl KitchenBridge {
    #[uniffi::constructor]
    pub fn new(
        work_root: String,
        config_path: String,
        max_threads: u32,
    ) -> Result<Arc<Self>, FfiError> {
        if work_root.trim().is_empty() || config_path.trim().is_empty() {
            return Err(
                CkError::InvalidArgument("work root and config path are required".into()).into(),
            );
        }
        let root = std::path::absolute(work_root.trim())?;
        fs::create_dir_all(&root)?;
        let path = PathBuf::from(config_path);
        let mut settings = if path.try_exists()? {
            KitchenSettings::load(&path)?
        } else {
            KitchenSettings::default()
        };
        settings.work_root = root.display().to_string();
        let effective = thread_count(max_threads);
        if settings.threads == 0 || max_threads != 0 {
            settings.threads = effective;
        }
        let pool = payload_pool(effective)?;
        settings.save(&path)?;
        ck_common::set_compression_thread_limit(effective);
        Ok(Arc::new(Self {
            engine: KitchenEngine::new(settings, Some(path)),
            active_tasks: Mutex::default(),
            payload_pool: Mutex::new(pool),
            config_lock: Mutex::default(),
        }))
    }

    pub fn engine_version(&self) -> String {
        env!("CARGO_PKG_VERSION").into()
    }

    pub fn effective_threads(&self) -> u32 {
        ck_common::compression_thread_limit()
    }

    pub fn set_thread_limit(&self, max_threads: u32) -> Result<u32, FfiError> {
        let updated = self.apply_settings(SettingsPatch {
            threads: Some(max_threads as usize),
            ..Default::default()
        })?;
        Ok(updated.threads as u32)
    }

    pub fn get_settings_json(&self) -> Result<String, FfiError> {
        encode(self.engine.settings())
    }

    pub fn update_settings_json(&self, patch_json: String) -> Result<String, FfiError> {
        let patch = serde_json::from_str(&patch_json).map_err(CkError::from)?;
        encode(self.apply_settings(patch)?)
    }

    pub fn list_toolchains_json(&self) -> Result<String, FfiError> {
        encode(self.engine.list_toolchains())
    }

    pub fn cancel_task(&self, task_id: String) -> bool {
        let mut tasks = self.active_tasks.lock();
        if let Some(token) = tasks.active.get(&task_id) {
            token.cancel();
            return true;
        }
        if !task_id.trim().is_empty()
            && !tasks.early.contains(&task_id)
            && !tasks.completed.contains(&task_id)
        {
            if tasks.early.len() == MAX_EARLY_CANCELS {
                tasks.early.pop_front();
            }
            tasks.early.push_back(task_id);
        }
        // Preserve the original return contract: true only for a running task.
        false
    }

    pub fn workspace_storage_stats_json(&self) -> Result<String, FfiError> {
        let root = self.engine.settings().work_root_path();
        let (available, total) = disk_space(&root)?;
        let mut count = 0usize;
        for entry in fs::read_dir(&root)? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && ck_engine::validate_project_name(&entry.file_name().to_string_lossy()).is_ok()
            {
                count += 1;
            }
        }
        encode(json!({
            "workRoot": root, "usedBytes": ck_common::calc_dir_size(&root).0,
            "availableBytes": available, "totalBytes": total, "projectCount": count,
        }))
    }

    pub fn list_projects_json(&self) -> Result<String, FfiError> {
        let settings = self.engine.settings();
        encode(
            json!({"activeProject":settings.active_project, "projects":ck_engine::list_projects(&settings)?}),
        )
    }

    pub fn create_project_json(&self, name: String) -> Result<String, FfiError> {
        let _lock = self.config_lock.lock();
        encode(self.engine.create_project(&name)?)
    }

    pub fn select_project(&self, name: String) -> Result<String, FfiError> {
        let _lock = self.config_lock.lock();
        Ok(self.engine.select_project(&name)?)
    }

    pub fn rename_project_json(
        &self,
        old_name: String,
        new_name: String,
    ) -> Result<String, FfiError> {
        let _lock = self.config_lock.lock();
        encode(
            self.engine
                .rename_project(&ck_engine::validate_project_name(&old_name)?, &new_name)?,
        )
    }

    pub fn delete_project(&self, name: String) -> Result<(), FfiError> {
        let _lock = self.config_lock.lock();
        Ok(self
            .engine
            .delete_project(&ck_engine::validate_project_name(&name)?)?)
    }

    pub fn get_project_summary_json(&self, project: String) -> Result<String, FfiError> {
        encode(self.engine.project_summary(&project)?)
    }

    pub fn list_partitions_json(&self, project: String) -> Result<String, FfiError> {
        encode(self.engine.scan_partitions(&project)?)
    }

    pub fn inspect_partition_details_json(
        &self,
        project: String,
        part_name: String,
    ) -> Result<String, FfiError> {
        encode(
            self.engine
                .inspect_partition_details(&project, &part_name)?,
        )
    }

    pub fn delete_partition(&self, project: String, part_name: String) -> Result<(), FfiError> {
        Ok(self.engine.delete_partition(&project, &part_name)?)
    }

    pub fn inspect_partition_entry_details_json(
        &self,
        project: String,
        file_name: String,
        in_output: bool,
    ) -> Result<String, FfiError> {
        encode(self.engine.inspect_partition_entry_details(
            &project,
            &file_name,
            Some(in_output),
        )?)
    }

    pub fn delete_partition_entry(
        &self,
        project: String,
        file_name: String,
        in_output: bool,
    ) -> Result<(), FfiError> {
        Ok(self
            .engine
            .delete_partition_entry(&project, &file_name, Some(in_output))?)
    }

    pub fn list_dir_entries_json(
        &self,
        project: String,
        rel_path: String,
    ) -> Result<String, FfiError> {
        let root = project_root(&self.engine.settings(), &project)?;
        let dir = checked_path(&root, &rel_path, Access::List)?;
        let mut entries = Vec::new();
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            let meta = fs::symlink_metadata(&path)?;
            let link = is_link(&meta);
            let target = if link {
                fs::read_link(&path).ok()
            } else {
                None
            };
            entries.push(json!({
                "name": path.file_name().unwrap_or_default().to_string_lossy(),
                "relPath": relative(&root, &path)?,
                "isDir": meta.is_dir() && !link, "isSymlink": link,
                "sizeBytes": if meta.is_file() { meta.len() } else { 0 },
                "symlinkTarget": target.map(|p| p.display().to_string())
            }));
        }
        entries.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        encode(entries)
    }

    pub fn read_text_file(
        &self,
        project: String,
        rel_path: String,
        max_bytes: u64,
    ) -> Result<String, FfiError> {
        let root = project_root(&self.engine.settings(), &project)?;
        let path = checked_path(&root, &rel_path, Access::File)?;
        let max_bytes = max_bytes.min(MAX_TEXT_BYTES);
        let meta = fs::metadata(&path)?;
        if !meta.is_file() || meta.len() > max_bytes {
            return Err(
                CkError::InvalidArgument("not a regular file or exceeds maxBytes".into()).into(),
            );
        }
        // Bound the read even if a pipeline appends to the file after metadata().
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(max_bytes.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > max_bytes {
            return Err(CkError::InvalidArgument("file exceeds maxBytes".into()).into());
        }
        let content = String::from_utf8(bytes).map_err(|_| FfiError::InvalidInput {
            message: "file is not UTF-8".into(),
        })?;
        validate_text(&content)?;
        Ok(content)
    }

    pub fn write_text_file(
        &self,
        project: String,
        rel_path: String,
        content: String,
    ) -> Result<(), FfiError> {
        validate_text(&content)?;
        let root = project_root(&self.engine.settings(), &project)?;
        let path = checked_path(&root, &rel_path, Access::File)?;
        let parent = path
            .parent()
            .ok_or_else(|| CkError::InvalidPath(path.clone()))?;
        fs::create_dir_all(parent)?;
        // Replace the directory entry without truncating hard links or using a predictable temp name.
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(content.as_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn delete_workspace_entry(
        &self,
        project: String,
        rel_path: String,
    ) -> Result<(), FfiError> {
        let root = project_root(&self.engine.settings(), &project)?;
        let path = checked_path(&root, &rel_path, Access::Delete)?;
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_dir() && !is_link(&meta) {
            fs::remove_dir_all(path)?;
        } else {
            #[cfg(windows)]
            if std::os::windows::fs::MetadataExt::file_attributes(&meta) & 0x10 != 0 {
                return Ok(fs::remove_dir(path)?);
            }
            fs::remove_file(path)?;
        }
        Ok(())
    }

    pub fn list_output_files_json(&self, project: String) -> Result<String, FfiError> {
        let settings = self.engine.settings();
        let root = project_root(&settings, &project)?;
        let output = project_output_dir(&settings, &project)?;
        let dist = project_dist_dir(&settings, &project)?;

        let mut scan_roots: Vec<(&'static str, PathBuf, bool)> = Vec::new();
        if dist != root {
            if let Ok(rel) = relative(&root, &dist) {
                if let Ok(dir) = checked_path(&root, &rel, Access::List) {
                    if dir.try_exists()? {
                        scan_roots.push(("dist", dir, true));
                    }
                }
            }
        }
        if output != root {
            if let Ok(rel) = relative(&root, &output) {
                if let Ok(dir) = checked_path(&root, &rel, Access::List) {
                    if dir.try_exists()? {
                        scan_roots.push(("output", dir, true));
                    }
                }
            }
        }
        // In legacy Single/Split modes, also include top-level root artifacts (excluding payload.bin).
        // In Layered mode, source/ and images/ stay separate from final exports in dist/ and output/.
        if settings.project_structure != ProjectStructure::Layered {
            scan_roots.push(("work", root.clone(), false));
        }

        let mut files = Vec::new();
        for (category, base_dir, recurse) in scan_roots {
            let mut dirs = vec![base_dir];
            while let Some(dir) = dirs.pop() {
                for entry in fs::read_dir(&dir)? {
                    let entry = entry?;
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let meta = fs::symlink_metadata(&path)?;
                    if name.starts_with('.') || is_link(&meta) {
                        continue;
                    }
                    if recurse && meta.is_dir() {
                        dirs.push(path);
                        continue;
                    }
                    if !meta.is_file() {
                        continue;
                    }
                    if category == "work" {
                        if !is_artifact(&name) || name.eq_ignore_ascii_case("payload.bin") {
                            continue;
                        }
                    }
                    let modified = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs())
                        .unwrap_or_default();
                    files.push(json!({
                        "name": name,
                        "absPath": path.display().to_string(),
                        "relPath": relative(&root, &path)?,
                        "sizeBytes": meta.len(),
                        "modifiedEpochSec": modified,
                        "category": category,
                    }));
                }
            }
        }
        let rank = |cat: &str| match cat {
            "dist" => 0u8,
            "output" => 1u8,
            _ => 2u8,
        };
        files.sort_by(|a, b| {
            rank(a["category"].as_str().unwrap_or(""))
                .cmp(&rank(b["category"].as_str().unwrap_or("")))
                .then_with(|| a["relPath"].as_str().cmp(&b["relPath"].as_str()))
        });
        encode(files)
    }

    pub fn import_source(
        &self,
        task_id: String,
        project: String,
        req_json: String,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<Vec<String>, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let req = serde_json::from_str(&req_json)?;
            let pool = self.payload_pool.lock().clone();
            let result = pool.install(|| self.engine.import_source_sync(&project, &req, sink))?;
            Ok(paths_to_strings(result))
        })
    }

    pub fn unpack_partitions(
        &self,
        task_id: String,
        project: String,
        req_json: String,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<Vec<String>, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let req = serde_json::from_str(&req_json)?;
            let pool = self.payload_pool.lock().clone();
            let result =
                pool.install(|| self.engine.unpack_partitions_sync(&project, &req, sink))?;
            Ok(paths_to_strings(result))
        })
    }

    pub fn pack_partitions(
        &self,
        task_id: String,
        project: String,
        req_json: String,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<Vec<String>, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let req = serde_json::from_str(&req_json)?;
            let result = self.engine.pack_partitions_sync(&project, &req, sink)?;
            Ok(paths_to_strings(result))
        })
    }

    pub fn convert_images(
        &self,
        task_id: String,
        project: String,
        req_json: String,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<Vec<String>, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let req = serde_json::from_str(&req_json)?;
            let result = self.engine.convert_images_sync(&project, &req, sink)?;
            Ok(paths_to_strings(result))
        })
    }

    pub fn pack_super(
        &self,
        task_id: String,
        project: String,
        req_json: String,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<String, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let req = serde_json::from_str(&req_json)?;
            let result = self.engine.pack_super_sync(&project, &req, sink)?;
            Ok(serde_json::to_string(&result)?)
        })
    }

    pub fn pack_rom_zip(
        &self,
        task_id: String,
        project: String,
        req_json: String,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<String, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let req = serde_json::from_str(&req_json)?;
            let result = self.engine.pack_rom_zip_sync(&project, &req, sink)?;
            Ok(result.display().to_string())
        })
    }

    pub fn patch_metadata(
        &self,
        task_id: String,
        project: String,
        req_json: String,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<String, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let req = serde_json::from_str(&req_json)?;
            let result = self.engine.patch_metadata_sync(&project, &req, sink)?;
            Ok(serde_json::to_string(&result)?)
        })
    }

    pub fn scan_apks_json(
        &self,
        task_id: String,
        project: String,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<String, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let items = self.engine.scan_apks(&project, sink)?;
            let count = self.engine.backup_count(&project)?;
            Ok(json!({"items": items, "backupCount": count}).to_string())
        })
    }

    pub fn remove_apks_json(
        &self,
        project: String,
        rel_paths: Vec<String>,
        backup: bool,
    ) -> Result<String, FfiError> {
        let root = project_root(&self.engine.settings(), &project)?;
        for rel in &rel_paths {
            check_apk(&root, rel.trim())?;
        }
        let (removed, count) = self.engine.remove_apks(&project, &rel_paths, backup)?;
        encode(json!({"removed":removed, "backupCount":count}))
    }

    pub fn restore_apks_json(
        &self,
        project: String,
        rel_paths: Option<Vec<String>>,
    ) -> Result<String, FfiError> {
        let root = project_root(&self.engine.settings(), &project)?;
        let backup = checked_path(&root, ck_engine::project::APK_BACKUP_DIR, Access::List)?;
        let mut paths = rel_paths.unwrap_or_default();
        if paths.is_empty() && backup.is_dir() {
            let mut dirs = vec![backup.clone()];
            while let Some(dir) = dirs.pop() {
                for entry in fs::read_dir(dir)? {
                    let path = entry?.path();
                    let meta = fs::symlink_metadata(&path)?;
                    if is_link(&meta) {
                        continue;
                    }
                    if meta.is_dir() {
                        dirs.push(path);
                    } else if meta.is_file() && is_apk(&path) {
                        paths.push(relative(&backup, &path)?);
                    }
                }
            }
        }
        if paths.is_empty() {
            return encode(json!({"restored":0, "backupCount":0}));
        }
        for rel in &paths {
            check_apk(&root, rel)?;
        }
        let (restored, count) = self.engine.restore_apks(&project, Some(&paths))?;
        encode(json!({"restored":restored, "backupCount":count}))
    }

    pub fn inspect_file_json(
        &self,
        path: String,
        compute_sha256: bool,
    ) -> Result<String, FfiError> {
        encode(self.engine.inspect_file(Path::new(&path), compute_sha256)?)
    }

    pub fn inspect_file_with_name_json(
        &self,
        path: String,
        file_name_hint: Option<String>,
        compute_sha256: bool,
    ) -> Result<String, FfiError> {
        encode(self.engine.inspect_file_full_with_name(
            Path::new(&path),
            file_name_hint.as_deref(),
            compute_sha256,
        )?)
    }

    pub fn byte_calc_json(&self, value: String, unit: String) -> Result<String, FfiError> {
        let result = ck_oem::calculate_bytes(&value, &unit)?;
        encode(result)
    }

    pub fn merge_sparse(
        &self,
        task_id: String,
        inputs: Vec<String>,
        output: String,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<String, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let paths: Vec<PathBuf> = inputs.into_iter().map(PathBuf::from).collect();
            let bytes = ck_storage::merge_sparse_images(&paths, Path::new(&output), sink)?;
            Ok(json!({"outputPath":output, "mergedBytes":bytes}).to_string())
        })
    }

    pub fn trim_raw_image(
        &self,
        task_id: String,
        input: String,
        output: Option<String>,
        align_bytes: u64,
        callback: Arc<dyn FfiProgressCallback>,
    ) -> Result<String, FfiError> {
        self.with_task(&task_id, callback, |sink| {
            let (old, new) = ck_oem::trim_raw_image(
                Path::new(&input),
                output.as_deref().map(Path::new),
                align_bytes,
                sink,
            )?;
            Ok(
                json!({"outputPath":output.unwrap_or(input), "oldBytes":old, "newBytes":new})
                    .to_string(),
            )
        })
    }

    pub fn inspect_mpk_json(&self, path: String) -> Result<String, FfiError> {
        let entries = ck_oem::inspect_mpk(Path::new(&path))?;
        let entries: Vec<_> = entries
            .into_iter()
            .map(|entry| {
                json!({
                    "path": entry.path, "compress": entry.compress, "offset": entry.offset,
                    "size": entry.size, "compressedBytes": entry.compressed_size,
                })
            })
            .collect();
        encode(json!({"entries":entries}))
    }

    pub fn edit_fstab_json(
        &self,
        path: String,
        mode: String,
        dry_run: bool,
    ) -> Result<String, FfiError> {
        let mode = serde_json::from_value(mode.into()).map_err(CkError::from)?;
        let result = ck_oem::edit_fstab_file(Path::new(&path), mode, dry_run)?;
        encode(json!({"changedLines":result.changed_lines, "preview":result.preview}))
    }

    pub fn inspect_vbmeta_json(&self, path: String) -> Result<String, FfiError> {
        encode(ck_oem::inspect_vbmeta(Path::new(&path))?)
    }

    pub fn patch_vbmeta_flags_json(&self, path: String, flags: u32) -> Result<String, FfiError> {
        encode(ck_oem::patch_vbmeta_flags(Path::new(&path), flags)?)
    }

    pub fn avc_to_rules_json(&self, log_text: String) -> Result<String, FfiError> {
        let result = ck_oem::avc_log_to_rules(&log_text);
        encode(
            json!({"teRules":result.te_rules, "cilRules":result.cil_rules, "ruleCount":result.rule_count}),
        )
    }

    pub fn te_to_cil_json(&self, te_text: String) -> Result<String, FfiError> {
        encode(json!({"cilText":ck_oem::te_to_cil(&te_text)}))
    }
}

fn paths_to_strings(paths: Vec<PathBuf>) -> Vec<String> {
    paths.into_iter().map(|p| p.display().to_string()).collect()
}

#[cfg(unix)]
fn disk_space(root: &Path) -> CkResult<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(root.as_os_str().as_bytes())
        .map_err(|_| CkError::InvalidPath(root.into()))?;
    let mut stats = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: name is NUL-terminated and stats is writable. Only read it on success.
    let stats = unsafe {
        if libc::statvfs(name.as_ptr(), stats.as_mut_ptr()) != 0 {
            return Err(io::Error::last_os_error().into());
        }
        stats.assume_init()
    };
    let unit = stats.f_frsize as u64;
    Ok((
        (stats.f_bavail as u64).saturating_mul(unit),
        (stats.f_blocks as u64).saturating_mul(unit),
    ))
}

#[cfg(not(unix))]
fn disk_space(_: &Path) -> CkResult<(u64, u64)> {
    Ok((0, 0))
}

fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Also reject junctions and other reparse points.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn project_root(settings: &KitchenSettings, project: &str) -> CkResult<PathBuf> {
    let root = project_work_dir(settings, project)?;
    let meta = fs::symlink_metadata(&root)?;
    if !meta.is_dir() || is_link(&meta) {
        return Err(CkError::InvalidPath(root));
    }
    Ok(root)
}

#[derive(PartialEq)]
enum Access {
    List,
    File,
    Delete,
}

fn checked_path(root: &Path, rel: &str, access: Access) -> CkResult<PathBuf> {
    if rel.starts_with(['/', '\\']) || rel.contains([':', '\0']) {
        return Err(CkError::InvalidPath(rel.into()));
    }
    let path = sanitize_rel_path(root, rel)?;
    if path == root && access != Access::List {
        return Err(CkError::InvalidPath(path));
    }
    let mut current = root.to_path_buf();
    for part in path
        .strip_prefix(root)
        .map_err(|_| CkError::InvalidPath(path.clone()))?
    {
        #[cfg(windows)]
        if part.to_string_lossy().ends_with([' ', '.']) {
            return Err(CkError::InvalidPath(path));
        }
        current.push(part);
        match fs::symlink_metadata(&current) {
            Ok(meta) if is_link(&meta) && !(current == path && access == Access::Delete) => {
                return Err(CkError::InvalidPath(current));
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(path)
}

fn relative(root: &Path, path: &Path) -> CkResult<String> {
    let rel = path
        .strip_prefix(root)
        .map_err(|_| CkError::InvalidPath(path.into()))?;
    Ok(rel.to_string_lossy().replace('\\', "/"))
}

fn is_artifact(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    [
        ".img", ".bin", ".zip", ".dat", ".br", ".list", ".zst", ".zstd", ".gz", ".xz", ".lz4",
        ".bz2", ".sparse", ".raw", ".erofs", ".ext4", ".f2fs", ".dtbo", ".dtb", ".mpk", ".tar",
        ".tgz", ".apk",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
        || name.contains(".img_sparsechunk.")
}

fn is_apk(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("apk"))
}

fn check_apk(root: &Path, rel: &str) -> CkResult<()> {
    let target = checked_path(root, rel, Access::File)?;
    let backup = ck_engine::project::APK_BACKUP_DIR;
    if !is_apk(&target) || target.starts_with(root.join(backup)) {
        return Err(CkError::InvalidPath(target));
    }
    checked_path(root, &format!("{backup}/{rel}"), Access::File)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Callback {
        values: Mutex<Vec<u64>>,
        levels: Mutex<Vec<String>>,
    }

    impl FfiProgressCallback for Callback {
        fn on_progress(&self, _: String, current: u64, total: u64, _: String) {
            assert_eq!(total, 100);
            self.values.lock().push(current);
        }
        fn on_log(&self, level: String, _: String) {
            self.levels.lock().push(level);
        }
    }

    #[test]
    fn text_guard_rejects_binary_and_oversized_utf8() {
        assert!(validate_text("a\t\r\n文本").is_ok());
        for control in ['\0', '\u{1b}', '\u{7f}'] {
            assert!(validate_text(&format!("abc{control}")).is_err());
        }
        let limit = "é".repeat(MAX_TEXT_BYTES as usize / 2);
        assert!(validate_text(&limit).is_ok());
        assert!(validate_text(&(limit + "x")).is_err());
    }

    #[test]
    fn duplicate_tasks_cannot_replace_tokens_and_panics_unregister() {
        let temp = tempfile::tempdir().unwrap();
        let bridge = KitchenBridge::new(
            temp.path().join("work").display().to_string(),
            temp.path().join("settings.json").display().to_string(),
            1,
        )
        .unwrap();
        assert_eq!(bridge.effective_threads(), 1);
        assert_eq!(bridge.set_thread_limit(30).unwrap(), 16);
        assert_eq!(bridge.effective_threads(), 16);
        let callback = Arc::new(Callback::default());
        let result = bridge.with_task("id", callback.clone(), |sink| {
            assert!(matches!(
                bridge.with_task("id", callback.clone(), |_| Ok(())),
                Err(FfiError::InvalidInput { .. })
            ));
            sink.progress(None, "");
            sink.progress(Some(-1.0), "");
            sink.progress(Some(75.9), "");
            sink.progress(Some(101.0), "");
            sink.info("start");
            sink.warn("warning");
            sink.error("error");
            assert!(bridge.cancel_task("id".into()));
            sink.check_canceled()
        });
        assert!(matches!(result, Err(FfiError::Canceled { .. })));
        assert_eq!(*callback.values.lock(), [0, 0, 0, 76, 100]);
        assert_eq!(*callback.levels.lock(), ["info", "warn", "error"]);
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = bridge.with_task::<()>("id", callback.clone(), |_| panic!("test cleanup"));
        }));
        assert!(panic.is_err());
        assert!(!bridge.cancel_task("early".into()));
        assert!(matches!(
            bridge.with_task::<()>("early", callback.clone(), |_| panic!(
                "pre-canceled task ran"
            )),
            Err(FfiError::Canceled { .. })
        ));
        assert_eq!(bridge.payload_pool.lock().current_num_threads(), 16);
        bridge
            .with_task("id", callback, |sink| sink.check_canceled())
            .unwrap();
    }
}
