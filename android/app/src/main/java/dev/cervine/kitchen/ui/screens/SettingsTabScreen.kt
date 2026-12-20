package dev.cervine.kitchen.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.shapes.Capsule
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.BuildConfig
import dev.cervine.kitchen.data.AppUpdateState
import dev.cervine.kitchen.data.AppUpdateStatus
import dev.cervine.kitchen.data.KitchenActions
import dev.cervine.kitchen.data.KitchenSettingsPatch
import dev.cervine.kitchen.data.KitchenUiState
import dev.cervine.kitchen.data.ToolStatusDto
import dev.cervine.kitchen.ui.components.BadgeTone
import dev.cervine.kitchen.ui.components.BrandLogoBadge
import dev.cervine.kitchen.ui.components.ButtonStyle
import dev.cervine.kitchen.ui.components.KitchenButton
import dev.cervine.kitchen.ui.components.KitchenGlassCard
import dev.cervine.kitchen.ui.components.KitchenHairline
import dev.cervine.kitchen.ui.components.KitchenIconButton
import dev.cervine.kitchen.ui.components.KitchenIcons
import dev.cervine.kitchen.ui.components.KitchenPill
import dev.cervine.kitchen.ui.components.KitchenSectionTitle
import dev.cervine.kitchen.ui.components.KitchenSegmentedBar
import dev.cervine.kitchen.ui.components.KitchenSwitchRow
import dev.cervine.kitchen.ui.components.formatBytes
import dev.cervine.kitchen.ui.effects.KitchenInsetPanel
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import dev.cervine.kitchen.ui.theme.CervineThemeId
import dev.cervine.kitchen.ui.theme.LocalKitchenColors

@Composable
fun SettingsTabScreen(
    state: KitchenUiState,
    actions: KitchenActions,
    notificationsGranted: Boolean,
    batteryIgnored: Boolean,
    onOpenAppearance: () -> Unit,
    onRequestNotificationPermission: () -> Unit,
    onRequestBatteryWhitelist: () -> Unit,
    onCopyText: (String) -> Unit,
    onPinQuickWidget: () -> Unit,
    onPinWorkbenchWidget: () -> Unit,
    onAddImportTile: () -> Unit,
    onAddToolsTile: () -> Unit,
    onInstallUpdateApk: (String) -> Unit,
) {
    val metrics = LocalKitchenMetrics.current
    val builtins = remember(state.toolchains) {
        state.toolchains.filter { it.builtin }
    }
    val autoThreadsPreferred = state.maxThreads == 0

    Box(
        modifier = Modifier.fillMaxSize(),
        contentAlignment = Alignment.TopCenter,
    ) {
        LazyColumn(
            modifier = Modifier
                .widthIn(max = 1120.dp)
                .fillMaxSize(),
            contentPadding = PaddingValues(
                start = metrics.startPadding,
                end = metrics.endPadding,
                top = metrics.topInset + 10.dp,
                bottom = metrics.bottomInset + 16.dp,
            ),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (metrics.isWide) {
                item(key = "settings_top_row") {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(IntrinsicSize.Max),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        AppearanceCard(
                            state = state,
                            onOpenAppearance = onOpenAppearance,
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxHeight(),
                        )
                        KeepAlivePermissionsCard(
                            notificationsGranted = notificationsGranted,
                            batteryIgnored = batteryIgnored,
                            onRequestNotificationPermission = onRequestNotificationPermission,
                            onRequestBatteryWhitelist = onRequestBatteryWhitelist,
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxHeight(),
                        )
                    }
                }
            } else {
                item(key = "appearance_card") {
                    AppearanceCard(
                        state = state,
                        onOpenAppearance = onOpenAppearance,
                    )
                }
            }

            item(key = "perf_section_title") {
                KitchenSectionTitle(title = "性能与工作区")
            }
            item(key = "perf_workspace_card") {
                MobilePerformanceWorkspaceCard(
                    state = state,
                    autoThreadsPreferred = autoThreadsPreferred,
                    onSelectThreadLimit = { limit ->
                        actions.setThreadLimit(limit)
                    },
                    onSelectProjectStructure = { structure ->
                        actions.updateEngineSettings(KitchenSettingsPatch(projectStructure = structure))
                    },
                    onToggleAutoUnpack = { enabled ->
                        actions.updateEngineSettings(KitchenSettingsPatch(autoUnpack = enabled))
                    },
                    onToggleKeepArchive = { enabled ->
                        actions.updateEngineSettings(KitchenSettingsPatch(keepImportedArchive = enabled))
                    },
                    onToggleSelinuxPatch = { enabled ->
                        actions.updateEngineSettings(KitchenSettingsPatch(selinuxPatch = enabled))
                    },
                    onCopyPath = onCopyText,
                    onClearTempCache = { actions.clearTempCache() },
                )
            }

            if (!metrics.isWide) {
                item(key = "keepalive_section_title") {
                    KitchenSectionTitle(title = "后台与权限")
                }
                item(key = "keepalive_card") {
                    KeepAlivePermissionsCard(
                        notificationsGranted = notificationsGranted,
                        batteryIgnored = batteryIgnored,
                        onRequestNotificationPermission = onRequestNotificationPermission,
                        onRequestBatteryWhitelist = onRequestBatteryWhitelist,
                    )
                }
            }

            item(key = "widgets_section_title") {
                KitchenSectionTitle(title = "小组件与磁贴")
            }
            item(key = "widgets_tiles_card") {
                WidgetsAndTilesCard(
                    syncWidgets = state.appearance.syncWidgets,
                    onToggleSyncWidgets = { enabled ->
                        actions.updateAppearance { it.copy(syncWidgets = enabled) }
                    },
                    onPinQuickWidget = onPinQuickWidget,
                    onPinWorkbenchWidget = onPinWorkbenchWidget,
                    onAddImportTile = onAddImportTile,
                    onAddToolsTile = onAddToolsTile,
                )
            }

            item(key = "engines_section_title") {
                KitchenSectionTitle(
                    title = "内置引擎",
                    trailing = {
                        KitchenPill(
                            text = "${builtins.size} 项就绪",
                            tone = BadgeTone.SUCCESS,
                        )
                    },
                )
            }
            item(key = "engines_card") {
                BuiltinEnginesCard(
                    builtins = builtins,
                    columns = if (metrics.isExpanded) 3 else 2,
                )
            }

            item(key = "update_section_title") {
                KitchenSectionTitle(title = "应用更新")
            }
            item(key = "update_card") {
                AppUpdateCard(
                    update = state.appUpdate,
                    onCheck = { actions.checkAppUpdate(manual = true) },
                    onDownload = { actions.downloadAppUpdate() },
                    onCancel = { actions.cancelAppUpdateDownload() },
                    onInstall = { path -> onInstallUpdateApk(path) },
                )
            }

            item(key = "about_section_title") {
                KitchenSectionTitle(title = "关于")
            }
            item(key = "about_card") {
                AboutKitchenCard(state = state)
            }
        }
    }
}

@Composable
private fun AppearanceCard(
    state: KitchenUiState,
    onOpenAppearance: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    val appearance = state.appearance
    KitchenGlassCard(modifier = modifier) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BrandLogoBadge(size = 42.dp, cornerRadius = 12.dp)
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "外观与主题",
                        color = c.text,
                        fontSize = 15.5.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    if (appearance.themeId == CervineThemeId.GRAPHITE) {
                        KitchenPill(text = "暖石墨", tone = BadgeTone.ACCENT)
                    } else {
                        KitchenPill(text = appearance.themeId.label, tone = BadgeTone.ACCENT)
                    }
                }
                Text(
                    text = "${appearance.darkMode.label} · 极光${appearance.backdropMode.label}",
                    color = c.textMuted,
                    fontSize = 12.sp,
                    lineHeight = 17.sp,
                )
            }
        }
        Spacer(Modifier.height(12.dp))
        KitchenButton(
            text = "自定义外观",
            icon = KitchenIcons.Palette,
            style = ButtonStyle.SECONDARY,
            compact = true,
            modifier = Modifier.fillMaxWidth(),
            onClick = onOpenAppearance,
        )
    }
}

private val PROJECT_STRUCTURE_OPTIONS = listOf(
    "layered" to "分层目录 (推荐)",
    "split" to "分离目录",
    "single" to "单目录",
)

@Composable
private fun MobilePerformanceWorkspaceCard(
    state: KitchenUiState,
    autoThreadsPreferred: Boolean,
    onSelectThreadLimit: (Int) -> Unit,
    onSelectProjectStructure: (String) -> Unit,
    onToggleAutoUnpack: (Boolean) -> Unit,
    onToggleKeepArchive: (Boolean) -> Unit,
    onToggleSelinuxPatch: (Boolean) -> Unit,
    onCopyPath: (String) -> Unit,
    onClearTempCache: () -> Unit,
) {
    val c = LocalKitchenColors.current
    val maxCores = state.cpuCores.coerceAtLeast(2)
    val threadOptions = remember(maxCores) {
        buildList {
            add(0 to "自动")
            listOf(2, 3, 4, 6, 8)
                .filter { it <= maxCores }
                .forEach { n -> add(n to "$n") }
        }
    }

    KitchenGlassCard {
        Text(
            text = "并行线程上限",
            color = c.text,
            fontSize = 14.5.sp,
            fontWeight = FontWeight.SemiBold,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            text = "当前 ${state.effectiveThreads} / ${state.cpuCores} 核",
            color = c.textMuted,
            fontSize = 12.sp,
            lineHeight = 17.sp,
        )
        Spacer(Modifier.height(10.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            threadOptions.forEach { (limit, label) ->
                val selected = if (limit == 0) {
                    autoThreadsPreferred
                } else {
                    !autoThreadsPreferred && state.effectiveThreads == limit
                }
                val shape = RoundedRectangle(10.dp)
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .clip(shape)
                        .background(if (selected) c.cta else c.insetFill, shape)
                        .kitchenClippedBorder(
                            width = if (selected) 0.dp else 0.5.dp,
                            color = c.cardEdge,
                            shape = shape,
                        )
                        .clickable { onSelectThreadLimit(limit) }
                        .padding(vertical = 8.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = label,
                        color = if (selected) c.accentFg else c.text,
                        fontSize = 12.5.sp,
                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                        fontFamily = if (limit > 0) FontFamily.Monospace else FontFamily.Default,
                    )
                }
            }
        }

        Spacer(Modifier.height(12.dp))
        KitchenHairline()
        Spacer(Modifier.height(12.dp))

        Text(
            text = "项目目录结构",
            color = c.text,
            fontSize = 14.5.sp,
            fontWeight = FontWeight.SemiBold,
        )
        Spacer(Modifier.height(4.dp))
        Text(
            text = "分层模式隔离 source / images / unpacked / output / dist，避免打包误收源包",
            color = c.textMuted,
            fontSize = 12.sp,
            lineHeight = 17.sp,
        )
        Spacer(Modifier.height(8.dp))
        KitchenSegmentedBar(
            options = PROJECT_STRUCTURE_OPTIONS,
            selected = state.settings.projectStructure.ifBlank { "layered" },
            onSelect = onSelectProjectStructure,
        )

        Spacer(Modifier.height(12.dp))
        KitchenHairline()

        KitchenSwitchRow(
            title = "导入后自动解包",
            subtitle = "",
            checked = state.settings.autoUnpack,
            onCheckedChange = onToggleAutoUnpack,
            grouped = true,
        )
        KitchenHairline()
        KitchenSwitchRow(
            title = "导入时保留原固件包",
            subtitle = "默认流式解压不复制源包，开启后在 source/ 保留副本",
            checked = state.settings.keepImportedArchive,
            onCheckedChange = onToggleKeepArchive,
            grouped = true,
        )
        KitchenHairline()
        KitchenSwitchRow(
            title = "自动修补 SELinux",
            subtitle = "打包同步 file_contexts",
            checked = state.settings.selinuxPatch,
            onCheckedChange = onToggleSelinuxPatch,
            grouped = true,
        )

        Spacer(Modifier.height(10.dp))
        KitchenHairline()
        Spacer(Modifier.height(12.dp))

        KitchenInsetPanel(contentPadding = PaddingValues(12.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.Top,
            ) {
                Column(
                    modifier = Modifier
                        .weight(1f)
                        .padding(end = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    Text(
                        text = "工作区目录",
                        color = c.textMuted,
                        fontSize = 11.5.sp,
                    )
                    Text(
                        text = state.storage.workRoot.ifBlank { "初始化中..." },
                        color = c.text,
                        fontSize = 12.sp,
                        lineHeight = 17.sp,
                        fontFamily = FontFamily.Monospace,
                    )
                }
                if (state.storage.workRoot.isNotBlank()) {
                    KitchenIconButton(
                        icon = KitchenIcons.Copy,
                        contentDescription = "复制工作区路径",
                        sizeDp = 32,
                        onClick = { onCopyPath(state.storage.workRoot) },
                    )
                }
            }
            Spacer(Modifier.height(8.dp))
            KitchenHairline()
            Spacer(Modifier.height(8.dp))
            Text(
                text = "已用 ${formatBytes(state.storage.usedBytes)} / 可用 ${formatBytes(state.storage.availableBytes)}",
                color = c.textSecondary,
                fontSize = 12.sp,
                lineHeight = 17.sp,
                fontFamily = FontFamily.Monospace,
            )
        }

        Spacer(Modifier.height(12.dp))

        KitchenButton(
            text = "清理临时缓存",
            icon = KitchenIcons.Trash,
            style = ButtonStyle.SECONDARY,
            compact = true,
            enabled = !state.activeTask.running,
            modifier = Modifier.fillMaxWidth(),
            onClick = onClearTempCache,
        )
    }
}

@Composable
private fun KeepAlivePermissionsCard(
    notificationsGranted: Boolean,
    batteryIgnored: Boolean,
    onRequestNotificationPermission: () -> Unit,
    onRequestBatteryWhitelist: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    KitchenGlassCard(modifier = modifier) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 4.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier
                    .weight(1f)
                    .padding(end = 10.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = "通知权限",
                    color = c.text,
                    fontSize = 14.5.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    text = if (notificationsGranted) "已允许" else "显示后台进度与取消",
                    color = c.textMuted,
                    fontSize = 12.sp,
                    lineHeight = 17.sp,
                )
            }
            if (notificationsGranted) {
                KitchenPill(text = "正常", tone = BadgeTone.SUCCESS)
            } else {
                KitchenButton(
                    text = "去授权",
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    onClick = onRequestNotificationPermission,
                )
            }
        }

        KitchenHairline(modifier = Modifier.padding(vertical = 10.dp))

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 4.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier
                    .weight(1f)
                    .padding(end = 10.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = "电池优化白名单",
                    color = c.text,
                    fontSize = 14.5.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    text = if (batteryIgnored) "已开启" else "防止后台任务中断",
                    color = c.textMuted,
                    fontSize = 12.sp,
                    lineHeight = 17.sp,
                )
            }
            if (batteryIgnored) {
                KitchenPill(text = "正常", tone = BadgeTone.SUCCESS)
            } else {
                KitchenButton(
                    text = "开启",
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    onClick = onRequestBatteryWhitelist,
                )
            }
        }
    }
}

@Composable
private fun WidgetsAndTilesCard(
    syncWidgets: Boolean,
    onToggleSyncWidgets: (Boolean) -> Unit,
    onPinQuickWidget: () -> Unit,
    onPinWorkbenchWidget: () -> Unit,
    onAddImportTile: () -> Unit,
    onAddToolsTile: () -> Unit,
) {
    KitchenGlassCard {
        KitchenSwitchRow(
            title = "小组件跟随应用主题",
            subtitle = "关闭则使用暖石墨",
            checked = syncWidgets,
            onCheckedChange = onToggleSyncWidgets,
            grouped = true,
        )
        KitchenHairline()
        Spacer(Modifier.height(10.dp))
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KitchenButton(
                    text = "2x1 快捷条",
                    icon = KitchenIcons.TabWorkspace,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    modifier = Modifier.weight(1f),
                    onClick = onPinQuickWidget,
                )
                KitchenButton(
                    text = "4x2 工作台",
                    icon = KitchenIcons.TabPackaging,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    modifier = Modifier.weight(1f),
                    onClick = onPinWorkbenchWidget,
                )
            }
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KitchenButton(
                    text = "导入固件磁贴",
                    icon = KitchenIcons.Import,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    modifier = Modifier.weight(1f),
                    onClick = onAddImportTile,
                )
                KitchenButton(
                    text = "工程工具磁贴",
                    icon = KitchenIcons.TabTools,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    modifier = Modifier.weight(1f),
                    onClick = onAddToolsTile,
                )
            }
        }
    }
}

@Composable
private fun BuiltinEnginesCard(
    builtins: List<ToolStatusDto>,
    columns: Int,
) {
    val c = LocalKitchenColors.current
    KitchenGlassCard {
        if (builtins.isEmpty()) {
            KitchenInsetPanel(contentPadding = PaddingValues(12.dp)) {
                Text(
                    text = "加载中...",
                    color = c.textMuted,
                    fontSize = 12.5.sp,
                    lineHeight = 17.sp,
                )
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                builtins.chunked(columns).forEach { rowItems ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(IntrinsicSize.Max),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        rowItems.forEach { engine ->
                            BuiltinEngineCell(
                                engine = engine,
                                modifier = Modifier
                                    .weight(1f)
                                    .fillMaxHeight(),
                            )
                        }
                        repeat(columns - rowItems.size) {
                            Spacer(Modifier.weight(1f))
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun BuiltinEngineCell(
    engine: ToolStatusDto,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    Column(
        modifier = modifier
            .clip(KitchenInsetShape)
            .background(c.insetFill, KitchenInsetShape)
            .padding(horizontal = 9.dp, vertical = 9.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.CenterVertically),
    ) {
        Row(
            horizontalArrangement = Arrangement.spacedBy(5.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(6.dp)
                    .clip(CircleShape)
                    .background(c.success, CircleShape),
            )
            Text(
                text = engine.name,
                color = c.text,
                fontWeight = FontWeight.SemiBold,
                fontFamily = FontFamily.Monospace,
                maxLines = 1,
                softWrap = false,
                autoSize = TextAutoSize.StepBased(
                    minFontSize = 8.sp,
                    maxFontSize = 12.sp,
                    stepSize = 0.5.sp,
                ),
            )
        }
        Text(
            text = engine.version?.takeIf { it.isNotBlank() } ?: "内置",
            color = c.textMuted,
            fontSize = 11.sp,
            lineHeight = 15.sp,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
private fun AppUpdateCard(
    update: AppUpdateState,
    onCheck: () -> Unit,
    onDownload: () -> Unit,
    onCancel: () -> Unit,
    onInstall: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    val curVer = update.currentVersion.ifBlank { BuildConfig.VERSION_NAME }
    val statusBadge: Pair<String, BadgeTone> = when (update.status) {
        AppUpdateStatus.CHECKING -> "检查中" to BadgeTone.INFO
        AppUpdateStatus.UP_TO_DATE -> "已是最新" to BadgeTone.SUCCESS
        AppUpdateStatus.AVAILABLE -> "发现 v${update.latestVersion.orEmpty()}" to BadgeTone.ACCENT
        AppUpdateStatus.DOWNLOADING -> "下载中 ${update.progressPct ?: 0}%" to BadgeTone.INFO
        AppUpdateStatus.VERIFYING -> "校验 SHA-256" to BadgeTone.INFO
        AppUpdateStatus.READY -> "已就绪" to BadgeTone.SUCCESS
        AppUpdateStatus.ERROR -> "更新失败" to BadgeTone.DANGER
        AppUpdateStatus.IDLE -> "v$curVer" to BadgeTone.NEUTRAL
    }

    KitchenGlassCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f).padding(end = 8.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = "Cervine Kitchen 更新",
                    color = c.text,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(
                    text = "当前版本 v$curVer (code ${BuildConfig.VERSION_CODE})",
                    color = c.textMuted,
                    fontSize = 12.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
            KitchenPill(text = statusBadge.first, tone = statusBadge.second, mono = update.status == AppUpdateStatus.IDLE)
        }

        if (!update.latestVersion.isNullOrBlank() &&
            update.status in setOf(
                AppUpdateStatus.AVAILABLE,
                AppUpdateStatus.DOWNLOADING,
                AppUpdateStatus.VERIFYING,
                AppUpdateStatus.READY,
                AppUpdateStatus.ERROR,
            )
        ) {
            Spacer(Modifier.height(10.dp))
            KitchenInsetPanel(contentPadding = PaddingValues(11.dp)) {
                Text(
                    text = "最新版本 v${update.latestVersion} (${formatBytes(update.sizeBytes)})",
                    color = c.text,
                    fontSize = 12.5.sp,
                    fontWeight = FontWeight.Medium,
                    fontFamily = FontFamily.Monospace,
                )
                if (!update.releaseNotes.isNullOrBlank()) {
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = update.releaseNotes,
                        color = c.textSecondary,
                        fontSize = 12.sp,
                        lineHeight = 17.sp,
                    )
                }
                if (!update.sha256.isNullOrBlank()) {
                    Spacer(Modifier.height(4.dp))
                    Text(
                        text = "SHA-256: ${update.sha256.take(16)}...",
                        color = c.textMuted,
                        fontSize = 11.sp,
                        fontFamily = FontFamily.Monospace,
                    )
                }
            }
        }

        if (update.status == AppUpdateStatus.DOWNLOADING || update.status == AppUpdateStatus.VERIFYING) {
            Spacer(Modifier.height(10.dp))
            val frac = ((update.progressPct ?: 0) / 100f).coerceIn(0f, 1f)
            val barShape = Capsule()
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(6.dp)
                    .clip(barShape)
                    .background(c.track, barShape),
            ) {
                if (frac > 0.01f) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth(frac)
                            .fillMaxHeight()
                            .background(c.cta, barShape),
                    )
                }
            }
            Spacer(Modifier.height(6.dp))
            Text(
                text = if (update.status == AppUpdateStatus.VERIFYING) {
                    "下载完成，正在核验 SHA-256 完整性..."
                } else {
                    "${formatBytes(update.downloadedBytes)} / ${formatBytes(update.sizeBytes)}"
                },
                color = c.textMuted,
                fontSize = 11.5.sp,
                fontFamily = FontFamily.Monospace,
            )
        }

        if (update.status == AppUpdateStatus.ERROR && !update.error.isNullOrBlank()) {
            Spacer(Modifier.height(8.dp))
            Text(
                text = update.error,
                color = c.dangerText,
                fontSize = 12.sp,
                lineHeight = 17.sp,
            )
        }

        Spacer(Modifier.height(12.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            KitchenButton(
                text = if (update.status == AppUpdateStatus.CHECKING) "检查中..." else "检查更新",
                icon = KitchenIcons.Refresh,
                style = ButtonStyle.SECONDARY,
                compact = true,
                enabled = update.status !in setOf(
                    AppUpdateStatus.CHECKING,
                    AppUpdateStatus.DOWNLOADING,
                    AppUpdateStatus.VERIFYING,
                ),
                modifier = Modifier.weight(1f),
                onClick = onCheck,
            )
            when (update.status) {
                AppUpdateStatus.AVAILABLE, AppUpdateStatus.ERROR -> {
                    if (!update.downloadUrl.isNullOrBlank()) {
                        KitchenButton(
                            text = "下载更新",
                            icon = KitchenIcons.Import,
                            style = ButtonStyle.PRIMARY,
                            compact = true,
                            modifier = Modifier.weight(1f),
                            onClick = onDownload,
                        )
                    }
                }
                AppUpdateStatus.DOWNLOADING -> {
                    KitchenButton(
                        text = "取消下载",
                        icon = KitchenIcons.Close,
                        style = ButtonStyle.DANGER,
                        compact = true,
                        modifier = Modifier.weight(1f),
                        onClick = onCancel,
                    )
                }
                AppUpdateStatus.READY -> {
                    val apkPath = update.downloadedApkPath
                    if (!apkPath.isNullOrBlank()) {
                        KitchenButton(
                            text = "立即安装",
                            icon = KitchenIcons.Check,
                            style = ButtonStyle.PRIMARY,
                            compact = true,
                            modifier = Modifier.weight(1f),
                            onClick = { onInstall(apkPath) },
                        )
                    }
                }
                else -> Unit
            }
        }
    }
}

@Composable
private fun AboutKitchenCard(state: KitchenUiState) {
    val c = LocalKitchenColors.current
    KitchenGlassCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BrandLogoBadge(size = 46.dp, cornerRadius = 13.dp)
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "Cervine Kitchen",
                        color = c.text,
                        fontSize = 16.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    KitchenPill(
                        text = "v${state.engineVersion}",
                        tone = BadgeTone.ACCENT,
                        mono = true,
                    )
                }
                Text(
                    text = "Rust UniFFI · arm64-v8a",
                    color = c.textSecondary,
                    fontSize = 12.sp,
                    lineHeight = 17.sp,
                    fontFamily = FontFamily.Monospace,
                )
                Text(
                    text = "AGPL-3.0",
                    color = c.textMuted,
                    fontSize = 11.5.sp,
                    lineHeight = 16.5.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
        }
    }
}
