//! Cervine Kitchen ROM orchestration engine: settings, project workspace manager,
//! async job scheduler, unpack/pack/convert/super/ZIP pipelines, and MCP JSON-RPC handler.

pub mod jobs;
pub mod mcp;
pub mod models;
pub mod pipeline;
pub mod project;
pub mod settings;

pub use jobs::{JobManager, JobProgressSink};
pub use mcp::{handle_mcp_request, handle_mcp_request_optional};
pub use models::{
    ApkItem, ConvertRequest, DetailRow, DetailSection, DeviceBuildInfo, FileInspectResult,
    ImportRequest, JobInfo, JobStatus, KitchenEvent, PackRequest, PackSuperRequest, PackZipRequest,
    PartitionDetails, PartitionEntry, PatchMetadataRequest, ProjectDetailSummary, ProjectSummary,
    UnpackRequest,
};
pub use pipeline::PartitionPatchOutcome;
pub use project::{
    backup_count, create_project, delete_partition, delete_partition_entry, delete_project,
    derive_partition_name, inspect_file_full, inspect_file_full_with_name,
    inspect_partition_details, inspect_partition_entry_details, is_reserved_project_dir_name,
    list_projects, load_parts_info, parse_device_build_info, project_config_dir, project_dist_dir,
    project_images_dir, project_output_dir, project_source_dir, project_summary,
    project_unpacked_dir, project_work_dir, remove_apks, rename_project, restore_apks,
    save_parts_info, scan_apks, scan_partitions, validate_partition_name, validate_project_name,
    PartRecord, PartsInfoMap, DIST_DIR_NAME, IMAGES_DIR_NAME, OUTPUT_DIR_NAME, SOURCE_DIR_NAME,
    STAGE_IMAGES, STAGE_OUTPUT, STAGE_SOURCE, STAGE_UNPACKED, STAGE_WORK, UNPACKED_DIR_NAME,
};
pub use settings::{KitchenSettings, ProjectStructure, SettingsPatch};

use ck_common::{CkError, CkResult, ProgressSink};
use ck_oem::{ToolStatus, ToolchainManager};
use ck_storage::SuperInfo;
use parking_lot::RwLock;
use std::path::{Path, PathBuf};

/// Central facade holding persistent settings, async job scheduler, and toolchain registry.
pub struct KitchenEngine {
    settings: RwLock<KitchenSettings>,
    config_path: Option<PathBuf>,
    jobs: JobManager,
    toolchain: RwLock<ToolchainManager>,
}

impl KitchenEngine {
    pub fn new(settings: KitchenSettings, config_path: Option<PathBuf>) -> Self {
        let toolchain = ToolchainManager::new(settings.external_tools_path());
        Self {
            settings: RwLock::new(settings),
            config_path,
            jobs: JobManager::new(),
            toolchain: RwLock::new(toolchain),
        }
    }

    pub fn from_config_path(config_path: PathBuf) -> CkResult<Self> {
        let settings = if config_path.is_file() {
            KitchenSettings::load(&config_path)?
        } else {
            KitchenSettings::default()
        };
        Ok(Self::new(settings, Some(config_path)))
    }

    pub fn with_work_root(work_root: impl Into<PathBuf>) -> Self {
        Self::new(KitchenSettings::with_work_root(work_root), None)
    }

    pub fn settings(&self) -> KitchenSettings {
        self.settings.read().clone()
    }

    pub fn config_path(&self) -> Option<&Path> {
        self.config_path.as_deref()
    }

    pub fn update_settings(&self, patch: SettingsPatch) -> CkResult<KitchenSettings> {
        let updated = {
            let mut guard = self.settings.write();
            guard.apply_patch(patch);
            guard.clone()
        };
        self.sync_toolchain_and_persist(&updated)?;
        self.jobs
            .emit_workspace_changed(updated.active_project.clone());
        Ok(updated)
    }

    pub fn set_settings(&self, new_settings: KitchenSettings) -> CkResult<KitchenSettings> {
        {
            let mut guard = self.settings.write();
            *guard = new_settings.clone();
        }
        self.sync_toolchain_and_persist(&new_settings)?;
        self.jobs
            .emit_workspace_changed(new_settings.active_project.clone());
        Ok(new_settings)
    }

    fn sync_toolchain_and_persist(&self, settings: &KitchenSettings) -> CkResult<()> {
        self.toolchain
            .write()
            .set_external_tools_dir(settings.external_tools_path());
        if let Some(cfg) = &self.config_path {
            settings.save(cfg)?;
        }
        Ok(())
    }

    pub fn toolchain(&self) -> ToolchainManager {
        self.toolchain.read().clone()
    }

    pub fn list_toolchains(&self) -> Vec<ToolStatus> {
        self.toolchain.read().list_tools()
    }

    pub fn jobs(&self) -> &JobManager {
        &self.jobs
    }

    // ========================================================================
    // Project & Workspace Operations
    // ========================================================================

    pub fn list_projects(&self) -> CkResult<Vec<ProjectSummary>> {
        let settings = self.settings();
        project::list_projects(&settings)
    }

    pub fn create_project(&self, name: &str) -> CkResult<ProjectSummary> {
        let settings = self.settings();
        let summary = project::create_project(&settings, name)?;
        self.select_project(&summary.name)?;
        Ok(summary)
    }

    pub fn select_project(&self, name: &str) -> CkResult<String> {
        let valid = validate_project_name(name)?;
        let settings = self.settings();
        let work = project_work_dir(&settings, &valid)?;
        if !work.is_dir() {
            return Err(CkError::NotFound(format!("project '{valid}' not found")));
        }
        let updated = {
            let mut guard = self.settings.write();
            guard.active_project = Some(valid.clone());
            guard.clone()
        };
        self.sync_toolchain_and_persist(&updated)?;
        self.jobs.emit_workspace_changed(Some(valid.clone()));
        Ok(valid)
    }

    pub fn rename_project(&self, old_name: &str, new_name: &str) -> CkResult<ProjectSummary> {
        let settings = self.settings();
        let summary = project::rename_project(&settings, old_name, new_name)?;
        if settings.active_project.as_deref() == Some(old_name) {
            let updated = {
                let mut guard = self.settings.write();
                guard.active_project = Some(summary.name.clone());
                guard.clone()
            };
            self.sync_toolchain_and_persist(&updated)?;
        }
        self.jobs.emit_workspace_changed(Some(summary.name.clone()));
        Ok(summary)
    }

    pub fn delete_project(&self, name: &str) -> CkResult<()> {
        let settings = self.settings();
        project::delete_project(&settings, name)?;
        if settings.active_project.as_deref() == Some(name) {
            let updated = {
                let mut guard = self.settings.write();
                guard.active_project = None;
                guard.clone()
            };
            self.sync_toolchain_and_persist(&updated)?;
        }
        self.jobs.emit_workspace_changed(None);
        Ok(())
    }

    pub fn project_summary(&self, project: &str) -> CkResult<ProjectDetailSummary> {
        let settings = self.settings();
        project::project_summary(&settings, project)
    }

    pub fn scan_partitions(&self, project: &str) -> CkResult<Vec<PartitionEntry>> {
        let settings = self.settings();
        project::scan_partitions(&settings, project)
    }

    pub fn inspect_partition_details(
        &self,
        project: &str,
        part_name: &str,
    ) -> CkResult<PartitionDetails> {
        let settings = self.settings();
        project::inspect_partition_details(&settings, project, part_name)
    }

    pub fn inspect_partition_entry_details(
        &self,
        project: &str,
        file_name: &str,
        in_output: Option<bool>,
    ) -> CkResult<PartitionDetails> {
        project::inspect_partition_entry_details(&self.settings(), project, file_name, in_output)
    }

    pub fn inspect_file_full_with_name(
        &self,
        path: &Path,
        file_name_hint: Option<&str>,
        compute_sha256: bool,
    ) -> CkResult<FileInspectResult> {
        project::inspect_file_full_with_name(path, file_name_hint, compute_sha256)
    }

    pub fn delete_partition_entry(
        &self,
        project: &str,
        file_name: &str,
        in_output: Option<bool>,
    ) -> CkResult<()> {
        project::delete_partition_entry(&self.settings(), project, file_name, in_output)?;
        self.jobs.emit_workspace_changed(Some(project.to_string()));
        Ok(())
    }

    pub fn inspect_file(&self, path: &Path, compute_sha256: bool) -> CkResult<FileInspectResult> {
        project::inspect_file_full(path, compute_sha256)
    }

    pub fn delete_partition(&self, project: &str, part_name: &str) -> CkResult<()> {
        let settings = self.settings();
        project::delete_partition(&settings, project, part_name)?;
        self.jobs.emit_workspace_changed(Some(project.to_string()));
        Ok(())
    }

    // ========================================================================
    // APK Manager
    // ========================================================================

    pub fn scan_apks(&self, project: &str, sink: &dyn ProgressSink) -> CkResult<Vec<ApkItem>> {
        let settings = self.settings();
        project::scan_apks(&settings, project, sink)
    }

    pub fn backup_count(&self, project: &str) -> CkResult<usize> {
        let settings = self.settings();
        project::backup_count(&settings, project)
    }

    pub fn remove_apks(
        &self,
        project: &str,
        rel_paths: &[String],
        backup: bool,
    ) -> CkResult<(usize, usize)> {
        let settings = self.settings();
        let res = project::remove_apks(&settings, project, rel_paths, backup)?;
        self.jobs.emit_workspace_changed(Some(project.to_string()));
        Ok(res)
    }

    pub fn restore_apks(
        &self,
        project: &str,
        rel_paths: Option<&[String]>,
    ) -> CkResult<(usize, usize)> {
        let settings = self.settings();
        let res = project::restore_apks(&settings, project, rel_paths)?;
        self.jobs.emit_workspace_changed(Some(project.to_string()));
        Ok(res)
    }

    // ========================================================================
    // Synchronous Pipelines (for CLI & Direct Execution)
    // ========================================================================

    pub fn import_source_sync(
        &self,
        project: &str,
        req: &ImportRequest,
        sink: &dyn ProgressSink,
    ) -> CkResult<Vec<PathBuf>> {
        let settings = self.settings();
        let tc = self.toolchain();
        pipeline::import_source(&settings, &tc, project, req, sink)
    }

    pub fn unpack_partitions_sync(
        &self,
        project: &str,
        req: &UnpackRequest,
        sink: &dyn ProgressSink,
    ) -> CkResult<Vec<PathBuf>> {
        let settings = self.settings();
        let tc = self.toolchain();
        pipeline::unpack_partitions(&settings, &tc, project, req, sink)
    }

    pub fn pack_partitions_sync(
        &self,
        project: &str,
        req: &PackRequest,
        sink: &dyn ProgressSink,
    ) -> CkResult<Vec<PathBuf>> {
        let settings = self.settings();
        let tc = self.toolchain();
        pipeline::pack_partitions(&settings, &tc, project, req, sink)
    }

    pub fn convert_images_sync(
        &self,
        project: &str,
        req: &ConvertRequest,
        sink: &dyn ProgressSink,
    ) -> CkResult<Vec<PathBuf>> {
        let settings = self.settings();
        pipeline::convert_images(&settings, project, req, sink)
    }

    pub fn pack_super_sync(
        &self,
        project: &str,
        req: &PackSuperRequest,
        sink: &dyn ProgressSink,
    ) -> CkResult<SuperInfo> {
        let settings = self.settings();
        pipeline::pack_super(&settings, project, req, sink)
    }

    pub fn pack_rom_zip_sync(
        &self,
        project: &str,
        req: &PackZipRequest,
        sink: &dyn ProgressSink,
    ) -> CkResult<PathBuf> {
        let settings = self.settings();
        pipeline::pack_rom_zip(&settings, project, req, sink)
    }

    pub fn patch_metadata_sync(
        &self,
        project: &str,
        req: &PatchMetadataRequest,
        sink: &dyn ProgressSink,
    ) -> CkResult<Vec<pipeline::PartitionPatchOutcome>> {
        let settings = self.settings();
        pipeline::patch_metadata(&settings, project, req, sink)
    }

    // ========================================================================
    // Async Job Launchers (Return jobId Immediately)
    // ========================================================================

    pub fn start_import(&self, project: String, req: ImportRequest) -> String {
        let settings = self.settings();
        let tc = self.toolchain();
        let proj = project.clone();
        self.jobs.spawn_blocking_job(
            format!("Import source into {project}"),
            Some(project),
            move |sink| {
                pipeline::import_source(&settings, &tc, &proj, &req, sink)?;
                Ok(())
            },
        )
    }

    pub fn start_unpack(&self, project: String, req: UnpackRequest) -> String {
        let settings = self.settings();
        let tc = self.toolchain();
        let proj = project.clone();
        self.jobs.spawn_blocking_job(
            format!("Unpack partitions ({project})"),
            Some(project),
            move |sink| {
                pipeline::unpack_partitions(&settings, &tc, &proj, &req, sink)?;
                Ok(())
            },
        )
    }

    pub fn start_pack(&self, project: String, req: PackRequest) -> String {
        let settings = self.settings();
        let tc = self.toolchain();
        let proj = project.clone();
        self.jobs.spawn_blocking_job(
            format!("Pack partitions ({project})"),
            Some(project),
            move |sink| {
                pipeline::pack_partitions(&settings, &tc, &proj, &req, sink)?;
                Ok(())
            },
        )
    }

    pub fn start_convert(&self, project: String, req: ConvertRequest) -> String {
        let settings = self.settings();
        let proj = project.clone();
        self.jobs.spawn_blocking_job(
            format!("Convert images ({project})"),
            Some(project),
            move |sink| {
                pipeline::convert_images(&settings, &proj, &req, sink)?;
                Ok(())
            },
        )
    }

    pub fn start_pack_super(&self, project: String, req: PackSuperRequest) -> String {
        let settings = self.settings();
        let proj = project.clone();
        self.jobs.spawn_blocking_job(
            format!("Pack super.img ({project})"),
            Some(project),
            move |sink| {
                pipeline::pack_super(&settings, &proj, &req, sink)?;
                Ok(())
            },
        )
    }

    pub fn start_pack_zip(&self, project: String, req: PackZipRequest) -> String {
        let settings = self.settings();
        let proj = project.clone();
        self.jobs.spawn_blocking_job(
            format!("Pack ROM ZIP ({project})"),
            Some(project),
            move |sink| {
                pipeline::pack_rom_zip(&settings, &proj, &req, sink)?;
                Ok(())
            },
        )
    }

    pub fn start_patch_metadata(&self, project: String, req: PatchMetadataRequest) -> String {
        let settings = self.settings();
        let proj = project.clone();
        self.jobs.spawn_blocking_job(
            format!("Patch metadata ({project})"),
            Some(project),
            move |sink| {
                pipeline::patch_metadata(&settings, &proj, &req, sink)?;
                Ok(())
            },
        )
    }

    // ========================================================================
    // MCP JSON-RPC 2.0 Handler
    // ========================================================================

    pub fn handle_request_optional(&self, raw: &serde_json::Value) -> Option<serde_json::Value> {
        mcp::handle_mcp_request_optional(self, raw)
    }

    pub fn handle_request(&self, raw: &serde_json::Value) -> serde_json::Value {
        self.handle_request_optional(raw)
            .unwrap_or(serde_json::Value::Null)
    }

    pub fn handle_mcp(&self, body: &serde_json::Value) -> serde_json::Value {
        self.handle_request(body)
    }
}
