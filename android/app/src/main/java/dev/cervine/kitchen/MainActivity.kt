package dev.cervine.kitchen

import android.Manifest
import android.annotation.SuppressLint
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color as AndroidColor
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.PowerManager
import android.provider.Settings
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.lifecycle.lifecycleScope
import dev.cervine.kitchen.tile.KitchenTileHelper
import dev.cervine.kitchen.tile.QuickImportTileService
import dev.cervine.kitchen.tile.QuickToolsTileService
import dev.cervine.kitchen.ui.components.KitchenConfirmDialog
import dev.cervine.kitchen.ui.screens.KitchenRootScreen
import dev.cervine.kitchen.ui.screens.KitchenToolKind
import dev.cervine.kitchen.ui.screens.NavJumpEvent
import dev.cervine.kitchen.ui.screens.ToolPickRequest
import dev.cervine.kitchen.ui.screens.ToolPickResult
import dev.cervine.kitchen.ui.screens.ToolPicker
import dev.cervine.kitchen.ui.theme.CervineKitchenTheme
import dev.cervine.kitchen.ui.theme.CervineToneKind
import dev.cervine.kitchen.ui.theme.resolveDarkTheme
import dev.cervine.kitchen.widget.KitchenQuickActionsWidgetProvider
import dev.cervine.kitchen.widget.KitchenWidgetUpdater
import dev.cervine.kitchen.widget.KitchenWorkbenchWidgetProvider
import dev.cervine.kitchen.widget.PinWidgetOutcome
import java.io.File
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json

private data class WidgetPinGuidePrompt(
    val label: String,
    val providerClass: Class<*>,
    val needHyperOsPerm: Boolean,
)

class MainActivity : ComponentActivity() {
    private var navSequence = 0L
    private var navJump by mutableStateOf<NavJumpEvent?>(null)

    private fun jumpTo(tab: Int) {
        navJump = NavJumpEvent(tab, ++navSequence)
    }

    private val notificationsGrantedState = mutableStateOf(true)
    private val batteryIgnoredState = mutableStateOf(false)
    private val widgetPinGuideState = mutableStateOf<WidgetPinGuidePrompt?>(null)
    private var delayedRefreshJob: Job? = null
    private var widgetPinWatchdogJob: Job? = null
    @Volatile
    private var widgetPinFocusLost = false

    private var pendingExportAbsPath: String? = null
    private var pendingInstallApkPath: String? = null
    private var pendingTool: ToolPickRequest? = null
    private var toolResult by mutableStateOf<ToolPickResult?>(null)

    private fun deliverToolResult(uris: List<Uri>) {
        val request = pendingTool ?: return
        pendingTool = null
        if (uris.isEmpty()) return
        toolResult = ToolPickResult(request, uris)
        jumpTo(2)
    }

    private val importDocLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument(),
    ) { uri: Uri? ->
        if (uri != null) {
            CervineKitchenApp.from(this).repository.importDocumentUri(uri)
        }
    }

    private val pickSingleToolLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument(),
    ) { uri: Uri? ->
        deliverToolResult(listOfNotNull(uri))
    }

    private val pickMultiToolLauncher = registerForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments(),
    ) { uris: List<Uri> ->
        deliverToolResult(uris)
    }

    private val exportDocLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("*/*"),
    ) { uri: Uri? ->
        val srcPath = pendingExportAbsPath
        pendingExportAbsPath = null
        if (uri != null && !srcPath.isNullOrBlank()) {
            CervineKitchenApp.from(this).repository.exportFileToUri(srcPath, uri)
        }
    }

    private val notificationPermissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) {
        schedulePermissionRefreshBurst()
    }

    private val batteryWhitelistLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult(),
    ) {
        schedulePermissionRefreshBurst()
    }

    private val unknownSourcesLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult(),
    ) {
        val pendingApk = pendingInstallApkPath
        pendingInstallApkPath = null
        if (!pendingApk.isNullOrBlank() && packageManager.canRequestPackageInstalls()) {
            launchVerifiedApkInstall(pendingApk)
        }
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putLong(STATE_NAV_SEQUENCE, navSequence)
        outState.putString(STATE_EXPORT_SOURCE, pendingExportAbsPath)
        val request = pendingTool ?: toolResult?.request ?: return
        outState.putString(STATE_TOOL, Json.encodeToString(request))
        toolResult?.let { result ->
            outState.putStringArrayList(STATE_TOOL_URIS, ArrayList(result.uris.map(Uri::toString)))
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        configureTransparentSystemBars(isDark = false)
        window.attributes = window.attributes.apply {
            layoutInDisplayCutoutMode =
                WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_ALWAYS
        }

        if (savedInstanceState == null) {
            handleIntent(intent)
        } else {
            navSequence = savedInstanceState.getLong(STATE_NAV_SEQUENCE)
            pendingExportAbsPath = savedInstanceState.getString(STATE_EXPORT_SOURCE)
            pendingTool = savedInstanceState.getString(STATE_TOOL)?.let { Json.decodeFromString<ToolPickRequest>(it) }
            savedInstanceState.getStringArrayList(STATE_TOOL_URIS)?.let { uris ->
                deliverToolResult(uris.map(Uri::parse))
            }
        }
        refreshSystemPermissionStates()

        val repository = CervineKitchenApp.from(this).repository

        setContent {
            val state by repository.uiState.collectAsState()
            val isDark = resolveDarkTheme(state.appearance.darkMode)
            var previewBackdropTone by remember { mutableStateOf(CervineToneKind.IDLE) }

            val liveBackdropTone = when {
                previewBackdropTone != CervineToneKind.IDLE -> previewBackdropTone
                state.activeTask.running -> CervineToneKind.DOWNLOADING
                !state.activeTask.lastError.isNullOrBlank() -> CervineToneKind.ERROR
                state.activeProject != null -> CervineToneKind.READY
                else -> CervineToneKind.IDLE
            }

            LaunchedEffect(isDark) {
                configureTransparentSystemBars(isDark)
            }

            CervineKitchenTheme(
                appearance = state.appearance,
                backdropTone = liveBackdropTone,
            ) {
                KitchenRootScreen(
                    state = state,
                    actions = repository,
                    navJump = navJump,
                    notificationsGranted = notificationsGrantedState.value,
                    batteryIgnored = batteryIgnoredState.value,
                    previewBackdropTone = previewBackdropTone,
                    onPreviewBackdropToneChange = { previewBackdropTone = it },
                    onRequestImportFile = {
                        launchSafImportPicker()
                    },
                    onRequestExportFile = { absPath, suggestedName ->
                        pendingExportAbsPath = absPath
                        val fallbackName = File(absPath).name.ifBlank { "export.bin" }
                        exportDocLauncher.launch(suggestedName.ifBlank { fallbackName })
                    },
                    onShareFile = { absPath ->
                        shareWorkspaceFile(absPath)
                    },
                    picker = ToolPicker(
                        result = toolResult,
                        launch = { request ->
                            pendingTool = request
                            if (request.tool == KitchenToolKind.SPARSE_MERGE) {
                                pickMultiToolLauncher.launch(arrayOf("*/*"))
                            } else {
                                pickSingleToolLauncher.launch(arrayOf("*/*"))
                            }
                        },
                        consume = { result -> if (toolResult === result) toolResult = null },
                    ),
                    onCopyText = { text ->
                        copyToClipboard(text)
                        repository.emitToast("已复制")
                    },
                    onRequestNotificationPermission = {
                        requestNotificationPermission()
                    },
                    onRequestBatteryWhitelist = {
                        requestIgnoreBatteryOptimizations()
                    },
                    onPinQuickWidget = {
                        requestPinWidgetWithFallback(
                            providerClass = KitchenQuickActionsWidgetProvider::class.java,
                            label = "2x1 快捷条",
                        )
                    },
                    onPinWorkbenchWidget = {
                        requestPinWidgetWithFallback(
                            providerClass = KitchenWorkbenchWidgetProvider::class.java,
                            label = "4x2 工作台",
                        )
                    },
                    onAddImportTile = {
                        KitchenTileHelper.requestAddTile(
                            context = this@MainActivity,
                            tileServiceClass = QuickImportTileService::class.java,
                            label = getString(R.string.tile_quick_import_label),
                            iconRes = R.drawable.ic_widget_import,
                            onResult = { msg -> repository.emitToast(msg) },
                        )
                    },
                    onAddToolsTile = {
                        KitchenTileHelper.requestAddTile(
                            context = this@MainActivity,
                            tileServiceClass = QuickToolsTileService::class.java,
                            label = getString(R.string.tile_quick_tools_label),
                            iconRes = R.drawable.ic_widget_tools,
                            onResult = { msg -> repository.emitToast(msg) },
                        )
                    },
                    onInstallUpdateApk = { apkPath ->
                        installUpdateApk(apkPath)
                    },
                )

                val activePrompt = widgetPinGuideState.value
                var lastWidgetPinPrompt by remember { mutableStateOf<WidgetPinGuidePrompt?>(null) }
                if (activePrompt != null) {
                    lastWidgetPinPrompt = activePrompt
                }
                val prompt = activePrompt ?: lastWidgetPinPrompt
                val isMiui = KitchenWidgetUpdater.isMiuiOrHyperOs()
                val title = when {
                    prompt == null -> ""
                    prompt.needHyperOsPerm -> "需要桌面快捷方式权限"
                    else -> "添加“${prompt.label}”小组件"
                }
                val message = when {
                    prompt == null -> ""
                    prompt.needHyperOsPerm ->
                        "请进入“其他权限 -> 桌面快捷方式”设为允许；也可返回桌面手动添加小组件。"
                    isMiui ->
                        "系统桌面未响应，请确认已允许“其他权限 -> 桌面快捷方式”，或返回桌面手动添加。"
                    else ->
                        "请返回桌面长按空白处，在小组件列表中选择 Cervine Kitchen。"
                }
                val confirmLabel = if (prompt?.needHyperOsPerm == true || isMiui) "去权限设置" else "知道了"
                KitchenConfirmDialog(
                    show = activePrompt != null,
                    title = title,
                    message = message,
                    confirmText = confirmLabel,
                    dismissText = if (prompt?.needHyperOsPerm == true || isMiui) "取消" else "关闭",
                    danger = false,
                    onConfirm = {
                        val current = widgetPinGuideState.value ?: lastWidgetPinPrompt
                        widgetPinGuideState.value = null
                        if (current != null && (current.needHyperOsPerm || isMiui)) {
                            KitchenWidgetUpdater.openAppPermissionSettings(this@MainActivity)
                        }
                    },
                    onDismiss = { widgetPinGuideState.value = null },
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        schedulePermissionRefreshBurst()
        runCatching { KitchenWidgetUpdater.refreshAll(this) }
        runCatching { KitchenTileHelper.requestSync(this) }
    }

    override fun onPause() {
        super.onPause()
        widgetPinFocusLost = true
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (!hasFocus) {
            widgetPinFocusLost = true
        } else {
            schedulePermissionRefreshBurst()
        }
    }

    private fun requestPinWidgetWithFallback(providerClass: Class<*>, label: String) {
        val repo = CervineKitchenApp.from(this).repository
        widgetPinWatchdogJob?.cancel()
        when (val outcome = KitchenWidgetUpdater.requestPinWidget(this, providerClass, label)) {
            is PinWidgetOutcome.NeedHyperOsShortcutPermission -> {
                widgetPinGuideState.value = WidgetPinGuidePrompt(
                    label = label,
                    providerClass = providerClass,
                    needHyperOsPerm = true,
                )
            }

            is PinWidgetOutcome.Unsupported -> {
                widgetPinGuideState.value = WidgetPinGuidePrompt(
                    label = label,
                    providerClass = providerClass,
                    needHyperOsPerm = false,
                )
            }

            is PinWidgetOutcome.Dispatched -> {
                widgetPinFocusLost = false
                val beforeSeq = repo.widgetPinnedCounter.value
                widgetPinWatchdogJob = lifecycleScope.launch {
                    delay(850L)
                    val afterSeq = repo.widgetPinnedCounter.value
                    val afterCount = KitchenWidgetUpdater.countWidgets(this@MainActivity, providerClass)
                    when {
                        afterSeq > beforeSeq -> Unit
                        afterCount > outcome.beforeCount -> {
                            repo.emitToast("已添加“$label”小组件")
                        }
                        !widgetPinFocusLost -> {
                            widgetPinGuideState.value = WidgetPinGuidePrompt(
                                label = label,
                                providerClass = providerClass,
                                needHyperOsPerm = false,
                            )
                        }
                    }
                }
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handleIntent(intent)
    }

    private fun handleIntent(intent: Intent?) {
        if (intent == null) return
        val tab = intent.getIntExtra(EXTRA_INITIAL_TAB, -1).takeIf { it in 0..3 }
            ?: intent.getStringExtra(EXTRA_INITIAL_TAB)?.toIntOrNull()?.takeIf { it in 0..3 }
            ?: -1
        val quickAction = intent.getStringExtra(EXTRA_QUICK_ACTION).orEmpty()

        when (quickAction) {
            QUICK_ACTION_IMPORT,
            SHORTCUT_ACTION_IMPORT,
            -> {
                jumpTo(0)
                window.decorView.post { launchSafImportPicker() }
            }

            QUICK_ACTION_TOOLS,
            SHORTCUT_ACTION_TOOLS,
            -> {
                jumpTo(2)
            }

            else -> if (tab in 0..3) jumpTo(tab)
        }
        intent.removeExtra(EXTRA_QUICK_ACTION)
    }

    private fun launchSafImportPicker() {
        runCatching {
            importDocLauncher.launch(arrayOf("*/*"))
        }.onFailure { err ->
            CervineKitchenApp.from(this).repository.emitToast(
                "无法打开系统文件选择器: ${err.message ?: err::class.java.simpleName}",
            )
        }
    }

    private fun shareWorkspaceFile(absPath: String) {
        val repo = CervineKitchenApp.from(this).repository
        val file = File(absPath)
        if (!file.isFile || !file.canRead()) {
            repo.emitToast("文件不存在或无法读取")
            return
        }
        runCatching {
            val uri = FileProvider.getUriForFile(this, "$packageName.fileprovider", file)
            val shareIntent = Intent(Intent.ACTION_SEND).apply {
                type = "*/*"
                putExtra(Intent.EXTRA_STREAM, uri)
                putExtra(Intent.EXTRA_SUBJECT, file.name)
                clipData = ClipData.newRawUri(file.name, uri)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            startActivity(Intent.createChooser(shareIntent, "分享 ${file.name}"))
        }.onFailure { err ->
            repo.emitToast("无法分享文件: ${err.message ?: err::class.java.simpleName}")
        }
    }

    private fun schedulePermissionRefreshBurst() {
        refreshSystemPermissionStates()
        delayedRefreshJob?.cancel()
        delayedRefreshJob = lifecycleScope.launch {
            val delays = longArrayOf(150L, 250L, 400L, 600L, 1000L)
            for (ms in delays) {
                if (batteryIgnoredState.value && notificationsGrantedState.value) break
                delay(ms)
                refreshSystemPermissionStates()
            }
        }
    }

    private fun refreshSystemPermissionStates() {
        notificationsGrantedState.value = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            ContextCompat.checkSelfPermission(
                this,
                Manifest.permission.POST_NOTIFICATIONS,
            ) == PackageManager.PERMISSION_GRANTED
        } else {
            true
        }
        batteryIgnoredState.value = runCatching {
            getSystemService(PowerManager::class.java)?.isIgnoringBatteryOptimizations(packageName) == true
        }.getOrDefault(false)
    }

    private fun configureTransparentSystemBars(isDark: Boolean) {
        val barStyle = if (isDark) {
            SystemBarStyle.dark(AndroidColor.TRANSPARENT)
        } else {
            SystemBarStyle.light(AndroidColor.TRANSPARENT, AndroidColor.TRANSPARENT)
        }
        enableEdgeToEdge(
            statusBarStyle = barStyle,
            navigationBarStyle = barStyle,
        )
        window.isNavigationBarContrastEnforced = false
        @Suppress("DEPRECATION")
        window.isStatusBarContrastEnforced = false
    }

    private fun requestNotificationPermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (!notificationsGrantedState.value) {
                notificationPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            } else {
                CervineKitchenApp.from(this).repository.emitToast("通知权限已开启")
            }
        }
    }

    @SuppressLint("BatteryLife")
    private fun requestIgnoreBatteryOptimizations() {
        val repo = CervineKitchenApp.from(this).repository
        val pm = getSystemService(PowerManager::class.java)
        if (pm?.isIgnoringBatteryOptimizations(packageName) == true) {
            batteryIgnoredState.value = true
            repo.emitToast("已开启后台保活")
            return
        }
        val launched = runCatching {
            batteryWhitelistLauncher.launch(
                Intent(
                    Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                    Uri.parse("package:$packageName"),
                ),
            )
            true
        }.getOrDefault(false)
        if (!launched) {
            runCatching {
                batteryWhitelistLauncher.launch(
                    Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS),
                )
            }
        }
    }

    private fun installUpdateApk(apkPath: String) {
        val repo = CervineKitchenApp.from(this).repository
        val update = repo.uiState.value.appUpdate
        val file = File(apkPath)
        val expectedSha = update.sha256
        val expectedSize = update.sizeBytes
        if (!file.isFile || expectedSha.isNullOrBlank() || expectedSize <= 0L ||
            !dev.cervine.kitchen.data.KitchenUpdateManager.verifyFileIntegrity(file, expectedSize, expectedSha)
        ) {
            repo.emitToast("安装包校验失败或文件不存在，请重新下载")
            return
        }
        if (!packageManager.canRequestPackageInstalls()) {
            pendingInstallApkPath = apkPath
            repo.emitToast("请先开启“允许安装未知应用”权限")
            val intent = Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:$packageName"),
            )
            runCatching { unknownSourcesLauncher.launch(intent) }
                .onFailure { repo.emitToast("无法打开安装权限设置页面") }
            return
        }
        launchVerifiedApkInstall(apkPath)
    }

    private fun launchVerifiedApkInstall(apkPath: String) {
        val repo = CervineKitchenApp.from(this).repository
        val file = File(apkPath)
        if (!file.isFile) {
            repo.emitToast("安装包文件不存在，请重新下载")
            return
        }
        runCatching {
            val uri = FileProvider.getUriForFile(this, "$packageName.fileprovider", file)
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            startActivity(intent)
        }.onFailure { err ->
            repo.emitToast("无法启动安装器: ${err.message ?: "未知错误"}")
        }
    }

    private fun copyToClipboard(text: String) {
        val cm = getSystemService(ClipboardManager::class.java) ?: return
        cm.setPrimaryClip(ClipData.newPlainText("Cervine Kitchen", text))
    }

    companion object {
        private const val STATE_NAV_SEQUENCE = "nav_sequence"
        private const val STATE_EXPORT_SOURCE = "export_source"
        private const val STATE_TOOL = "tool_request"
        private const val STATE_TOOL_URIS = "tool_uris"
        const val EXTRA_INITIAL_TAB = "extra_initial_tab"
        const val EXTRA_QUICK_ACTION = "extra_quick_action"
        const val QUICK_ACTION_IMPORT = "quick_import"
        const val QUICK_ACTION_TOOLS = "quick_tools"
        const val SHORTCUT_ACTION_IMPORT = "import_firmware"
        const val SHORTCUT_ACTION_TOOLS = "open_tools"
    }
}
