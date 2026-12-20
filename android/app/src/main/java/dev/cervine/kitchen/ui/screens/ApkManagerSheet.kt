package dev.cervine.kitchen.ui.screens

import android.graphics.BitmapFactory
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.data.ApkItemDto
import dev.cervine.kitchen.data.KitchenActions
import dev.cervine.kitchen.data.KitchenUiState
import dev.cervine.kitchen.ui.components.BadgeTone
import dev.cervine.kitchen.ui.components.ButtonStyle
import dev.cervine.kitchen.ui.components.FadingHorizontalRow
import dev.cervine.kitchen.ui.components.KitchenButton
import dev.cervine.kitchen.ui.components.KitchenConfirmDialog
import dev.cervine.kitchen.ui.components.KitchenEmptyState
import dev.cervine.kitchen.ui.components.KitchenHairline
import dev.cervine.kitchen.ui.components.KitchenIcons
import dev.cervine.kitchen.ui.components.KitchenPill
import dev.cervine.kitchen.ui.components.KitchenSwitchRow
import dev.cervine.kitchen.ui.components.KitchenTextField
import dev.cervine.kitchen.ui.components.KitchenTonalIconTile
import dev.cervine.kitchen.ui.components.formatBytes
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import dev.cervine.kitchen.ui.theme.LocalKitchenColors
import top.yukonga.miuix.kmp.extra.WindowBottomSheet

private fun decodeDataUrlImageBitmap(dataUrl: String?): ImageBitmap? {
    if (dataUrl.isNullOrBlank()) return null
    val comma = dataUrl.indexOf(',')
    val payload = if (comma >= 0) dataUrl.substring(comma + 1) else dataUrl
    if (payload.isBlank()) return null
    return runCatching {
        val bytes = Base64.decode(payload, Base64.DEFAULT)
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size)?.asImageBitmap()
    }.getOrNull()
}

@Composable
fun ApkManagerSheet(
    show: Boolean,
    state: KitchenUiState,
    actions: KitchenActions,
    onDismiss: () -> Unit,
) {
    val c = LocalKitchenColors.current
    var query by remember { mutableStateOf("") }
    var partitionFilter by remember { mutableStateOf<String?>(null) }
    var selectedPaths by remember { mutableStateOf<Set<String>>(emptySet()) }
    var backupBeforeRemove by remember { mutableStateOf(true) }
    var pendingRemovePaths by remember { mutableStateOf<List<String>?>(null) }
    var lastRemovePaths by remember { mutableStateOf<List<String>>(emptyList()) }
    if (pendingRemovePaths != null) {
        lastRemovePaths = pendingRemovePaths.orEmpty()
    }

    LaunchedEffect(state.apks) {
        val valid = state.apks.mapTo(hashSetOf()) { it.relPath }
        selectedPaths = selectedPaths.filterTo(linkedSetOf()) { it in valid }
    }

    val partitions = remember(state.apks) {
        state.apks.map { it.partition }.filter { it.isNotBlank() }.distinct().sorted()
    }

    val filtered = remember(state.apks, query, partitionFilter) {
        val needle = query.trim().lowercase()
        state.apks.filter { item ->
            val partOk = partitionFilter == null || item.partition.equals(partitionFilter, ignoreCase = true)
            val queryOk = needle.isEmpty() ||
                item.label.lowercase().contains(needle) ||
                item.packageName.lowercase().contains(needle) ||
                item.partition.lowercase().contains(needle) ||
                item.relPath.lowercase().contains(needle)
            partOk && queryOk
        }
    }

    val busy = state.apkScanning || state.activeTask.running

    WindowBottomSheet(
        show = show,
        title = "APK 精简",
        onDismissRequest = onDismiss,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(bottom = 16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                KitchenButton(
                    text = if (state.apkScanning) "扫描中" else "扫描 APK",
                    icon = KitchenIcons.Search,
                    style = ButtonStyle.PRIMARY,
                    compact = true,
                    enabled = !busy && !state.activeProject.isNullOrBlank(),
                    onClick = { actions.scanApks() },
                )
                KitchenPill(
                    text = "备份 ${state.apkBackupCount}",
                    tone = if (state.apkBackupCount > 0) BadgeTone.ACCENT else BadgeTone.NEUTRAL,
                )
                Spacer(Modifier.weight(1f))
                if (selectedPaths.isNotEmpty()) {
                    KitchenPill(
                        text = "已选 ${selectedPaths.size}",
                        tone = BadgeTone.WARNING,
                        mono = true,
                    )
                }
            }

            KitchenTextField(
                value = query,
                onValueChange = { query = it },
                placeholder = "搜索应用名、包名或分区",
                leadingIcon = KitchenIcons.Search,
                modifier = Modifier.fillMaxWidth(),
            )

            if (partitions.isNotEmpty()) {
                FadingHorizontalRow(spacing = 6.dp, fadeWidth = 18.dp) {
                    ApkFilterChip(
                        label = "全部 (${state.apks.size})",
                        selected = partitionFilter == null,
                        onClick = { partitionFilter = null },
                    )
                    partitions.forEach { part ->
                        ApkFilterChip(
                            label = part,
                            selected = partitionFilter == part,
                            onClick = {
                                partitionFilter = if (partitionFilter == part) null else part
                            },
                        )
                    }
                }
            }

            if (filtered.isNotEmpty()) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "共 ${filtered.size} 项",
                        color = c.textMuted,
                        fontSize = 12.sp,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text(
                            text = "全选",
                            color = c.accent,
                            fontSize = 12.sp,
                            fontWeight = FontWeight.Medium,
                            modifier = Modifier.clickable {
                                selectedPaths = selectedPaths + filtered.map { it.relPath }
                            },
                        )
                        if (selectedPaths.isNotEmpty()) {
                            Text(
                                text = "清空",
                                color = c.textMuted,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.Medium,
                                modifier = Modifier.clickable { selectedPaths = emptySet() },
                            )
                        }
                    }
                }
            }

            if (state.apks.isEmpty()) {
                KitchenEmptyState(
                    icon = KitchenIcons.Apk,
                    title = if (state.apkScanning) "扫描中" else "尚未扫描",
                    subtitle = if (state.apkScanning) "" else "点击“扫描 APK”读取已解包分区应用",
                )
            } else if (filtered.isEmpty()) {
                KitchenEmptyState(
                    icon = KitchenIcons.Search,
                    title = "无匹配应用",
                    subtitle = "",
                )
            } else {
                LazyColumn(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(max = 310.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    items(filtered, key = { it.id.ifBlank { it.relPath } }) { item ->
                        val checked = item.relPath in selectedPaths
                        ApkItemRow(
                            item = item,
                            checked = checked,
                            onToggle = {
                                selectedPaths = if (checked) {
                                    selectedPaths - item.relPath
                                } else {
                                    selectedPaths + item.relPath
                                }
                            },
                        )
                    }
                }
            }

            KitchenHairline()

            KitchenSwitchRow(
                title = "移除前备份",
                subtitle = "",
                checked = backupBeforeRemove,
                onCheckedChange = { backupBeforeRemove = it },
                grouped = true,
            )

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                KitchenButton(
                    text = if (backupBeforeRemove) "备份并移除" else "彻底移除",
                    icon = KitchenIcons.Trash,
                    style = ButtonStyle.DANGER,
                    compact = true,
                    enabled = selectedPaths.isNotEmpty() && !busy,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        val list = selectedPaths.toList()
                        if (backupBeforeRemove) {
                            actions.removeApks(list, backup = true)
                            selectedPaths = emptySet()
                        } else {
                            pendingRemovePaths = list
                        }
                    },
                )
                KitchenButton(
                    text = "恢复备份",
                    icon = KitchenIcons.Restore,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    enabled = state.apkBackupCount > 0 && !busy,
                    modifier = Modifier.weight(1f),
                    onClick = { actions.restoreApks(null) },
                )
            }
        }
    }

    val confirmCount = (pendingRemovePaths ?: lastRemovePaths).size
    KitchenConfirmDialog(
        show = pendingRemovePaths != null,
        title = "彻底移除 APK",
        message = "直接删除所选 $confirmCount 个 APK 且不备份？不可恢复。",
        confirmText = "移除",
        danger = true,
        onConfirm = {
            val targets = pendingRemovePaths ?: lastRemovePaths
            pendingRemovePaths = null
            if (targets.isNotEmpty()) {
                actions.removeApks(targets, backup = false)
                selectedPaths = emptySet()
            }
        },
        onDismiss = { pendingRemovePaths = null },
    )
}

@Composable
private fun ApkFilterChip(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val c = LocalKitchenColors.current
    val shape = RoundedRectangle(10.dp)
    Box(
        modifier = Modifier
            .clip(shape)
            .background(if (selected) c.accentSoft else c.insetFill, shape)
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 5.dp),
    ) {
        Text(
            text = label,
            color = if (selected) c.accent else c.textSecondary,
            fontSize = 11.5.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
            maxLines = 1,
            softWrap = false,
        )
    }
}

@Composable
private fun ApkItemRow(
    item: ApkItemDto,
    checked: Boolean,
    onToggle: () -> Unit,
) {
    val c = LocalKitchenColors.current
    val iconBitmap = remember(item.id, item.iconDataUrl) {
        decodeDataUrlImageBitmap(item.iconDataUrl)
    }
    val checkShape = RoundedRectangle(7.dp)
    val rowBg = if (checked) c.accentSoft else c.insetFill

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(KitchenInsetShape)
            .background(rowBg, KitchenInsetShape)
            .clickable(onClick = onToggle)
            .padding(horizontal = 10.dp, vertical = 9.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(20.dp)
                .clip(checkShape)
                .background(if (checked) c.cta else c.surfaceStrong, checkShape)
                .kitchenClippedBorder(0.8.dp, if (checked) c.cta else c.borderStrong, checkShape),
            contentAlignment = Alignment.Center,
        ) {
            if (checked) {
                Icon(
                    imageVector = KitchenIcons.Check,
                    contentDescription = null,
                    tint = c.accentFg,
                    modifier = Modifier.size(13.dp),
                )
            }
        }

        if (iconBitmap != null) {
            Image(
                bitmap = iconBitmap,
                contentDescription = item.label.ifBlank { item.packageName },
                contentScale = ContentScale.Crop,
                modifier = Modifier
                    .size(36.dp)
                    .clip(RoundedRectangle(10.dp)),
            )
        } else {
            KitchenTonalIconTile(
                icon = KitchenIcons.Apk,
                size = 36.dp,
                tone = BadgeTone.NEUTRAL,
            )
        }

        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = item.label.ifBlank { item.packageName.ifBlank { item.relPath.substringAfterLast('/') } },
                    color = c.text,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f).padding(end = 6.dp),
                )
                Text(
                    text = formatBytes(item.sizeBytes),
                    color = c.textMuted,
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 1,
                )
            }
            if (item.packageName.isNotBlank()) {
                Text(
                    text = item.packageName,
                    color = c.textSecondary,
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Row(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (item.partition.isNotBlank()) {
                    KitchenPill(text = item.partition, tone = BadgeTone.INFO, mono = true)
                }
                if (item.versionName.isNotBlank()) {
                    Text(
                        text = "v${item.versionName}",
                        color = c.textMuted,
                        fontSize = 10.5.sp,
                        fontFamily = FontFamily.Monospace,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}
