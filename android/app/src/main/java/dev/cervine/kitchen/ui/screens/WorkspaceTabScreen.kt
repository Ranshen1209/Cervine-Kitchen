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
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.shapes.Capsule
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.data.DeviceBuildInfoDto
import dev.cervine.kitchen.data.KitchenActions
import dev.cervine.kitchen.data.KitchenUiState
import dev.cervine.kitchen.data.PartitionEntryDto
import dev.cervine.kitchen.data.UnpackRequestDto
import dev.cervine.kitchen.ui.components.BadgeTone
import dev.cervine.kitchen.ui.components.ButtonStyle
import dev.cervine.kitchen.ui.components.FadingHorizontalRow
import dev.cervine.kitchen.ui.components.KitchenButton
import dev.cervine.kitchen.ui.components.KitchenConfirmDialog
import dev.cervine.kitchen.ui.components.KitchenEmptyState
import dev.cervine.kitchen.ui.components.KitchenFormatPill
import dev.cervine.kitchen.ui.components.KitchenGlassCard
import dev.cervine.kitchen.ui.components.KitchenHairline
import dev.cervine.kitchen.ui.components.KitchenIconButton
import dev.cervine.kitchen.ui.components.KitchenIcons
import dev.cervine.kitchen.ui.components.KitchenMetricGrid
import dev.cervine.kitchen.ui.components.KitchenMetricSpec
import dev.cervine.kitchen.ui.components.KitchenPill
import dev.cervine.kitchen.ui.components.KitchenQuietCard
import dev.cervine.kitchen.ui.components.KitchenSectionTitle
import dev.cervine.kitchen.ui.components.KitchenSegmentedBar
import dev.cervine.kitchen.ui.components.KitchenTextInputDialog
import dev.cervine.kitchen.ui.components.KitchenTonalIconTile
import dev.cervine.kitchen.ui.components.formatBytes
import dev.cervine.kitchen.ui.effects.KitchenInsetPanel
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import dev.cervine.kitchen.ui.theme.LocalKitchenColors

private enum class PartitionFilter(val label: String) {
    ALL("全部"),
    SOURCE("源目录"),
    IMAGES("镜像"),
    UNPACKED("已解包"),
    OUTPUT("输出"),
}

private val PARTITION_FILTER_OPTIONS = PartitionFilter.entries.map { it to it.label }

@Composable
fun WorkspaceTabScreen(
    state: KitchenUiState,
    actions: KitchenActions,
    onRequestImportFile: () -> Unit,
    onRequestExportFile: (absPath: String, suggestedName: String) -> Unit,
    onCopyText: (String) -> Unit,
    onOpenLogDrawer: () -> Unit,
) {
    val metrics = LocalKitchenMetrics.current
    val c = LocalKitchenColors.current

    var partitionFilter by rememberSaveable { mutableStateOf(PartitionFilter.ALL) }
    var showCreateDialog by remember { mutableStateOf(false) }
    var createProjectName by remember { mutableStateOf("") }

    var renameProjectTarget by remember { mutableStateOf<String?>(null) }
    var renameProjectInput by remember { mutableStateOf("") }
    var lastRenameTarget by remember { mutableStateOf<String?>(null) }
    if (renameProjectTarget != null) {
        lastRenameTarget = renameProjectTarget
    }

    var deleteProjectTarget by remember { mutableStateOf<String?>(null) }
    var lastDeleteProject by remember { mutableStateOf<String?>(null) }
    if (deleteProjectTarget != null) {
        lastDeleteProject = deleteProjectTarget
    }

    var deletePartitionTarget by remember(state.activeProject) { mutableStateOf<PartitionEntryDto?>(null) }
    var lastDeletePartition by remember(state.activeProject) { mutableStateOf<PartitionEntryDto?>(null) }
    if (deletePartitionTarget != null) {
        lastDeletePartition = deletePartitionTarget
    }

    var detailPartition by remember(state.activeProject) { mutableStateOf<PartitionEntryDto?>(null) }
    var browserOpen by remember(state.activeProject) { mutableStateOf(false) }
    var browserInitialPath by remember { mutableStateOf("") }
    var apkManagerOpen by remember(state.activeProject) { mutableStateOf(false) }

    val taskBusy = state.activeTask.running
    val imageCount = remember(state.partitions) { state.partitions.count { !it.isUnpackedDir } }
    val unpackedCount = remember(state.partitions) { state.partitions.count { it.isUnpackedDir } }
    val filteredPartitions = remember(state.partitions, partitionFilter) {
        when (partitionFilter) {
            PartitionFilter.ALL -> state.partitions
            PartitionFilter.SOURCE -> state.partitions.filter { it.resolvedStage == "source" }
            PartitionFilter.IMAGES -> state.partitions.filter { !it.isUnpackedDir && it.resolvedStage != "output" && it.resolvedStage != "source" }
            PartitionFilter.UNPACKED -> state.partitions.filter { it.isUnpackedDir }
            PartitionFilter.OUTPUT -> state.partitions.filter { it.resolvedStage == "output" || it.inOutput }
        }
    }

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
            if (!state.initError.isNullOrBlank()) {
                item(key = "init_error") {
                    KitchenGlassCard(strong = true) {
                        KitchenInsetPanel(
                            fillColor = c.dangerSoft,
                            borderColor = c.dangerBorder,
                            contentPadding = PaddingValues(14.dp),
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(10.dp),
                                verticalAlignment = Alignment.Top,
                            ) {
                                KitchenTonalIconTile(
                                    icon = KitchenIcons.Warning,
                                    size = 38.dp,
                                    tone = BadgeTone.DANGER,
                                )
                                Column(
                                    modifier = Modifier.weight(1f),
                                    verticalArrangement = Arrangement.spacedBy(4.dp),
                                ) {
                                    Text(
                                        text = "引擎初始化失败",
                                        color = c.dangerText,
                                        fontSize = 14.5.sp,
                                        fontWeight = FontWeight.SemiBold,
                                    )
                                    Text(
                                        text = state.initError,
                                        color = c.textSecondary,
                                        fontSize = 12.sp,
                                        lineHeight = 17.sp,
                                        fontFamily = FontFamily.Monospace,
                                    )
                                }
                                KitchenIconButton(
                                    icon = KitchenIcons.Copy,
                                    contentDescription = "复制错误信息",
                                    onClick = { onCopyText(state.initError) },
                                )
                            }
                        }
                    }
                }
            }

            item(key = "project_switcher_card") {
                ProjectSwitcherCard(
                    state = state,
                    taskBusy = taskBusy,
                    imageCount = imageCount,
                    unpackedCount = unpackedCount,
                    isWide = metrics.isWide,
                    onSelectProject = { actions.selectProject(it) },
                    onCreateProject = {
                        createProjectName = ""
                        showCreateDialog = true
                    },
                    onRenameProject = { current ->
                        renameProjectInput = current
                        renameProjectTarget = current
                    },
                    onDeleteProject = { current -> deleteProjectTarget = current },
                    onRefresh = { actions.refreshAll(silent = false) },
                    onImport = onRequestImportFile,
                    onUnpackAll = { actions.unpackPartitions(UnpackRequestDto()) },
                    onOpenApkManager = { apkManagerOpen = true },
                    onOpenLogDrawer = onOpenLogDrawer,
                    onBrowseRoot = {
                        browserInitialPath = ""
                        browserOpen = true
                    },
                    onCopyText = onCopyText,
                )
            }

            val hasActiveProject = !state.activeProject.isNullOrBlank()
            if (metrics.isWide && hasActiveProject) {
                item(key = "device_and_storage_row") {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(IntrinsicSize.Max),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        DeviceProfileCard(
                            device = state.projectDetail?.device,
                            onCopyText = onCopyText,
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxHeight(),
                        )
                        InternalStorageCard(
                            state = state,
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxHeight(),
                        )
                    }
                }
            } else {
                if (hasActiveProject) {
                    item(key = "device_profile_card") {
                        DeviceProfileCard(
                            device = state.projectDetail?.device,
                            onCopyText = onCopyText,
                        )
                    }
                }
                item(key = "internal_storage_card") {
                    InternalStorageCard(state = state)
                }
            }

            item(key = "partitions_header") {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    KitchenSectionTitle(
                        title = "分区",
                        trailing = {
                            KitchenPill(
                                text = "${filteredPartitions.size} / ${state.partitions.size}",
                                tone = BadgeTone.NEUTRAL,
                                mono = true,
                            )
                        },
                    )
                    if (state.partitions.isNotEmpty()) {
                        KitchenSegmentedBar(
                            options = PARTITION_FILTER_OPTIONS,
                            selected = partitionFilter,
                            onSelect = { partitionFilter = it },
                        )
                    }
                }
            }

            if (!hasActiveProject) {
                item(key = "no_project_empty") {
                    KitchenGlassCard {
                        KitchenEmptyState(
                            icon = KitchenIcons.Project,
                            title = "暂无项目",
                            subtitle = "新建项目后导入固件或镜像",
                            actionLabel = "新建项目",
                            onAction = {
                                createProjectName = ""
                                showCreateDialog = true
                            },
                        )
                    }
                }
            } else if (filteredPartitions.isEmpty()) {
                item(key = "no_partition_empty") {
                    KitchenGlassCard {
                        KitchenEmptyState(
                            icon = KitchenIcons.Import,
                            title = if (state.partitions.isEmpty()) "暂无分区" else "无匹配分区",
                            subtitle = if (state.partitions.isEmpty()) {
                                "支持 ZIP / payload.bin / super.img / EROFS / EXT4"
                            } else {
                                ""
                            },
                            actionLabel = if (state.partitions.isEmpty()) "导入固件" else null,
                            onAction = if (state.partitions.isEmpty()) onRequestImportFile else null,
                        )
                    }
                }
            } else {
                items(
                    items = filteredPartitions,
                    key = { entry -> "${entry.resolvedStage}:${entry.inOutput}:${entry.kind}:${entry.fileName}" },
                ) { part ->
                    PartitionRowCard(
                        partition = part,
                        taskBusy = taskBusy,
                        onUnpack = {
                            actions.unpackPartitions(UnpackRequestDto(partitions = listOf(part.entrySpec)))
                        },
                        onBrowse = {
                            browserInitialPath = part.browseRelPath
                            browserOpen = true
                        },
                        onInspect = { detailPartition = part },
                    )
                }
            }
        }
    }

    // Create Project Dialog
    KitchenTextInputDialog(
        show = showCreateDialog,
        title = "新建项目",
        value = createProjectName,
        onValueChange = { createProjectName = it },
        placeholder = "例如 songyuan_os4",
        confirmText = "创建",
        mono = true,
        onConfirm = {
            val trimmed = createProjectName.trim()
            if (trimmed.isNotEmpty()) {
                showCreateDialog = false
                actions.createProject(trimmed)
            }
        },
        onDismiss = { showCreateDialog = false },
    )

    // Rename Project Dialog
    val activeRename = renameProjectTarget ?: lastRenameTarget
    KitchenTextInputDialog(
        show = renameProjectTarget != null,
        title = "重命名项目",
        value = renameProjectInput,
        onValueChange = { renameProjectInput = it },
        placeholder = "新项目名",
        confirmText = "保存",
        confirmEnabled = renameProjectInput.isNotBlank() && renameProjectInput.trim() != activeRename,
        mono = true,
        onConfirm = {
            val oldName = renameProjectTarget ?: lastRenameTarget
            val newName = renameProjectInput.trim()
            renameProjectTarget = null
            if (!oldName.isNullOrBlank() && newName.isNotBlank() && newName != oldName) {
                actions.renameProject(oldName, newName)
            }
        },
        onDismiss = { renameProjectTarget = null },
    )

    // Delete Project Confirm Dialog
    val activeDeleteProject = deleteProjectTarget ?: lastDeleteProject
    KitchenConfirmDialog(
        show = deleteProjectTarget != null,
        title = "删除项目",
        message = activeDeleteProject?.let {
            "删除项目“$it”及全部文件？不可恢复。"
        }.orEmpty(),
        confirmText = "删除",
        danger = true,
        onConfirm = {
            val target = deleteProjectTarget ?: lastDeleteProject
            deleteProjectTarget = null
            if (!target.isNullOrBlank()) {
                actions.deleteProject(target)
            }
        },
        onDismiss = { deleteProjectTarget = null },
    )

    // Delete Partition Confirm Dialog
    val activeDeletePartition = deletePartitionTarget ?: lastDeletePartition
    KitchenConfirmDialog(
        show = deletePartitionTarget != null,
        title = "删除分区",
        message = activeDeletePartition?.let { part ->
            "删除“${part.entrySpec}”（${formatBytes(part.sizeBytes)}）？不可恢复。"
        }.orEmpty(),
        confirmText = "删除",
        danger = true,
        onConfirm = {
            val target = deletePartitionTarget ?: lastDeletePartition
            deletePartitionTarget = null
            if (target != null) {
                if (detailPartition == target) {
                    detailPartition = null
                }
                state.activeProject?.let { actions.deletePartitionEntry(it, target.entrySpec, target.inOutput) }
            }
        },
        onDismiss = { deletePartitionTarget = null },
    )

    // Partition Detail Bottom Sheet
    PartitionDetailSheet(
        partition = detailPartition,
        activeProject = state.activeProject,
        taskBusy = taskBusy,
        actions = actions,
        onBrowsePartition = { part ->
            detailPartition = null
            browserInitialPath = part.browseRelPath
            browserOpen = true
        },
        onExportImage = onRequestExportFile,
        onRequestDelete = { part ->
            deletePartitionTarget = part
        },
        onCopyText = onCopyText,
        onDismiss = { detailPartition = null },
    )

    key(state.activeProject) {
        WorkspaceFileBrowserSheet(
            show = browserOpen,
            initialRelPath = browserInitialPath,
            activeProject = state.activeProject,
            projectWorkPath = state.projectDetail?.workPath.orEmpty(),
            actions = actions,
            onCopyText = onCopyText,
            onDismiss = { browserOpen = false },
        )
        ApkManagerSheet(
            show = apkManagerOpen,
            state = state,
            actions = actions,
            onDismiss = { apkManagerOpen = false },
        )
    }
}

@Composable
private fun ProjectSwitcherCard(
    state: KitchenUiState,
    taskBusy: Boolean,
    imageCount: Int,
    unpackedCount: Int,
    isWide: Boolean,
    onSelectProject: (String) -> Unit,
    onCreateProject: () -> Unit,
    onRenameProject: (String) -> Unit,
    onDeleteProject: (String) -> Unit,
    onRefresh: () -> Unit,
    onImport: () -> Unit,
    onUnpackAll: () -> Unit,
    onOpenApkManager: () -> Unit,
    onOpenLogDrawer: () -> Unit,
    onBrowseRoot: () -> Unit,
    onCopyText: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    val activeProject = state.activeProject
    val hasProject = !activeProject.isNullOrBlank()
    val summaryLine = if (hasProject) {
        val totalSize = state.projectDetail?.totalBytes ?: 0L
        "$imageCount 镜像 · $unpackedCount 已解包 · ${formatBytes(totalSize)}"
    } else {
        "新建或选择项目"
    }

    KitchenGlassCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            KitchenTonalIconTile(
                icon = KitchenIcons.Project,
                tone = BadgeTone.ACCENT,
            )
            Text(
                text = activeProject ?: "未选择项目",
                color = c.text,
                fontSize = 16.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                if (hasProject) {
                    KitchenIconButton(
                        icon = KitchenIcons.Edit,
                        contentDescription = "重命名项目",
                        enabled = !taskBusy,
                        onClick = { onRenameProject(activeProject!!) },
                    )
                    KitchenIconButton(
                        icon = KitchenIcons.Trash,
                        contentDescription = "删除项目",
                        enabled = !taskBusy,
                        tint = c.danger,
                        onClick = { onDeleteProject(activeProject!!) },
                    )
                }
                KitchenIconButton(
                    icon = KitchenIcons.Refresh,
                    contentDescription = "刷新工作区",
                    enabled = !state.refreshing,
                    onClick = onRefresh,
                )
            }
        }

        Spacer(Modifier.height(6.dp))
        Text(
            text = summaryLine,
            color = c.textMuted,
            fontSize = 12.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )

        val projectWorkPath = state.projectDetail?.workPath?.takeIf { it.isNotBlank() }
            ?: state.projects.firstOrNull { it.name == activeProject }?.path?.takeIf { it.isNotBlank() }
        if (hasProject && projectWorkPath != null) {
            Spacer(Modifier.height(10.dp))
            KitchenInsetPanel(contentPadding = PaddingValues(horizontal = 11.dp, vertical = 9.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        Text(
                            text = "项目绝对路径（供 Root / MT 管理器访问）",
                            color = c.textMuted,
                            fontSize = 11.sp,
                        )
                        Text(
                            text = projectWorkPath,
                            color = c.text,
                            fontSize = 11.5.sp,
                            fontFamily = FontFamily.Monospace,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                    KitchenIconButton(
                        icon = KitchenIcons.Copy,
                        contentDescription = "复制项目路径",
                        sizeDp = 32,
                        onClick = { onCopyText(projectWorkPath) },
                    )
                }
                val quickDirs = buildList {
                    val detail = state.projectDetail
                    if (!detail?.sourcePath.isNullOrBlank() && detail!!.sourcePath != projectWorkPath) {
                        add("source/" to detail.sourcePath)
                    }
                    if (!detail?.imagesPath.isNullOrBlank() && detail!!.imagesPath != projectWorkPath) {
                        add("images/" to detail.imagesPath)
                    }
                    if (!detail?.unpackedPath.isNullOrBlank() && detail!!.unpackedPath != projectWorkPath) {
                        add("unpacked/" to detail.unpackedPath)
                    }
                    if (!detail?.outputPath.isNullOrBlank() && detail!!.outputPath != projectWorkPath) {
                        add("output/" to detail.outputPath)
                    }
                    if (!detail?.distPath.isNullOrBlank() && detail!!.distPath != projectWorkPath) {
                        add("dist/" to detail.distPath)
                    }
                }
                if (quickDirs.isNotEmpty()) {
                    Spacer(Modifier.height(8.dp))
                    FadingHorizontalRow(spacing = 6.dp, fadeWidth = 14.dp) {
                        quickDirs.forEach { (dirLabel, dirPath) ->
                            val chipShape = RoundedRectangle(8.dp)
                            Row(
                                modifier = Modifier
                                    .clip(chipShape)
                                    .background(c.tonal, chipShape)
                                    .clickable { onCopyText(dirPath) }
                                    .padding(horizontal = 8.dp, vertical = 4.dp),
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Icon(
                                    imageVector = KitchenIcons.Copy,
                                    contentDescription = null,
                                    tint = c.textMuted,
                                    modifier = Modifier.size(11.dp),
                                )
                                Text(
                                    text = dirLabel,
                                    color = c.textSecondary,
                                    fontSize = 11.sp,
                                    fontFamily = FontFamily.Monospace,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                }
            }
        }

        Spacer(Modifier.height(12.dp))

        FadingHorizontalRow(spacing = 6.dp, fadeWidth = 20.dp) {
            state.projects.forEach { proj ->
                val selected = proj.name == activeProject
                val chipShape = RoundedRectangle(11.dp)
                Row(
                    modifier = Modifier
                        .clip(chipShape)
                        .background(if (selected) c.accentSoft else c.insetFill, chipShape)
                        .kitchenClippedBorder(
                            width = if (selected) 0.9.dp else 0.dp,
                            color = if (selected) c.accent.copy(alpha = 0.45f) else c.cardEdge,
                            shape = chipShape,
                        )
                        .clickable(enabled = !taskBusy) { onSelectProject(proj.name) }
                        .padding(horizontal = 11.dp, vertical = 7.dp),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = proj.name,
                        color = if (selected) c.accent else c.textSecondary,
                        fontSize = 12.5.sp,
                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                        fontFamily = FontFamily.Monospace,
                        maxLines = 1,
                        softWrap = false,
                    )
                    Text(
                        text = "${proj.partitionCount}",
                        color = if (selected) c.accent else c.textMuted,
                        fontSize = 11.sp,
                        fontFamily = FontFamily.Monospace,
                        maxLines = 1,
                    )
                }
            }

            val addShape = RoundedRectangle(11.dp)
            Row(
                modifier = Modifier
                    .clip(addShape)
                    .background(c.tonal, addShape)
                    .clickable(enabled = !taskBusy, onClick = onCreateProject)
                    .padding(horizontal = 11.dp, vertical = 7.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = KitchenIcons.Plus,
                    contentDescription = null,
                    tint = c.text,
                    modifier = Modifier.size(14.dp),
                )
                Text(
                    text = "新建项目",
                    color = c.text,
                    fontSize = 12.5.sp,
                    fontWeight = FontWeight.Medium,
                    maxLines = 1,
                    softWrap = false,
                )
            }
        }

        Spacer(Modifier.height(14.dp))
        KitchenHairline()
        Spacer(Modifier.height(14.dp))

        if (isWide) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KitchenButton(
                    text = "导入固件",
                    icon = KitchenIcons.Import,
                    style = ButtonStyle.PRIMARY,
                    enabled = hasProject && !taskBusy,
                    compact = true,
                    modifier = Modifier.weight(1.25f),
                    onClick = onImport,
                )
                KitchenButton(
                    text = "全部解包",
                    icon = KitchenIcons.Unpack,
                    style = ButtonStyle.SECONDARY,
                    enabled = hasProject && imageCount > 0 && !taskBusy,
                    compact = true,
                    modifier = Modifier.weight(1f),
                    onClick = onUnpackAll,
                )
                KitchenButton(
                    text = "APK 精简",
                    icon = KitchenIcons.Apk,
                    style = ButtonStyle.SECONDARY,
                    enabled = hasProject,
                    compact = true,
                    modifier = Modifier.weight(1f),
                    onClick = onOpenApkManager,
                )
                KitchenButton(
                    text = "文件浏览",
                    icon = KitchenIcons.Folder,
                    style = ButtonStyle.SECONDARY,
                    enabled = hasProject,
                    compact = true,
                    modifier = Modifier.weight(1f),
                    onClick = onBrowseRoot,
                )
                KitchenButton(
                    text = "日志",
                    icon = KitchenIcons.Terminal,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    modifier = Modifier.weight(0.85f),
                    onClick = onOpenLogDrawer,
                )
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    KitchenButton(
                        text = "导入固件",
                        icon = KitchenIcons.Import,
                        style = ButtonStyle.PRIMARY,
                        enabled = hasProject && !taskBusy,
                        compact = true,
                        modifier = Modifier.weight(1f),
                        onClick = onImport,
                    )
                    KitchenButton(
                        text = "全部解包",
                        icon = KitchenIcons.Unpack,
                        style = ButtonStyle.SECONDARY,
                        enabled = hasProject && imageCount > 0 && !taskBusy,
                        compact = true,
                        modifier = Modifier.weight(1f),
                        onClick = onUnpackAll,
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    KitchenButton(
                        text = "APK 精简",
                        icon = KitchenIcons.Apk,
                        style = ButtonStyle.SECONDARY,
                        enabled = hasProject,
                        compact = true,
                        modifier = Modifier.weight(1.1f),
                        onClick = onOpenApkManager,
                    )
                    KitchenButton(
                        text = "文件浏览",
                        icon = KitchenIcons.Folder,
                        style = ButtonStyle.SECONDARY,
                        enabled = hasProject,
                        compact = true,
                        modifier = Modifier.weight(1.1f),
                        onClick = onBrowseRoot,
                    )
                    KitchenButton(
                        text = "日志",
                        icon = KitchenIcons.Terminal,
                        style = ButtonStyle.SECONDARY,
                        compact = true,
                        modifier = Modifier.weight(0.75f),
                        onClick = onOpenLogDrawer,
                    )
                }
            }
        }
    }
}

@Composable
private fun DeviceProfileCard(
    device: DeviceBuildInfoDto?,
    onCopyText: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    val info = device?.takeIf { it.hasAnyValue() }

    KitchenGlassCard(modifier = modifier) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                modifier = Modifier.weight(1f),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                KitchenTonalIconTile(
                    icon = KitchenIcons.Info,
                    size = 36.dp,
                    tone = if (info != null) BadgeTone.ACCENT else BadgeTone.NEUTRAL,
                )
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(1.dp),
                ) {
                    Text(
                        text = "机型信息",
                        color = c.text,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                        maxLines = 1,
                    )
                    if (info != null) {
                        val headerSub = listOfNotNull(info.marketName, info.model)
                            .filter { it.isNotBlank() }
                            .distinct()
                            .joinToString(" / ")
                            .ifBlank { info.device.orEmpty() }
                        if (headerSub.isNotBlank()) {
                            Text(
                                text = headerSub,
                                color = c.textMuted,
                                fontSize = 12.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    } else {
                        Text(
                            text = "解包 system / vendor 后自动读取",
                            color = c.textMuted,
                            fontSize = 12.sp,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            val abiTag = info?.abi?.takeIf { it.isNotBlank() }
            if (abiTag != null) {
                KitchenPill(text = abiTag, tone = BadgeTone.INFO, mono = true)
            }
        }

        if (info != null) {
            Spacer(Modifier.height(12.dp))
            val androidLine = when {
                !info.androidVersion.isNullOrBlank() && !info.sdkVersion.isNullOrBlank() ->
                    "Android ${info.androidVersion} (API ${info.sdkVersion})"
                !info.androidVersion.isNullOrBlank() -> "Android ${info.androidVersion}"
                !info.sdkVersion.isNullOrBlank() -> "API ${info.sdkVersion}"
                else -> "--"
            }
            val modelLine = info.marketName?.takeIf { it.isNotBlank() }
                ?: info.model?.takeIf { it.isNotBlank() }
                ?: "--"
            val osLine = info.osVersion?.takeIf { it.isNotBlank() }
                ?: info.incremental?.takeIf { it.isNotBlank() }
                ?: "--"
            val cells = listOf(
                "机型" to modelLine,
                "设备代号" to (info.device?.takeIf { it.isNotBlank() } ?: "--"),
                "系统版本" to osLine,
                "Android" to androidLine,
                "ABI 架构" to (info.abi?.takeIf { it.isNotBlank() } ?: "--"),
                "安全补丁" to (info.securityPatch?.takeIf { it.isNotBlank() } ?: "--"),
            )

            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                cells.chunked(2).forEach { pair ->
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(IntrinsicSize.Max),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        pair.forEach { (label, value) ->
                            DeviceMetaTile(
                                label = label,
                                value = value,
                                onClick = { if (value != "--") onCopyText(value) },
                                modifier = Modifier
                                    .weight(1f)
                                    .fillMaxHeight(),
                            )
                        }
                        if (pair.size == 1) {
                            Spacer(Modifier.weight(1f))
                        }
                    }
                }
                val fp = info.fingerprint?.takeIf { it.isNotBlank() }
                if (fp != null) {
                    DeviceMetaTile(
                        label = "构建指纹",
                        value = fp,
                        onClick = { onCopyText(fp) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
    }
}

@Composable
private fun DeviceMetaTile(
    label: String,
    value: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    Column(
        modifier = modifier
            .clip(KitchenInsetShape)
            .background(c.insetFill, KitchenInsetShape)
            .clickable(onClick = onClick)
            .padding(horizontal = 11.dp, vertical = 9.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp, Alignment.CenterVertically),
    ) {
        Text(
            text = label,
            color = c.textMuted,
            fontSize = 11.sp,
            lineHeight = 14.sp,
        )
        Text(
            text = value,
            color = c.text,
            fontSize = 12.sp,
            lineHeight = 16.5.sp,
            fontWeight = FontWeight.SemiBold,
            fontFamily = FontFamily.Monospace,
        )
    }
}

@Composable
private fun InternalStorageCard(
    state: KitchenUiState,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    val storage = state.storage
    val projectBytes = state.projectDetail?.totalBytes ?: 0L
    val lowSpaceThreshold = 4L * 1024L * 1024L * 1024L
    val freeTone = when {
        storage.availableBytes in 1L until lowSpaceThreshold -> BadgeTone.WARNING
        storage.availableBytes >= lowSpaceThreshold -> BadgeTone.SUCCESS
        else -> BadgeTone.NEUTRAL
    }

    val total = storage.totalBytes.coerceAtLeast(1L)
    val otherWorkBytes = (storage.usedBytes - projectBytes).coerceAtLeast(0L)
    val systemUsedBytes = (storage.totalBytes - storage.availableBytes - storage.usedBytes).coerceAtLeast(0L)

    val projectFrac = (projectBytes.toDouble() / total.toDouble()).toFloat().coerceIn(0f, 1f)
    val otherWorkFrac = (otherWorkBytes.toDouble() / total.toDouble()).toFloat().coerceIn(0f, 1f - projectFrac)
    val systemFrac = (systemUsedBytes.toDouble() / total.toDouble()).toFloat()
        .coerceIn(0f, (1f - projectFrac - otherWorkFrac).coerceAtLeast(0f))
    val freeFrac = (1f - projectFrac - otherWorkFrac - systemFrac).coerceAtLeast(0f)

    KitchenGlassCard(modifier = modifier) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                KitchenTonalIconTile(
                    icon = KitchenIcons.Storage,
                    size = 36.dp,
                    tone = freeTone,
                )
                Column(verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(
                        text = "存储空间",
                        color = c.text,
                        fontSize = 15.sp,
                        fontWeight = FontWeight.SemiBold,
                    )
                    Text(
                        text = if (!state.activeProject.isNullOrBlank()) {
                            "当前 ${formatBytes(projectBytes)} / 共 ${formatBytes(storage.totalBytes)}"
                        } else {
                            "总容量 ${formatBytes(storage.totalBytes)}"
                        },
                        color = c.textMuted,
                        fontSize = 12.sp,
                    )
                }
            }
            if (storage.availableBytes in 1L until lowSpaceThreshold) {
                KitchenPill(text = "空间偏紧", tone = BadgeTone.WARNING)
            }
        }

        Spacer(Modifier.height(12.dp))

        KitchenMetricGrid(
            tiles = listOf(
                KitchenMetricSpec(
                    label = "工作区",
                    value = formatBytes(storage.usedBytes),
                    tone = BadgeTone.ACCENT,
                    mono = true,
                ),
                KitchenMetricSpec(
                    label = "可用",
                    value = formatBytes(storage.availableBytes),
                    tone = freeTone,
                    mono = true,
                ),
                KitchenMetricSpec(
                    label = "项目数",
                    value = "${storage.projectCount}",
                    tone = BadgeTone.NEUTRAL,
                    mono = true,
                ),
            ),
            columns = 3,
        )

        Spacer(Modifier.height(12.dp))

        // Segmented internal storage bar
        val barShape = Capsule()
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(8.dp)
                .clip(barShape)
                .background(c.track, barShape),
            horizontalArrangement = Arrangement.spacedBy(1.5.dp),
        ) {
            if (projectFrac > 0.004f) {
                Box(
                    modifier = Modifier
                        .weight(projectFrac.coerceAtLeast(0.015f))
                        .fillMaxHeight()
                        .background(c.cta),
                )
            }
            if (otherWorkFrac > 0.004f) {
                Box(
                    modifier = Modifier
                        .weight(otherWorkFrac.coerceAtLeast(0.015f))
                        .fillMaxHeight()
                        .background(c.info),
                )
            }
            if (systemFrac > 0.004f) {
                Box(
                    modifier = Modifier
                        .weight(systemFrac.coerceAtLeast(0.015f))
                        .fillMaxHeight()
                        .background(c.textMuted.copy(alpha = 0.35f)),
                )
            }
            if (freeFrac > 0.004f) {
                Spacer(modifier = Modifier.weight(freeFrac.coerceAtLeast(0.015f)))
            }
        }

        Spacer(Modifier.height(8.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            StorageLegendDot(color = c.cta, label = "当前")
            StorageLegendDot(color = c.info, label = "其他")
            StorageLegendDot(color = c.textMuted.copy(alpha = 0.45f), label = "系统")
            StorageLegendDot(color = c.track, label = "可用")
        }
    }
}

@Composable
private fun StorageLegendDot(
    color: androidx.compose.ui.graphics.Color,
    label: String,
) {
    val c = LocalKitchenColors.current
    Row(
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(7.dp)
                .clip(CircleShape)
                .background(color, CircleShape),
        )
        Text(
            text = label,
            color = c.textMuted,
            fontSize = 11.sp,
            maxLines = 1,
        )
    }
}

@Composable
private fun PartitionRowCard(
    partition: PartitionEntryDto,
    taskBusy: Boolean,
    onUnpack: () -> Unit,
    onBrowse: () -> Unit,
    onInspect: () -> Unit,
) {
    val c = LocalKitchenColors.current
    KitchenQuietCard(contentPadding = PaddingValues(14.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier
                    .weight(1f)
                    .padding(end = 8.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = partition.name,
                    color = c.text,
                    fontSize = 15.sp,
                    fontWeight = FontWeight.SemiBold,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (partition.fileName.isNotBlank() && partition.fileName != partition.name) {
                    Text(
                        text = partition.fileName,
                        color = c.textMuted,
                        fontSize = 11.5.sp,
                        fontFamily = FontFamily.Monospace,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            Row(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                KitchenFormatPill(format = partition.format)
                Text(
                    text = formatBytes(partition.sizeBytes),
                    color = c.textSecondary,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Medium,
                    fontFamily = FontFamily.Monospace,
                )
            }
        }

        Spacer(Modifier.height(10.dp))

        FadingHorizontalRow(spacing = 6.dp, fadeWidth = 16.dp) {
            KitchenPill(
                text = if (partition.isUnpackedDir) "目录" else "镜像",
                tone = if (partition.isUnpackedDir) BadgeTone.SUCCESS else BadgeTone.INFO,
            )
            if (partition.hasFsConfig) {
                KitchenPill(text = "fs_config", tone = BadgeTone.ACCENT, mono = true)
            }
            if (partition.hasFileContexts) {
                KitchenPill(text = "contexts", tone = BadgeTone.ACCENT, mono = true)
            }
            KitchenPill(
                text = partition.stageLabel,
                tone = when (partition.resolvedStage) {
                    "source" -> BadgeTone.WARNING
                    "output" -> BadgeTone.INFO
                    "unpacked" -> BadgeTone.SUCCESS
                    else -> BadgeTone.NEUTRAL
                },
                mono = partition.stageLabel.endsWith("/"),
            )
            if (!partition.fsTypeHint.isNullOrBlank()) {
                KitchenPill(text = partition.fsTypeHint.uppercase(), tone = BadgeTone.NEUTRAL, mono = true)
            }
        }

        Spacer(Modifier.height(12.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            if (!partition.isUnpackedDir) {
                KitchenButton(
                    text = "解包",
                    icon = KitchenIcons.Unpack,
                    style = ButtonStyle.PRIMARY,
                    compact = true,
                    enabled = !taskBusy,
                    modifier = Modifier.weight(1f),
                    onClick = onUnpack,
                )
            } else {
                KitchenButton(
                    text = "浏览文件",
                    icon = KitchenIcons.Folder,
                    style = ButtonStyle.PRIMARY,
                    compact = true,
                    modifier = Modifier.weight(1f),
                    onClick = onBrowse,
                )
            }
            KitchenButton(
                text = "详情",
                icon = KitchenIcons.Inspect,
                style = ButtonStyle.SECONDARY,
                compact = true,
                modifier = Modifier.weight(1f),
                onClick = onInspect,
            )
        }
    }
}
