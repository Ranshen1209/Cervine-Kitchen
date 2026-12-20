package dev.cervine.kitchen.data

import android.content.Context
import android.net.Uri
import dev.cervine.kitchen.BuildConfig
import dev.cervine.kitchen.service.KitchenForegroundService
import dev.cervine.kitchen.service.KitchenNotifications
import dev.cervine.kitchen.tile.KitchenTileHelper
import dev.cervine.kitchen.ui.components.formatBytes
import dev.cervine.kitchen.ui.theme.KitchenAppearanceConfig
import dev.cervine.kitchen.widget.KitchenWidgetUpdater
import java.io.File
import java.nio.file.Files
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.UUID
import java.util.concurrent.CancellationException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import uniffi.ck_android_ffi.FfiException
import uniffi.ck_android_ffi.FfiProgressCallback
import uniffi.ck_android_ffi.KitchenBridge

class KitchenRepository(
    context: Context,
) : KitchenActions {
    private val appContext: Context = context.applicationContext
    private val prefs = KitchenPrefs(appContext)
    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
        explicitNulls = false
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val bridgeMutex = Mutex()
    @Volatile
    private var bridge: KitchenBridge? = null

    // The published running state is the admission gate, including final refresh.
    private val taskControl = Any()
    private val canceledTaskIds = ConcurrentHashMap.newKeySet<String>()
    private val refreshMutex = Mutex()

    private val logLock = Any()
    private val logBuffer = ArrayDeque<KitchenLogEntry>(MAX_LOG_ENTRIES)
    private val logIdSeq = AtomicLong(1L)
    private val timeFormat = SimpleDateFormat("HH:mm:ss", Locale.US)

    private val workDir: File
        get() = File(appContext.filesDir, "work")

    private val configFile: File
        get() = File(appContext.filesDir, "config/settings.json")

    private val toolsOutDir: File
        get() = File(workDir, "_tools_out")

    private val _uiState = MutableStateFlow(
        KitchenUiState(
            cpuCores = Runtime.getRuntime().availableProcessors().coerceAtLeast(1),
            maxThreads = prefs.loadMaxThreads(),
            effectiveThreads = KitchenPrefs.recommendedAutoThreads(),
            appearance = prefs.loadAppearance(),
            appUpdate = AppUpdateState(
                currentVersion = BuildConfig.VERSION_NAME,
                currentVersionCode = BuildConfig.VERSION_CODE,
            ),
        ),
    )
    override val uiState: StateFlow<KitchenUiState> = _uiState.asStateFlow()

    @Volatile
    private var updateDownloadJob: Job? = null
    private val updateDownloadCanceled = AtomicBoolean(false)

    private val _toasts = MutableSharedFlow<String>(extraBufferCapacity = 16)
    override val toasts: SharedFlow<String> = _toasts.asSharedFlow()

    private val _widgetPinnedCounter = MutableStateFlow(0)
    val widgetPinnedCounter: StateFlow<Int> = _widgetPinnedCounter.asStateFlow()

    @Volatile
    private var lastExternalSyncMs: Long = 0L

    fun notifyWidgetPinned(label: String) {
        _widgetPinnedCounter.update { it + 1 }
        emitToast("已将“$label”添加到桌面")
        syncWidgetsAndTiles(force = true)
    }

    private fun saveCurrentWidgetSnapshot(state: KitchenUiState) {
        val device = state.projectDetail?.device
        val deviceName = device?.marketName?.takeIf { it.isNotBlank() }
            ?: device?.model?.takeIf { it.isNotBlank() }
            ?: device?.device?.takeIf { it.isNotBlank() }
            ?: ""
        prefs.saveWidgetSnapshot(
            WidgetSnapshot(
                activeProject = state.activeProject.orEmpty(),
                deviceName = deviceName,
                partitionCount = state.partitions.size,
                outputCount = state.outputFiles.size,
                availableBytes = state.storage.availableBytes,
                usedBytes = state.storage.usedBytes,
            ),
        )
    }

    private fun syncWidgetsAndTiles(force: Boolean = false) {
        val now = System.currentTimeMillis()
        if (!force && now - lastExternalSyncMs < WIDGET_SYNC_THROTTLE_MS) return
        lastExternalSyncMs = now
        runCatching { KitchenWidgetUpdater.refreshAll(appContext) }
        runCatching { KitchenTileHelper.requestSync(appContext) }
    }

    fun initialize() {
        scope.launch {
            try {
                ensureBridge()
                refreshAllInternal(silent = true)
            } catch (t: Throwable) {
                appendLog("error", "引擎初始化失败: ${formatError(t)}")
            }
            val now = System.currentTimeMillis()
            if (now - prefs.loadLastUpdateCheckMs() >= AUTO_UPDATE_CHECK_INTERVAL_MS) {
                checkAppUpdate(manual = false)
            }
        }
    }

    fun shutdown() {
        cancelAppUpdateDownload()
        cancelActiveTask()
        runCatching { bridge?.close() }
        bridge = null
        scope.cancel()
    }

    private suspend fun ensureBridge(): KitchenBridge {
        bridge?.let { return it }
        return bridgeMutex.withLock {
            bridge?.let { return@withLock it }
            try {
                workDir.mkdirs()
                configFile.parentFile?.mkdirs()
                val configuredThreads = prefs.loadMaxThreads().toUInt()
                val created = KitchenBridge(
                    workRoot = workDir.absolutePath,
                    configPath = configFile.absolutePath,
                    maxThreads = configuredThreads,
                )
                bridge = created
                val cores = Runtime.getRuntime().availableProcessors().coerceAtLeast(1)
                val version = created.engineVersion()
                val effective = created.effectiveThreads().toInt()
                _uiState.update {
                    it.copy(
                        initialized = true,
                        initError = null,
                        engineVersion = version,
                        cpuCores = cores,
                        effectiveThreads = effective,
                    )
                }
                appendLog("info", "Cervine Kitchen 引擎已就绪 v$version (核心 $cores / 并发 $effective)")
                created
            } catch (t: Throwable) {
                val msg = formatError(t)
                _uiState.update {
                    it.copy(
                        initialized = false,
                        initError = msg,
                    )
                }
                throw t
            }
        }
    }

    override fun emitToast(message: String) {
        if (message.isNotBlank()) {
            _toasts.tryEmit(message)
        }
    }

    override fun clearLogs() {
        synchronized(logLock) {
            logBuffer.clear()
        }
        _uiState.update { it.copy(logs = emptyList()) }
    }

    override fun updateAppearance(transform: (KitchenAppearanceConfig) -> KitchenAppearanceConfig) {
        var prev: KitchenAppearanceConfig? = null
        var updated: KitchenAppearanceConfig? = null
        _uiState.update { state ->
            prev = state.appearance
            val next = transform(state.appearance)
            updated = next
            state.copy(appearance = next)
        }
        updated?.let { next ->
            prefs.saveAppearance(next)
            val old = prev
            if (old == null ||
                next.themeId != old.themeId ||
                next.darkMode != old.darkMode ||
                next.syncWidgets != old.syncWidgets
            ) {
                syncWidgetsAndTiles(force = true)
            }
        }
    }

    override fun refreshAll(silent: Boolean) {
        scope.launch {
            refreshAllInternal(silent)
        }
    }

    private suspend fun refreshAllInternal(silent: Boolean) = refreshMutex.withLock {
        if (!silent) {
            _uiState.update { it.copy(refreshing = true) }
        }
        try {
            val b = ensureBridge()
            val settings = runCatching {
                json.decodeFromString<KitchenEngineSettings>(b.getSettingsJson())
            }.getOrDefault(_uiState.value.settings)
            val storage = runCatching {
                json.decodeFromString<WorkspaceStorageStats>(b.workspaceStorageStatsJson())
            }.getOrDefault(_uiState.value.storage)
            val toolchains = runCatching {
                json.decodeFromString<List<ToolStatusDto>>(b.listToolchainsJson())
            }.getOrDefault(_uiState.value.toolchains)
            val projectsDto = runCatching {
                json.decodeFromString<ProjectsListDto>(b.listProjectsJson())
            }.getOrDefault(ProjectsListDto())

            val validProjects = projectsDto.projects.filterNot { it.name == "_tools_out" }
            val resolvedActive = projectsDto.activeProject
                ?.takeIf { name -> validProjects.any { it.name == name } }
                ?: validProjects.firstOrNull()?.name

            val projectDetail = if (resolvedActive != null) {
                runCatching {
                    json.decodeFromString<ProjectDetailSummaryDto>(
                        b.getProjectSummaryJson(resolvedActive),
                    )
                }.getOrNull()
            } else {
                null
            }
            val partitions = if (resolvedActive != null) {
                runCatching {
                    json.decodeFromString<List<PartitionEntryDto>>(
                        b.listPartitionsJson(resolvedActive),
                    )
                }.getOrDefault(projectDetail?.partitions.orEmpty())
            } else {
                emptyList()
            }
            val outputFiles = if (resolvedActive != null) {
                runCatching {
                    json.decodeFromString<List<OutputFileEntryDto>>(
                        b.listOutputFilesJson(resolvedActive),
                    )
                }.getOrDefault(emptyList())
            } else {
                listToolsOutEntries()
            }
            val effectiveThreads = runCatching { b.effectiveThreads().toInt() }
                .getOrDefault(_uiState.value.effectiveThreads)

            _uiState.update { state ->
                val projectChanged = state.activeProject != resolvedActive
                state.copy(
                    initialized = true,
                    initError = null,
                    effectiveThreads = effectiveThreads,
                    settings = settings,
                    storage = storage,
                    toolchains = toolchains,
                    projects = validProjects,
                    activeProject = resolvedActive,
                    projectDetail = projectDetail,
                    partitions = partitions,
                    outputFiles = outputFiles,
                    apkScanGeneration = if (projectChanged) state.apkScanGeneration + 1 else state.apkScanGeneration,
                    apkScanning = !projectChanged && state.apkScanning,
                    apks = if (projectChanged) emptyList() else state.apks,
                    apkBackupCount = if (projectChanged) 0 else state.apkBackupCount,
                    refreshing = false,
                )
            }
            saveCurrentWidgetSnapshot(_uiState.value)
            syncWidgetsAndTiles(force = true)
        } catch (t: Throwable) {
            _uiState.update { it.copy(refreshing = false) }
            if (!silent) {
                val msg = formatError(t)
                appendLog("error", "刷新工作区失败: $msg")
                emitToast("刷新失败: $msg")
            }
        }
    }

    private fun listToolsOutEntries(): List<OutputFileEntryDto> {
        val dir = toolsOutDir
        if (!dir.isDirectory) return emptyList()
        return dir.listFiles()
            ?.filter { it.isFile && !it.name.startsWith('.') }
            ?.sortedByDescending { it.lastModified() }
            ?.map { file ->
                OutputFileEntryDto(
                    name = file.name,
                    absPath = file.absolutePath,
                    relPath = "_tools_out/${file.name}",
                    sizeBytes = file.length(),
                    modifiedEpochSec = file.lastModified() / 1000L,
                )
            }
            .orEmpty()
    }

    override fun setThreadLimit(threads: Int) {
        scope.launch {
            try {
                val clamped = threads.coerceIn(0, KitchenPrefs.MAX_THREAD_CAP)
                val b = ensureBridge()
                val effective = b.setThreadLimit(clamped.toUInt()).toInt()
                prefs.saveMaxThreads(clamped)
                val settings = runCatching {
                    json.decodeFromString<KitchenEngineSettings>(b.getSettingsJson())
                }.getOrDefault(_uiState.value.settings.copy(threads = effective))
                _uiState.update {
                    it.copy(
                        maxThreads = clamped,
                        effectiveThreads = effective,
                        settings = settings,
                    )
                }
                val label = if (clamped == 0) {
                    "已设为自动并发 ($effective 线程)"
                } else {
                    "并发线程上限已设为 $effective"
                }
                appendLog("info", label)
                emitToast(label)
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "更新并发线程失败: $msg")
                emitToast("更新线程设置失败: $msg")
            }
        }
    }

    override fun updateEngineSettings(patch: KitchenSettingsPatch) {
        scope.launch {
            try {
                val b = ensureBridge()
                val updatedJson = b.updateSettingsJson(json.encodeToString(patch))
                val updated = json.decodeFromString<KitchenEngineSettings>(updatedJson)
                val effective = b.effectiveThreads().toInt()
                patch.threads?.let { prefs.saveMaxThreads(it) }
                _uiState.update {
                    it.copy(
                        maxThreads = patch.threads ?: it.maxThreads,
                        settings = updated,
                        effectiveThreads = effective,
                    )
                }
                if (patch.projectStructure != null) {
                    refreshAllInternal(silent = true)
                }
                appendLog("info", "已更新引擎配置")
                emitToast("引擎设置已保存")
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "更新引擎配置失败: $msg")
                emitToast("保存设置失败: $msg")
            }
        }
    }

    override fun clearTempCache() {
        scope.launch {
            try {
                val freedStage = SafStorageBridge.clearStageCache(appContext)
                val freedShare = SafStorageBridge.clearStageCache(appContext, "share")
                val freedUpdates = SafStorageBridge.clearStageCache(appContext, "updates")
                val totalFreed = freedStage + freedShare + freedUpdates
                refreshAllInternal(silent = true)
                val msg = "已清理临时缓存 (${formatBytes(totalFreed)})"
                appendLog("info", msg)
                emitToast(msg)
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "清理缓存失败: $msg")
                emitToast("清理缓存失败: $msg")
            }
        }
    }

    override fun createProject(name: String) {
        val clean = name.trim()
        if (clean.isEmpty()) {
            emitToast("请输入工程名称")
            return
        }
        scope.launch {
            try {
                val b = ensureBridge()
                b.createProjectJson(clean)
                b.selectProject(clean)
                refreshAllInternal(silent = true)
                appendLog("info", "已创建并切换到工程: $clean")
                emitToast("已创建工程 $clean")
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "创建工程失败 ($clean): $msg")
                emitToast("创建工程失败: $msg")
            }
        }
    }

    override fun selectProject(name: String) {
        scope.launch {
            try {
                val b = ensureBridge()
                b.selectProject(name)
                refreshAllInternal(silent = true)
                appendLog("info", "已切换工程: $name")
                emitToast("已切换至 $name")
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "切换工程失败 ($name): $msg")
                emitToast("切换工程失败: $msg")
            }
        }
    }

    override fun renameProject(oldName: String, newName: String) {
        val cleanNew = newName.trim()
        if (cleanNew.isEmpty()) {
            emitToast("请输入新工程名称")
            return
        }
        scope.launch {
            try {
                val b = ensureBridge()
                b.renameProjectJson(oldName, cleanNew)
                refreshAllInternal(silent = true)
                appendLog("info", "工程已重命名: $oldName -> $cleanNew")
                emitToast("已重命名为 $cleanNew")
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "重命名工程失败: $msg")
                emitToast("重命名失败: $msg")
            }
        }
    }

    override fun deleteProject(name: String) {
        scope.launch {
            try {
                val b = ensureBridge()
                b.deleteProject(name)
                refreshAllInternal(silent = true)
                appendLog("warn", "已删除工程: $name")
                emitToast("已删除工程 $name")
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "删除工程失败 ($name): $msg")
                emitToast("删除工程失败: $msg")
            }
        }
    }

    override fun importDocumentUri(uri: Uri, autoUnpack: Boolean?) {
        val displayName = SafStorageBridge.queryDisplayName(appContext, uri)
        launchLongTask(
            title = "导入 $displayName",
            initialStage = "导入文件",
        ) { taskId, b, canceled, callback, updateProgress ->
            val project = ensureActiveProjectForImport(b, displayName)
            updateProgress("导入文件", 0, "正在打开源文件 $displayName...")
            SafStorageBridge.openReadableSource(
                context = appContext,
                uri = uri,
                isCanceled = canceled,
            ) { copied, total ->
                val pct = if (total > 0L) {
                    ((copied.toDouble() / total.toDouble()) * 100.0).toInt().coerceIn(0, 100)
                } else {
                    null
                }
                val detail = if (total > 0L) {
                    "正在暂存到工作区 (${formatBytes(copied)} / ${formatBytes(total)})"
                } else {
                    "正在暂存到工作区 (${formatBytes(copied)})"
                }
                updateProgress("导入文件", pct, detail)
            }.use { source ->
                if (source.isDirectFd) {
                    appendLog("info", "直读 SAF 源文件: ${source.displayName}")
                } else {
                    appendLog("info", "已暂存 SAF 源文件: ${source.displayName}")
                }
                updateProgress("解析固件", 0, "正在解析 ${source.displayName}...")
                val req = ImportRequestDto(
                    sourcePath = source.path,
                    sourceName = source.displayName,
                    autoUnpack = autoUnpack,
                )
                checkTaskCanceled(taskId)
                val imported = b.importSource(
                    taskId = taskId,
                    project = project,
                    reqJson = json.encodeToString(req),
                    callback = callback,
                )
                "已导入 ${imported.size} 个镜像到 $project"
            }
        }
    }

    override fun exportFileToUri(sourceAbsPath: String, destinationUri: Uri) {
        val srcFile = File(sourceAbsPath)
        launchLongTask(
            title = "导出 ${srcFile.name}",
            initialStage = "导出文件",
            onNotStarted = { SafStorageBridge.deleteCreatedDocument(appContext, destinationUri) },
        ) { _, _, canceled, _, updateProgress ->
            val written = SafStorageBridge.copyFileToUri(
                context = appContext,
                srcFile = srcFile,
                destUri = destinationUri,
                newlyCreated = true,
                isCanceled = canceled,
            ) { copied, total ->
                val pct = if (total > 0L) {
                    ((copied.toDouble() / total.toDouble()) * 100.0).toInt().coerceIn(0, 100)
                } else {
                    null
                }
                val detail = if (total > 0L) {
                    "正在写入外部存储 (${formatBytes(copied)} / ${formatBytes(total)})"
                } else {
                    "正在写入外部存储 (${formatBytes(copied)})"
                }
                updateProgress("导出文件", pct, detail)
            }
            "已导出 ${srcFile.name} (${formatBytes(written)})"
        }
    }

    override fun unpackPartitions(req: UnpackRequestDto) {
        val project = requireActiveProjectOrToast() ?: return
        val label = if (req.partitions.size == 1) {
            "解包 ${req.partitions.first()}"
        } else if (req.partitions.isNotEmpty()) {
            "解包 ${req.partitions.size} 个分区"
        } else {
            "解包工程镜像"
        }
        launchLongTask(title = label, initialStage = "解包中") { taskId, b, _, callback, _ ->
            val results = b.unpackPartitions(taskId, project, json.encodeToString(req), callback)
            "解包完成，共 ${results.size} 个目标"
        }
    }

    override fun packPartitions(req: PackRequestDto) {
        val project = requireActiveProjectOrToast() ?: return
        val label = if (req.partitions.size == 1) {
            "打包 ${req.partitions.first()}"
        } else {
            "打包 ${req.partitions.size} 个分区"
        }
        launchLongTask(title = label, initialStage = "打包中") { taskId, b, _, callback, _ ->
            val results = b.packPartitions(taskId, project, json.encodeToString(req), callback)
            "分区打包完成，生成 ${results.size} 个产物"
        }
    }

    override fun convertImages(req: ConvertRequestDto) {
        val project = requireActiveProjectOrToast() ?: return
        launchLongTask(
            title = "转换镜像 -> ${req.dstFormat.uppercase()}",
            initialStage = "转换中",
        ) { taskId, b, _, callback, _ ->
            val results = b.convertImages(taskId, project, json.encodeToString(req), callback)
            "格式转换完成，生成 ${results.size} 个文件"
        }
    }

    override fun packSuper(req: PackSuperRequestDto) {
        val project = requireActiveProjectOrToast() ?: return
        launchLongTask(
            title = "构建 Super 镜像",
            initialStage = "构建 Super",
        ) { taskId, b, _, callback, _ ->
            b.packSuper(taskId, project, json.encodeToString(req), callback)
            "Super 动态分区镜像构建完成"
        }
    }

    override fun packRomZip(req: PackZipRequestDto) {
        val project = requireActiveProjectOrToast() ?: return
        launchLongTask(
            title = "打包 ROM 刷机包",
            initialStage = "打包 ZIP",
        ) { taskId, b, _, callback, _ ->
            val outPath = b.packRomZip(taskId, project, json.encodeToString(req), callback)
            "刷机包生成完成: ${File(outPath).name}"
        }
    }

    override fun patchMetadata(req: PatchMetadataRequestDto) {
        val project = requireActiveProjectOrToast() ?: return
        launchLongTask(
            title = "修补分区元数据",
            initialStage = "修补中",
        ) { taskId, b, _, callback, _ ->
            b.patchMetadata(taskId, project, json.encodeToString(req), callback)
            "fs_config 与 file_contexts 修补完成"
        }
    }

    override fun deletePartitionEntry(project: String, fileName: String, inOutput: Boolean) {
        if (project != _uiState.value.activeProject) return
        scope.launch {
            try {
                val b = ensureBridge()
                b.deletePartitionEntry(project, fileName, inOutput)
                refreshAllInternal(silent = true)
                appendLog("warn", "已删除分区: $fileName")
                emitToast("已删除分区 $fileName")
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "删除分区失败 ($fileName): $msg")
                emitToast("删除分区失败: $msg")
            }
        }
    }

    override fun cancelActiveTask() = cancelTask(_uiState.value.activeTask.taskId)

    fun cancelTask(taskId: String) {
        synchronized(taskControl) {
            val task = _uiState.value.activeTask
            if (!task.running || task.finishing || task.taskId != taskId || !canceledTaskIds.add(taskId)) return
            _uiState.update { state ->
                state.copy(activeTask = state.activeTask.copy(
                    canceling = true,
                    stage = "正在取消",
                    message = "正在等待底层任务安全中止...",
                ))
            }
        }
        // Rust also remembers cancellation between the local check and registration.
        runCatching { bridge?.cancelTask(taskId) }
        syncWidgetsAndTiles(force = true)
        appendLog("warn", "请求取消任务 [$taskId]")
        emitToast("正在取消任务...")
    }

    private fun checkTaskCanceled(taskId: String) {
        if (taskId in canceledTaskIds) throw CancellationException("任务已取消")
    }

    override suspend fun inspectPartitionEntryDetails(project: String, fileName: String, inOutput: Boolean): Result<PartitionDetailsDto> =
        withContext(Dispatchers.IO) {
            runCatching {
                val b = ensureBridge()
                json.decodeFromString<PartitionDetailsDto>(
                    b.inspectPartitionEntryDetailsJson(project, fileName, inOutput),
                )
            }
        }

    override suspend fun listDirEntries(relPath: String): Result<List<WorkspaceDirEntryDto>> =
        withContext(Dispatchers.IO) {
            runCatching {
                val project = _uiState.value.activeProject
                    ?: throw IllegalStateException("请先选择或创建工程")
                val b = ensureBridge()
                json.decodeFromString<List<WorkspaceDirEntryDto>>(
                    b.listDirEntriesJson(project, relPath),
                )
            }
        }

    override suspend fun readTextFile(relPath: String, maxBytes: Long): Result<String> =
        withContext(Dispatchers.IO) {
            runCatching {
                val project = _uiState.value.activeProject
                    ?: throw IllegalStateException("请先选择或创建工程")
                val b = ensureBridge()
                b.readTextFile(project, relPath, maxBytes.coerceAtLeast(1L).toULong())
            }
        }

    override suspend fun writeTextFile(relPath: String, content: String): Result<Unit> =
        withContext(Dispatchers.IO) {
            runCatching {
                val project = _uiState.value.activeProject
                    ?: throw IllegalStateException("请先选择或创建工程")
                val b = ensureBridge()
                b.writeTextFile(project, relPath, content)
            }
        }

    override suspend fun deleteWorkspaceEntry(relPath: String): Result<Unit> =
        withContext(Dispatchers.IO) {
            runCatching {
                val project = _uiState.value.activeProject
                    ?: throw IllegalStateException("请先选择或创建工程")
                val b = ensureBridge()
                b.deleteWorkspaceEntry(project, relPath)
                refreshAllInternal(silent = true)
            }
        }

    override fun scanApks() {
        val scanProject = requireActiveProjectOrToast() ?: return
        val generation: Long
        while (true) {
            val state = _uiState.value
            if (state.activeProject != scanProject) return
            if (state.apkScanning) {
                emitToast("正在扫描系统应用，请稍候")
                return
            }
            val next = state.copy(apkScanning = true, apkScanGeneration = state.apkScanGeneration + 1)
            if (_uiState.compareAndSet(state, next)) {
                generation = next.apkScanGeneration
                break
            }
        }
        fun publish(result: ApkScanResultDto?): Boolean {
            while (true) {
                val state = _uiState.value
                if (state.activeProject != scanProject || state.apkScanGeneration != generation) return false
                val next = state.copy(
                    apks = result?.items ?: state.apks,
                    apkBackupCount = result?.backupCount ?: state.apkBackupCount,
                    apkScanning = false,
                )
                if (_uiState.compareAndSet(state, next)) return true
            }
        }
        scope.launch {
            try {
                val b = ensureBridge()
                val scanTaskId = "apk-${UUID.randomUUID().toString().take(8)}"
                val cb = object : FfiProgressCallback {
                    override fun onProgress(
                        stage: String,
                        current: ULong,
                        total: ULong,
                        message: String,
                    ) {
                        // Scan progress is lightweight; logs carry key diagnostics.
                    }

                    override fun onLog(level: String, message: String) {
                        appendLog(level, message)
                    }
                }
                val res = json.decodeFromString<ApkScanResultDto>(
                    b.scanApksJson(scanTaskId, scanProject, cb),
                )
                if (!publish(res)) return@launch
                appendLog("info", "APK 扫描完成: ${res.items.size} 个应用，备份 ${res.backupCount} 个")
                emitToast("扫描到 ${res.items.size} 个系统应用")
            } catch (t: Throwable) {
                val msg = formatError(t)
                if (!publish(null)) return@launch
                appendLog("error", "扫描 APK 失败: $msg")
                emitToast("扫描 APK 失败: $msg")
            }
        }
    }

    override fun removeApks(relPaths: List<String>, backup: Boolean) {
        val project = requireActiveProjectOrToast() ?: return
        if (relPaths.isEmpty()) {
            emitToast("请先选择要精简的应用")
            return
        }
        scope.launch {
            try {
                val b = ensureBridge()
                val res = json.decodeFromString<ApkMutationResultDto>(
                    b.removeApksJson(project, relPaths, backup),
                )
                val removedSet = relPaths.toSet()
                _uiState.update { state ->
                    if (state.activeProject != project) return@update state
                    state.copy(
                        apks = state.apks.filterNot { it.relPath in removedSet },
                        apkBackupCount = res.backupCount,
                    )
                }
                val suffix = if (backup) "（已备份）" else "（未备份）"
                val msg = "已精简 ${res.removed} 个系统应用$suffix"
                appendLog("info", msg)
                emitToast(msg)
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "精简 APK 失败: $msg")
                emitToast("精简失败: $msg")
            }
        }
    }

    override fun restoreApks(relPaths: List<String>?) {
        val project = requireActiveProjectOrToast() ?: return
        scope.launch {
            try {
                val b = ensureBridge()
                val res = json.decodeFromString<ApkMutationResultDto>(
                    b.restoreApksJson(project, relPaths),
                )
                _uiState.update { if (it.activeProject == project) it.copy(apkBackupCount = res.backupCount) else it }
                val msg = "已恢复 ${res.restored} 个备份应用"
                appendLog("info", msg)
                emitToast(msg)
                if (res.restored > 0 && _uiState.value.activeProject == project) {
                    scanApks()
                }
            } catch (t: Throwable) {
                val msg = formatError(t)
                appendLog("error", "恢复 APK 失败: $msg")
                emitToast("恢复失败: $msg")
            }
        }
    }

    override suspend fun inspectUriFile(
        uri: Uri,
        computeSha256: Boolean,
    ): Result<FileInspectResultDto> = withContext(Dispatchers.IO) {
        runCatching {
            val b = ensureBridge()
            SafStorageBridge.openReadableSource(appContext, uri).use { source ->
                if (source.isDirectFd) {
                    appendLog("info", "直读检测 SAF 文件: ${source.displayName}")
                } else {
                    appendLog("info", "暂存检测 SAF 文件: ${source.displayName}")
                }
                val dto = json.decodeFromString<FileInspectResultDto>(
                    b.inspectFileWithNameJson(source.path, source.displayName, computeSha256),
                )
                dto.copy(
                    fileName = source.displayName,
                    path = if (source.isDirectFd) source.displayName else dto.path,
                )
            }
        }
    }

    override suspend fun calculateBytes(
        value: String,
        unit: String,
    ): Result<ByteCalcResultDto> = withContext(Dispatchers.IO) {
        runCatching {
            val b = ensureBridge()
            json.decodeFromString<ByteCalcResultDto>(b.byteCalcJson(value, unit))
        }
    }

    override fun mergeSparseUris(uris: List<Uri>, outputFileName: String) {
        if (uris.isEmpty()) {
            emitToast("请先选择至少一个 Sparse 分片镜像")
            return
        }
        val cleanOutName = sanitizeOutputFileName(outputFileName, "super_merged.img")
        launchLongTask(
            title = "合并 Sparse ($cleanOutName)",
            initialStage = "导入分片",
        ) { taskId, b, canceled, callback, updateProgress ->
            val sources = mutableListOf<SafReadableSource>()
            try {
                // merge_sparse_images sorts multi-chunk inputs by filename (e.g. super.img_sparsechunk.0, .1),
                // so only use zero-copy /proc/self/fd/<fd> for single-file input and keep staged names when uris.size > 1.
                val allowDirectFd = uris.size == 1
                uris.forEachIndexed { idx, uri ->
                    val name = SafStorageBridge.queryDisplayName(appContext, uri)
                    updateProgress(
                        "导入分片",
                        ((idx.toDouble() / uris.size.toDouble()) * 100.0).toInt().coerceIn(0, 99),
                        "准备分片 ${idx + 1}/${uris.size}: $name",
                    )
                    val source = if (allowDirectFd) {
                        SafStorageBridge.openReadableSource(
                            context = appContext,
                            uri = uri,
                            isCanceled = canceled,
                        )
                    } else {
                        val staged = SafStorageBridge.stageUriToTemp(
                            context = appContext,
                            uri = uri,
                            isCanceled = canceled,
                        )
                        SafReadableSource(
                            path = staged.absolutePath,
                            displayName = name,
                            isDirectFd = false,
                        ) {
                            SafStorageBridge.deleteStagedFile(appContext, staged)
                        }
                    }
                    if (source.isDirectFd) {
                        appendLog("info", "直读 SAF 源文件: ${source.displayName}")
                    }
                    sources.add(source)
                }
                val outDir = resolveToolOutputDir()
                val outFile = File(outDir, cleanOutName)
                updateProgress("合并 Sparse", 0, "正在合并 ${sources.size} 个分片...")
                checkTaskCanceled(taskId)
                val resJson = b.mergeSparse(
                    taskId = taskId,
                    inputs = sources.map { it.path },
                    output = outFile.absolutePath,
                    callback = callback,
                )
                val res = json.decodeFromString<SparseMergeResultDto>(resJson)
                "Sparse 合并完成: ${outFile.name} (${formatBytes(res.mergedBytes)})"
            } finally {
                sources.forEach { runCatching { it.close() } }
            }
        }
    }

    override fun trimRawUri(uri: Uri, alignBytes: Long, outputFileName: String) {
        val displayName = SafStorageBridge.queryDisplayName(appContext, uri)
        val defaultOut = displayName.substringBeforeLast('.') + "_trimmed.img"
        val cleanOutName = sanitizeOutputFileName(outputFileName, defaultOut)
        launchLongTask(
            title = "裁剪 Raw ($cleanOutName)",
            initialStage = "导入镜像",
        ) { taskId, b, canceled, callback, updateProgress ->
            SafStorageBridge.openReadableSource(
                context = appContext,
                uri = uri,
                isCanceled = canceled,
            ) { copied, total ->
                val pct = if (total > 0L) {
                    ((copied.toDouble() / total.toDouble()) * 100.0).toInt().coerceIn(0, 100)
                } else {
                    null
                }
                updateProgress("导入镜像", pct, "正在暂存 $displayName...")
            }.use { source ->
                if (source.isDirectFd) {
                    appendLog("info", "直读 SAF 源文件: ${source.displayName}")
                }
                val outDir = resolveToolOutputDir()
                val outFile = File(outDir, cleanOutName)
                updateProgress("裁剪 Raw", 0, "正在执行尾部零块裁剪...")
                require(!outFile.exists() || !Files.isSameFile(File(source.path).toPath(), outFile.toPath())) {
                    "输出文件与源镜像相同，请更换文件名"
                }
                val res = SafStorageBridge.writeAtomically(outFile, canceled) { temp ->
                    checkTaskCanceled(taskId)
                    val resJson = b.trimRawImage(
                        taskId = taskId,
                        input = source.path,
                        output = temp.absolutePath,
                        alignBytes = alignBytes.coerceAtLeast(0L).toULong(),
                        callback = callback,
                    )
                    json.decodeFromString<TrimRawResultDto>(resJson)
                }
                "Raw 裁剪完成: ${outFile.name} (${formatBytes(res.oldBytes)} -> ${formatBytes(res.newBytes)})"
            }
        }
    }

    override suspend fun inspectMpkUri(uri: Uri): Result<MpkInspectResultDto> =
        withContext(Dispatchers.IO) {
            runCatching {
                val b = ensureBridge()
                SafStorageBridge.openReadableSource(appContext, uri).use { source ->
                    if (source.isDirectFd) {
                        appendLog("info", "直读检测 MPK: ${source.displayName}")
                    }
                    json.decodeFromString<MpkInspectResultDto>(
                        b.inspectMpkJson(source.path),
                    )
                }
            }
        }

    override suspend fun editFstabUri(
        uri: Uri,
        mode: String,
        dryRun: Boolean,
    ): Result<FstabEditResultDto> = withContext(Dispatchers.IO) {
        val readOnly = dryRun || mode.equals("inspect", ignoreCase = true)
        if (readOnly) {
            runCatching {
                val b = ensureBridge()
                SafStorageBridge.openReadableSource(appContext, uri).use { source ->
                    json.decodeFromString<FstabEditResultDto>(
                        b.editFstabJson(source.path, mode, dryRun),
                    )
                }
            }
        } else {
            var staged: File? = null
            try {
                val b = ensureBridge()
                staged = SafStorageBridge.stageUriToTemp(appContext, uri)
                val dto = json.decodeFromString<FstabEditResultDto>(
                    b.editFstabJson(staged.absolutePath, mode, dryRun),
                )
                Result.success(dto)
            } catch (t: Throwable) {
                Result.failure(t)
            } finally {
                SafStorageBridge.deleteStagedFile(appContext, staged)
            }
        }
    }

    override suspend fun inspectVbmetaUri(uri: Uri): Result<VbmetaInfoDto> =
        withContext(Dispatchers.IO) {
            runCatching {
                val b = ensureBridge()
                SafStorageBridge.openReadableSource(appContext, uri).use { source ->
                    json.decodeFromString<VbmetaInfoDto>(
                        b.inspectVbmetaJson(source.path),
                    )
                }
            }
        }

    override suspend fun patchVbmetaUriToOutput(
        uri: Uri,
        flags: Int,
        outputFileName: String,
    ): Result<Pair<VbmetaInfoDto, String>> = withContext(Dispatchers.IO) {
        try {
            val b = ensureBridge()
            val cleanName = sanitizeOutputFileName(outputFileName, "vbmeta_patched.img")
            val target = File(resolveToolOutputDir(), cleanName)
            val canceled = { !isActive }
            val info = SafStorageBridge.stageAndCommitUri(appContext, uri, target, canceled) { temp ->
                json.decodeFromString<VbmetaInfoDto>(
                    b.patchVbmetaFlagsJson(temp.absolutePath, flags.toUInt()),
                )
            }
            refreshAllInternal(silent = true)
            appendLog("info", "已修补 VBMeta (${target.name}, flags=0x${flags.toString(16)})")
            Result.success(info to target.absolutePath)
        } catch (t: Throwable) {
            Result.failure(t)
        }
    }

    override suspend fun avcToRules(logText: String): Result<SelinuxAuditResultDto> =
        withContext(Dispatchers.IO) {
            runCatching {
                val b = ensureBridge()
                json.decodeFromString<SelinuxAuditResultDto>(b.avcToRulesJson(logText))
            }
        }

    override suspend fun teToCil(teText: String): Result<Te2CilResultDto> =
        withContext(Dispatchers.IO) {
            runCatching {
                val b = ensureBridge()
                json.decodeFromString<Te2CilResultDto>(b.teToCilJson(teText))
            }
        }

    private fun launchLongTask(
        title: String,
        initialStage: String = "准备中",
        onNotStarted: () -> Unit = {},
        block: suspend (
            taskId: String,
            bridge: KitchenBridge,
            canceled: () -> Boolean,
            callback: FfiProgressCallback,
            updateProgress: (stage: String, pct: Int?, message: String) -> Unit,
        ) -> String,
    ) {
        val taskId = "task-${UUID.randomUUID()}"
        synchronized(taskControl) {
            if (_uiState.value.activeTask.running) {
                scope.launch { onNotStarted() }
                emitToast("已有任务正在运行，请等待完成或先取消")
                return
            }
            val task = ActiveTaskState(
                taskId = taskId,
                title = title,
                stage = initialStage,
                message = "准备执行...",
                running = true,
            )
            _uiState.update { it.copy(activeTask = task) }
        }
        appendLog("info", "启动任务: $title [$taskId]")
        KitchenForegroundService.start(appContext)
        syncWidgetsAndTiles(force = true)

        scope.launch {
            val lastProgressAtMs = AtomicLong(0L)
            val activeStageRef = arrayOf(initialStage)

            val updateProgress: (String, Int?, String) -> Unit = { stage, pct, message ->
                val cleanStage = stage.takeIf { it.isNotBlank() && it != taskId }
                    ?: activeStageRef[0]
                val stageChanged = cleanStage != activeStageRef[0]
                activeStageRef[0] = cleanStage
                val now = System.currentTimeMillis()
                val prev = lastProgressAtMs.get()
                val force = stageChanged || pct == null || pct == 0 || pct >= 100
                if (force || now - prev >= PROGRESS_THROTTLE_MS) {
                    lastProgressAtMs.set(now)
                    _uiState.update { state ->
                        if (state.activeTask.taskId != taskId) return@update state
                        state.copy(
                            activeTask = state.activeTask.copy(
                                stage = if (state.activeTask.canceling) "正在取消" else cleanStage,
                                message = message.ifBlank { state.activeTask.message },
                                progressPct = pct?.coerceIn(0, 100),
                            ),
                        )
                    }
                    syncWidgetsAndTiles(force = false)
                }
            }

            val ffiCallback = object : FfiProgressCallback {
                override fun onProgress(
                    stage: String,
                    current: ULong,
                    total: ULong,
                    message: String,
                ) {
                    val pct = if (total > 0UL) {
                        ((current.toDouble() / total.toDouble()) * 100.0).toInt().coerceIn(0, 100)
                    } else {
                        null
                    }
                    updateProgress(stage, pct, message)
                }

                override fun onLog(level: String, message: String) {
                    appendLog(level, message)
                }
            }

            var started = false
            val result = runCatching {
                val b = ensureBridge()
                checkTaskCanceled(taskId)
                started = true
                block(taskId, b, { taskId in canceledTaskIds }, ffiCallback, updateProgress)
            }
            val error = result.exceptionOrNull()
            val canceled = synchronized(taskControl) {
                _uiState.update { state ->
                    state.copy(activeTask = state.activeTask.copy(
                        stage = "刷新工作区",
                        message = "正在更新工程和产物列表",
                        progressPct = null,
                        finishing = true,
                        canceling = false,
                    ))
                }
                val requested = canceledTaskIds.remove(taskId)
                error != null && (requested || error is FfiException.Canceled || error is CancellationException)
            }
            val summary = when {
                canceled -> "已按请求取消"
                error != null -> formatError(error)
                else -> result.getOrThrow()
            }
            val finalTask = ActiveTaskState(
                taskId = taskId,
                title = title,
                stage = if (canceled) "已取消" else if (error != null) "执行失败" else "已完成",
                message = summary,
                progressPct = if (error == null) 100 else null,
                lastError = summary.takeIf { error != null && !canceled },
            )
            try {
                if (!started) onNotStarted()
                refreshAllInternal(silent = true)
                val level = if (canceled) "warn" else if (error != null) "error" else "info"
                appendLog(level, "${finalTask.stage} ($title): $summary")
                emitToast(if (error == null) summary else "$title ${finalTask.stage}: $summary")
                runCatching {
                    KitchenNotifications.notifyTaskFinished(appContext, title, summary, result.isSuccess, canceled)
                }
            } finally {
                synchronized(taskControl) {
                    _uiState.update { it.copy(activeTask = finalTask) }
                }
                syncWidgetsAndTiles(force = true)
            }
        }
    }

    private fun requireActiveProjectOrToast(): String? {
        val active = _uiState.value.activeProject
        if (active.isNullOrBlank()) {
            emitToast("请先创建或选择一个工作区工程")
            return null
        }
        return active
    }

    private fun ensureActiveProjectForImport(
        b: KitchenBridge,
        displayName: String,
    ): String {
        _uiState.value.activeProject?.takeIf { it.isNotBlank() }?.let { return it }
        val existing = runCatching {
            json.decodeFromString<ProjectsListDto>(b.listProjectsJson())
        }.getOrNull()
        val existingActive = existing?.activeProject?.takeIf { it.isNotBlank() && it != "_tools_out" }
            ?: existing?.projects?.firstOrNull { it.name != "_tools_out" }?.name
        if (existingActive != null) {
            runCatching { b.selectProject(existingActive) }
            return existingActive
        }

        val stem = displayName
            .substringBeforeLast('.')
            .replace(Regex("[^A-Za-z0-9._-]"), "_")
            .trim('_', '.', ' ')
            .take(40)
        val baseName = if (stem.isNotEmpty() && !stem.startsWith('.')) {
            stem
        } else {
            "rom_${SimpleDateFormat("MMdd_HHmm", Locale.US).format(Date())}"
        }
        b.createProjectJson(baseName)
        b.selectProject(baseName)
        appendLog("info", "未检测到活动工程，已自动创建工程: $baseName")
        return baseName
    }

    private fun resolveToolOutputDir(): File {
        val state = _uiState.value
        val active = state.activeProject
        val dir = when {
            !state.projectDetail?.outputPath.isNullOrBlank() -> File(state.projectDetail!!.outputPath)
            !active.isNullOrBlank() -> {
                val summaryOut = state.projects.firstOrNull { it.name == active }?.outputPath
                if (!summaryOut.isNullOrBlank()) File(summaryOut) else File(workDir, active)
            }
            else -> toolsOutDir
        }
        if (!dir.exists()) {
            dir.mkdirs()
        }
        return dir
    }

    private fun sanitizeOutputFileName(requested: String, fallback: String): String {
        val raw = requested.trim().ifEmpty { fallback }
        return SafStorageBridge.sanitizeFileName(raw, fallbackPrefix = "output")
    }

    private fun appendLog(level: String, message: String) {
        val normalized = when (level.trim().lowercase(Locale.US)) {
            "err", "error" -> "error"
            "warn", "warning" -> "warn"
            "debug", "trace" -> "debug"
            else -> "info"
        }
        val snapshot: List<KitchenLogEntry>
        synchronized(logLock) {
            val entry = KitchenLogEntry(
                id = logIdSeq.getAndIncrement(),
                timestamp = timeFormat.format(Date()),
                level = normalized,
                message = message,
            )
            if (logBuffer.size >= MAX_LOG_ENTRIES) {
                logBuffer.removeFirst()
            }
            logBuffer.addLast(entry)
            snapshot = logBuffer.toList()
        }
        _uiState.update { it.copy(logs = snapshot) }
    }

    override fun checkAppUpdate(manual: Boolean) {
        val curStatus = _uiState.value.appUpdate.status
        if (curStatus == AppUpdateStatus.CHECKING ||
            curStatus == AppUpdateStatus.DOWNLOADING ||
            curStatus == AppUpdateStatus.VERIFYING
        ) {
            return
        }
        scope.launch {
            _uiState.update {
                it.copy(
                    appUpdate = it.appUpdate.copy(
                        status = AppUpdateStatus.CHECKING,
                        error = null,
                    ),
                )
            }
            try {
                val result = KitchenUpdateManager.checkForUpdate(
                    currentVersionName = BuildConfig.VERSION_NAME,
                    currentVersionCode = BuildConfig.VERSION_CODE,
                    cacheDir = appContext.cacheDir,
                )
                prefs.saveLastUpdateCheckMs(System.currentTimeMillis())
                val skippedVer = prefs.loadSkippedUpdateVersion()
                val shouldSuppressPrompt = !manual &&
                    !result.mandatory &&
                    result.latestVersion != null &&
                    result.latestVersion == skippedVer
                val finalState = result.copy(promptDismissed = shouldSuppressPrompt)
                _uiState.update { it.copy(appUpdate = finalState) }
                when (finalState.status) {
                    AppUpdateStatus.AVAILABLE, AppUpdateStatus.READY -> {
                        appendLog("info", "检测到 Cervine Kitchen 新版本 v${finalState.latestVersion}")
                        if (manual) {
                            emitToast("发现新版本 v${finalState.latestVersion}")
                        }
                    }
                    AppUpdateStatus.UP_TO_DATE -> {
                        if (manual) {
                            emitToast("当前已是最新版本 v${BuildConfig.VERSION_NAME}")
                        }
                    }
                    else -> Unit
                }
            } catch (t: Throwable) {
                val msg = formatError(t)
                _uiState.update {
                    it.copy(
                        appUpdate = it.appUpdate.copy(
                            status = if (manual) AppUpdateStatus.ERROR else AppUpdateStatus.IDLE,
                            error = if (manual) msg else null,
                        ),
                    )
                }
                if (manual) {
                    appendLog("warn", "检查更新失败: $msg")
                    emitToast("检查更新失败: $msg")
                }
            }
        }
    }

    override fun downloadAppUpdate() {
        val current = _uiState.value.appUpdate
        if (current.status == AppUpdateStatus.DOWNLOADING || current.status == AppUpdateStatus.VERIFYING) {
            return
        }
        val url = current.downloadUrl
        val fileName = current.fileName
        val sha256 = current.sha256
        val sizeBytes = current.sizeBytes
        if (url.isNullOrBlank() || fileName.isNullOrBlank() || sha256.isNullOrBlank() || sizeBytes <= 0L) {
            emitToast("请先检查更新")
            return
        }
        updateDownloadCanceled.set(false)
        updateDownloadJob?.cancel()
        updateDownloadJob = scope.launch {
            _uiState.update {
                it.copy(
                    appUpdate = it.appUpdate.copy(
                        status = AppUpdateStatus.DOWNLOADING,
                        downloadedBytes = 0L,
                        progressPct = 0,
                        downloadedApkPath = null,
                        promptDismissed = false,
                        error = null,
                    ),
                )
            }
            try {
                val apkFile = KitchenUpdateManager.downloadAndVerifyApk(
                    downloadUrl = url,
                    fileName = fileName,
                    expectedSizeBytes = sizeBytes,
                    expectedSha256 = sha256,
                    cacheDir = appContext.cacheDir,
                    isCanceled = { updateDownloadCanceled.get() },
                    onProgress = { dl, total ->
                        val pct = if (total > 0L) ((dl * 100L) / total).toInt().coerceIn(0, 100) else 0
                        _uiState.update {
                            it.copy(
                                appUpdate = it.appUpdate.copy(
                                    status = AppUpdateStatus.DOWNLOADING,
                                    downloadedBytes = dl,
                                    progressPct = pct,
                                ),
                            )
                        }
                    },
                    onVerifying = {
                        _uiState.update {
                            it.copy(
                                appUpdate = it.appUpdate.copy(
                                    status = AppUpdateStatus.VERIFYING,
                                    progressPct = 100,
                                ),
                            )
                        }
                    },
                )
                _uiState.update {
                    it.copy(
                        appUpdate = it.appUpdate.copy(
                            status = AppUpdateStatus.READY,
                            downloadedBytes = sizeBytes,
                            progressPct = 100,
                            downloadedApkPath = apkFile.absolutePath,
                            error = null,
                        ),
                    )
                }
                appendLog("info", "更新包校验通过: ${apkFile.name}")
                emitToast("安装包已通过 SHA-256 校验，点击立即安装")
            } catch (_: KitchenUpdateManager.UpdateCanceledException) {
                _uiState.update {
                    it.copy(
                        appUpdate = it.appUpdate.copy(
                            status = AppUpdateStatus.AVAILABLE,
                            downloadedBytes = 0L,
                            progressPct = 0,
                            downloadedApkPath = null,
                            error = null,
                        ),
                    )
                }
                emitToast("已取消更新下载")
            } catch (t: Throwable) {
                val msg = formatError(t)
                _uiState.update {
                    it.copy(
                        appUpdate = it.appUpdate.copy(
                            status = AppUpdateStatus.ERROR,
                            downloadedApkPath = null,
                            error = msg,
                        ),
                    )
                }
                appendLog("error", "更新下载失败: $msg")
                emitToast("更新下载失败: $msg")
            }
        }
    }

    override fun cancelAppUpdateDownload() {
        updateDownloadCanceled.set(true)
        updateDownloadJob?.cancel()
        updateDownloadJob = null
    }

    override fun dismissAppUpdatePrompt(skipVersion: Boolean) {
        val ver = _uiState.value.appUpdate.latestVersion
        if (skipVersion && !ver.isNullOrBlank()) {
            prefs.saveSkippedUpdateVersion(ver)
        }
        _uiState.update {
            it.copy(appUpdate = it.appUpdate.copy(promptDismissed = true))
        }
    }

    private fun formatError(t: Throwable): String {
        val raw = t.message?.trim()
        return if (!raw.isNullOrEmpty()) raw else t::class.java.simpleName
    }

    companion object {
        private const val MAX_LOG_ENTRIES = 600
        private const val PROGRESS_THROTTLE_MS = 120L
        private const val AUTO_UPDATE_CHECK_INTERVAL_MS = 6L * 60L * 60L * 1000L
        private const val WIDGET_SYNC_THROTTLE_MS = 500L
    }
}
