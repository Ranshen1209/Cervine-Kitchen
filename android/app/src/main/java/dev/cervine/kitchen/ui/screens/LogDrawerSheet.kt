package dev.cervine.kitchen.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.data.ActiveTaskState
import dev.cervine.kitchen.data.KitchenLogEntry
import dev.cervine.kitchen.ui.components.BadgeTone
import dev.cervine.kitchen.ui.components.ButtonStyle
import dev.cervine.kitchen.ui.components.FadingHorizontalRow
import dev.cervine.kitchen.ui.components.KitchenButton
import dev.cervine.kitchen.ui.components.KitchenEmptyState
import dev.cervine.kitchen.ui.components.KitchenHairline
import dev.cervine.kitchen.ui.components.KitchenIcons
import dev.cervine.kitchen.ui.components.KitchenPill
import dev.cervine.kitchen.ui.components.KitchenProgressBanner
import dev.cervine.kitchen.ui.effects.KitchenInsetPanel
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import dev.cervine.kitchen.ui.theme.LocalKitchenColors
import top.yukonga.miuix.kmp.extra.WindowBottomSheet

private enum class LogFilter(val label: String) {
    ALL("全部"),
    INFO("信息"),
    WARN("警告"),
    ERROR("错误"),
}

/**
 * Miuix [WindowBottomSheet] displaying active task status / cancel controls,
 * level filter chips, monospace log stream, copy-all, and clear actions.
 * Always driven by dynamic [show] state (never hardcoded true).
 */
@Composable
fun LogDrawerSheet(
    show: Boolean,
    activeTask: ActiveTaskState,
    logs: List<KitchenLogEntry>,
    onCancelTask: () -> Unit,
    onClearLogs: () -> Unit,
    onCopyAll: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    val c = LocalKitchenColors.current
    var filter by remember { mutableStateOf(LogFilter.ALL) }
    val filteredLogs = remember(logs, filter) {
        when (filter) {
            LogFilter.ALL -> logs
            LogFilter.INFO -> logs.filter { it.level == "info" || it.level == "debug" }
            LogFilter.WARN -> logs.filter { it.level == "warn" }
            LogFilter.ERROR -> logs.filter { it.level == "error" }
        }
    }
    val listState = rememberLazyListState()

    LaunchedEffect(show, filteredLogs.size) {
        if (show && filteredLogs.isNotEmpty()) {
            listState.scrollToItem(filteredLogs.lastIndex)
        }
    }

    WindowBottomSheet(
        show = show,
        title = "运行日志",
        onDismissRequest = onDismiss,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(bottom = 18.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (activeTask.running) {
                KitchenProgressBanner(
                    title = activeTask.title.ifBlank { "任务运行中" },
                    detail = activeTask.message,
                    progress = activeTask.progressPct?.let { it / 100f },
                    stageLabel = if (activeTask.canceling) "取消中" else activeTask.stage,
                    onCancel = if (activeTask.canceling || activeTask.finishing) null else onCancelTask,
                )
            } else if (!activeTask.lastError.isNullOrBlank()) {
                KitchenInsetPanel(
                    fillColor = c.dangerSoft,
                    borderColor = c.dangerBorder,
                    contentPadding = PaddingValues(12.dp),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text(
                            text = activeTask.title.ifBlank { "任务失败" },
                            color = c.dangerText,
                            fontSize = 13.sp,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f),
                        )
                        KitchenPill(text = "失败", tone = BadgeTone.DANGER)
                    }
                    Text(
                        text = activeTask.lastError,
                        color = c.dangerText,
                        fontSize = 12.sp,
                        fontFamily = FontFamily.Monospace,
                        lineHeight = 17.sp,
                        modifier = Modifier.padding(top = 4.dp),
                    )
                }
            }

            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                FadingHorizontalRow(
                    spacing = 6.dp,
                    fadeWidth = 18.dp,
                    modifier = Modifier.weight(1f),
                ) {
                    LogFilter.entries.forEach { item ->
                        val active = filter == item
                        val count = when (item) {
                            LogFilter.ALL -> logs.size
                            LogFilter.INFO -> logs.count { it.level == "info" || it.level == "debug" }
                            LogFilter.WARN -> logs.count { it.level == "warn" }
                            LogFilter.ERROR -> logs.count { it.level == "error" }
                        }
                        val chipBg = when {
                            item == LogFilter.ERROR && active -> c.dangerSoft
                            item == LogFilter.WARN && active -> c.warningSoft
                            active -> c.accentSoft
                            else -> c.insetFill
                        }
                        val chipFg = when {
                            item == LogFilter.ERROR && active -> c.dangerText
                            item == LogFilter.WARN && active -> c.warningText
                            active -> c.accent
                            else -> c.textSecondary
                        }
                        val chipShape = RoundedRectangle(10.dp)
                        Box(
                            modifier = Modifier
                                .clip(chipShape)
                                .background(chipBg, chipShape)
                                .clickable { filter = item }
                                .padding(horizontal = 10.dp, vertical = 6.dp),
                        ) {
                            Text(
                                text = "${item.label} ($count)",
                                color = chipFg,
                                fontSize = 12.sp,
                                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                                maxLines = 1,
                                softWrap = false,
                            )
                        }
                    }
                }
            }

            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f, fill = false)
                    .heightIn(min = 180.dp, max = 320.dp)
                    .clip(KitchenInsetShape)
                    .background(c.termBg, KitchenInsetShape)
                    .kitchenClippedBorder(0.6.dp, c.hairline, KitchenInsetShape),
            ) {
                if (filteredLogs.isEmpty()) {
                    KitchenEmptyState(
                        icon = KitchenIcons.Terminal,
                        title = "暂无日志",
                        subtitle = "",
                    )
                } else {
                    LazyColumn(
                        state = listState,
                        contentPadding = PaddingValues(10.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        items(filteredLogs, key = { it.id }) { entry ->
                            LogEntryRow(entry = entry)
                        }
                    }
                }
            }

            KitchenHairline()

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                KitchenButton(
                    text = "复制",
                    icon = KitchenIcons.Copy,
                    style = ButtonStyle.SECONDARY,
                    compact = true,
                    enabled = filteredLogs.isNotEmpty(),
                    onClick = {
                        val dumped = filteredLogs.joinToString("\n") { row ->
                            "[${row.timestamp}] [${row.level.uppercase()}] ${row.message}"
                        }
                        onCopyAll(dumped)
                    },
                    modifier = Modifier.weight(1f),
                )
                KitchenButton(
                    text = "清空",
                    icon = KitchenIcons.Trash,
                    style = ButtonStyle.DANGER,
                    compact = true,
                    enabled = logs.isNotEmpty(),
                    onClick = onClearLogs,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

@Composable
private fun LogEntryRow(entry: KitchenLogEntry) {
    val c = LocalKitchenColors.current
    val (tagLabel, tagTone, msgColor) = when (entry.level) {
        "error" -> Triple("ERR", BadgeTone.DANGER, c.dangerText)
        "warn" -> Triple("WRN", BadgeTone.WARNING, c.warningText)
        "debug" -> Triple("DBG", BadgeTone.NEUTRAL, c.textMuted)
        else -> Triple("INF", BadgeTone.INFO, c.text)
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedRectangle(8.dp))
            .background(c.termRow, RoundedRectangle(8.dp))
            .padding(horizontal = 8.dp, vertical = 6.dp),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            KitchenPill(text = tagLabel, tone = tagTone, mono = true)
            Text(
                text = entry.timestamp,
                color = c.textMuted,
                fontSize = 11.sp,
                fontFamily = FontFamily.Monospace,
                maxLines = 1,
            )
        }
        Text(
            text = entry.message,
            color = msgColor,
            fontSize = 12.sp,
            fontFamily = FontFamily.Monospace,
            lineHeight = 17.sp,
        )
    }
}
