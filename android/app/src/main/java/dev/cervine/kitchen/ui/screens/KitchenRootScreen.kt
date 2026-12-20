package dev.cervine.kitchen.ui.screens

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.calculateEndPadding
import androidx.compose.foundation.layout.calculateStartPadding
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.backdrop.backdrops.layerBackdrop
import com.kyant.backdrop.backdrops.rememberCombinedBackdrop
import com.kyant.backdrop.backdrops.rememberLayerBackdrop
import dev.cervine.kitchen.data.AppUpdateStatus
import dev.cervine.kitchen.data.KitchenActions
import dev.cervine.kitchen.data.KitchenUiState
import dev.cervine.kitchen.ui.components.AppearanceBottomSheet
import dev.cervine.kitchen.ui.components.BrandLogoBadge
import dev.cervine.kitchen.ui.components.FloatingLiquidNavBar
import dev.cervine.kitchen.ui.components.KitchenConfirmDialog
import dev.cervine.kitchen.ui.components.KitchenIconButton
import dev.cervine.kitchen.ui.components.KitchenIcons
import dev.cervine.kitchen.ui.components.KitchenProgressBanner
import dev.cervine.kitchen.ui.components.KitchenTab
import dev.cervine.kitchen.ui.components.KitchenToastBanner
import dev.cervine.kitchen.ui.components.TopGlassTabTrack
import dev.cervine.kitchen.ui.effects.AmbientDriftCanvas
import dev.cervine.kitchen.ui.effects.LocalAmbientBackdrop
import dev.cervine.kitchen.ui.effects.ProgressiveTopBlurHolder
import dev.cervine.kitchen.ui.liquid.kitchenSafePlainBackdrop
import dev.cervine.kitchen.ui.theme.CervineToneKind
import dev.cervine.kitchen.ui.theme.LocalBackdropTone
import dev.cervine.kitchen.ui.theme.LocalKitchenColors
import dev.cervine.kitchen.ui.theme.rememberKitchenDisplayFontFamily
import kotlinx.coroutines.delay

internal data class NavJumpEvent(val tab: Int, val seq: Long)

/**
 * Adaptive Edge-to-Edge master shell for Cervine Kitchen:
 * - Layer 0: Full-bleed 3-tier AGSL aurora canvas recorded into [ambientBackdrop]
 * - Layer 1: Active 4-tab workspace recorded into [contentBackdrop]
 * - Layer 2: Seamless floating top bar with 3-band AGSL progressive blur
 * - Layer 3: Floating active task progress pill + portrait LiquidBottomTabs glass bar
 * - Layer 4: Crisp bottom-anchored frosted Toast + dynamic Miuix Appearance & Log sheets
 */
@Composable
internal fun KitchenRootScreen(
    state: KitchenUiState,
    actions: KitchenActions,
    navJump: NavJumpEvent?,
    notificationsGranted: Boolean,
    batteryIgnored: Boolean,
    previewBackdropTone: CervineToneKind,
    onPreviewBackdropToneChange: (CervineToneKind) -> Unit,
    onRequestImportFile: () -> Unit,
    onRequestExportFile: (absPath: String, suggestedName: String) -> Unit,
    onShareFile: (absPath: String) -> Unit,
    picker: ToolPicker,
    onCopyText: (String) -> Unit,
    onRequestNotificationPermission: () -> Unit,
    onRequestBatteryWhitelist: () -> Unit,
    onPinQuickWidget: () -> Unit,
    onPinWorkbenchWidget: () -> Unit,
    onAddImportTile: () -> Unit,
    onAddToolsTile: () -> Unit,
    onInstallUpdateApk: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    val displayFont = rememberKitchenDisplayFontFamily()
    val layoutDir = LocalLayoutDirection.current

    var selectedTab by rememberSaveable {
        mutableStateOf(KitchenTab.WORKSPACE)
    }
    var showAppearanceSheet by remember { mutableStateOf(false) }
    var showLogDrawer by remember { mutableStateOf(false) }
    var activeToast by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(navJump?.seq) {
        navJump?.let { event ->
            KitchenTab.entries.getOrNull(event.tab)?.let { selectedTab = it }
        }
    }

    LaunchedEffect(actions) {
        actions.toasts.collect { msg ->
            activeToast = msg
        }
    }

    LaunchedEffect(activeToast) {
        if (activeToast != null) {
            delay(2400L)
            activeToast = null
        }
    }

    val statusBarTop: Dp = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    val navPadding = WindowInsets.navigationBars.asPaddingValues()
    val cutoutPadding = WindowInsets.displayCutout.asPaddingValues()
    val navBarBottom: Dp = navPadding.calculateBottomPadding()
    val imeBottom: Dp = WindowInsets.ime.asPaddingValues().calculateBottomPadding()
    val imeVisible = imeBottom > navBarBottom + 48.dp

    val startSafe = maxOf(
        navPadding.calculateStartPadding(layoutDir),
        cutoutPadding.calculateStartPadding(layoutDir),
    )
    val endSafe = maxOf(
        navPadding.calculateEndPadding(layoutDir),
        cutoutPadding.calculateEndPadding(layoutDir),
    )

    val ambientBackdrop = rememberLayerBackdrop()
    val contentBackdrop = rememberLayerBackdrop()
    val backdrop = rememberCombinedBackdrop(ambientBackdrop, contentBackdrop)
    val topBlurHolder = remember { ProgressiveTopBlurHolder() }

    val topBarVeilMaxAlpha = if (c.isDark) 0.62f else 0.68f
    val topBarVeilBrush = remember(c.bg, topBarVeilMaxAlpha) {
        Brush.verticalGradient(
            0.00f to c.bg.copy(alpha = topBarVeilMaxAlpha),
            0.35f to c.bg.copy(alpha = topBarVeilMaxAlpha * 0.92f),
            0.66f to c.bg.copy(alpha = topBarVeilMaxAlpha * 0.68f),
            0.86f to c.bg.copy(alpha = topBarVeilMaxAlpha * 0.24f),
            0.96f to Color.Transparent,
            1.00f to Color.Transparent,
        )
    }
    val bottomFadeBrush = remember(c.bg, c.isDark) {
        Brush.verticalGradient(
            0.00f to Color.Transparent,
            0.55f to c.bg.copy(alpha = if (c.isDark) 0.44f else 0.40f),
            1.00f to c.bg.copy(alpha = if (c.isDark) 0.72f else 0.64f),
        )
    }

    BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
        val isWide = maxWidth >= 600.dp
        val isExpanded = maxWidth >= 840.dp
        val showBrandTitleInWide = maxWidth >= 780.dp
        val compactTopTabs = maxWidth < 720.dp

        val topBarContentHeight = if (isWide) 50.dp else 52.dp
        val totalTopInset = statusBarTop + topBarContentHeight
        val taskBannerSpace = if (state.activeTask.running) 86.dp else 0.dp
        val bottomInset = when {
            imeVisible -> imeBottom + 10.dp
            isWide -> navBarBottom + 14.dp + taskBannerSpace
            else -> navBarBottom + 86.dp + taskBannerSpace
        }
        val horizontalMargin = if (isWide) 20.dp else 16.dp

        val metrics = KitchenLayoutMetrics(
            isWide = isWide,
            isExpanded = isExpanded,
            topInset = totalTopInset,
            bottomInset = bottomInset,
            startPadding = startSafe + horizontalMargin,
            endPadding = endSafe + horizontalMargin,
            navBarBottom = navBarBottom,
            imeBottom = imeBottom,
            imeVisible = imeVisible,
        )

        CompositionLocalProvider(
            LocalKitchenMetrics provides metrics,
            LocalAmbientBackdrop provides ambientBackdrop,
        ) {
            Box(modifier = Modifier.fillMaxSize()) {
                // Layer 0: Full-bleed Cervine 3-tier AGSL aurora canvas recorded into ambientBackdrop
                val activeTone = LocalBackdropTone.current
                val auroraPulse = when (activeTone) {
                    CervineToneKind.DOWNLOADING -> 0.85f
                    CervineToneKind.CHECKING -> 0.55f
                    else -> 0f
                }
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .layerBackdrop(ambientBackdrop),
                ) {
                    AmbientDriftCanvas(
                        backdropMode = state.appearance.backdropMode,
                        overlayBlocking = false,
                        pulse = auroraPulse,
                    )
                }

                // Layer 1: Active tab content recorded into contentBackdrop
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .layerBackdrop(contentBackdrop),
                ) {
                    AnimatedContent(
                        targetState = selectedTab,
                        transitionSpec = {
                            fadeIn(tween(150)) togetherWith fadeOut(tween(95))
                        },
                        label = "kitchenRootTabs",
                        modifier = Modifier.fillMaxSize(),
                    ) { tab ->
                        when (tab) {
                            KitchenTab.WORKSPACE -> WorkspaceTabScreen(
                                state = state,
                                actions = actions,
                                onRequestImportFile = onRequestImportFile,
                                onRequestExportFile = onRequestExportFile,
                                onCopyText = onCopyText,
                                onOpenLogDrawer = { showLogDrawer = true },
                            )

                            KitchenTab.PACKAGING -> PackagingTabScreen(
                                state = state,
                                actions = actions,
                                onRequestExportFile = onRequestExportFile,
                                onShareFile = onShareFile,
                                onCopyText = onCopyText,
                                onOpenLogDrawer = { showLogDrawer = true },
                            )

                            KitchenTab.TOOLS -> ToolsTabScreen(
                                state = state,
                                actions = actions,
                                picker = picker,
                                onRequestExportFile = onRequestExportFile,
                                onCopyText = onCopyText,
                            )

                            KitchenTab.SETTINGS -> SettingsTabScreen(
                                state = state,
                                actions = actions,
                                notificationsGranted = notificationsGranted,
                                batteryIgnored = batteryIgnored,
                                onOpenAppearance = { showAppearanceSheet = true },
                                onRequestNotificationPermission = onRequestNotificationPermission,
                                onRequestBatteryWhitelist = onRequestBatteryWhitelist,
                                onCopyText = onCopyText,
                                onPinQuickWidget = onPinQuickWidget,
                                onPinWorkbenchWidget = onPinWorkbenchWidget,
                                onAddImportTile = onAddImportTile,
                                onAddToolsTile = onAddToolsTile,
                                onInstallUpdateApk = onInstallUpdateApk,
                            )
                        }
                    }
                }

                // Layer 2: Seamless floating top bar with 3-band AGSL vertical progressive blur
                val topBlurHeight = totalTopInset + 16.dp
                Box(
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .fillMaxWidth()
                        .height(topBlurHeight),
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .kitchenSafePlainBackdrop(
                                backdrop = backdrop,
                                enabled = true,
                                tag = "KitchenRootScreen",
                                name = "top_bar_progressive_blur",
                                shape = { RectangleShape },
                                effects = {
                                    padding = 0f
                                    val effect = topBlurHolder.resolve(
                                        heightPx = size.height,
                                        fadeStartPx = totalTopInset.toPx() * 0.72f,
                                        fadeEndPx = (totalTopInset + 14.dp).toPx(),
                                        density = density,
                                    )
                                    if (effect != null) {
                                        renderEffect = effect
                                    }
                                },
                                onDrawSurface = { drawRect(brush = topBarVeilBrush) },
                            ),
                    )

                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(
                                top = statusBarTop,
                                start = startSafe + horizontalMargin,
                                end = endSafe + horizontalMargin,
                            )
                            .height(topBarContentHeight),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(9.dp),
                        ) {
                            BrandLogoBadge(size = 28.dp, cornerRadius = 7.dp)
                            if (!isWide || showBrandTitleInWide) {
                                Text(
                                    text = "Cervine Kitchen",
                                    color = c.text,
                                    fontSize = 16.sp,
                                    fontFamily = displayFont,
                                    fontWeight = FontWeight.SemiBold,
                                    letterSpacing = (-0.25).sp,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }

                        if (isWide) {
                            Box(
                                modifier = Modifier.weight(1f),
                                contentAlignment = Alignment.Center,
                            ) {
                                TopGlassTabTrack(
                                    selected = selectedTab,
                                    compactIcons = compactTopTabs,
                                    onSelect = { selectedTab = it },
                                    backdrop = backdrop,
                                    activeJobCount = if (state.activeTask.running) 1 else 0,
                                    modifier = Modifier
                                        .widthIn(max = 440.dp)
                                        .fillMaxWidth(),
                                )
                            }
                        } else {
                            Spacer(Modifier.weight(1f))
                        }

                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(7.dp),
                        ) {
                            LogDrawerActionButton(
                                running = state.activeTask.running,
                                hasError = !state.activeTask.lastError.isNullOrBlank(),
                                onClick = { showLogDrawer = true },
                            )
                            KitchenIconButton(
                                icon = KitchenIcons.Palette,
                                contentDescription = "外观",
                                onClick = { showAppearanceSheet = true },
                            )
                            KitchenIconButton(
                                icon = KitchenIcons.Refresh,
                                contentDescription = "刷新",
                                enabled = !state.refreshing,
                                onClick = { actions.refreshAll(silent = false) },
                            )
                        }
                    }
                }

                // Floating active task progress pill anchored cleanly above bottom nav
                val progressBottom = if (isWide) navBarBottom + 14.dp else navBarBottom + 84.dp
                AnimatedVisibility(
                    visible = state.activeTask.running && !imeVisible,
                    enter = fadeIn(tween(180)) + slideInVertically(tween(200)) { it / 2 },
                    exit = fadeOut(tween(130)) + slideOutVertically(tween(150)) { it / 2 },
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .padding(
                            start = startSafe + horizontalMargin,
                            end = endSafe + horizontalMargin,
                            bottom = progressBottom,
                        )
                        .widthIn(max = 520.dp),
                ) {
                    KitchenProgressBanner(
                        title = state.activeTask.title.ifBlank { "任务运行中" },
                        detail = state.activeTask.message,
                        progress = state.activeTask.progressPct?.let { it / 100f },
                        stageLabel = if (state.activeTask.canceling) "取消中" else state.activeTask.stage,
                        onCancel = if (state.activeTask.canceling || state.activeTask.finishing) null else {
                            { actions.cancelActiveTask() }
                        },
                        backdrop = backdrop,
                        modifier = Modifier.clickable { showLogDrawer = true },
                    )
                }

                // Layer 3: Portrait Liquid Glass bottom bar with subtle bottom fade
                if (!isWide && !imeVisible) {
                    Box(
                        modifier = Modifier
                            .align(Alignment.BottomCenter)
                            .fillMaxWidth()
                            .height(68.dp + navBarBottom)
                            .background(bottomFadeBrush),
                    )
                }

                AnimatedVisibility(
                    visible = !isWide && !imeVisible,
                    enter = fadeIn(tween(180)) + slideInVertically(tween(200)) { it / 2 },
                    exit = fadeOut(tween(120)) + slideOutVertically(tween(150)) { it / 2 },
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .padding(bottom = navBarBottom + 12.dp),
                ) {
                    FloatingLiquidNavBar(
                        selected = selectedTab,
                        backdrop = backdrop,
                        activeJobCount = if (state.activeTask.running) 1 else 0,
                        onSelect = { selectedTab = it },
                    )
                }

                // Layer 4: Crisp bottom-anchored Toast
                val toastBottom = when {
                    imeVisible -> imeBottom + 14.dp
                    state.activeTask.running && isWide -> navBarBottom + 104.dp
                    state.activeTask.running -> navBarBottom + 174.dp
                    isWide -> navBarBottom + 18.dp
                    else -> navBarBottom + 88.dp
                }
                AnimatedVisibility(
                    visible = activeToast != null,
                    enter = fadeIn(tween(150)) + slideInVertically(tween(180)) { it / 2 },
                    exit = fadeOut(tween(130)) + slideOutVertically(tween(140)) { it / 2 },
                    modifier = Modifier
                        .align(Alignment.BottomCenter)
                        .padding(horizontal = 24.dp)
                        .padding(bottom = toastBottom),
                ) {
                    KitchenToastBanner(message = activeToast.orEmpty(), backdrop = backdrop)
                }
            }
        }
    }

    AppearanceBottomSheet(
        show = showAppearanceSheet,
        appearance = state.appearance,
        previewTone = previewBackdropTone,
        onPreviewToneChange = onPreviewBackdropToneChange,
        onUpdate = actions::updateAppearance,
        onDismiss = { showAppearanceSheet = false },
    )

    LogDrawerSheet(
        show = showLogDrawer,
        activeTask = state.activeTask,
        logs = state.logs,
        onCancelTask = actions::cancelActiveTask,
        onClearLogs = actions::clearLogs,
        onCopyAll = onCopyText,
        onDismiss = { showLogDrawer = false },
    )

    val update = state.appUpdate
    val showUpdateDialog = !update.promptDismissed &&
        (update.status == AppUpdateStatus.AVAILABLE || update.status == AppUpdateStatus.READY)
    KitchenConfirmDialog(
        show = showUpdateDialog,
        title = "发现新版本 v${update.latestVersion.orEmpty()}",
        message = buildString {
            if (!update.releaseNotes.isNullOrBlank()) {
                append(update.releaseNotes)
                append("\n\n")
            }
            if (update.status == AppUpdateStatus.READY) {
                append("安装包已通过 SHA-256 完整性校验，是否立即安装？")
            } else {
                append("可在应用内直接下载并通过 SHA-256 校验后安装。")
            }
        },
        confirmText = if (update.status == AppUpdateStatus.READY) "立即安装" else "立即下载",
        dismissText = "稍后提醒",
        danger = false,
        onConfirm = {
            if (update.status == AppUpdateStatus.READY && !update.downloadedApkPath.isNullOrBlank()) {
                actions.dismissAppUpdatePrompt(skipVersion = false)
                onInstallUpdateApk(update.downloadedApkPath)
            } else {
                actions.dismissAppUpdatePrompt(skipVersion = false)
                actions.downloadAppUpdate()
                selectedTab = KitchenTab.SETTINGS
            }
        },
        onDismiss = { actions.dismissAppUpdatePrompt(skipVersion = true) },
    )
}

@Composable
private fun LogDrawerActionButton(
    running: Boolean,
    hasError: Boolean,
    onClick: () -> Unit,
) {
    val c = LocalKitchenColors.current
    Box(contentAlignment = Alignment.TopEnd) {
        KitchenIconButton(
            icon = KitchenIcons.Terminal,
            contentDescription = "运行日志",
            tint = when {
                running -> c.accent
                hasError -> c.danger
                else -> null
            },
            onClick = onClick,
        )
        if (running) {
            val pulseTransition = rememberInfiniteTransition(label = "logPulse")
            val pulseAlpha by pulseTransition.animateFloat(
                initialValue = 0.35f,
                targetValue = 1.0f,
                animationSpec = infiniteRepeatable(
                    animation = tween(durationMillis = 760),
                    repeatMode = RepeatMode.Reverse,
                ),
                label = "logPulseAlpha",
            )
            Box(
                modifier = Modifier
                    .offset(x = (-2).dp, y = 2.dp)
                    .size(8.dp)
                    .alpha(pulseAlpha)
                    .clip(CircleShape)
                    .background(c.accent),
            )
        } else if (hasError) {
            Box(
                modifier = Modifier
                    .offset(x = (-2).dp, y = 2.dp)
                    .size(8.dp)
                    .clip(CircleShape)
                    .background(c.danger),
            )
        }
    }
}
