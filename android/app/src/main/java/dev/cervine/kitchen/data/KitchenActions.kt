package dev.cervine.kitchen.data

import android.net.Uri
import dev.cervine.kitchen.ui.theme.KitchenAppearanceConfig
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow

/**
 * Unified action contract exposed by [KitchenRepository] to all Compose screens,
 * bottom sheets, [MainActivity], and [KitchenForegroundService].
 */
interface KitchenActions {
    val uiState: StateFlow<KitchenUiState>
    val toasts: SharedFlow<String>

    fun emitToast(message: String)
    fun clearLogs()
    fun updateAppearance(transform: (KitchenAppearanceConfig) -> KitchenAppearanceConfig)

    // Workspace & Settings
    fun refreshAll(silent: Boolean = false)
    fun setThreadLimit(threads: Int)
    fun updateEngineSettings(patch: KitchenSettingsPatch)
    fun clearTempCache()

    // Project CRUD
    fun createProject(name: String)
    fun selectProject(name: String)
    fun renameProject(oldName: String, newName: String)
    fun deleteProject(name: String)

    // SAF Import & Export
    fun importDocumentUri(uri: Uri, autoUnpack: Boolean? = null)
    fun exportFileToUri(sourceAbsPath: String, destinationUri: Uri)

    // Partition & Pipeline Tasks (ForegroundService-backed & cancellable)
    fun unpackPartitions(req: UnpackRequestDto)
    fun packPartitions(req: PackRequestDto)
    fun convertImages(req: ConvertRequestDto)
    fun packSuper(req: PackSuperRequestDto)
    fun packRomZip(req: PackZipRequestDto)
    fun patchMetadata(req: PatchMetadataRequestDto)
    fun deletePartitionEntry(project: String, fileName: String, inOutput: Boolean)
    fun cancelActiveTask()

    // Partition Details & On-Device Workspace File Browser / Text Editor
    suspend fun inspectPartitionEntryDetails(project: String, fileName: String, inOutput: Boolean): Result<PartitionDetailsDto>
    suspend fun listDirEntries(relPath: String): Result<List<WorkspaceDirEntryDto>>
    suspend fun readTextFile(relPath: String, maxBytes: Long = 512 * 1024L): Result<String>
    suspend fun writeTextFile(relPath: String, content: String): Result<Unit>
    suspend fun deleteWorkspaceEntry(relPath: String): Result<Unit>

    // APK Manager
    fun scanApks()
    fun removeApks(relPaths: List<String>, backup: Boolean)
    fun restoreApks(relPaths: List<String>? = null)

    // Standalone Pure-Rust Engineering Tools (SAF-friendly)
    suspend fun inspectUriFile(uri: Uri, computeSha256: Boolean): Result<FileInspectResultDto>
    suspend fun calculateBytes(value: String, unit: String): Result<ByteCalcResultDto>
    fun mergeSparseUris(uris: List<Uri>, outputFileName: String)
    fun trimRawUri(uri: Uri, alignBytes: Long, outputFileName: String)
    suspend fun inspectMpkUri(uri: Uri): Result<MpkInspectResultDto>
    suspend fun editFstabUri(uri: Uri, mode: String, dryRun: Boolean): Result<FstabEditResultDto>
    suspend fun inspectVbmetaUri(uri: Uri): Result<VbmetaInfoDto>
    suspend fun patchVbmetaUriToOutput(uri: Uri, flags: Int, outputFileName: String): Result<Pair<VbmetaInfoDto, String>>
    suspend fun avcToRules(logText: String): Result<SelinuxAuditResultDto>
    suspend fun teToCil(teText: String): Result<Te2CilResultDto>

    // In-App Auto-Update
    fun checkAppUpdate(manual: Boolean = false)
    fun downloadAppUpdate()
    fun cancelAppUpdateDownload()
    fun dismissAppUpdatePrompt(skipVersion: Boolean = false)
}
