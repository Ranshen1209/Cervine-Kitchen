package dev.cervine.kitchen.ui.components

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.backdrop.Backdrop
import com.kyant.backdrop.effects.blur
import com.kyant.backdrop.effects.colorControls
import dev.cervine.kitchen.ui.liquid.LiquidBottomTab
import dev.cervine.kitchen.ui.liquid.LiquidBottomTabs
import dev.cervine.kitchen.ui.liquid.LocalLiquidTabActiveLayer
import dev.cervine.kitchen.ui.liquid.kitchenSafePlainBackdrop
import dev.cervine.kitchen.ui.theme.LocalKitchenColors

enum class KitchenTab(val title: String, val icon: ImageVector) {
    WORKSPACE("工作区", KitchenIcons.TabWorkspace),
    PACKAGING("打包", KitchenIcons.TabPackaging),
    TOOLS("工具", KitchenIcons.TabTools),
    SETTINGS("设置", KitchenIcons.TabSettings),
}

/**
 * Floating Liquid Glass bottom navigation bar (portrait phones) matching Cervine Settings.
 * Optionally displays an active-job indicator badge on [badgeTab] when [activeJobCount] > 0.
 */
@Composable
fun FloatingLiquidNavBar(
    selected: KitchenTab,
    backdrop: Backdrop,
    onSelect: (KitchenTab) -> Unit,
    modifier: Modifier = Modifier,
    activeJobCount: Int = 0,
    badgeTab: KitchenTab = KitchenTab.PACKAGING,
) {
    val c = LocalKitchenColors.current
    val haptic = LocalHapticFeedback.current
    val containerColor = if (c.isDark) {
        c.bg.copy(alpha = 0x66 / 255f)
    } else {
        Color(0x66FFFFFF)
    }

    LiquidBottomTabs(
        selectedTabIndex = { selected.ordinal },
        onTabSelected = { idx ->
            val target = KitchenTab.entries.getOrElse(idx) { KitchenTab.WORKSPACE }
            if (target != selected) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onSelect(target)
            }
        },
        backdrop = backdrop,
        tabsCount = KitchenTab.entries.size,
        barHeight = 62.dp,
        accentColor = c.accent,
        containerColor = containerColor,
        isLightTheme = !c.isDark,
        modifier = modifier
            .padding(horizontal = 20.dp)
            .widthIn(max = 380.dp)
            .fillMaxWidth(),
    ) {
        KitchenTab.entries.forEach { tab ->
            val isSelected = tab == selected
            val inActivePill = LocalLiquidTabActiveLayer.current
            val itemColor = if (inActivePill) {
                c.accent
            } else {
                c.text.copy(alpha = if (c.isDark) 0.62f else 0.56f)
            }
            LiquidBottomTab(
                onClick = {
                    if (!isSelected) {
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        onSelect(tab)
                    }
                },
                modifier = Modifier.semantics {
                    this.selected = isSelected
                    role = Role.Tab
                    contentDescription = tab.title
                },
            ) {
                Box(contentAlignment = Alignment.TopEnd) {
                    Icon(
                        imageVector = tab.icon,
                        contentDescription = null,
                        tint = itemColor,
                        modifier = Modifier.size(21.dp),
                    )
                    if (tab == badgeTab && activeJobCount > 0) {
                        if (activeJobCount == 1) {
                            Box(
                                modifier = Modifier
                                    .offset(x = 4.dp, y = (-2).dp)
                                    .size(8.dp)
                                    .clip(CircleShape)
                                    .background(c.accent),
                            )
                        } else {
                            Box(
                                modifier = Modifier
                                    .offset(x = 7.dp, y = (-3).dp)
                                    .size(15.dp)
                                    .clip(CircleShape)
                                    .background(c.cta),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    text = if (activeJobCount > 9) "9+" else activeJobCount.toString(),
                                    color = c.accentFg,
                                    fontSize = 9.sp,
                                    fontWeight = FontWeight.Bold,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                }
                Text(
                    text = tab.title,
                    color = itemColor,
                    fontSize = 11.sp,
                    fontWeight = if (inActivePill) FontWeight.Bold else FontWeight.Medium,
                    maxLines = 1,
                    softWrap = false,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

/**
 * Top-bar centered glass tab pill for landscape phones and tablets.
 */
@Composable
fun TopGlassTabTrack(
    selected: KitchenTab,
    compactIcons: Boolean,
    onSelect: (KitchenTab) -> Unit,
    modifier: Modifier = Modifier,
    backdrop: Backdrop? = null,
    activeJobCount: Int = 0,
    badgeTab: KitchenTab = KitchenTab.PACKAGING,
) {
    val c = LocalKitchenColors.current
    val haptic = LocalHapticFeedback.current
    val tabs = KitchenTab.entries
    val trackBg = if (backdrop != null) {
        c.floatSolid.copy(alpha = if (c.isDark) 0.56f else 0.58f)
    } else {
        c.surfaceSubtle
    }

    BoxWithConstraints(
        modifier = modifier
            .height(36.dp)
            .clip(CircleShape)
            .then(
                if (backdrop != null) {
                    Modifier.kitchenSafePlainBackdrop(
                        backdrop = backdrop,
                        enabled = true,
                        tag = "TopGlassTabTrack",
                        name = "top_tab_track_blur",
                        shape = { CircleShape },
                        effects = {
                            colorControls(saturation = 1.15f)
                            blur(18.dp.toPx())
                        },
                        onDrawSurface = { drawRect(trackBg) },
                    )
                } else {
                    Modifier.background(trackBg, CircleShape)
                },
            )
            .border(0.75.dp, c.borderStrong, CircleShape)
            .padding(3.dp),
    ) {
        val slotWidth = maxWidth / tabs.size
        val indicatorOffset by animateDpAsState(
            targetValue = slotWidth * selected.ordinal,
            animationSpec = spring(dampingRatio = 0.84f, stiffness = Spring.StiffnessMediumLow),
            label = "topTabIndicator",
        )

        Box(
            modifier = Modifier
                .offset(x = indicatorOffset)
                .width(slotWidth)
                .fillMaxHeight()
                .clip(CircleShape)
                .background(c.surfaceStrong, CircleShape)
                .background(c.accent.copy(alpha = if (c.isDark) 0.16f else 0.08f), CircleShape)
                .border(0.7.dp, c.accent.copy(alpha = if (c.isDark) 0.38f else 0.24f), CircleShape),
        )

        Row(modifier = Modifier.fillMaxWidth().fillMaxHeight()) {
            tabs.forEach { tab ->
                val active = tab == selected
                val fg by animateColorAsState(
                    targetValue = if (active) c.accent else c.textSecondary,
                    animationSpec = tween(140),
                    label = "topTabFg",
                )
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .clip(CircleShape)
                        .clickable(
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null,
                            role = Role.Tab,
                        ) {
                            if (!active) {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                onSelect(tab)
                            }
                        }
                        .padding(horizontal = 8.dp),
                    horizontalArrangement = Arrangement.Center,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (!compactIcons) {
                        Icon(
                            imageVector = tab.icon,
                            contentDescription = null,
                            tint = fg,
                            modifier = Modifier.size(15.dp),
                        )
                        Spacer(Modifier.width(5.dp))
                    }
                    Text(
                        text = tab.title,
                        color = fg,
                        fontSize = 12.sp,
                        fontWeight = if (active) FontWeight.Bold else FontWeight.Medium,
                        maxLines = 1,
                        softWrap = false,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (tab == badgeTab && activeJobCount > 0) {
                        Spacer(Modifier.width(4.dp))
                        if (activeJobCount == 1) {
                            Box(
                                modifier = Modifier
                                    .size(7.dp)
                                    .clip(CircleShape)
                                    .background(c.accent),
                            )
                        } else {
                            Box(
                                modifier = Modifier
                                    .size(15.dp)
                                    .clip(CircleShape)
                                    .background(c.cta),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    text = if (activeJobCount > 9) "9+" else activeJobCount.toString(),
                                    color = c.accentFg,
                                    fontSize = 9.sp,
                                    fontWeight = FontWeight.Bold,
                                    maxLines = 1,
                                )
                            }
                        }
                    }
                }
            }
        }
    }
}
