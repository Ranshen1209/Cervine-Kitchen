use ck_common::LogLevel;
use ck_media::ApkEntry;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub source_path: String,
    #[serde(default)]
    pub images_path: String,
    #[serde(default)]
    pub unpacked_path: String,
    pub output_path: String,
    #[serde(default)]
    pub dist_path: String,
    pub partition_count: usize,
    pub unpacked_count: usize,
    pub total_bytes: u64,
    pub modified_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceBuildInfo {
    pub brand: Option<String>,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub market_name: Option<String>,
    pub device: Option<String>,
    pub android_version: Option<String>,
    pub sdk_version: Option<String>,
    pub os_version: Option<String>,
    pub incremental: Option<String>,
    pub security_patch: Option<String>,
    pub build_date: Option<String>,
    pub abi: Option<String>,
    pub fingerprint: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartitionEntry {
    pub name: String,
    pub file_name: String,
    pub path: String,
    pub kind: String,
    pub format: String,
    pub size_bytes: u64,
    pub has_fs_config: bool,
    pub has_file_contexts: bool,
    pub fs_type_hint: Option<String>,
    pub in_output: bool,
    #[serde(default)]
    pub stage: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectDetailSummary {
    pub project: String,
    pub work_path: String,
    #[serde(default)]
    pub source_path: String,
    #[serde(default)]
    pub images_path: String,
    #[serde(default)]
    pub unpacked_path: String,
    pub output_path: String,
    #[serde(default)]
    pub dist_path: String,
    pub total_bytes: u64,
    pub file_count: usize,
    pub dir_count: usize,
    pub device: DeviceBuildInfo,
    pub partitions: Vec<PartitionEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailRow {
    pub key: String,
    pub value: String,
}

impl DetailRow {
    pub fn new(key: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            value: value.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetailSection {
    pub title: String,
    pub rows: Vec<DetailRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PartitionDetails {
    pub name: String,
    pub format: String,
    pub size_bytes: u64,
    pub sections: Vec<DetailSection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInspectResult {
    pub path: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub format: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub details: Vec<DetailRow>,
}

/// CamelCase DTO aligning `ck_media::ApkEntry` with `docs/API_CONTRACT.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkItem {
    pub id: String,
    pub package_name: String,
    pub label: String,
    pub version_name: String,
    pub version_code: u64,
    pub min_sdk: u32,
    pub target_sdk: u32,
    pub partition: String,
    pub category: String,
    pub rel_path: String,
    pub size_bytes: u64,
    pub icon_data_url: Option<String>,
}

impl From<ApkEntry> for ApkItem {
    fn from(src: ApkEntry) -> Self {
        Self {
            id: src.id,
            package_name: src.package_name,
            label: src.label,
            version_name: src.version_name,
            version_code: src.version_code,
            min_sdk: src.min_sdk.unwrap_or(0),
            target_sdk: src.target_sdk.unwrap_or(0),
            partition: src.partition,
            category: src.category,
            rel_path: src.rel_path,
            size_bytes: src.size_bytes,
            icon_data_url: src.icon_data_url,
        }
    }
}

// ============================================================================
// Operation Request DTOs
// ============================================================================

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ImportRequest {
    pub source_path: String,
    pub source_name: Option<String>,
    pub auto_unpack: Option<bool>,
    pub keep_source_archive: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct UnpackRequest {
    pub partitions: Vec<String>,
    pub source_kind: Option<String>,
    pub delete_source: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackRequest {
    pub partitions: Vec<String>,
    pub output_format: String,
    pub fs_convert: bool,
    pub origin_fs: Option<String>,
    pub target_fs: Option<String>,
    pub erofs_compression: String,
    pub erofs_level: u32,
    pub erofs_legacy_compress: bool,
    pub ext4_packer: String,
    pub ext4_keep_origin_size: bool,
    pub f2fs_read_only: bool,
    pub f2fs_compress: bool,
    pub brotli_quality: u32,
    pub dat_version: u32,
    pub utc_timestamp: Option<u64>,
    pub patch_fs_config: bool,
    pub patch_file_contexts: bool,
    pub remove_source_dir: bool,
}

impl Default for PackRequest {
    fn default() -> Self {
        Self {
            partitions: Vec::new(),
            output_format: "raw".to_string(),
            fs_convert: false,
            origin_fs: None,
            target_fs: None,
            erofs_compression: "lz4hc".to_string(),
            erofs_level: 9,
            erofs_legacy_compress: false,
            ext4_packer: "mke2fs".to_string(),
            ext4_keep_origin_size: false,
            f2fs_read_only: false,
            f2fs_compress: false,
            brotli_quality: 4,
            dat_version: 4,
            utc_timestamp: None,
            patch_fs_config: true,
            patch_file_contexts: true,
            remove_source_dir: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConvertRequest {
    pub files: Vec<String>,
    pub src_format: String,
    pub dst_format: String,
    pub brotli_quality: u32,
    pub zstd_level: u32,
    pub dat_version: u32,
    pub delete_source: bool,
}

impl Default for ConvertRequest {
    fn default() -> Self {
        Self {
            files: Vec::new(),
            src_format: "auto".to_string(),
            dst_format: "raw".to_string(),
            brotli_quality: 4,
            zstd_level: 5,
            dat_version: 4,
            delete_source: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackSuperRequest {
    pub partitions: Vec<String>,
    pub group_name: String,
    pub block_device_name: String,
    pub super_size_bytes: u64,
    pub slot_mode: String,
    pub sparse: bool,
    pub readonly: bool,
    pub delete_source: bool,
}

impl Default for PackSuperRequest {
    fn default() -> Self {
        Self {
            partitions: Vec::new(),
            group_name: "qti_dynamic_partitions".to_string(),
            block_device_name: "super".to_string(),
            super_size_bytes: 0,
            slot_mode: "virtual_ab".to_string(),
            sparse: true,
            readonly: true,
            delete_source: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackZipRequest {
    pub output_path: Option<String>,
    pub hybrid_mode: bool,
    pub device_code: Option<String>,
    pub zstd_threshold_mb: Option<u64>,
    #[serde(default)]
    pub images: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PatchMetadataRequest {
    pub partitions: Vec<String>,
    pub patch_fs_config: bool,
    pub patch_file_contexts: bool,
}

impl Default for PatchMetadataRequest {
    fn default() -> Self {
        Self {
            partitions: Vec::new(),
            patch_fs_config: true,
            patch_file_contexts: true,
        }
    }
}

// ============================================================================
// Job & Real-Time Event DTOs
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Running,
    Completed,
    Failed,
    Canceled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobInfo {
    pub job_id: String,
    pub title: String,
    pub project: Option<String>,
    pub status: JobStatus,
    pub percent: Option<f32>,
    pub message: String,
    pub started_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum KitchenEvent {
    #[serde(rename_all = "camelCase")]
    JobStarted {
        job_id: String,
        title: String,
        started_at: String,
    },
    #[serde(rename_all = "camelCase")]
    JobProgress {
        job_id: String,
        percent: Option<f32>,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        step: Option<usize>,
        #[serde(skip_serializing_if = "Option::is_none")]
        total_steps: Option<usize>,
    },
    #[serde(rename_all = "camelCase")]
    JobLog {
        job_id: Option<String>,
        level: LogLevel,
        message: String,
        timestamp: String,
    },
    #[serde(rename_all = "camelCase")]
    JobFinished {
        job_id: String,
        status: JobStatus,
        duration_ms: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    WorkspaceChanged { project: Option<String> },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kitchen_events_serialize_matching_api_contract() {
        let ev = KitchenEvent::JobStarted {
            job_id: "j1".into(),
            title: "Unpack".into(),
            started_at: "2026-12-19T10:00:00Z".into(),
        };
        let v = serde_json::to_value(&ev).unwrap();
        assert_eq!(v["type"], "job_started");
        assert_eq!(v["jobId"], "j1");
        assert_eq!(v["startedAt"], "2026-12-19T10:00:00Z");

        let fin = KitchenEvent::JobFinished {
            job_id: "j1".into(),
            status: JobStatus::Completed,
            duration_ms: 42,
            error: None,
        };
        let v = serde_json::to_value(&fin).unwrap();
        assert_eq!(v["type"], "job_finished");
        assert_eq!(v["status"], "completed");
        assert_eq!(v["durationMs"], 42);
        assert!(v.get("error").is_none());

        let ws = KitchenEvent::WorkspaceChanged {
            project: Some("demo".into()),
        };
        let v = serde_json::to_value(&ws).unwrap();
        assert_eq!(v["type"], "workspace_changed");
        assert_eq!(v["project"], "demo");
    }
}
