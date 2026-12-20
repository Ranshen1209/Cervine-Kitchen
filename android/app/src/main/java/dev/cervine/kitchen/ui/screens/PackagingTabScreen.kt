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
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.data.ConvertRequestDto
import dev.cervine.kitchen.data.KitchenActions
import dev.cervine.kitchen.data.KitchenUiState
import dev.cervine.kitchen.data.OutputFileEntryDto
import dev.cervine.kitchen.data.PackRequestDto
import dev.cervine.kitchen.data.PackSuperRequestDto
import dev.cervine.kitchen.data.PackZipRequestDto
import dev.cervine.kitchen.data.PartitionEntryDto
import dev.cervine.kitchen.data.PatchMetadataRequestDto
import dev.cervine.kitchen.ui.components.BadgeTone
import dev.cervine.kitchen.ui.components.ButtonStyle
import dev.cervine.kitchen.ui.components.FadingHorizontalRow
import dev.cervine.kitchen.ui.components.KitchenButton
import dev.cervine.kitchen.ui.components.KitchenEmptyState
import dev.cervine.kitchen.ui.components.KitchenGlassCard
import dev.cervine.kitchen.ui.components.KitchenHairline
import dev.cervine.kitchen.ui.components.KitchenIcons
import dev.cervine.kitchen.ui.components.KitchenPill
import dev.cervine.kitchen.ui.components.KitchenSectionTitle
import dev.cervine.kitchen.ui.components.KitchenSegmentedBar
import dev.cervine.kitchen.ui.components.KitchenSwitchRow
import dev.cervine.kitchen.ui.components.KitchenTextField
import dev.cervine.kitchen.ui.components.KitchenTonalIconTile
import dev.cervine.kitchen.ui.components.formatBytes
import dev.cervine.kitchen.ui.effects.KitchenInsetPanel
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import dev.cervine.kitchen.ui.theme.LocalKitchenColors

private enum class TargetFsChoice(val label: String, val fsValue: String?) {
    KEEP("原格式", null),
    EROFS("EROFS", "erofs"),
    EXT4("EXT4", "ext4"),
}

private val TARGET_FS_OPTIONS = TargetFsChoice.entries.map { it to it.label }
private val EROFS_COMPRESSIONS = listOf("lz4hc", "lz4", "deflate", "zstd", "none")
private val EROFS_LEVELS = listOf(1, 6, 9, 12)
private val PACK_OUTPUT_FORMATS = listOf(
    "raw" to "RAW",
    "sparse" to "SPARSE",
    "dat" to "DAT",
    "br" to "BR",
)
private val SUPER_SLOT_MODES = listOf(
    "a_only" to "A-only",
    "ab" to "A/B",
    "virtual_ab" to "Virtual A/B",
)
private val CONVERT_DST_FORMATS = listOf(
    "raw" to "RAW",
    "sparse" to "SPARSE",
    "dat" to "DAT",
    "br" to "BR",
    "zstd" to "ZSTD",
)
private val BROTLI_QUALITIES = listOf(1, 4, 6, 9)
private val ZSTD_LEVELS = listOf(1, 3, 5, 9, 15)

@Composable
fun PackagingTabScreen(
    state: KitchenUiState,
    actions: KitchenActions,
    onRequestExportFile: (absPath: String, suggestedName: String) -> Unit,
    onShareFile: (absPath: String) -> Unit,
    onOpenLogDrawer: () -> Unit,
) {
    val metrics = LocalKitchenMetrics.current
    val taskBusy = state.activeTask.running
    val hasProject = !state.activeProject.isNullOrBlank()

    val unpackedDirs = remember(state.partitions) {
        state.partitions.filter { it.isUnpackedDir }
    }
    val imagePartitions = remember(state.partitions) {
        state.partitions.filter { !it.isUnpackedDir }
    }

    // Card 1: Pack Partitions state
    var selectedPackDirs by remember { mutableStateOf<Set<String>>(emptySet()) }
    var targetFsChoice by rememberSaveable { mutableStateOf(TargetFsChoice.KEEP) }
    var erofsCompression by rememberSaveable { mutableStateOf("lz4hc") }
    var erofsLevel by rememberSaveable { mutableIntStateOf(9) }
    var packOutputFormat by rememberSaveable { mutableStateOf("raw") }
    var patchMetadataEnabled by rememberSaveable(state.settings.selinuxPatch) {
        mutableStateOf(state.settings.selinuxPatch)
    }
    var removeSourceDir by rememberSaveable { mutableStateOf(false) }

    // Card 2: Super lpmake state
    var selectedSuperImgs by remember { mutableStateOf<Set<String>>(emptySet()) }
    var superGroupName by rememberSaveable { mutableStateOf("qti_dynamic_partitions") }
    var superSizeMibInput by rememberSaveable { mutableStateOf("0") }
    var superSlotMode by rememberSaveable { mutableStateOf("virtual_ab") }
    var superSparse by rememberSaveable { mutableStateOf(true) }
    var superReadonly by rememberSaveable { mutableStateOf(true) }

    // Card 3: Convert Images state
    var selectedConvertImgs by remember { mutableStateOf<Set<String>>(emptySet()) }
    var convertDstFormat by rememberSaveable { mutableStateOf("raw") }
    var convertBrotliQuality by rememberSaveable { mutableIntStateOf(4) }
    var convertZstdLevel by rememberSaveable { mutableIntStateOf(5) }
    var convertDeleteSource by rememberSaveable { mutableStateOf(false) }

    // Card 4: ROM ZIP state
    var zipHybridMode by rememberSaveable { mutableStateOf(false) }
    var zipDeviceCode by rememberSaveable { mutableStateOf("") }

    LaunchedEffect(unpackedDirs) {
        val valid = unpackedDirs.mapTo(hashSetOf()) { it.name }
        selectedPackDirs = selectedPackDirs.filterTo(linkedSetOf()) { it in valid }
    }
    LaunchedEffect(imagePartitions) {
        val valid = imagePartitions.mapTo(hashSetOf()) { it.fileName.ifBlank { it.name } }
        selectedSuperImgs = selectedSuperImgs.filterTo(linkedSetOf()) { it in valid }
        selectedConvertImgs = selectedConvertImgs.filterTo(linkedSetOf()) { it in valid }
    }

    val packCard: @Composable (Modifier) -> Unit = { mod ->
        PackPartitionsCard(
            unpackedDirs = unpackedDirs,
            selectedDirs = selectedPackDirs,
            onToggleDir = { name ->
                selectedPackDirs = if (name in selectedPackDirs) {
                    selectedPackDirs - name
                } else {
                    selectedPackDirs + name
                }
            },
            onSelectAll = { selectedPackDirs = unpackedDirs.mapTo(linkedSetOf()) { it.name } },
            onClearAll = { selectedPackDirs = emptySet() },
            targetFsChoice = targetFsChoice,
            onTargetFsChange = { targetFsChoice = it },
            erofsCompression = erofsCompression,
            onErofsCompressionChange = { erofsCompression = it },
            erofsLevel = erofsLevel,
            onErofsLevelChange = { erofsLevel = it },
            outputFormat = packOutputFormat,
            onOutputFormatChange = { packOutputFormat = it },
            patchMetadata = patchMetadataEnabled,
            onPatchMetadataChange = { patchMetadataEnabled = it },
            removeSourceDir = removeSourceDir,
            onRemoveSourceDirChange = { removeSourceDir = it },
            enabled = hasProject && !taskBusy,
            onPack = {
                val targetFs = targetFsChoice.fsValue
                actions.packPartitions(
                    PackRequestDto(
                        partitions = selectedPackDirs.toList(),
                        outputFormat = packOutputFormat,
                        fsConvert = targetFs != null,
                        targetFs = targetFs,
                        erofsCompression = erofsCompression,
                        erofsLevel = erofsLevel,
                        ext4Packer = "builtin",
                        patchFsConfig = patchMetadataEnabled,
                        patchFileContexts = patchMetadataEnabled,
                        removeSourceDir = removeSourceDir,
                    ),
                )
            },
            onPatchMetadataOnly = {
                actions.patchMetadata(
                    PatchMetadataRequestDto(
                        partitions = selectedPackDirs.toList(),
                        patchFsConfig = patchMetadataEnabled,
                        patchFileContexts = patchMetadataEnabled,
                    ),
                )
            },
            modifier = mod,
        )
    }

    val superCard: @Composable (Modifier) -> Unit = { mod ->
        SuperSynthesisCard(
            imagePartitions = imagePartitions,
            selectedImgs = selectedSuperImgs,
            onToggleImg = { spec ->
                selectedSuperImgs = if (spec in selectedSuperImgs) {
                    selectedSuperImgs - spec
                } else {
                    selectedSuperImgs + spec
                }
            },
            onSelectAll = {
                selectedSuperImgs = imagePartitions.mapTo(linkedSetOf()) { it.fileName.ifBlank { it.name } }
            },
            onClearAll = { selectedSuperImgs = emptySet() },
            groupName = superGroupName,
            onGroupNameChange = { superGroupName = it },
            sizeMibInput = superSizeMibInput,
            onSizeMibChange = { superSizeMibInput = it },
            slotMode = superSlotMode,
            onSlotModeChange = { superSlotMode = it },
            sparse = superSparse,
            onSparseChange = { superSparse = it },
            readonly = superReadonly,
            onReadonlyChange = { superReadonly = it },
            enabled = hasProject && !taskBusy,
            onSynthesize = {
                val sizeMib = superSizeMibInput.trim().toLongOrNull()?.coerceAtLeast(0L) ?: 0L
                val sizeBytes = sizeMib * 1024L * 1024L
                actions.packSuper(
                    PackSuperRequestDto(
                        partitions = selectedSuperImgs.toList(),
                        groupName = superGroupName.trim().ifEmpty { "qti_dynamic_partitions" },
                        superSizeBytes = sizeBytes,
                        slotMode = superSlotMode,
                        sparse = superSparse,
                        readonly = superReadonly,
                    ),
                )
            },
            modifier = mod,
        )
    }

    val convertCard: @Composable (Modifier) -> Unit = { mod ->
        ConvertImagesCard(
            imagePartitions = imagePartitions,
            selectedImgs = selectedConvertImgs,
            onToggleImg = { spec ->
                selectedConvertImgs = if (spec in selectedConvertImgs) {
                    selectedConvertImgs - spec
                } else {
                    selectedConvertImgs + spec
                }
            },
            onSelectAll = {
                selectedConvertImgs = imagePartitions.mapTo(linkedSetOf()) { it.fileName.ifBlank { it.name } }
            },
            onClearAll = { selectedConvertImgs = emptySet() },
            dstFormat = convertDstFormat,
            onDstFormatChange = { convertDstFormat = it },
            brotliQuality = convertBrotliQuality,
            onBrotliQualityChange = { convertBrotliQuality = it },
            zstdLevel = convertZstdLevel,
            onZstdLevelChange = { convertZstdLevel = it },
            deleteSource = convertDeleteSource,
            onDeleteSourceChange = { convertDeleteSource = it },
            enabled = hasProject && !taskBusy,
            onConvert = {
                actions.convertImages(
                    ConvertRequestDto(
                        files = selectedConvertImgs.toList(),
                        dstFormat = convertDstFormat,
                        brotliQuality = convertBrotliQuality,
                        zstdLevel = convertZstdLevel,
                        deleteSource = convertDeleteSource,
                    ),
                )
            },
            modifier = mod,
        )
    }

    val romZipCard: @Composable (Modifier) -> Unit = { mod ->
        RomZipCard(
            hybridMode = zipHybridMode,
            onHybridModeChange = { zipHybridMode = it },
            deviceCode = zipDeviceCode,
            onDeviceCodeChange = { zipDeviceCode = it },
            detectedDevice = state.projectDetail?.device?.device,
            enabled = hasProject && !taskBusy,
            onPackZip = {
                actions.packRomZip(
                    PackZipRequestDto(
                        hybridMode = zipHybridMode,
                        deviceCode = zipDeviceCode.trim().takeIf { it.isNotEmpty() },
                    ),
                )
            },
            modifier = mod,
        )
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
            if (!hasProject) {
                item(key = "packaging_no_project") {
                    KitchenGlassCard {
                        KitchenEmptyState(
                            icon = KitchenIcons.TabPackaging,
                            title = "请先在工作区选择项目",
                            subtitle = "",
                        )
                    }
                }
            }

            if (metrics.isWide) {
                item(key = "pack_and_super_row") {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(IntrinsicSize.Max),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        packCard(Modifier.weight(1f).fillMaxHeight())
                        superCard(Modifier.weight(1f).fillMaxHeight())
                    }
                }
                item(key = "convert_and_zip_row") {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(IntrinsicSize.Max),
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        convertCard(Modifier.weight(1f).fillMaxHeight())
                        romZipCard(Modifier.weight(1f).fillMaxHeight())
                    }
                }
            } else {
                item(key = "pack_partitions_card") { packCard(Modifier) }
                item(key = "super_synthesis_card") { superCard(Modifier) }
                item(key = "convert_images_card") { convertCard(Modifier) }
                item(key = "rom_zip_card") { romZipCard(Modifier) }
            }

            item(key = "export_center_header") {
                KitchenSectionTitle(
                    title = "成品导出",
                    trailing = {
                        Row(
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            KitchenPill(
                                text = "${state.outputFiles.size} 项",
                                tone = if (state.outputFiles.isNotEmpty()) BadgeTone.SUCCESS else BadgeTone.NEUTRAL,
                                mono = true,
                            )
                            KitchenButton(
                                text = "日志",
                                icon = KitchenIcons.Terminal,
                                style = ButtonStyle.SECONDARY,
                                compact = true,
                                onClick = onOpenLogDrawer,
                            )
                        }
                    },
                )
            }

            item(key = "export_center_card") {
                ExportCenterCard(
                    outputFiles = state.outputFiles,
                    onRequestExportFile = onRequestExportFile,
                    onShareFile = onShareFile,
                )
            }
        }
    }
}

@Composable
private fun PackPartitionsCard(
    unpackedDirs: List<PartitionEntryDto>,
    selectedDirs: Set<String>,
    onToggleDir: (String) -> Unit,
    onSelectAll: () -> Unit,
    onClearAll: () -> Unit,
    targetFsChoice: TargetFsChoice,
    onTargetFsChange: (TargetFsChoice) -> Unit,
    erofsCompression: String,
    onErofsCompressionChange: (String) -> Unit,
    erofsLevel: Int,
    onErofsLevelChange: (Int) -> Unit,
    outputFormat: String,
    onOutputFormatChange: (String) -> Unit,
    patchMetadata: Boolean,
    onPatchMetadataChange: (Boolean) -> Unit,
    removeSourceDir: Boolean,
    onRemoveSourceDirChange: (Boolean) -> Unit,
    enabled: Boolean,
    onPack: () -> Unit,
    onPatchMetadataOnly: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    KitchenGlassCard(modifier = modifier) {
        CardHeaderRow(
            icon = KitchenIcons.Pack,
            title = "分区打包",
            tone = BadgeTone.ACCENT,
            badgeText = if (selectedDirs.isNotEmpty()) "${selectedDirs.size} 项" else null,
        )

        Spacer(Modifier.height(12.dp))

        SelectionHeaderRow(
            label = "解包目录",
            hasItems = unpackedDirs.isNotEmpty(),
            hasSelection = selectedDirs.isNotEmpty(),
            onSelectAll = onSelectAll,
            onClearAll = onClearAll,
        )

        Spacer(Modifier.height(6.dp))

        if (unpackedDirs.isEmpty()) {
            KitchenInsetPanel(contentPadding = PaddingValues(11.dp)) {
                Text(
                    text = "无解包目录",
                    color = c.textMuted,
                    fontSize = 12.sp,
                )
            }
        } else {
            FadingHorizontalRow(spacing = 6.dp, fadeWidth = 18.dp) {
                unpackedDirs.forEach { part ->
                    SelectableChip(
                        label = part.name,
                        selected = part.name in selectedDirs,
                        mono = true,
                        onClick = { onToggleDir(part.name) },
                    )
                }
            }
        }

        Spacer(Modifier.height(12.dp))

        Text("文件系统", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(6.dp))
        KitchenSegmentedBar(
            options = TARGET_FS_OPTIONS,
            selected = targetFsChoice,
            onSelect = onTargetFsChange,
        )

        if (targetFsChoice == TargetFsChoice.EROFS) {
            Spacer(Modifier.height(10.dp))
            Text("压缩算法", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            Spacer(Modifier.height(6.dp))
            FadingHorizontalRow(spacing = 6.dp, fadeWidth = 16.dp) {
                EROFS_COMPRESSIONS.forEach { algo ->
                    SelectableChip(
                        label = algo,
                        selected = erofsCompression == algo,
                        mono = true,
                        onClick = { onErofsCompressionChange(algo) },
                    )
                }
            }
            if (erofsCompression != "none") {
                Spacer(Modifier.height(8.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("压缩级别", color = c.textMuted, fontSize = 12.sp)
                    Spacer(Modifier.weight(1f))
                    EROFS_LEVELS.forEach { lvl ->
                        SelectableChip(
                            label = "$lvl",
                            selected = erofsLevel == lvl,
                            mono = true,
                            onClick = { onErofsLevelChange(lvl) },
                        )
                    }
                }
            }
        }

        Spacer(Modifier.height(12.dp))
        Text("输出格式", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(6.dp))
        KitchenSegmentedBar(
            options = PACK_OUTPUT_FORMATS,
            selected = outputFormat,
            onSelect = onOutputFormatChange,
        )

        Spacer(Modifier.height(10.dp))
        KitchenHairline()
        KitchenSwitchRow(
            title = "自动修补权限与上下文",
            subtitle = "",
            checked = patchMetadata,
            onCheckedChange = onPatchMetadataChange,
            grouped = true,
        )
        KitchenHairline()
        KitchenSwitchRow(
            title = "打包后删除原目录",
            subtitle = "",
            checked = removeSourceDir,
            onCheckedChange = onRemoveSourceDirChange,
            grouped = true,
        )

        Spacer(Modifier.height(12.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            KitchenButton(
                text = "开始打包",
                icon = KitchenIcons.Pack,
                style = ButtonStyle.PRIMARY,
                enabled = enabled && selectedDirs.isNotEmpty(),
                modifier = Modifier.weight(1.1f),
                onClick = onPack,
            )
            KitchenButton(
                text = "修补配置",
                icon = KitchenIcons.Shield,
                style = ButtonStyle.SECONDARY,
                enabled = enabled && patchMetadata && selectedDirs.isNotEmpty(),
                modifier = Modifier.weight(1f),
                onClick = onPatchMetadataOnly,
            )
        }
    }
}

@Composable
private fun SuperSynthesisCard(
    imagePartitions: List<PartitionEntryDto>,
    selectedImgs: Set<String>,
    onToggleImg: (String) -> Unit,
    onSelectAll: () -> Unit,
    onClearAll: () -> Unit,
    groupName: String,
    onGroupNameChange: (String) -> Unit,
    sizeMibInput: String,
    onSizeMibChange: (String) -> Unit,
    slotMode: String,
    onSlotModeChange: (String) -> Unit,
    sparse: Boolean,
    onSparseChange: (Boolean) -> Unit,
    readonly: Boolean,
    onReadonlyChange: (Boolean) -> Unit,
    enabled: Boolean,
    onSynthesize: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    val parsedMib = sizeMibInput.trim().toLongOrNull()?.coerceAtLeast(0L) ?: 0L
    val sizePreview = if (parsedMib == 0L) {
        "自动对齐"
    } else {
        formatBytes(parsedMib * 1024L * 1024L)
    }

    KitchenGlassCard(modifier = modifier) {
        CardHeaderRow(
            icon = KitchenIcons.Super,
            title = "Super 合成",
            tone = BadgeTone.INFO,
            badgeText = if (selectedImgs.isNotEmpty()) "${selectedImgs.size} 项" else null,
        )

        Spacer(Modifier.height(12.dp))

        SelectionHeaderRow(
            label = "分区镜像",
            hasItems = imagePartitions.isNotEmpty(),
            hasSelection = selectedImgs.isNotEmpty(),
            onSelectAll = onSelectAll,
            onClearAll = onClearAll,
        )

        Spacer(Modifier.height(6.dp))

        if (imagePartitions.isEmpty()) {
            KitchenInsetPanel(contentPadding = PaddingValues(11.dp)) {
                Text(
                    text = "无可用镜像",
                    color = c.textMuted,
                    fontSize = 12.sp,
                )
            }
        } else {
            FadingHorizontalRow(spacing = 6.dp, fadeWidth = 18.dp) {
                imagePartitions.forEach { part ->
                    val spec = part.fileName.ifBlank { part.name }
                    SelectableChip(
                        label = part.name,
                        selected = spec in selectedImgs,
                        mono = true,
                        onClick = { onToggleImg(spec) },
                    )
                }
            }
        }

        Spacer(Modifier.height(12.dp))

        Text("分区组", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(6.dp))
        KitchenTextField(
            value = groupName,
            onValueChange = onGroupNameChange,
            placeholder = "qti_dynamic_partitions",
            mono = true,
            modifier = Modifier.fillMaxWidth(),
        )

        Spacer(Modifier.height(10.dp))

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("容量 (MiB)", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            Text(
                text = sizePreview,
                color = c.textMuted,
                fontSize = 11.sp,
                fontFamily = if (parsedMib > 0L) FontFamily.Monospace else FontFamily.Default,
            )
        }
        Spacer(Modifier.height(6.dp))
        KitchenTextField(
            value = sizeMibInput,
            onValueChange = onSizeMibChange,
            placeholder = "0 自动",
            mono = true,
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
            modifier = Modifier.fillMaxWidth(),
        )

        Spacer(Modifier.height(10.dp))
        Text("槽位", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(6.dp))
        KitchenSegmentedBar(
            options = SUPER_SLOT_MODES,
            selected = slotMode,
            onSelect = onSlotModeChange,
        )

        Spacer(Modifier.height(10.dp))
        KitchenHairline()
        KitchenSwitchRow(
            title = "输出 Sparse",
            subtitle = "",
            checked = sparse,
            onCheckedChange = onSparseChange,
            grouped = true,
        )
        KitchenHairline()
        KitchenSwitchRow(
            title = "只读分区",
            subtitle = "",
            checked = readonly,
            onCheckedChange = onReadonlyChange,
            grouped = true,
        )

        Spacer(Modifier.height(12.dp))

        KitchenButton(
            text = "合成 super.img",
            icon = KitchenIcons.Super,
            style = ButtonStyle.PRIMARY,
            enabled = enabled && selectedImgs.isNotEmpty(),
            modifier = Modifier.fillMaxWidth(),
            onClick = onSynthesize,
        )
    }
}

@Composable
private fun ConvertImagesCard(
    imagePartitions: List<PartitionEntryDto>,
    selectedImgs: Set<String>,
    onToggleImg: (String) -> Unit,
    onSelectAll: () -> Unit,
    onClearAll: () -> Unit,
    dstFormat: String,
    onDstFormatChange: (String) -> Unit,
    brotliQuality: Int,
    onBrotliQualityChange: (Int) -> Unit,
    zstdLevel: Int,
    onZstdLevelChange: (Int) -> Unit,
    deleteSource: Boolean,
    onDeleteSourceChange: (Boolean) -> Unit,
    enabled: Boolean,
    onConvert: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    KitchenGlassCard(modifier = modifier) {
        CardHeaderRow(
            icon = KitchenIcons.Convert,
            title = "格式转换",
            tone = BadgeTone.WARNING,
            badgeText = if (selectedImgs.isNotEmpty()) "${selectedImgs.size} 项" else null,
        )

        Spacer(Modifier.height(12.dp))

        SelectionHeaderRow(
            label = "源镜像",
            hasItems = imagePartitions.isNotEmpty(),
            hasSelection = selectedImgs.isNotEmpty(),
            onSelectAll = onSelectAll,
            onClearAll = onClearAll,
        )

        Spacer(Modifier.height(6.dp))

        if (imagePartitions.isEmpty()) {
            KitchenInsetPanel(contentPadding = PaddingValues(11.dp)) {
                Text(
                    text = "无可用镜像",
                    color = c.textMuted,
                    fontSize = 12.sp,
                )
            }
        } else {
            FadingHorizontalRow(spacing = 6.dp, fadeWidth = 18.dp) {
                imagePartitions.forEach { part ->
                    val spec = part.fileName.ifBlank { part.name }
                    SelectableChip(
                        label = spec,
                        selected = spec in selectedImgs,
                        mono = true,
                        onClick = { onToggleImg(spec) },
                    )
                }
            }
        }

        Spacer(Modifier.height(12.dp))
        Text("目标格式", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(6.dp))
        KitchenSegmentedBar(
            options = CONVERT_DST_FORMATS,
            selected = dstFormat,
            onSelect = onDstFormatChange,
        )

        if (dstFormat == "br") {
            Spacer(Modifier.height(10.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Brotli 等级", color = c.textMuted, fontSize = 12.sp)
                Spacer(Modifier.weight(1f))
                BROTLI_QUALITIES.forEach { q ->
                    SelectableChip(
                        label = "$q",
                        selected = brotliQuality == q,
                        mono = true,
                        onClick = { onBrotliQualityChange(q) },
                    )
                }
            }
        } else if (dstFormat == "zstd") {
            Spacer(Modifier.height(10.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Zstd 等级", color = c.textMuted, fontSize = 12.sp)
                Spacer(Modifier.weight(1f))
                ZSTD_LEVELS.forEach { lvl ->
                    SelectableChip(
                        label = "$lvl",
                        selected = zstdLevel == lvl,
                        mono = true,
                        onClick = { onZstdLevelChange(lvl) },
                    )
                }
            }
        }

        Spacer(Modifier.height(10.dp))
        KitchenHairline()
        KitchenSwitchRow(
            title = "转换后删除源文件",
            subtitle = "",
            checked = deleteSource,
            onCheckedChange = onDeleteSourceChange,
            grouped = true,
        )

        Spacer(Modifier.height(12.dp))

        KitchenButton(
            text = "开始转换",
            icon = KitchenIcons.Convert,
            style = ButtonStyle.PRIMARY,
            enabled = enabled && selectedImgs.isNotEmpty(),
            modifier = Modifier.fillMaxWidth(),
            onClick = onConvert,
        )
    }
}

@Composable
private fun RomZipCard(
    hybridMode: Boolean,
    onHybridModeChange: (Boolean) -> Unit,
    deviceCode: String,
    onDeviceCodeChange: (String) -> Unit,
    detectedDevice: String?,
    enabled: Boolean,
    onPackZip: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val c = LocalKitchenColors.current
    KitchenGlassCard(modifier = modifier) {
        CardHeaderRow(
            icon = KitchenIcons.Zip,
            title = "卡刷包 ZIP",
            tone = BadgeTone.SUCCESS,
            badgeText = null,
        )

        Spacer(Modifier.height(10.dp))
        KitchenSwitchRow(
            title = "Hybrid Zstd",
            subtitle = "分块流式",
            checked = hybridMode,
            onCheckedChange = onHybridModeChange,
            grouped = true,
        )
        KitchenHairline(modifier = Modifier.padding(vertical = 8.dp))

        Text("设备代号", color = c.textMuted, fontSize = 12.sp, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(6.dp))
        KitchenTextField(
            value = deviceCode,
            onValueChange = onDeviceCodeChange,
            placeholder = detectedDevice?.takeIf { it.isNotBlank() } ?: "自动推断",
            mono = true,
            modifier = Modifier.fillMaxWidth(),
        )

        Spacer(Modifier.height(14.dp))

        KitchenButton(
            text = "封装 ZIP",
            icon = KitchenIcons.Zip,
            style = ButtonStyle.PRIMARY,
            enabled = enabled,
            modifier = Modifier.fillMaxWidth(),
            onClick = onPackZip,
        )
    }
}

@Composable
private fun ExportCenterCard(
    outputFiles: List<OutputFileEntryDto>,
    onRequestExportFile: (absPath: String, suggestedName: String) -> Unit,
    onShareFile: (absPath: String) -> Unit,
) {
    val c = LocalKitchenColors.current
    KitchenGlassCard {
        if (outputFiles.isEmpty()) {
            KitchenEmptyState(
                icon = KitchenIcons.Export,
                title = "暂无成品",
                subtitle = "",
            )
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                outputFiles.forEachIndexed { idx, file ->
                    if (idx > 0) {
                        KitchenHairline()
                    }
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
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
                                    text = file.name,
                                    color = c.text,
                                    fontSize = 14.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    fontFamily = FontFamily.Monospace,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = file.relPath,
                                    color = c.textMuted,
                                    fontSize = 11.5.sp,
                                    fontFamily = FontFamily.Monospace,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                            KitchenPill(
                                text = formatBytes(file.sizeBytes),
                                tone = BadgeTone.NEUTRAL,
                                mono = true,
                            )
                        }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            KitchenButton(
                                text = "导出",
                                icon = KitchenIcons.Export,
                                style = ButtonStyle.PRIMARY,
                                compact = true,
                                modifier = Modifier.weight(1.2f),
                                onClick = { onRequestExportFile(file.absPath, file.name) },
                            )
                            KitchenButton(
                                text = "分享",
                                icon = KitchenIcons.Share,
                                style = ButtonStyle.SECONDARY,
                                compact = true,
                                modifier = Modifier.weight(0.8f),
                                onClick = { onShareFile(file.absPath) },
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun CardHeaderRow(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    title: String,
    tone: BadgeTone,
    badgeText: String?,
    subtitle: String = "",
) {
    val c = LocalKitchenColors.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        KitchenTonalIconTile(icon = icon, size = 36.dp, tone = tone)
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(1.dp),
        ) {
            Text(
                text = title,
                color = c.text,
                fontSize = 15.sp,
                fontWeight = FontWeight.SemiBold,
            )
            if (subtitle.isNotBlank()) {
                Text(
                    text = subtitle,
                    color = c.textMuted,
                    fontSize = 11.5.sp,
                    lineHeight = 16.sp,
                )
            }
        }
        if (!badgeText.isNullOrBlank()) {
            KitchenPill(text = badgeText, tone = tone, mono = true)
        }
    }
}

@Composable
private fun SelectionHeaderRow(
    label: String,
    hasItems: Boolean,
    hasSelection: Boolean,
    onSelectAll: () -> Unit,
    onClearAll: () -> Unit,
) {
    val c = LocalKitchenColors.current
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            color = c.textMuted,
            fontSize = 12.sp,
            fontWeight = FontWeight.Medium,
        )
        if (hasItems) {
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    text = "全选",
                    color = c.accent,
                    fontSize = 12.sp,
                    fontWeight = FontWeight.Medium,
                    modifier = Modifier.clickable(onClick = onSelectAll),
                )
                if (hasSelection) {
                    Text(
                        text = "清空",
                        color = c.textMuted,
                        fontSize = 12.sp,
                        fontWeight = FontWeight.Medium,
                        modifier = Modifier.clickable(onClick = onClearAll),
                    )
                }
            }
        }
    }
}

@Composable
private fun SelectableChip(
    label: String,
    selected: Boolean,
    mono: Boolean = false,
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
