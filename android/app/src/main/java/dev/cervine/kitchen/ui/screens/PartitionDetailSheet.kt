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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.cervine.kitchen.data.DetailSectionDto
import dev.cervine.kitchen.data.KitchenActions
import dev.cervine.kitchen.data.PartitionDetailsDto
import dev.cervine.kitchen.data.PartitionEntryDto
import dev.cervine.kitchen.data.UnpackRequestDto
import dev.cervine.kitchen.ui.components.BadgeTone
import dev.cervine.kitchen.ui.components.ButtonStyle
import dev.cervine.kitchen.ui.components.FadingHorizontalRow
import dev.cervine.kitchen.ui.components.KitchenButton
import dev.cervine.kitchen.ui.components.KitchenFormatPill
import dev.cervine.kitchen.ui.components.KitchenHairline
import dev.cervine.kitchen.ui.components.KitchenIcons
import dev.cervine.kitchen.ui.components.KitchenPill
import dev.cervine.kitchen.ui.components.formatBytes
import dev.cervine.kitchen.ui.effects.KitchenInsetPanel
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.theme.LocalKitchenColors
import top.yukonga.miuix.kmp.extra.WindowBottomSheet

@Composable
fun PartitionDetailSheet(
    partition: PartitionEntryDto?,
    activeProject: String?,
    taskBusy: Boolean,
    actions: KitchenActions,
    onBrowsePartition: (PartitionEntryDto) -> Unit,
    onExportImage: (absPath: String, suggestedName: String) -> Unit,
    onRequestDelete: (PartitionEntryDto) -> Unit,
    onCopyText: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val c = LocalKitchenColors.current
    var lastPartition by remember { mutableStateOf<PartitionEntryDto?>(null) }
    if (partition != null) {
        lastPartition = partition
    }
    val active = partition ?: lastPartition

    var loading by remember { mutableStateOf(false) }
    var errorMessage by remember { mutableStateOf<String?>(null) }
    var details by remember { mutableStateOf<PartitionDetailsDto?>(null) }
    var reloadNonce by remember { mutableIntStateOf(0) }

    LaunchedEffect(partition?.entrySpec, partition?.inOutput, activeProject, reloadNonce) {
        val target = partition ?: return@LaunchedEffect
        val project = activeProject ?: return@LaunchedEffect
        loading = true
        errorMessage = null
        details = null
        actions.inspectPartitionEntryDetails(project, target.entrySpec, target.inOutput)
            .onSuccess { result ->
                details = result
                loading = false
            }
            .onFailure { err ->
                errorMessage = err.message ?: "读取详情失败"
                loading = false
            }
    }

    WindowBottomSheet(
        show = partition != null,
        title = active?.let { "分区 ${it.entrySpec}" } ?: "分区详情",
        onDismissRequest = onDismiss,
    ) {
        if (active == null) return@WindowBottomSheet
        val displayFormat = details?.format?.takeIf { it.isNotBlank() } ?: active.format
        val displaySize = details?.sizeBytes?.takeIf { it > 0L } ?: active.sizeBytes

        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(bottom = 18.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            KitchenInsetPanel(contentPadding = PaddingValues(14.dp)) {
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
                            text = active.name,
                            color = c.text,
                            fontSize = 16.sp,
                            fontWeight = FontWeight.SemiBold,
                            fontFamily = FontFamily.Monospace,
                        )
                        if (active.fileName.isNotBlank() && active.fileName != active.name) {
                            Text(
                                text = active.fileName,
                                color = c.textMuted,
                                fontSize = 12.sp,
                                fontFamily = FontFamily.Monospace,
                            )
                        }
                    }
                    KitchenFormatPill(format = displayFormat)
                }
                Spacer(Modifier.height(10.dp))
                FadingHorizontalRow(spacing = 6.dp, fadeWidth = 16.dp) {
                    KitchenPill(
                        text = if (active.isUnpackedDir) "已解包" else "镜像",
                        tone = if (active.isUnpackedDir) BadgeTone.SUCCESS else BadgeTone.INFO,
                    )
                    KitchenPill(
                        text = formatBytes(displaySize),
                        tone = BadgeTone.NEUTRAL,
                        mono = true,
                    )
                    if (active.hasFsConfig) {
                        KitchenPill(text = "fs_config", tone = BadgeTone.ACCENT, mono = true)
                    }
                    if (active.hasFileContexts) {
                        KitchenPill(text = "contexts", tone = BadgeTone.ACCENT, mono = true)
                    }
                    KitchenPill(
                        text = active.stageLabel,
                        tone = when (active.resolvedStage) {
                            "source" -> BadgeTone.WARNING
                            "output" -> BadgeTone.INFO
                            "unpacked" -> BadgeTone.SUCCESS
                            else -> BadgeTone.NEUTRAL
                        },
                        mono = active.stageLabel.endsWith("/"),
                    )
                    if (!active.fsTypeHint.isNullOrBlank()) {
                        KitchenPill(text = active.fsTypeHint.uppercase(), tone = BadgeTone.NEUTRAL, mono = true)
                    }
                }
                if (active.path.isNotBlank()) {
                    Spacer(Modifier.height(10.dp))
                    KitchenHairline()
                    Spacer(Modifier.height(6.dp))
                    DetailRowItem(
                        key = "绝对路径（点击复制）",
                        value = active.path,
                        onCopy = onCopyText,
                    )
                }
            }

            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    if (!active.isUnpackedDir) {
                        KitchenButton(
                            text = "解包",
                            icon = KitchenIcons.Unpack,
                            style = ButtonStyle.PRIMARY,
                            enabled = !taskBusy,
                            compact = true,
                            modifier = Modifier.weight(1f),
                            onClick = {
                                val targetSpec = active.entrySpec
                                onDismiss()
                                actions.unpackPartitions(
                                    UnpackRequestDto(partitions = listOf(targetSpec)),
                                )
                            },
                        )
                    } else {
                        KitchenButton(
                            text = "浏览",
                            icon = KitchenIcons.Folder,
                            style = ButtonStyle.PRIMARY,
                            compact = true,
                            modifier = Modifier.weight(1f),
                            onClick = { onBrowsePartition(active) },
                        )
                    }

                    if (!active.isUnpackedDir && active.path.isNotBlank()) {
                        KitchenButton(
                            text = "导出",
                            icon = KitchenIcons.Export,
                            style = ButtonStyle.SECONDARY,
                            compact = true,
                            modifier = Modifier.weight(1f),
                            onClick = {
                                val suggested = active.fileName.ifBlank { "${active.name}.img" }
                                onExportImage(active.path, suggested)
                            },
                        )
                    }

                    KitchenButton(
                        text = "删除",
                        icon = KitchenIcons.Trash,
                        style = ButtonStyle.DANGER,
                        enabled = !taskBusy,
                        compact = true,
                        modifier = Modifier.weight(1f),
                        onClick = { onRequestDelete(active) },
                    )
                }
                if (!active.isUnpackedDir && active.isContainer) {
                    KitchenButton(
                        text = "解包并删除源容器（释放空间）",
                        icon = KitchenIcons.Unpack,
                        style = ButtonStyle.SECONDARY,
                        enabled = !taskBusy,
                        compact = true,
                        modifier = Modifier.fillMaxWidth(),
                        onClick = {
                            val targetSpec = active.entrySpec
                            onDismiss()
                            actions.unpackPartitions(
                                UnpackRequestDto(
                                    partitions = listOf(targetSpec),
                                    deleteSource = true,
                                ),
                            )
                        },
                    )
                }
            }

            if (loading) {
                KitchenInsetPanel(contentPadding = PaddingValues(14.dp)) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        KitchenPill(text = "解析中", tone = BadgeTone.ACCENT)
                        Text(
                            text = "正在探测元数据...",
                            color = c.textSecondary,
                            fontSize = 12.5.sp,
                        )
                    }
                }
            } else if (!errorMessage.isNullOrBlank()) {
                KitchenInsetPanel(
                    fillColor = c.dangerSoft,
                    borderColor = c.dangerBorder,
                    contentPadding = PaddingValues(14.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Column(
                            modifier = Modifier.weight(1f).padding(end = 8.dp),
                            verticalArrangement = Arrangement.spacedBy(3.dp),
                        ) {
                            Text(
                                text = "探测失败",
                                color = c.dangerText,
                                fontSize = 13.5.sp,
                                fontWeight = FontWeight.SemiBold,
                            )
                            Text(
                                text = errorMessage.orEmpty(),
                                color = c.textSecondary,
                                fontSize = 12.sp,
                                lineHeight = 17.sp,
                            )
                        }
                        KitchenButton(
                            text = "重试",
                            icon = KitchenIcons.Refresh,
                            style = ButtonStyle.SECONDARY,
                            compact = true,
                            onClick = { reloadNonce++ },
                        )
                    }
                }
            } else {
                val sections = details?.sections.orEmpty()
                if (sections.isEmpty()) {
                    KitchenInsetPanel(contentPadding = PaddingValues(14.dp)) {
                        DetailRowItem(
                            key = "路径",
                            value = active.path.ifBlank { "--" },
                            onCopy = onCopyText,
                        )
                        KitchenHairline(modifier = Modifier.padding(vertical = 8.dp))
                        DetailRowItem(
                            key = "大小",
                            value = "$displaySize B (${formatBytes(displaySize)})",
                            onCopy = onCopyText,
                        )
                    }
                } else {
                    sections.forEach { section ->
                        PartitionDetailSectionBlock(
                            section = section,
                            onCopyText = onCopyText,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun PartitionDetailSectionBlock(
    section: DetailSectionDto,
    onCopyText: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = section.title,
            color = c.textMuted,
            fontSize = 12.5.sp,
            fontWeight = FontWeight.Medium,
            modifier = Modifier.padding(horizontal = 4.dp),
        )
        KitchenInsetPanel(contentPadding = PaddingValues(horizontal = 12.dp, vertical = 8.dp)) {
            section.rows.forEachIndexed { idx, row ->
                if (idx > 0) {
                    KitchenHairline(modifier = Modifier.padding(vertical = 6.dp))
                }
                DetailRowItem(
                    key = row.key,
                    value = row.value,
                    onCopy = onCopyText,
                )
            }
        }
    }
}

@Composable
private fun DetailRowItem(
    key: String,
    value: String,
    onCopy: (String) -> Unit,
) {
    val c = LocalKitchenColors.current
    val copyable = value.isNotBlank() && value != "--"
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(KitchenInsetShape)
            .then(
                if (copyable) {
                    Modifier.clickable { onCopy(value) }
                } else {
                    Modifier
                },
            )
            .padding(vertical = 4.dp, horizontal = 2.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.Top,
    ) {
        Column(
            modifier = Modifier.weight(1f).padding(end = 8.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = key,
                color = c.textMuted,
                fontSize = 11.5.sp,
                lineHeight = 15.sp,
            )
            Text(
                text = value.ifBlank { "--" },
                color = c.text,
                fontSize = 12.5.sp,
                lineHeight = 18.sp,
                fontWeight = FontWeight.Medium,
                fontFamily = FontFamily.Monospace,
            )
        }
        if (copyable) {
            Box(
                modifier = Modifier.padding(top = 4.dp),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = KitchenIcons.Copy,
                    contentDescription = "复制",
                    tint = c.textMuted,
                    modifier = Modifier.size(14.dp),
                )
            }
        }
    }
}
