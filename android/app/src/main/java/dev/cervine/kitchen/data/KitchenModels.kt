package dev.cervine.kitchen.data

import androidx.compose.runtime.Immutable
import dev.cervine.kitchen.ui.theme.KitchenAppearanceConfig
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Immutable
@Serializable
data class KitchenEngineSettings(
    val workRoot: String = "",
    val projectStructure: String = "layered",
    val autoUnpack: Boolean = false,
    val keepImportedArchive: Boolean = false,
    val selinuxPatch: Boolean = true,
    val threads: Int = 2,
    val externalToolsDir: String = "",
    val activeProject: String? = null,
)

@Serializable
data class KitchenSettingsPatch(
    val projectStructure: String? = null,
    val autoUnpack: Boolean? = null,
    val keepImportedArchive: Boolean? = null,
    val selinuxPatch: Boolean? = null,
    val threads: Int? = null,
)

@Immutable
@Serializable
data class WorkspaceStorageStats(
    val workRoot: String = "",
    val usedBytes: Long = 0L,
    val availableBytes: Long = 0L,
    val totalBytes: Long = 0L,
    val projectCount: Int = 0,
)

@Immutable
@Serializable
data class ProjectSummaryDto(
    val name: String,
    val path: String = "",
    val sourcePath: String = "",
    val imagesPath: String = "",
    val unpackedPath: String = "",
    val outputPath: String = "",
    val distPath: String = "",
    val partitionCount: Int = 0,
    val unpackedCount: Int = 0,
    val totalBytes: Long = 0L,
    val modifiedAt: String = "",
)

@Serializable
data class ProjectsListDto(
    val activeProject: String? = null,
    val projects: List<ProjectSummaryDto> = emptyList(),
)

@Immutable
@Serializable
data class DeviceBuildInfoDto(
    val brand: String? = null,
    val manufacturer: String? = null,
    val model: String? = null,
    val marketName: String? = null,
    val device: String? = null,
    val androidVersion: String? = null,
    val sdkVersion: String? = null,
    val osVersion: String? = null,
    val incremental: String? = null,
    val securityPatch: String? = null,
    val buildDate: String? = null,
    val abi: String? = null,
    val fingerprint: String? = null,
) {
    fun hasAnyValue(): Boolean =
        !marketName.isNullOrBlank() ||
            !model.isNullOrBlank() ||
            !device.isNullOrBlank() ||
            !osVersion.isNullOrBlank() ||
            !androidVersion.isNullOrBlank() ||
            !incremental.isNullOrBlank() ||
            !abi.isNullOrBlank()
}

@Immutable
@Serializable
data class PartitionEntryDto(
    val name: String,
    val fileName: String = "",
    val path: String = "",
    val kind: String = "image",
    val format: String = "unknown",
    val sizeBytes: Long = 0L,
    val hasFsConfig: Boolean = false,
    val hasFileContexts: Boolean = false,
    val fsTypeHint: String? = null,
    val inOutput: Boolean = false,
    val stage: String = "",
) {
    val isUnpackedDir: Boolean
        get() = kind.equals("directory", ignoreCase = true) ||
            kind.equals("dir", ignoreCase = true) ||
            kind.equals("unpacked", ignoreCase = true)

    val isContainer: Boolean
        get() = kind.equals("payload", ignoreCase = true) ||
            kind.equals("super", ignoreCase = true) ||
            format.equals("payload", ignoreCase = true) ||
            format.equals("super", ignoreCase = true) ||
            fileName.equals("UPDATE.APP", ignoreCase = true)

    val resolvedStage: String
        get() = stage.ifBlank {
            when {
                inOutput -> "output"
                isUnpackedDir -> "work"
                else -> "work"
            }
        }

    val entrySpec: String
        get() {
            val leaf = fileName.ifBlank { name }
            return when (resolvedStage) {
                "source" -> "source/$leaf"
                "images" -> "images/$leaf"
                "unpacked" -> "unpacked/$leaf"
                "output" -> "out/$leaf"
                else -> "${if (inOutput) "out" else "work"}/$leaf"
            }
        }

    val stageLabel: String
        get() = when (resolvedStage) {
            "source" -> "source/"
            "images" -> "images/"
            "unpacked" -> "unpacked/"
            "output" -> "output/"
            else -> if (inOutput) "output/" else "工作区"
        }

    val browseRelPath: String
        get() = if (resolvedStage == "unpacked") "unpacked/$name" else name
}

@Immutable
@Serializable
data class ProjectDetailSummaryDto(
    val project: String,
    val workPath: String = "",
    val sourcePath: String = "",
    val imagesPath: String = "",
    val unpackedPath: String = "",
    val outputPath: String = "",
    val distPath: String = "",
    val totalBytes: Long = 0L,
    val fileCount: Int = 0,
    val dirCount: Int = 0,
    val device: DeviceBuildInfoDto = DeviceBuildInfoDto(),
    val partitions: List<PartitionEntryDto> = emptyList(),
)

@Immutable
@Serializable
data class DetailRowDto(
    val key: String,
    val value: String,
)

@Immutable
@Serializable
data class DetailSectionDto(
    val title: String,
    val rows: List<DetailRowDto> = emptyList(),
)

@Immutable
@Serializable
data class PartitionDetailsDto(
    val name: String,
    val format: String = "unknown",
    val sizeBytes: Long = 0L,
    val sections: List<DetailSectionDto> = emptyList(),
)

@Immutable
@Serializable
data class FileInspectResultDto(
    val path: String = "",
    val fileName: String = "",
    val sizeBytes: Long = 0L,
    val format: String = "unknown",
    val sha256: String? = null,
    val details: List<DetailRowDto> = emptyList(),
)

@Immutable
@Serializable
data class WorkspaceDirEntryDto(
    val name: String,
    val relPath: String,
    val isDir: Boolean = false,
    val isSymlink: Boolean = false,
    val sizeBytes: Long = 0L,
    val symlinkTarget: String? = null,
)

@Immutable
@Serializable
data class OutputFileEntryDto(
    val name: String,
    val absPath: String,
    val relPath: String,
    val sizeBytes: Long = 0L,
    val modifiedEpochSec: Long = 0L,
    val category: String = "output",
)

@Immutable
@Serializable
data class ApkItemDto(
    val id: String,
    val packageName: String = "",
    val label: String = "",
    val versionName: String = "",
    val versionCode: Long = 0L,
    val minSdk: Int = 0,
    val targetSdk: Int = 0,
    val partition: String = "",
    val category: String = "",
    val relPath: String = "",
    val sizeBytes: Long = 0L,
    val iconDataUrl: String? = null,
)

@Immutable
@Serializable
data class ApkScanResultDto(
    val items: List<ApkItemDto> = emptyList(),
    val backupCount: Int = 0,
)

@Serializable
data class ApkMutationResultDto(
    val removed: Int = 0,
    val restored: Int = 0,
    val backupCount: Int = 0,
)

@Immutable
@Serializable
data class ToolStatusDto(
    val name: String,
    val available: Boolean = false,
    val builtin: Boolean = false,
    val path: String? = null,
    val version: String? = null,
)

@Immutable
@Serializable
data class ByteCalcResultDto(
    val bytes: ULong = 0uL,
    val aligned4k: ULong = 0uL,
    val aligned1m: ULong = 0uL,
    val hex: String = "0x0",
    val human: String = "0 B",
    val sectors512: ULong = 0uL,
    val blocks4k: ULong = 0uL,
    @SerialName("formatted_table")
    val formattedTable: String = "",
)

@Immutable
@Serializable
data class SparseMergeResultDto(
    val outputPath: String = "",
    val mergedBytes: Long = 0L,
)

@Immutable
@Serializable
data class TrimRawResultDto(
    val outputPath: String = "",
    val oldBytes: Long = 0L,
    val newBytes: Long = 0L,
)

@Immutable
@Serializable
data class MpkEntryDto(
    val path: String,
    val compress: Int = 0,
    val offset: Long = 0L,
    val size: Long = 0L,
    val compressedBytes: Long? = null,
)

@Immutable
@Serializable
data class MpkInspectResultDto(
    val entries: List<MpkEntryDto> = emptyList(),
)

@Immutable
@Serializable
data class FstabEditResultDto(
    val changedLines: Int = 0,
    val preview: String = "",
)

@Immutable
@Serializable
data class VbmetaInfoDto(
    val magic: String = "",
    @SerialName("libavb_version_major")
    val libavbVersionMajor: UInt = 0u,
    @SerialName("libavb_version_minor")
    val libavbVersionMinor: UInt = 0u,
    @SerialName("algorithm_type")
    val algorithmType: UInt = 0u,
    @SerialName("rollback_index")
    val rollbackIndex: ULong = 0uL,
    val flags: UInt = 0u,
    @SerialName("release_string")
    val releaseString: String = "",
    @SerialName("hashtree_disabled")
    val hashtreeDisabled: Boolean = false,
    @SerialName("verification_disabled")
    val verificationDisabled: Boolean = false,
)

@Immutable
@Serializable
data class SelinuxAuditResultDto(
    val teRules: String = "",
    val cilRules: String = "",
    val ruleCount: Int = 0,
)

@Immutable
@Serializable
data class Te2CilResultDto(
    val cilText: String = "",
)

// ============================================================================
// Pipeline Request DTOs (camelCase matching crates/ck-engine/src/models.rs)
// ============================================================================

@Serializable
data class ImportRequestDto(
    val sourcePath: String,
    val sourceName: String? = null,
    val autoUnpack: Boolean? = null,
    val keepSourceArchive: Boolean? = null,
)

@Serializable
data class UnpackRequestDto(
    val partitions: List<String> = emptyList(),
    val sourceKind: String? = null,
    val deleteSource: Boolean = false,
)

@Serializable
data class PackRequestDto(
    val partitions: List<String>,
    val outputFormat: String = "raw",
    val fsConvert: Boolean = false,
    val originFs: String? = null,
    val targetFs: String? = null,
    val erofsCompression: String = "lz4hc",
    val erofsLevel: Int = 9,
    val erofsLegacyCompress: Boolean = false,
    val ext4Packer: String = "builtin",
    val ext4KeepOriginSize: Boolean = false,
    val f2fsReadOnly: Boolean = false,
    val f2fsCompress: Boolean = false,
    val brotliQuality: Int = 4,
    val datVersion: Int = 4,
    val utcTimestamp: Long? = null,
    val patchFsConfig: Boolean = true,
    val patchFileContexts: Boolean = true,
    val removeSourceDir: Boolean = false,
)

@Serializable
data class ConvertRequestDto(
    val files: List<String>,
    val srcFormat: String = "auto",
    val dstFormat: String = "raw",
    val brotliQuality: Int = 4,
    val zstdLevel: Int = 5,
    val datVersion: Int = 4,
    val deleteSource: Boolean = false,
)

@Serializable
data class PackSuperRequestDto(
    val partitions: List<String>,
    val groupName: String = "qti_dynamic_partitions",
    val blockDeviceName: String = "super",
    val superSizeBytes: Long = 0L,
    val slotMode: String = "virtual_ab",
    val sparse: Boolean = true,
    val readonly: Boolean = true,
    val deleteSource: Boolean = false,
)

@Serializable
data class PackZipRequestDto(
    val outputPath: String? = null,
    val hybridMode: Boolean = false,
    val deviceCode: String? = null,
    val zstdThresholdMb: Long? = null,
    val images: List<String> = emptyList(),
)

@Serializable
data class PatchMetadataRequestDto(
    val partitions: List<String>,
    val patchFsConfig: Boolean = true,
    val patchFileContexts: Boolean = true,
)

// ============================================================================
// Live Task, Log & Complete UI State
// ============================================================================

@Immutable
data class ActiveTaskState(
    val taskId: String = "",
    val title: String = "",
    val stage: String = "",
    val message: String = "",
    val progressPct: Int? = null,
    val running: Boolean = false,
    val finishing: Boolean = false,
    val canceling: Boolean = false,
    val lastError: String? = null,
)

@Immutable
data class KitchenLogEntry(
    val id: Long,
    val timestamp: String,
    val level: String,
    val message: String,
)

@Immutable
data class KitchenUiState(
    val initialized: Boolean = false,
    val initError: String? = null,
    val engineVersion: String = "0.3.1",
    val cpuCores: Int = 4,
    val maxThreads: Int = 0,
    val effectiveThreads: Int = 2,
    val appearance: KitchenAppearanceConfig = KitchenAppearanceConfig(),
    val settings: KitchenEngineSettings = KitchenEngineSettings(),
    val storage: WorkspaceStorageStats = WorkspaceStorageStats(),
    val toolchains: List<ToolStatusDto> = emptyList(),
    val projects: List<ProjectSummaryDto> = emptyList(),
    val activeProject: String? = null,
    val projectDetail: ProjectDetailSummaryDto? = null,
    val partitions: List<PartitionEntryDto> = emptyList(),
    val outputFiles: List<OutputFileEntryDto> = emptyList(),
    val apks: List<ApkItemDto> = emptyList(),
    val apkBackupCount: Int = 0,
    val apkScanGeneration: Long = 0L,
    val apkScanning: Boolean = false,
    val activeTask: ActiveTaskState = ActiveTaskState(),
    val logs: List<KitchenLogEntry> = emptyList(),
    val refreshing: Boolean = false,
    val appUpdate: AppUpdateState = AppUpdateState(),
)
