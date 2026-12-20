package dev.cervine.kitchen.ui.screens

import android.net.Uri
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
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
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.data.ByteCalcResultDto
import dev.cervine.kitchen.data.FileInspectResultDto
import dev.cervine.kitchen.data.FstabEditResultDto
import dev.cervine.kitchen.data.KitchenActions
import dev.cervine.kitchen.data.KitchenUiState
import dev.cervine.kitchen.data.MpkInspectResultDto
import dev.cervine.kitchen.data.SelinuxAuditResultDto
import dev.cervine.kitchen.data.Te2CilResultDto
import dev.cervine.kitchen.data.VbmetaInfoDto
import dev.cervine.kitchen.ui.components.BadgeTone
import dev.cervine.kitchen.ui.components.ButtonStyle
import dev.cervine.kitchen.ui.components.FadingHorizontalRow
import dev.cervine.kitchen.ui.components.KitchenButton
import dev.cervine.kitchen.ui.components.KitchenEmptyState
import dev.cervine.kitchen.ui.components.KitchenFormatPill
import dev.cervine.kitchen.ui.components.KitchenGlassCard
import dev.cervine.kitchen.ui.components.KitchenHairline
import dev.cervine.kitchen.ui.components.KitchenIconButton
import dev.cervine.kitchen.ui.components.KitchenIcons
import dev.cervine.kitchen.ui.components.KitchenMetricGrid
import dev.cervine.kitchen.ui.components.KitchenMetricSpec
import dev.cervine.kitchen.ui.components.KitchenPill
import dev.cervine.kitchen.ui.components.KitchenSectionTitle
import dev.cervine.kitchen.ui.components.KitchenSegmentedBar
import dev.cervine.kitchen.ui.components.KitchenSwitchRow
import dev.cervine.kitchen.ui.components.KitchenTextField
import dev.cervine.kitchen.ui.components.KitchenTonalIconTile
import dev.cervine.kitchen.ui.components.formatBytes
import dev.cervine.kitchen.ui.effects.KitchenCardShape
import dev.cervine.kitchen.ui.effects.KitchenDesignTokens
import dev.cervine.kitchen.ui.effects.KitchenInsetPanel
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import dev.cervine.kitchen.ui.theme.LocalKitchenColors
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import top.yukonga.miuix.kmp.extra.WindowBottomSheet

@Serializable
internal data class ToolPickRequest(
    val tool: KitchenToolKind,
    val computeSha256: Boolean = true,
    val mode: String = "inspect",
    val alignBytes: Long = 4096L,
    val flags: Int = 3,
    val outputName: String = "",
)

internal data class ToolPickResult(val request: ToolPickRequest, val uris: List<Uri>)

internal class ToolPicker(
    val result: ToolPickResult?,
    val launch: (ToolPickRequest) -> Unit,
    val consume: (ToolPickResult) -> Unit,
) {
    @Composable
    fun OnResult(tool: KitchenToolKind, apply: (ToolPickRequest, List<Uri>) -> Unit) {
        LaunchedEffect(result) {
            if (result != null && result.request.tool == tool) {
                apply(result.request, result.uris)
                consume(result)
            }
        }
    }
}

@Serializable
internal enum class KitchenToolKind(
    val title: String,
    val subtitle: String,
    val tone: BadgeTone,
) {
    INSPECT("文件探测", "格式与摘要", BadgeTone.ACCENT),
    BYTES("字节换算", "单位与对齐", BadgeTone.INFO),
    SPARSE_MERGE("Sparse 合并", "分段合成", BadgeTone.WARNING),
    RAW_TRIM("Raw 裁剪", "尾部零块", BadgeTone.ACCENT),
    FSTAB("fstab 清理", "挂载项处理", BadgeTone.INFO),
    VBMETA("vbmeta", "标志读写", BadgeTone.SUCCESS),
    SELINUX("SELinux", "AVC / TE 转 CIL", BadgeTone.ACCENT),
    MPK("MPK 检查", "归档目录", BadgeTone.INFO),
}

private fun KitchenToolKind.icon(): ImageVector = when (this) {
    KitchenToolKind.INSPECT -> KitchenIcons.Inspect
    KitchenToolKind.BYTES -> KitchenIcons.Calculator
    KitchenToolKind.SPARSE_MERGE -> KitchenIcons.Merge
    KitchenToolKind.RAW_TRIM -> KitchenIcons.Trim
    KitchenToolKind.FSTAB -> KitchenIcons.Fstab
    KitchenToolKind.VBMETA -> KitchenIcons.Vbmeta
    KitchenToolKind.SELINUX -> KitchenIcons.Shield
    KitchenToolKind.MPK -> KitchenIcons.Archive
}

private val BYTE_UNITS = listOf(
    "B" to "B",
    "KB" to "KB",
    "MB" to "MB",
    "GB" to "GB",
    "KiB" to "KiB",
    "MiB" to "MiB",
    "GiB" to "GiB",
    "sectors512" to "512B",
    "blocks4k" to "4K",
)

private val BYTE_PRESETS = listOf(
    Triple("512 MiB", "512", "MiB"),
    Triple("4 GiB", "4", "GiB"),
    Triple("8 GiB", "8", "GiB"),
    Triple("9126805504 B", "9126805504", "B"),
)

private val TRIM_ALIGNMENTS = listOf(
    4096L to "4 KiB",
    65536L to "64 KiB",
    1048576L to "1 MiB",
)

private val FSTAB_MODES = listOf(
    "inspect" to "仅预览",
    "strip_avb" to "移除 AVB",
    "strip_encryption" to "移除加密",
)

private val VBMETA_PRESETS = listOf(
    0 to "0 完整",
    1 to "1 禁 hashtree",
    2 to "2 禁校验",
    3 to "3 全禁用",
)

private val SELINUX_MODES = listOf(
    "avc" to "AVC 转规则",
    "te" to "TE 转 CIL",
)

private fun uriDisplayLabel(uri: Uri): String {
    val seg = uri.lastPathSegment?.substringAfterLast('/')?.substringAfterLast(':')
    return seg?.takeIf { it.isNotBlank() } ?: uri.toString()
}

@Composable
internal fun ToolsTabScreen(
    state: KitchenUiState,
    actions: KitchenActions,
    picker: ToolPicker,
    onRequestExportFile: (absPath: String, suggestedName: String) -> Unit,
    onCopyText: (String) -> Unit,
) {
    val metrics = LocalKitchenMetrics.current
    var activeTool by rememberSaveable { mutableStateOf(KitchenToolKind.INSPECT) }
    var activeSheetTool by rememberSaveable { mutableStateOf<KitchenToolKind?>(null) }
    var lastSheetTool by remember { mutableStateOf<KitchenToolKind?>(null) }
    if (activeSheetTool != null) {
        lastSheetTool = activeSheetTool
    }
    val displaySheetTool = activeSheetTool ?: lastSheetTool

    LaunchedEffect(picker.result, metrics.isWide) {
        picker.result?.let { result ->
            activeTool = result.request.tool
            if (!metrics.isWide) activeSheetTool = activeTool
        }
        if (metrics.isWide && activeSheetTool != null) {
            activeTool = activeSheetTool!!
            activeSheetTool = null
        }
    }

    Box(
        modifier = Modifier.fillMaxSize(),
        contentAlignment = Alignment.TopCenter,
    ) {
        if (metrics.isWide) {
            Row(
                modifier = Modifier
                    .widthIn(max = 1120.dp)
                    .fillMaxSize()
                    .padding(start = metrics.startPadding, end = metrics.endPadding),
                horizontalArrangement = Arrangement.spacedBy(14.dp),
            ) {
                LazyColumn(
                    modifier = Modifier
                        .weight(0.44f)
                        .fillMaxHeight(),
                    contentPadding = PaddingValues(
                        top = metrics.topInset + 10.dp,
                        bottom = metrics.bottomInset + 16.dp,
                    ),
                    verticalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    item(key = "tools_header") {
                        KitchenSectionTitle(
                            title = "离线工具",
                            trailing = {
                                KitchenPill(text = "8 项", tone = BadgeTone.ACCENT)
                            },
                        )
                    }
                    item(key = "tools_grid") {
                        ToolGrid(
                            selectedTool = activeTool,
                            highlightSelection = true,
                            onSelectTool = { activeTool = it },
                        )
                    }
                }

                LazyColumn(
                    modifier = Modifier
                        .weight(0.56f)
                        .fillMaxHeight(),
                    contentPadding = PaddingValues(
                        top = metrics.topInset + 10.dp,
                        bottom = metrics.bottomInset + 16.dp,
                    ),
                    verticalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    item(key = "active_tool_card") {
                        KitchenGlassCard {
                            ToolCardHeader(tool = activeTool)
                            Spacer(Modifier.height(12.dp))
                            ToolPanelContent(
                                tool = activeTool,
                                taskBusy = state.activeTask.running,
                                actions = actions,
                                picker = picker,
                                onRequestExportFile = onRequestExportFile,
                                onCopyText = onCopyText,
                            )
                        }
                    }
                }
            }
        } else {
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
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                item(key = "tools_header") {
                    KitchenSectionTitle(
                        title = "离线工具",
                        trailing = {
                            KitchenPill(text = "8 项", tone = BadgeTone.ACCENT)
                        },
                    )
                }
                item(key = "tools_grid") {
                    ToolGrid(
                        selectedTool = null,
                        highlightSelection = false,
                        onSelectTool = { tool ->
                            activeTool = tool
                            activeSheetTool = tool
                        },
                    )
                }
            }
        }
    }

    WindowBottomSheet(
        show = !metrics.isWide && activeSheetTool != null,
        title = displaySheetTool?.title ?: "离线工具",
        onDismissRequest = { activeSheetTool = null },
    ) {
        val sheetTool = displaySheetTool ?: return@WindowBottomSheet
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(bottom = 18.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            ToolPanelContent(
                tool = sheetTool,
                taskBusy = state.activeTask.running,
                actions = actions,
                picker = picker,
                onRequestExportFile = onRequestExportFile,
                onCopyText = onCopyText,
            )
        }
    }
}

@Composable
private fun ToolGrid(
    selectedTool: KitchenToolKind?,
    highlightSelection: Boolean,
    onSelectTool: (KitchenToolKind) -> Unit,
) {
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        KitchenToolKind.entries.chunked(2).forEach { pair ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(IntrinsicSize.Max),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                pair.forEach { tool ->
                    ToolGridTile(
                        tool = tool,
                        selected = highlightSelection && tool == selectedTool,
                        onClick = { onSelectTool(tool) },
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight(),
                    )
                }
                if (pair.size < 2) {
                    Spacer(Modifier.weight(1f))
                }
            }
        }
    }
}

@Composable
private fun ToolGridTile(
    tool: KitchenToolKind,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    val haptic = LocalHapticFeedback.current
    val interactionSource = remember { MutableInteractionSource() }
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) 0.97f else 1f,
        animationSpec = spring(dampingRatio = 0.72f, stiffness = 850f),
        label = "toolTileScale",
    )

    Box(
        modifier = modifier
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .clip(KitchenCardShape)
            .background(if (selected) c.surfaceStrong else c.surface, KitchenCardShape)
            .drawBehind {
                if (c.crystalSheen.alpha > 0.001f) {
                    drawRect(
                        brush = Brush.verticalGradient(
                            colors = listOf(c.crystalSheen, Color.Transparent),
                            startY = 0f,
                            endY = minOf(size.height, 44.dp.toPx()),
                        ),
                    )
                }
            }
            .drawWithContent {
                drawContent()
                if (pressed) drawRect(c.pressVeil)
            }
            .kitchenClippedBorder(
                width = if (selected) 1.25.dp else KitchenDesignTokens.CARD_BORDER_WIDTH,
                color = if (selected) c.accent.copy(alpha = 0.75f) else c.cardEdge,
                shape = KitchenCardShape,
            )
            .clickable(
                interactionSource = interactionSource,
                indication = null,
                role = Role.Button,
            ) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onClick()
            }
            .padding(14.dp),
    ) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            KitchenTonalIconTile(
                icon = tool.icon(),
                size = 38.dp,
                tone = tool.tone,
            )
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = tool.title,
                    color = if (selected) c.accent else c.text,
                    fontSize = 14.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = tool.subtitle,
                    color = c.textMuted,
                    fontSize = 11.5.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
private fun ToolCardHeader(tool: KitchenToolKind) {
    val c = LocalKitchenColors.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        KitchenTonalIconTile(icon = tool.icon(), size = 36.dp, tone = tool.tone)
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(1.dp),
        ) {
            Text(
                text = tool.title,
                color = c.text,
                fontSize = 15.5.sp,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = tool.subtitle,
                color = c.textMuted,
                fontSize = 12.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun ToolPanelContent(
    tool: KitchenToolKind,
    taskBusy: Boolean,
    actions: KitchenActions,
    picker: ToolPicker,
    onRequestExportFile: (absPath: String, suggestedName: String) -> Unit,
    onCopyText: (String) -> Unit,
) {
    when (tool) {
        KitchenToolKind.INSPECT -> FileInspectToolContent(
            actions = actions,
            picker = picker,
            onCopyText = onCopyText,
        )

        KitchenToolKind.BYTES -> ByteCalculatorToolContent(
            actions = actions,
            onCopyText = onCopyText,
        )

        KitchenToolKind.SPARSE_MERGE -> SparseMergeToolContent(
            taskBusy = taskBusy,
            actions = actions,
            picker = picker,
        )

        KitchenToolKind.RAW_TRIM -> RawTrimToolContent(
            taskBusy = taskBusy,
            actions = actions,
            picker = picker,
        )

        KitchenToolKind.FSTAB -> FstabToolContent(
            actions = actions,
            picker = picker,
            onCopyText = onCopyText,
        )

        KitchenToolKind.VBMETA -> VbmetaToolContent(
            actions = actions,
            picker = picker,
            onRequestExportFile = onRequestExportFile,
            onCopyText = onCopyText,
        )

        KitchenToolKind.SELINUX -> SelinuxToolContent(
            actions = actions,
            onCopyText = onCopyText,
        )

        KitchenToolKind.MPK -> MpkInspectToolContent(
            actions = actions,
            picker = picker,
            onCopyText = onCopyText,
        )
    }
}

@Composable
private fun FileInspectToolContent(
    actions: KitchenActions,
    picker: ToolPicker,
    onCopyText: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    val scope = rememberCoroutineScope()
    var computeSha256 by rememberSaveable { mutableStateOf(true) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var result by remember { mutableStateOf<FileInspectResultDto?>(null) }
    var lastUri by remember { mutableStateOf<Uri?>(null) }

    var inspectGeneration by remember { mutableLongStateOf(0L) }

    fun inspect(uri: Uri) {
        val generation = ++inspectGeneration
        val sha = computeSha256
        lastUri = uri
        result = null
        loading = true
        error = null
        scope.launch {
            val response = actions.inspectUriFile(uri, sha)
            if (lastUri != uri || inspectGeneration != generation) return@launch
            response
                .onSuccess { res ->
                    result = res
                    loading = false
                }
                .onFailure { err ->
                    error = err.message ?: "探测失败"
                    loading = false
                }
        }
    }

    picker.OnResult(KitchenToolKind.INSPECT) { request, uris ->
        computeSha256 = request.computeSha256
        inspect(uris.first())
    }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        KitchenSwitchRow(
            title = "计算 SHA-256",
            subtitle = "",
            checked = computeSha256,
            onCheckedChange = { computeSha256 = it },
            grouped = true,
        )

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            KitchenButton(
                text = if (loading) "探测中..." else "选择文件",
                icon = KitchenIcons.Inspect,
                style = ButtonStyle.PRIMARY,
                enabled = !loading,
                modifier = Modifier.weight(1f),
                onClick = { picker.launch(ToolPickRequest(KitchenToolKind.INSPECT, computeSha256)) },
            )
            if (lastUri != null) {
                KitchenButton(
                    text = "重测",
                    icon = KitchenIcons.Refresh,
                    style = ButtonStyle.SECONDARY,
                    enabled = !loading,
                    compact = true,
                    onClick = { lastUri?.let { inspect(it) } },
                )
            }
        }

        if (!error.isNullOrBlank()) {
            ToolErrorBanner(error.orEmpty())
        }

        val res = result
        if (res != null) {
            KitchenHairline()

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
                        text = res.fileName.ifBlank { res.path.substringAfterLast('/') },
                        color = c.text,
                        fontSize = 14.sp,
                        fontWeight = FontWeight.SemiBold,
                        fontFamily = FontFamily.Monospace,
                    )
                    Text(
                        text = "${formatBytes(res.sizeBytes)} (${res.sizeBytes} B)",
                        color = c.textMuted,
                        fontSize = 12.sp,
                        fontFamily = FontFamily.Monospace,
                    )
                }
                KitchenFormatPill(format = res.format)
            }

            if (!res.sha256.isNullOrBlank()) {
                CopyableValueBox(
                    label = "SHA-256",
                    value = res.sha256,
                    onCopy = { onCopyText(res.sha256) },
                )
            }

            if (res.details.isNotEmpty()) {
                KitchenInsetPanel(contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp)) {
                    res.details.forEachIndexed { index, row ->
                        if (index > 0) {
                            KitchenHairline(modifier = Modifier.padding(vertical = 6.dp))
                        }
                        ToolKeyValueRow(
                            key = row.key,
                            value = row.value,
                            onCopy = { onCopyText(row.value) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ByteCalculatorToolContent(
    actions: KitchenActions,
    onCopyText: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    var rawValue by rememberSaveable { mutableStateOf("4") }
    var selectedUnit by rememberSaveable { mutableStateOf("GiB") }
    var calcResult by remember { mutableStateOf<ByteCalcResultDto?>(null) }
    var error by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(rawValue, selectedUnit) {
        val trimmed = rawValue.trim()
        if (trimmed.isEmpty()) {
            calcResult = null
            error = null
            return@LaunchedEffect
        }
        actions.calculateBytes(trimmed, selectedUnit)
            .onSuccess { res ->
                calcResult = res
                error = null
            }
            .onFailure { err ->
                error = err.message ?: "换算失败"
            }
    }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        KitchenTextField(
            value = rawValue,
            onValueChange = { rawValue = it },
            placeholder = "数值或 0x 十六进制",
            mono = true,
            modifier = Modifier.fillMaxWidth(),
        )

        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("单位", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            FadingHorizontalRow(spacing = 6.dp, fadeWidth = 18.dp) {
                BYTE_UNITS.forEach { (unitKey, unitLabel) ->
                    ToolOptionChip(
                        label = unitLabel,
                        selected = selectedUnit == unitKey,
                        mono = true,
                        onClick = { selectedUnit = unitKey },
                    )
                }
            }
        }

        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("预设", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            FadingHorizontalRow(spacing = 6.dp, fadeWidth = 18.dp) {
                BYTE_PRESETS.forEach { (label, v, u) ->
                    ToolOptionChip(
                        label = label,
                        selected = rawValue == v && selectedUnit == u,
                        mono = true,
                        onClick = {
                            rawValue = v
                            selectedUnit = u
                        },
                    )
                }
            }
        }

        if (!error.isNullOrBlank()) {
            ToolErrorBanner(error.orEmpty())
        }

        val res = calcResult
        if (res != null) {
            KitchenMetricGrid(
                tiles = listOf(
                    KitchenMetricSpec(label = "可读", value = res.human, tone = BadgeTone.ACCENT, mono = true),
                    KitchenMetricSpec(label = "Hex", value = res.hex, tone = BadgeTone.INFO, mono = true),
                    KitchenMetricSpec(label = "字节", value = res.bytes.toString(), tone = BadgeTone.NEUTRAL, mono = true),
                ),
                columns = 3,
                onTileClick = { tile -> onCopyText(tile.value) },
            )

            KitchenInsetPanel(contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp)) {
                val rows = listOf(
                    "4K 对齐" to "${res.aligned4k} B (0x${res.aligned4k.toString(16).uppercase()})",
                    "1MiB 对齐" to "${res.aligned1m} B (0x${res.aligned1m.toString(16).uppercase()})",
                    "512B 扇区" to res.sectors512.toString(),
                    "4K 块" to res.blocks4k.toString(),
                )
                rows.forEachIndexed { idx, (k, v) ->
                    if (idx > 0) KitchenHairline(modifier = Modifier.padding(vertical = 6.dp))
                    ToolKeyValueRow(key = k, value = v, onCopy = { onCopyText(v) })
                }
            }

            if (res.formattedTable.isNotBlank()) {
                KitchenButton(
                    text = "复制",
                    icon = KitchenIcons.Copy,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    modifier = Modifier.fillMaxWidth(),
                    onClick = { onCopyText(res.formattedTable) },
                )
            }
        }
    }
}

@Composable
private fun SparseMergeToolContent(
    taskBusy: Boolean,
    actions: KitchenActions,
    picker: ToolPicker,
) {
    val c = LocalKitchenColors.current
    var pickedUris by remember { mutableStateOf<List<Uri>>(emptyList()) }
    var outputFileName by rememberSaveable { mutableStateOf("merged_super.img") }

    picker.OnResult(KitchenToolKind.SPARSE_MERGE) { request, uris ->
        outputFileName = request.outputName
        pickedUris = uris
    }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            KitchenButton(
                text = "选择分段",
                icon = KitchenIcons.Import,
                style = ButtonStyle.SECONDARY,
                compact = true,
                enabled = !taskBusy,
                modifier = Modifier.weight(1f),
                onClick = {
                    picker.launch(ToolPickRequest(KitchenToolKind.SPARSE_MERGE, outputName = outputFileName))
                },
            )
            KitchenPill(
                text = "${pickedUris.size} 项",
                tone = if (pickedUris.size >= 2) BadgeTone.SUCCESS else BadgeTone.NEUTRAL,
                mono = true,
            )
        }

        if (pickedUris.isNotEmpty()) {
            KitchenInsetPanel(contentPadding = PaddingValues(12.dp)) {
                pickedUris.forEachIndexed { idx, uri ->
                    if (idx > 0) KitchenHairline(modifier = Modifier.padding(vertical = 5.dp))
                    Text(
                        text = "${idx + 1}. ${uriDisplayLabel(uri)}",
                        color = c.text,
                        fontSize = 12.sp,
                        fontFamily = FontFamily.Monospace,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }

        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("输出文件名", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            KitchenTextField(
                value = outputFileName,
                onValueChange = { outputFileName = it },
                placeholder = "merged_super.img",
                mono = true,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        KitchenButton(
            text = "开始合并",
            icon = KitchenIcons.Merge,
            style = ButtonStyle.PRIMARY,
            enabled = pickedUris.size >= 2 && outputFileName.isNotBlank() && !taskBusy,
            modifier = Modifier.fillMaxWidth(),
            onClick = {
                actions.mergeSparseUris(pickedUris, outputFileName.trim())
            },
        )
    }
}

@Composable
private fun RawTrimToolContent(
    taskBusy: Boolean,
    actions: KitchenActions,
    picker: ToolPicker,
) {
    val c = LocalKitchenColors.current
    var pickedUri by remember { mutableStateOf<Uri?>(null) }
    var alignBytes by rememberSaveable { mutableLongStateOf(4096L) }
    var outputFileName by rememberSaveable { mutableStateOf("trimmed.img") }

    picker.OnResult(KitchenToolKind.RAW_TRIM) { request, uris ->
        val uri = uris.first()
        pickedUri = uri
        alignBytes = request.alignBytes
        val base = uriDisplayLabel(uri).substringBeforeLast('.')
        outputFileName = if (base.isNotBlank()) "${base}_trimmed.img" else request.outputName
    }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        KitchenButton(
            text = if (pickedUri == null) "选择文件" else "重新选择",
            icon = KitchenIcons.Import,
            style = ButtonStyle.SECONDARY,
            compact = true,
            enabled = !taskBusy,
            modifier = Modifier.fillMaxWidth(),
            onClick = {
                picker.launch(ToolPickRequest(KitchenToolKind.RAW_TRIM, alignBytes = alignBytes, outputName = outputFileName))
            },
        )

        if (pickedUri != null) {
            KitchenInsetPanel(contentPadding = PaddingValues(11.dp)) {
                Text(
                    text = uriDisplayLabel(pickedUri!!),
                    color = c.text,
                    fontSize = 12.sp,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }

        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("对齐边界", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            KitchenSegmentedBar(
                options = TRIM_ALIGNMENTS,
                selected = alignBytes,
                onSelect = { alignBytes = it },
            )
        }

        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("输出文件名", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            KitchenTextField(
                value = outputFileName,
                onValueChange = { outputFileName = it },
                placeholder = "trimmed.img",
                mono = true,
                modifier = Modifier.fillMaxWidth(),
            )
        }

        KitchenButton(
            text = "开始裁剪",
            icon = KitchenIcons.Trim,
            style = ButtonStyle.PRIMARY,
            enabled = pickedUri != null && outputFileName.isNotBlank() && !taskBusy,
            modifier = Modifier.fillMaxWidth(),
            onClick = {
                pickedUri?.let { uri ->
                    actions.trimRawUri(uri, alignBytes, outputFileName.trim())
                }
            },
        )
    }
}

@Composable
private fun FstabToolContent(
    actions: KitchenActions,
    picker: ToolPicker,
    onCopyText: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    val scope = rememberCoroutineScope()
    var mode by rememberSaveable { mutableStateOf("inspect") }
    var pickedUri by remember { mutableStateOf<Uri?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var result by remember { mutableStateOf<FstabEditResultDto?>(null) }

    var inspectGeneration by remember { mutableLongStateOf(0L) }

    fun runFstab(uri: Uri, targetMode: String) {
        val generation = ++inspectGeneration
        result = null
        pickedUri = uri
        loading = true
        error = null
        scope.launch {
            val response = actions.editFstabUri(uri, targetMode, dryRun = true)
            if (pickedUri != uri || inspectGeneration != generation) return@launch
            response
                .onSuccess { res ->
                    result = res
                    loading = false
                }
                .onFailure { err ->
                    error = err.message ?: "解析失败"
                    loading = false
                }
        }
    }

    picker.OnResult(KitchenToolKind.FSTAB) { request, uris ->
        mode = request.mode
        runFstab(uris.first(), mode)
    }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text("模式", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            KitchenSegmentedBar(
                options = FSTAB_MODES,
                selected = mode,
                onSelect = { newMode ->
                    mode = newMode
                    pickedUri?.let { runFstab(it, newMode) }
                },
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            KitchenButton(
                text = if (loading) "处理中..." else "选择文件",
                icon = KitchenIcons.Fstab,
                style = ButtonStyle.PRIMARY,
                enabled = !loading,
                modifier = Modifier.weight(1f),
                onClick = { picker.launch(ToolPickRequest(KitchenToolKind.FSTAB, mode = mode)) },
            )
            if (pickedUri != null) {
                KitchenButton(
                    text = "重跑",
                    icon = KitchenIcons.Refresh,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    enabled = !loading,
                    onClick = { pickedUri?.let { runFstab(it, mode) } },
                )
            }
        }

        if (!error.isNullOrBlank()) {
            ToolErrorBanner(error.orEmpty())
        }

        val res = result
        if (res != null) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                KitchenPill(
                    text = "变更 ${res.changedLines} 行",
                    tone = if (res.changedLines > 0) BadgeTone.WARNING else BadgeTone.SUCCESS,
                    mono = true,
                )
                KitchenButton(
                    text = "复制",
                    icon = KitchenIcons.Copy,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    onClick = { onCopyText(res.preview) },
                )
            }
            CodeOutputBox(text = res.preview)
        }
    }
}

@Composable
private fun VbmetaToolContent(
    actions: KitchenActions,
    picker: ToolPicker,
    onRequestExportFile: (absPath: String, suggestedName: String) -> Unit,
    onCopyText: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    val scope = rememberCoroutineScope()
    var pickedUri by remember { mutableStateOf<Uri?>(null) }
    var info by remember { mutableStateOf<VbmetaInfoDto?>(null) }
    var loading by remember { mutableStateOf(false) }
    var patching by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var selectedFlags by rememberSaveable { mutableIntStateOf(3) }
    var outputFileName by rememberSaveable { mutableStateOf("vbmeta_patched.img") }
    var patchedFilePath by remember { mutableStateOf<String?>(null) }

    var inspectGeneration by remember { mutableLongStateOf(0L) }
    var inspectedUri by remember { mutableStateOf<Uri?>(null) }

    fun inspectVbmeta(uri: Uri) {
        val generation = ++inspectGeneration
        info = null
        inspectedUri = null
        pickedUri = uri
        patchedFilePath = null
        loading = true
        error = null
        scope.launch {
            val response = actions.inspectVbmetaUri(uri)
            if (pickedUri != uri || inspectGeneration != generation) return@launch
            response
                .onSuccess { res ->
                    info = res
                    inspectedUri = uri
                    selectedFlags = res.flags.toInt()
                    loading = false
                }
                .onFailure { err ->
                    error = err.message ?: "读取失败"
                    loading = false
                }
        }
    }

    picker.OnResult(KitchenToolKind.VBMETA) { request, uris ->
        outputFileName = request.outputName
        selectedFlags = request.flags
        inspectVbmeta(uris.first())
    }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        KitchenButton(
            text = if (loading) "读取中..." else "选择文件",
            icon = KitchenIcons.Vbmeta,
            style = ButtonStyle.PRIMARY,
            enabled = !loading && !patching,
            modifier = Modifier.fillMaxWidth(),
            onClick = {
                picker.launch(ToolPickRequest(KitchenToolKind.VBMETA, flags = selectedFlags, outputName = outputFileName))
            },
        )

        if (!error.isNullOrBlank()) {
            ToolErrorBanner(error.orEmpty())
        }

        val currentInfo = info
        if (currentInfo != null) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KitchenPill(
                    text = if (currentInfo.hashtreeDisabled) "Hashtree 禁用" else "Hashtree 启用",
                    tone = if (currentInfo.hashtreeDisabled) BadgeTone.WARNING else BadgeTone.SUCCESS,
                )
                KitchenPill(
                    text = if (currentInfo.verificationDisabled) "校验禁用" else "校验启用",
                    tone = if (currentInfo.verificationDisabled) BadgeTone.WARNING else BadgeTone.SUCCESS,
                )
            }

            KitchenInsetPanel(contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp)) {
                val rows = listOf(
                    "Magic" to currentInfo.magic,
                    "libavb" to "${currentInfo.libavbVersionMajor}.${currentInfo.libavbVersionMinor}",
                    "算法" to currentInfo.algorithmType.toString(),
                    "Rollback" to currentInfo.rollbackIndex.toString(),
                    "Flags" to "0x%08X (%d)".format(currentInfo.flags.toLong(), currentInfo.flags.toLong()),
                    "Release" to currentInfo.releaseString.ifBlank { "--" },
                )
                rows.forEachIndexed { idx, (k, v) ->
                    if (idx > 0) KitchenHairline(modifier = Modifier.padding(vertical = 6.dp))
                    ToolKeyValueRow(key = k, value = v, onCopy = { onCopyText(v) })
                }
            }

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("目标 Flags", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                FadingHorizontalRow(spacing = 6.dp, fadeWidth = 18.dp) {
                    VBMETA_PRESETS.forEach { (flagVal, label) ->
                        ToolOptionChip(
                            label = label,
                            selected = selectedFlags == flagVal,
                            mono = false,
                            onClick = { selectedFlags = flagVal },
                        )
                    }
                }
            }

            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("输出文件名", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
                KitchenTextField(
                    value = outputFileName,
                    onValueChange = { outputFileName = it },
                    placeholder = "vbmeta_patched.img",
                    mono = true,
                    modifier = Modifier.fillMaxWidth(),
                )
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KitchenButton(
                    text = if (patching) "修补中..." else "写入标志",
                    icon = KitchenIcons.Shield,
                    style = ButtonStyle.PRIMARY,
                    enabled = inspectedUri != null && inspectedUri == pickedUri && !loading && !patching && outputFileName.isNotBlank(),
                    modifier = Modifier.weight(1f),
                    onClick = {
                        val uri = inspectedUri?.takeIf { it == pickedUri && info != null && !loading } ?: return@KitchenButton
                        val generation = inspectGeneration
                        val flags = selectedFlags
                        val output = outputFileName.trim()
                        patching = true
                        error = null
                        scope.launch {
                            val response = actions.patchVbmetaUriToOutput(uri, flags, output)
                            if (pickedUri != uri || inspectGeneration != generation) return@launch
                            response
                                .onSuccess { (updatedInfo, absPath) ->
                                    patchedFilePath = absPath
                                    patching = false
                                    actions.emitToast("已写入 Flags 0x%08X".format(updatedInfo.flags.toLong()))
                                }
                                .onFailure { err ->
                                    error = err.message ?: "修补失败"
                                    patching = false
                                }
                        }
                    },
                )
                if (!patchedFilePath.isNullOrBlank()) {
                    KitchenButton(
                        text = "导出结果",
                        icon = KitchenIcons.Export,
                        style = ButtonStyle.SECONDARY,
                        onClick = {
                            onRequestExportFile(
                                patchedFilePath!!,
                                outputFileName.trim().ifBlank { "vbmeta_patched.img" },
                            )
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun SelinuxToolContent(
    actions: KitchenActions,
    onCopyText: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    val scope = rememberCoroutineScope()
    var mode by rememberSaveable { mutableStateOf("avc") }
    var inputText by rememberSaveable { mutableStateOf("") }
    var running by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var avcResult by remember { mutableStateOf<SelinuxAuditResultDto?>(null) }
    var teResult by remember { mutableStateOf<Te2CilResultDto?>(null) }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        KitchenSegmentedBar(
            options = SELINUX_MODES,
            selected = mode,
            onSelect = { mode = it },
        )

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = if (mode == "avc") "AVC 日志" else "TE 规则",
                color = c.textMuted,
                fontSize = 12.sp,
                fontWeight = FontWeight.Medium,
            )
            if (inputText.isNotEmpty()) {
                KitchenButton(
                    text = "清空",
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    onClick = { inputText = "" },
                )
            }
        }

        val inputShape = RoundedRectangle(14.dp)
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 124.dp, max = 210.dp)
                .clip(inputShape)
                .background(c.insetFill, inputShape)
                .kitchenClippedBorder(0.6.dp, c.hairline, inputShape)
                .verticalScroll(rememberScrollState())
                .padding(12.dp),
        ) {
            if (inputText.isEmpty()) {
                Text(
                    text = if (mode == "avc") {
                        "avc: denied { read } ..."
                    } else {
                        "allow src tgt:class { perm };"
                    },
                    color = c.textMuted,
                    fontSize = 12.sp,
                    lineHeight = 18.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
            BasicTextField(
                value = inputText,
                onValueChange = { inputText = it },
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

        KitchenButton(
            text = if (running) "转换中..." else "转换",
            icon = KitchenIcons.Shield,
            style = ButtonStyle.PRIMARY,
            enabled = inputText.isNotBlank() && !running,
            modifier = Modifier.fillMaxWidth(),
            onClick = {
                running = true
                error = null
                scope.launch {
                    if (mode == "avc") {
                        actions.avcToRules(inputText)
                            .onSuccess { res ->
                                avcResult = res
                                running = false
                            }
                            .onFailure { err ->
                                error = err.message ?: "解析失败"
                                running = false
                            }
                    } else {
                        actions.teToCil(inputText)
                            .onSuccess { res ->
                                teResult = res
                                running = false
                            }
                            .onFailure { err ->
                                error = err.message ?: "转换失败"
                                running = false
                            }
                    }
                }
            },
        )

        if (!error.isNullOrBlank()) {
            ToolErrorBanner(error.orEmpty())
        }

        if (mode == "avc" && avcResult != null) {
            val res = avcResult!!
            KitchenPill(
                text = "${res.ruleCount} 条规则",
                tone = if (res.ruleCount > 0) BadgeTone.SUCCESS else BadgeTone.NEUTRAL,
                mono = true,
            )
            if (res.teRules.isNotBlank()) {
                CopyableCodeSection(
                    title = "TE",
                    content = res.teRules,
                    onCopy = { onCopyText(res.teRules) },
                )
            }
            if (res.cilRules.isNotBlank()) {
                CopyableCodeSection(
                    title = "CIL",
                    content = res.cilRules,
                    onCopy = { onCopyText(res.cilRules) },
                )
            }
        } else if (mode == "te" && teResult != null) {
            val cil = teResult!!.cilText
            CopyableCodeSection(
                title = "CIL",
                content = cil.ifBlank { "无有效规则" },
                onCopy = { onCopyText(cil) },
            )
        }
    }
}

@Composable
private fun MpkInspectToolContent(
    actions: KitchenActions,
    picker: ToolPicker,
    onCopyText: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    val scope = rememberCoroutineScope()
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var result by remember { mutableStateOf<MpkInspectResultDto?>(null) }
    var targetUri by remember { mutableStateOf<Uri?>(null) }
    var inspectGeneration by remember { mutableLongStateOf(0L) }

    picker.OnResult(KitchenToolKind.MPK) { _, uris ->
        val uri = uris.first()
        val generation = ++inspectGeneration
        targetUri = uri
        result = null
        loading = true
        error = null
        scope.launch {
            val response = actions.inspectMpkUri(uri)
            if (targetUri != uri || inspectGeneration != generation) return@launch
            loading = false
            response.onSuccess { result = it }
                .onFailure { error = it.message ?: "解析失败" }
        }
    }

    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        KitchenButton(
            text = if (loading) "解析中..." else "选择文件",
            icon = KitchenIcons.Archive,
            style = ButtonStyle.PRIMARY,
            enabled = !loading,
            modifier = Modifier.fillMaxWidth(),
            onClick = { picker.launch(ToolPickRequest(KitchenToolKind.MPK)) },
        )

        if (!error.isNullOrBlank()) {
            ToolErrorBanner(error.orEmpty())
        }

        val res = result
        if (res != null) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = targetUri?.let(::uriDisplayLabel).orEmpty(),
                    color = c.text,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f).padding(end = 8.dp),
                )
                KitchenPill(text = "${res.entries.size} 项", tone = BadgeTone.ACCENT, mono = true)
            }

            if (res.entries.isEmpty()) {
                KitchenEmptyState(
                    icon = KitchenIcons.Archive,
                    title = "无条目",
                    subtitle = "",
                )
            } else {
                KitchenInsetPanel(contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp)) {
                    res.entries.forEachIndexed { idx, entry ->
                        if (idx > 0) KitchenHairline(modifier = Modifier.padding(vertical = 6.dp))
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(KitchenInsetShape)
                                .clickable { onCopyText(entry.path) }
                                .padding(vertical = 2.dp),
                            verticalArrangement = Arrangement.spacedBy(3.dp),
                        ) {
                            Text(
                                text = entry.path,
                                color = c.text,
                                fontSize = 12.5.sp,
                                fontWeight = FontWeight.Medium,
                                fontFamily = FontFamily.Monospace,
                            )
                            Text(
                                text = "${entry.compress}  0x${entry.offset.toString(16).uppercase()}  ${formatBytes(entry.size)}" +
                                    (entry.compressedBytes?.let { "  压缩后 ${formatBytes(it)}" } ?: ""),
                                color = c.textMuted,
                                fontSize = 11.sp,
                                fontFamily = FontFamily.Monospace,
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun ToolOptionChip(
    label: String,
    selected: Boolean,
    mono: Boolean,
    onClick: () -> Unit,
) {
    val c = LocalKitchenColors.current
    val shape = RoundedRectangle(10.dp)
    Box(
        modifier = Modifier
            .clip(shape)
            .background(if (selected) c.accentSoft else c.insetFill, shape)
            .kitchenClippedBorder(
                width = if (selected) 0.85.dp else 0.dp,
                color = if (selected) c.accent.copy(alpha = 0.45f) else c.cardEdge,
                shape = shape,
            )
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 6.dp),
    ) {
        Text(
            text = label,
            color = if (selected) c.accent else c.textSecondary,
            fontSize = 12.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
            fontFamily = if (mono) FontFamily.Monospace else FontFamily.Default,
            maxLines = 1,
            softWrap = false,
        )
    }
}

@Composable
private fun ToolErrorBanner(message: String) {
    val c = LocalKitchenColors.current
    KitchenInsetPanel(
        fillColor = c.dangerSoft,
        borderColor = c.dangerBorder,
        contentPadding = PaddingValues(12.dp),
    ) {
        Text(
            text = message,
            color = c.dangerText,
            fontSize = 12.sp,
            lineHeight = 17.sp,
        )
    }
}

@Composable
private fun CopyableValueBox(
    label: String,
    value: String,
    onCopy: () -> Unit,
) {
    val c = LocalKitchenColors.current
    KitchenInsetPanel(contentPadding = PaddingValues(12.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(
                modifier = Modifier.weight(1f).padding(end = 8.dp),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Text(text = label, color = c.textMuted, fontSize = 11.sp)
                Text(
                    text = value,
                    color = c.text,
                    fontSize = 12.sp,
                    lineHeight = 17.sp,
                    fontFamily = FontFamily.Monospace,
                )
            }
            KitchenIconButton(
                icon = KitchenIcons.Copy,
                contentDescription = "复制",
                sizeDp = 32,
                onClick = onCopy,
            )
        }
    }
}

@Composable
private fun ToolKeyValueRow(
    key: String,
    value: String,
    onCopy: () -> Unit,
) {
    val c = LocalKitchenColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(KitchenInsetShape)
            .clickable(onClick = onCopy)
            .padding(vertical = 3.dp, horizontal = 2.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.Top,
    ) {
        Column(
            modifier = Modifier.weight(1f).padding(end = 8.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(text = key, color = c.textMuted, fontSize = 11.5.sp)
            Text(
                text = value,
                color = c.text,
                fontSize = 12.5.sp,
                lineHeight = 17.sp,
                fontWeight = FontWeight.Medium,
                fontFamily = FontFamily.Monospace,
            )
        }
        Icon(
            imageVector = KitchenIcons.Copy,
            contentDescription = "复制",
            tint = c.textMuted,
            modifier = Modifier
                .padding(top = 4.dp)
                .size(14.dp),
        )
    }
}

@Composable
private fun CopyableCodeSection(
    title: String,
    content: String,
    onCopy: () -> Unit,
) {
    val c = LocalKitchenColors.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(text = title, color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            KitchenButton(
                text = "复制",
                icon = KitchenIcons.Copy,
                style = ButtonStyle.SECONDARY,
                compact = true,
                onClick = onCopy,
            )
        }
        CodeOutputBox(text = content)
    }
}

@Composable
private fun CodeOutputBox(text: String) {
    val c = LocalKitchenColors.current
    val shape = RoundedRectangle(12.dp)
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(max = 240.dp)
            .clip(shape)
            .background(c.codeBg, shape)
            .kitchenClippedBorder(0.6.dp, c.hairline, shape)
            .verticalScroll(rememberScrollState())
            .padding(12.dp),
    ) {
        Text(
            text = text,
            color = c.text,
            fontSize = 11.5.sp,
            lineHeight = 17.sp,
            fontFamily = FontFamily.Monospace,
        )
    }
}
