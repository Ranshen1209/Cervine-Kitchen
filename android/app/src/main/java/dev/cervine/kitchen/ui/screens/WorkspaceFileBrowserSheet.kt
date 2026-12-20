package dev.cervine.kitchen.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.data.KitchenActions
import dev.cervine.kitchen.data.WorkspaceDirEntryDto
import dev.cervine.kitchen.ui.components.BadgeTone
import dev.cervine.kitchen.ui.components.ButtonStyle
import dev.cervine.kitchen.ui.components.FadingHorizontalRow
import dev.cervine.kitchen.ui.components.KitchenButton
import dev.cervine.kitchen.ui.components.KitchenConfirmDialog
import dev.cervine.kitchen.ui.components.KitchenEmptyState
import dev.cervine.kitchen.ui.components.KitchenHairline
import dev.cervine.kitchen.ui.components.KitchenIconButton
import dev.cervine.kitchen.ui.components.KitchenIcons
import dev.cervine.kitchen.ui.components.KitchenPill
import dev.cervine.kitchen.ui.components.formatBytes
import dev.cervine.kitchen.ui.effects.KitchenInsetPanel
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import dev.cervine.kitchen.ui.theme.LocalKitchenColors
import kotlinx.coroutines.launch
import top.yukonga.miuix.kmp.extra.WindowBottomSheet

private const val MAX_INLINE_TEXT_BYTES: Long = 512L * 1024L

private val KNOWN_TEXT_EXTENSIONS = setOf(
    "prop",
    "rc",
    "xml",
    "json",
    "txt",
    "fstab",
    "cil",
    "te",
    "sh",
    "conf",
    "cfg",
    "ini",
    "list",
    "map",
    "yml",
    "yaml",
    "md",
    "csv",
    "policy",
    "contexts",
    "config",
)

private fun isKnownTextFileName(name: String): Boolean {
    val lower = name.lowercase()
    val ext = lower.substringAfterLast('.', "")
    return ext in KNOWN_TEXT_EXTENSIONS ||
        lower.contains("fs_config") ||
        lower.contains("file_contexts") ||
        lower.contains("fstab") ||
        lower.endsWith("build.prop")
}

@Composable
fun WorkspaceFileBrowserSheet(
    show: Boolean,
    initialRelPath: String,
    activeProject: String?,
    projectWorkPath: String,
    actions: KitchenActions,
    onCopyText: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val c = LocalKitchenColors.current
    val scope = rememberCoroutineScope()

    fun resolveAbsPath(rel: String): String {
        val base = projectWorkPath.trimEnd('/')
        if (base.isEmpty()) return rel
        val clean = rel.trim('/')
        return if (clean.isEmpty()) base else "$base/$clean"
    }

    var currentRelPath by remember { mutableStateOf("") }
    var entries by remember { mutableStateOf<List<WorkspaceDirEntryDto>>(emptyList()) }
    var loading by remember { mutableStateOf(false) }
    var loadError by remember { mutableStateOf<String?>(null) }
    var refreshNonce by remember { mutableIntStateOf(0) }

    var readGeneration by remember { mutableLongStateOf(0L) }
    var editingRelPath by remember { mutableStateOf<String?>(null) }
    var editorText by remember { mutableStateOf("") }
    var savedText by remember { mutableStateOf("") }
    var editorLoading by remember { mutableStateOf(false) }
    var editorSaving by remember { mutableStateOf(false) }
    var editorError by remember { mutableStateOf<String?>(null) }

    var pendingDelete by remember { mutableStateOf<WorkspaceDirEntryDto?>(null) }
    var lastDelete by remember { mutableStateOf<WorkspaceDirEntryDto?>(null) }
    if (pendingDelete != null) {
        lastDelete = pendingDelete
    }

    LaunchedEffect(show, initialRelPath, activeProject) {
        readGeneration++
        editingRelPath = null
        editorSaving = false
        pendingDelete = null
        if (show) {
            currentRelPath = initialRelPath.trim('/')
            editorError = null
            refreshNonce++
        }
    }

    LaunchedEffect(show, currentRelPath, activeProject, refreshNonce) {
        if (!show || activeProject.isNullOrBlank()) return@LaunchedEffect
        loading = true
        loadError = null
        actions.listDirEntries(currentRelPath)
            .onSuccess { list ->
                entries = list.sortedWith(
                    compareByDescending<WorkspaceDirEntryDto> { it.isDir }
                        .thenBy { it.name.lowercase() },
                )
                loading = false
            }
            .onFailure { err ->
                loadError = err.message ?: "读取目录失败"
                entries = emptyList()
                loading = false
            }
    }

    fun openTextEditor(entry: WorkspaceDirEntryDto) {
        if (entry.isSymlink) {
            actions.emitToast("链接 -> ${entry.symlinkTarget.orEmpty()}")
            return
        }
        if (entry.sizeBytes > MAX_INLINE_TEXT_BYTES) {
            actions.emitToast("超过 512 KiB，不支持编辑")
            return
        }
        val activePath = entry.relPath
        val generation = ++readGeneration
        editingRelPath = activePath
        editorSaving = false
        editorLoading = true
        editorError = null
        editorText = ""
        savedText = ""
        scope.launch {
            val result = actions.readTextFile(activePath, MAX_INLINE_TEXT_BYTES)
            if (editingRelPath != activePath || generation != readGeneration) return@launch
            result
                .onSuccess { content ->
                    editorText = content
                    savedText = content
                    editorLoading = false
                }
                .onFailure { err ->
                    editorLoading = false
                    editorError = err.message ?: "非 UTF-8 文本"
                }
        }
    }

    val sheetTitle = when {
        editingRelPath != null -> editingRelPath!!.substringAfterLast('/')
        !activeProject.isNullOrBlank() -> "文件 · $activeProject"
        else -> "文件浏览"
    }

    WindowBottomSheet(
        show = show,
        title = sheetTitle,
        onDismissRequest = onDismiss,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            val activeEditPath = editingRelPath
            if (activeEditPath != null) {
                val dirty = editorText != savedText
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    KitchenButton(
                        text = "返回",
                        style = ButtonStyle.SECONDARY,
                        compact = true,
                        onClick = {
                            readGeneration++
                            editingRelPath = null
                            editorError = null
                        },
                    )
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (dirty) {
                            KitchenPill(text = "未保存", tone = BadgeTone.WARNING)
                        }
                        KitchenIconButton(
                            icon = KitchenIcons.Copy,
                            contentDescription = "复制全文",
                            enabled = !editorLoading && editorError == null,
                            onClick = { onCopyText(editorText) },
                        )
                        KitchenButton(
                            text = if (editorSaving) "保存中" else "保存",
                            icon = KitchenIcons.Check,
                            style = ButtonStyle.PRIMARY,
                            compact = true,
                            enabled = !editorLoading && !editorSaving && editorError == null && dirty,
                            onClick = {
                                val snapshotText = editorText
                                if (snapshotText.toByteArray().size > MAX_INLINE_TEXT_BYTES ||
                                    snapshotText.any { it.isISOControl() && it !in "\t\r\n" }
                                ) {
                                    actions.emitToast("文本不能超过 512 KiB，也不能包含二进制控制字符")
                                    return@KitchenButton
                                }
                                val generation = readGeneration
                                editorSaving = true
                                scope.launch {
                                    val result = actions.writeTextFile(activeEditPath, snapshotText)
                                    if (editingRelPath != activeEditPath || generation != readGeneration) return@launch
                                    result
                                        .onSuccess {
                                            savedText = snapshotText
                                            editorSaving = false
                                            actions.emitToast("已保存 $activeEditPath")
                                            refreshNonce++
                                        }
                                        .onFailure { err ->
                                            editorSaving = false
                                            actions.emitToast(err.message ?: "保存失败")
                                        }
                                }
                            },
                        )
                    }
                }

                KitchenInsetPanel(contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp)) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = resolveAbsPath(activeEditPath),
                            color = c.textMuted,
                            fontSize = 11.5.sp,
                            fontFamily = FontFamily.Monospace,
                            modifier = Modifier.weight(1f).padding(end = 8.dp),
                        )
                        KitchenIconButton(
                            icon = KitchenIcons.Copy,
                            contentDescription = "复制文件路径",
                            sizeDp = 28,
                            onClick = { onCopyText(resolveAbsPath(activeEditPath)) },
                        )
                    }
                }

                when {
                    editorLoading -> {
                        KitchenInsetPanel(contentPadding = PaddingValues(16.dp)) {
                            Text(
                                text = "读取中...",
                                color = c.textSecondary,
                                fontSize = 13.sp,
                            )
                        }
                    }

                    editorError != null -> {
                        KitchenInsetPanel(
                            fillColor = c.dangerSoft,
                            borderColor = c.dangerBorder,
                            contentPadding = PaddingValues(14.dp),
                        ) {
                            Text(
                                text = "无法打开",
                                color = c.dangerText,
                                fontSize = 13.5.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Spacer(Modifier.height(4.dp))
                            Text(
                                text = editorError.orEmpty(),
                                color = c.textSecondary,
                                fontSize = 12.sp,
                                lineHeight = 17.sp,
                            )
                        }
                    }

                    else -> {
                        val editorShape = RoundedRectangle(14.dp)
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(min = 240.dp, max = 380.dp)
                                .clip(editorShape)
                                .background(c.codeBg, editorShape)
                                .kitchenClippedBorder(0.6.dp, c.hairline, editorShape)
                                .verticalScroll(rememberScrollState())
                                .padding(12.dp),
                        ) {
                            BasicTextField(
                                value = editorText,
                                onValueChange = { editorText = it },
                                textStyle = TextStyle(
                                    color = c.text,
                                    fontSize = 12.sp,
                                    lineHeight = 18.sp,
                                    fontFamily = FontFamily.Monospace,
                                ),
                                cursorBrush = SolidColor(c.accent),
                                modifier = Modifier.fillMaxWidth(),
                            )
                        }
                    }
                }
            } else {
                // Breadcrumb bar + Up + Refresh
                val segments = remember(currentRelPath) {
                    currentRelPath.split('/').filter { it.isNotBlank() }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    KitchenButton(
                        text = "上一级",
                        style = ButtonStyle.SECONDARY,
                        compact = true,
                        enabled = segments.isNotEmpty(),
                        onClick = {
                            currentRelPath = segments.dropLast(1).joinToString("/")
                        },
                    )
                    KitchenPill(
                        text = "${entries.size} 项",
                        tone = BadgeTone.NEUTRAL,
                        mono = true,
                    )
                    Spacer(Modifier.weight(1f))
                    if (projectWorkPath.isNotBlank()) {
                        KitchenButton(
                            text = "复制路径",
                            icon = KitchenIcons.Copy,
                            style = ButtonStyle.SECONDARY,
                            compact = true,
                            onClick = { onCopyText(resolveAbsPath(currentRelPath)) },
                        )
                    }
                    KitchenIconButton(
                        icon = KitchenIcons.Refresh,
                        contentDescription = "刷新目录",
                        onClick = { refreshNonce++ },
                    )
                }

                FadingHorizontalRow(spacing = 4.dp, fadeWidth = 18.dp) {
                    BreadcrumbChip(
                        label = "根目录",
                        active = segments.isEmpty(),
                        onClick = { currentRelPath = "" },
                    )
                    segments.forEachIndexed { index, seg ->
                        Icon(
                            imageVector = KitchenIcons.ChevronRight,
                            contentDescription = null,
                            tint = c.textMuted,
                            modifier = Modifier.size(13.dp),
                        )
                        val pathUpTo = segments.take(index + 1).joinToString("/")
                        BreadcrumbChip(
                            label = seg,
                            active = index == segments.lastIndex,
                            onClick = { currentRelPath = pathUpTo },
                        )
                    }
                }

                when {
                    loading -> {
                        KitchenInsetPanel(contentPadding = PaddingValues(16.dp)) {
                            Text(
                                text = "加载中...",
                                color = c.textSecondary,
                                fontSize = 13.sp,
                            )
                        }
                    }

                    loadError != null -> {
                        KitchenInsetPanel(
                            fillColor = c.dangerSoft,
                            borderColor = c.dangerBorder,
                            contentPadding = PaddingValues(14.dp),
                        ) {
                            Text(
                                text = loadError.orEmpty(),
                                color = c.dangerText,
                                fontSize = 12.5.sp,
                                lineHeight = 18.sp,
                            )
                        }
                    }

                    entries.isEmpty() -> {
                        KitchenEmptyState(
                            icon = KitchenIcons.Folder,
                            title = "空目录",
                            subtitle = "",
                        )
                    }

                    else -> {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxWidth()
                                .heightIn(max = 380.dp),
                            verticalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            items(entries, key = { it.relPath }) { entry ->
                                WorkspaceEntryRow(
                                    entry = entry,
                                    onClick = {
                                        if (entry.isDir) {
                                            currentRelPath = entry.relPath
                                        } else {
                                            openTextEditor(entry)
                                        }
                                    },
                                    onCopyPath = { onCopyText(resolveAbsPath(entry.relPath)) },
                                    onDelete = { pendingDelete = entry },
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    val deleteTarget = pendingDelete ?: lastDelete
    KitchenConfirmDialog(
        show = pendingDelete != null,
        title = "删除条目",
        message = deleteTarget?.let { target ->
            "删除“${target.relPath}”？不可恢复。"
        }.orEmpty(),
        confirmText = "删除",
        danger = true,
        onConfirm = {
            val target = pendingDelete ?: lastDelete
            pendingDelete = null
            if (target != null) {
                scope.launch {
                    actions.deleteWorkspaceEntry(target.relPath)
                        .onSuccess {
                            actions.emitToast("已删除 ${target.name}")
                            refreshNonce++
                        }
                        .onFailure { err ->
                            actions.emitToast(err.message ?: "删除失败")
                        }
                }
            }
        },
        onDismiss = { pendingDelete = null },
    )
}

@Composable
private fun BreadcrumbChip(
    label: String,
    active: Boolean,
    onClick: () -> Unit,
) {
    val c = LocalKitchenColors.current
    val shape = RoundedRectangle(9.dp)
    Box(
        modifier = Modifier
            .clip(shape)
            .background(if (active) c.accentSoft else c.insetFill, shape)
            .clickable(onClick = onClick)
            .padding(horizontal = 9.dp, vertical = 5.dp),
    ) {
        Text(
            text = label,
            color = if (active) c.accent else c.textSecondary,
            fontSize = 11.5.sp,
            fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
            fontFamily = FontFamily.Monospace,
            maxLines = 1,
            softWrap = false,
        )
    }
}

@Composable
private fun WorkspaceEntryRow(
    entry: WorkspaceDirEntryDto,
    onClick: () -> Unit,
    onCopyPath: () -> Unit,
    onDelete: () -> Unit,
) {
    val c = LocalKitchenColors.current
    val knownText = !entry.isDir && !entry.isSymlink && isKnownTextFileName(entry.name)
    val icon = when {
        entry.isDir -> KitchenIcons.Folder
        knownText -> KitchenIcons.FileCode
        else -> KitchenIcons.File
    }
    val iconTint = when {
        entry.isDir -> c.accent
        knownText -> c.info
        else -> c.textSecondary
    }
    val subtitle = when {
        entry.isSymlink -> "-> ${entry.symlinkTarget.orEmpty()}"
        entry.isDir -> "目录"
        else -> {
            val sizeText = formatBytes(entry.sizeBytes)
            if (entry.sizeBytes <= MAX_INLINE_TEXT_BYTES && knownText) "$sizeText · 可编辑" else sizeText
        }
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(KitchenInsetShape)
            .background(c.insetFill, KitchenInsetShape)
            .clickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = iconTint,
            modifier = Modifier.size(19.dp),
        )
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = entry.name,
                color = c.text,
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium,
                fontFamily = FontFamily.Monospace,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = subtitle,
                color = c.textMuted,
                fontSize = 11.sp,
                fontFamily = if (entry.isSymlink) FontFamily.Monospace else FontFamily.Default,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        if (entry.isDir) {
            Icon(
                imageVector = KitchenIcons.ChevronRight,
                contentDescription = null,
                tint = c.textMuted,
                modifier = Modifier.size(16.dp),
            )
        }
        KitchenIconButton(
            icon = KitchenIcons.Copy,
            contentDescription = "复制 ${entry.name} 路径",
            sizeDp = 30,
            onClick = onCopyPath,
        )
        KitchenIconButton(
            icon = KitchenIcons.Trash,
            contentDescription = "删除 ${entry.name}",
            sizeDp = 30,
            tint = c.danger,
            onClick = onDelete,
        )
    }
}
