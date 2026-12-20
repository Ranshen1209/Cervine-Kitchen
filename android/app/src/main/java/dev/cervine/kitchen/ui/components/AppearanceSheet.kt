package dev.cervine.kitchen.ui.components

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.ui.effects.KitchenInsetShape
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import dev.cervine.kitchen.ui.theme.CervineBackdropMode
import dev.cervine.kitchen.ui.theme.CervineDarkMode
import dev.cervine.kitchen.ui.theme.CervineThemeEngine
import dev.cervine.kitchen.ui.theme.CervineThemeId
import dev.cervine.kitchen.ui.theme.CervineToneKind
import dev.cervine.kitchen.ui.theme.KitchenAppearanceConfig
import dev.cervine.kitchen.ui.theme.KitchenColorTokens
import dev.cervine.kitchen.ui.theme.LocalKitchenColors
import dev.cervine.kitchen.ui.theme.ThemeSeed
import dev.cervine.kitchen.ui.theme.readDynamicAccentPair
import dev.cervine.kitchen.ui.theme.readDynamicSwatchTriad
import kotlinx.coroutines.delay
import top.yukonga.miuix.kmp.extra.WindowBottomSheet

private val DARK_MODE_OPTIONS = CervineDarkMode.entries.map { it to it.label }
private val BACKDROP_MODE_OPTIONS = CervineBackdropMode.entries.map { it to it.label }
private val SWATCH_SPRING = spring<Float>(dampingRatio = 0.58f, stiffness = 420f)
private val PRESS_SPRING = spring<Float>(dampingRatio = 0.70f, stiffness = 520f)

private val BACKDROP_TONE_PREVIEWS = listOf(
    CervineToneKind.IDLE to "空闲",
    CervineToneKind.CHECKING to "检测",
    CervineToneKind.READY to "就绪",
    CervineToneKind.DOWNLOADING to "处理中",
    CervineToneKind.INSTALLED to "完成",
    CervineToneKind.ERROR to "异常",
)

private val SWATCH_THEME_ORDER = listOf(
    CervineThemeId.GRAPHITE,
    CervineThemeId.DYNAMIC,
    CervineThemeId.PINE,
    CervineThemeId.GLACIER,
    CervineThemeId.IRIS,
    CervineThemeId.TITANIUM,
    CervineThemeId.OBSIDIAN,
    CervineThemeId.AMBER,
    CervineThemeId.TERRACOTTA,
)

/**
 * Full appearance bottom sheet inside Miuix 0.8.8 [WindowBottomSheet] with dynamic [show] state:
 * - Real-time workbench and controls preview with semantic isolation badges and 6-state aurora preview
 * - Full 9-theme OKLab/OKLCH swatch gallery (Warm Graphite default first, Dynamic Monet, and 7 presets)
 * - Dark mode (`跟随系统` / `浅色` / `深色`) and 3-tier aurora backdrop intensity (`完整` / `环境` / `静态`)
 */
@Composable
fun AppearanceBottomSheet(
    show: Boolean,
    appearance: KitchenAppearanceConfig,
    previewTone: CervineToneKind,
    onPreviewToneChange: (CervineToneKind) -> Unit,
    onUpdate: ((KitchenAppearanceConfig) -> KitchenAppearanceConfig) -> Unit,
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    val c = LocalKitchenColors.current
    val dynamicPair = remember(context, c.isDark) { readDynamicAccentPair(context) }
    val dynamicTriad = remember(context, c.isDark) { readDynamicSwatchTriad(context, c.isDark) }
    val dynamicAvailable = dynamicPair != null

    LaunchedEffect(show, previewTone) {
        if (!show && previewTone != CervineToneKind.IDLE) {
            onPreviewToneChange(CervineToneKind.IDLE)
        } else if (show && previewTone != CervineToneKind.IDLE) {
            delay(4_000L)
            onPreviewToneChange(CervineToneKind.IDLE)
        }
    }

    WindowBottomSheet(
        show = show,
        title = "外观与主题",
        onDismissRequest = onDismiss,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .navigationBarsPadding()
                .padding(bottom = 24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            // 1. Live Interactive Preview Card
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedRectangle(18.dp))
                    .background(c.surfaceStrong, RoundedRectangle(18.dp))
                    .kitchenClippedBorder(0.6.dp, c.hairline, RoundedRectangle(18.dp))
                    .padding(14.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(112.dp),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    MiniWorkbenchPreview(
                        tokens = c,
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight(),
                    )
                    MiniPrimitivesPreview(
                        tokens = c,
                        themeLabel = appearance.themeId.label,
                        themeSubtitle = appearance.themeId.subtitle,
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight(),
                    )
                }

                KitchenHairline()

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    KitchenPill("正常", tone = BadgeTone.SUCCESS)
                    KitchenPill("注意", tone = BadgeTone.WARNING)
                    KitchenPill("异常", tone = BadgeTone.DANGER)
                    KitchenPill("信息", tone = BadgeTone.INFO)
                }

                FadingHorizontalRow(spacing = 6.dp, fadeWidth = 20.dp) {
                    BACKDROP_TONE_PREVIEWS.forEach { (tone, label) ->
                        val active = previewTone == tone
                        val chipBg = when {
                            tone == CervineToneKind.ERROR && active -> c.dangerSoft
                            active -> c.accentSoft
                            else -> c.insetFill
                        }
                        val chipFg = when {
                            tone == CervineToneKind.ERROR && active -> c.danger
                            active -> c.accent
                            else -> c.textSecondary
                        }
                        Box(
                            modifier = Modifier
                                .clip(RoundedRectangle(10.dp))
                                .background(chipBg, RoundedRectangle(10.dp))
                                .clickable {
                                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    onPreviewToneChange(tone)
                                }
                                .padding(horizontal = 11.dp, vertical = 6.dp),
                        ) {
                            Text(
                                text = label,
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

            // 2. Full 9-Theme Swatch Gallery (Warm Graphite Default First)
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "主题配色",
                        color = c.textMuted,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                    )
                    if (appearance.themeId == CervineThemeId.GRAPHITE) {
                        KitchenPill(text = "默认", tone = BadgeTone.ACCENT)
                    }
                }
                FadingHorizontalRow(spacing = 2.dp, fadeWidth = 22.dp) {
                    SWATCH_THEME_ORDER.forEach { themeId ->
                        val enabled = themeId != CervineThemeId.DYNAMIC || dynamicAvailable
                        val seed = remember(themeId, dynamicPair) {
                            CervineThemeEngine.resolveSeed(themeId, dynamicPair?.first, dynamicPair?.second)
                        }
                        KitchenThemeSwatchItem(
                            themeId = themeId,
                            seed = seed,
                            dynamicTriad = if (themeId == CervineThemeId.DYNAMIC) dynamicTriad else null,
                            selected = appearance.themeId == themeId,
                            enabled = enabled,
                            isDefaultTheme = themeId == CervineThemeId.GRAPHITE,
                            tokens = c,
                            onClick = {
                                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                onUpdate { it.copy(themeId = themeId) }
                            },
                        )
                    }
                }
                if (!dynamicAvailable) {
                    Text(
                        text = "系统未提供动态取色",
                        fontSize = 11.5.sp,
                        color = c.textMuted,
                    )
                }
            }

            KitchenHairline()

            // 3. Dark Mode
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "深浅模式",
                    color = c.text,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.Medium,
                )
                KitchenSegmentedBar(
                    options = DARK_MODE_OPTIONS,
                    selected = appearance.darkMode,
                    onSelect = { mode -> onUpdate { it.copy(darkMode = mode) } },
                )
            }

            // 4. 3-Tier Aurora Backdrop Mode
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    text = "极光背景",
                    color = c.text,
                    fontSize = 14.sp,
                    fontWeight = FontWeight.Medium,
                )
                KitchenSegmentedBar(
                    options = BACKDROP_MODE_OPTIONS,
                    selected = appearance.backdropMode,
                    onSelect = { mode -> onUpdate { it.copy(backdropMode = mode) } },
                )
            }
        }
    }
}

@Composable
private fun MiniWorkbenchPreview(
    tokens: KitchenColorTokens,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .clip(KitchenInsetShape)
            .background(tokens.insetFill, KitchenInsetShape)
            .kitchenClippedBorder(0.6.dp, tokens.hairline, KitchenInsetShape)
            .padding(10.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "工作区",
                fontSize = 11.sp,
                color = tokens.textMuted,
                maxLines = 1,
                softWrap = false,
            )
            Text(
                text = "EROFS",
                fontSize = 10.sp,
                color = tokens.accent,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                softWrap = false,
            )
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(26.dp)
                .clip(RoundedRectangle(8.dp))
                .background(tokens.accentSoft, RoundedRectangle(8.dp))
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                text = "system_a",
                fontSize = 10.sp,
                color = tokens.textMuted,
                maxLines = 1,
            )
            Text(
                text = "已解包",
                fontSize = 10.5.sp,
                fontWeight = FontWeight.SemiBold,
                color = tokens.accent,
                maxLines = 1,
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(26.dp)
                    .clip(RoundedRectangle(8.dp))
                    .background(tokens.surfaceStrong, RoundedRectangle(8.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "解包",
                    fontSize = 10.sp,
                    fontWeight = FontWeight.Medium,
                    color = tokens.text,
                    maxLines = 1,
                )
            }
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(26.dp)
                    .clip(RoundedRectangle(8.dp))
                    .background(tokens.accentSoft, RoundedRectangle(8.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "打包",
                    fontSize = 10.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.accent,
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
private fun MiniPrimitivesPreview(
    tokens: KitchenColorTokens,
    themeLabel: String,
    themeSubtitle: String,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .clip(KitchenInsetShape)
            .background(tokens.insetFill, KitchenInsetShape)
            .kitchenClippedBorder(0.6.dp, tokens.hairline, KitchenInsetShape)
            .padding(10.dp),
        verticalArrangement = Arrangement.SpaceBetween,
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(
                text = themeLabel,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                color = tokens.text,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = themeSubtitle,
                fontSize = 10.5.sp,
                color = tokens.textMuted,
                maxLines = 1,
                softWrap = false,
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(26.dp)
                    .clip(RoundedRectangle(8.dp))
                    .background(tokens.cta, RoundedRectangle(8.dp)),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "打包",
                    fontSize = 11.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.accentFg,
                    maxLines = 1,
                    softWrap = false,
                )
            }
            Box(
                modifier = Modifier
                    .width(36.dp)
                    .height(20.dp)
                    .clip(CircleShape)
                    .background(tokens.cta)
                    .padding(3.dp),
                contentAlignment = Alignment.CenterEnd,
            ) {
                Box(
                    modifier = Modifier
                        .size(14.dp)
                        .clip(CircleShape)
                        .background(tokens.accentFg),
                )
            }
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(26.dp)
                .clip(CircleShape)
                .background(tokens.surfaceStrong)
                .border(0.5.dp, tokens.cardEdge, CircleShape)
                .padding(3.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxHeight()
                    .clip(CircleShape)
                    .background(tokens.accentSoft),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "工作区",
                    fontSize = 10.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.accent,
                    maxLines = 1,
                )
            }
            Box(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxHeight(),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = "打包",
                    fontSize = 10.sp,
                    color = tokens.textMuted,
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
private fun rememberSwatchSpringScale(
    selected: Boolean,
    interactionSource: MutableInteractionSource,
): Float {
    val pressed by interactionSource.collectIsPressedAsState()
    val pressScale by animateFloatAsState(
        targetValue = if (pressed) 0.94f else 1f,
        animationSpec = PRESS_SPRING,
        label = "swatchPressScale",
    )
    val selectPop = remember { Animatable(1f) }
    var seenSelected by remember { mutableStateOf(selected) }
    LaunchedEffect(selected) {
        if (selected && !seenSelected) {
            selectPop.snapTo(0.94f)
            selectPop.animateTo(1f, animationSpec = SWATCH_SPRING)
        }
        seenSelected = selected
    }
    return pressScale * selectPop.value
}

@Composable
private fun KitchenThemeSwatchItem(
    themeId: CervineThemeId,
    seed: ThemeSeed,
    dynamicTriad: Triple<Int, Int, Int>?,
    selected: Boolean,
    enabled: Boolean,
    isDefaultTheme: Boolean,
    tokens: KitchenColorTokens,
    onClick: () -> Unit,
) {
    val dark = tokens.isDark
    val currentPalette = remember(seed, dark) {
        CervineThemeEngine.deriveBackdropPalette(seed, CervineToneKind.IDLE, dark)
    }
    val currentAccent = Color(if (dark) seed.accentDark else seed.accentLight)
    val oppositeBase = Color(if (dark) seed.baseLight else seed.baseDark)
    val oppositeAccent = Color(if (dark) seed.accentLight else seed.accentDark)
    val interactionSource = remember { MutableInteractionSource() }
    val scale = rememberSwatchSpringScale(selected, interactionSource)

    val innerShape = RoundedCornerShape(18.dp)
    val outerRingShape = RoundedCornerShape(22.dp)

    Column(
        modifier = Modifier
            .width(74.dp)
            .alpha(if (enabled) 1f else 0.42f)
            .clip(RoundedCornerShape(16.dp))
            .semantics {
                this.selected = selected
                contentDescription = if (isDefaultTheme) "${themeId.label} 默认" else themeId.label
            }
            .clickable(
                interactionSource = interactionSource,
                indication = LocalIndication.current,
                enabled = enabled,
                role = Role.RadioButton,
                onClick = onClick,
            )
            .padding(horizontal = 5.dp, vertical = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Box(
            modifier = Modifier
                .size(64.dp)
                .graphicsLayer {
                    scaleX = scale
                    scaleY = scale
                }
                .then(
                    if (selected) {
                        Modifier.border(2.dp, currentAccent, outerRingShape)
                    } else {
                        Modifier
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                modifier = Modifier
                    .size(56.dp)
                    .clip(innerShape)
                    .border(1.dp, currentAccent.copy(alpha = 0.22f), innerShape),
            ) {
                Canvas(Modifier.fillMaxSize()) {
                    val w = size.width
                    val h = size.height
                    val baseColor = Color(currentPalette.base)

                    if (themeId == CervineThemeId.DYNAMIC) {
                        val c1 = Color(dynamicTriad?.first ?: 0xFFA3CCF2.toInt())
                        val c2 = Color(dynamicTriad?.second ?: 0xFF93D9C4.toInt())
                        val c3 = Color(dynamicTriad?.third ?: 0xFFCDBFE8.toInt())
                        drawRect(
                            brush = Brush.sweepGradient(
                                colors = listOf(c1, c2, c3, c1),
                                center = Offset(w * 0.5f, h * 0.5f),
                            ),
                        )
                        drawRect(
                            brush = Brush.radialGradient(
                                0f to baseColor.copy(alpha = if (dark) 0.26f else 0.18f),
                                1f to Color.Transparent,
                                center = Offset(w * 0.5f, h * 0.5f),
                                radius = w * 0.72f,
                            ),
                        )
                    } else {
                        drawRect(baseColor)
                        fun drawMiniVeil(argb: Int, cx: Float, cy: Float, radius: Float, strength: Float) {
                            val veil = Color(argb)
                            val a = (veil.alpha * strength).coerceIn(0f, 1f)
                            drawRect(
                                brush = Brush.radialGradient(
                                    0f to veil.copy(alpha = a),
                                    0.52f to veil.copy(alpha = a * 0.44f),
                                    1f to Color.Transparent,
                                    center = Offset(cx, cy),
                                    radius = radius,
                                ),
                            )
                        }
                        drawMiniVeil(currentPalette.veilA, w * 0.16f, h * 0.20f, w * 0.85f, 0.94f)
                        drawMiniVeil(currentPalette.veilB, w * 0.94f, h * 0.48f, w * 0.78f, 0.88f)
                        drawMiniVeil(currentPalette.veilC, w * 0.44f, h * 0.98f, w * 0.78f, 0.88f)
                    }

                    val dotRadius = size.minDimension * 0.14f
                    val dotInset = 5.5.dp.toPx()
                    val dotCenter = Offset(w - dotRadius - dotInset, h - dotRadius - dotInset)
                    drawCircle(
                        color = currentAccent,
                        radius = dotRadius,
                        center = dotCenter,
                    )
                    drawCircle(
                        color = if (dark) Color.Black.copy(alpha = 0.24f) else Color.White.copy(alpha = 0.36f),
                        radius = dotRadius,
                        center = dotCenter,
                        style = Stroke(width = 0.6.dp.toPx()),
                    )

                    val cornerRadius = size.minDimension * 0.36f
                    drawCircle(
                        brush = Brush.linearGradient(
                            colors = listOf(oppositeBase, oppositeAccent),
                            start = Offset.Zero,
                            end = Offset(cornerRadius, cornerRadius),
                        ),
                        radius = cornerRadius,
                        center = Offset.Zero,
                    )
                    drawArc(
                        color = if (dark) Color.White.copy(alpha = 0.24f) else Color.Black.copy(alpha = 0.14f),
                        startAngle = 0f,
                        sweepAngle = 90f,
                        useCenter = false,
                        topLeft = Offset(-cornerRadius, -cornerRadius),
                        size = Size(cornerRadius * 2f, cornerRadius * 2f),
                        style = Stroke(width = 1.dp.toPx()),
                    )
                }
            }
        }
        Text(
            text = themeId.label,
            fontSize = 11.5.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            color = if (selected) tokens.text else tokens.textSecondary,
            maxLines = 1,
            softWrap = false,
            overflow = TextOverflow.Ellipsis,
        )
        if (isDefaultTheme) {
            Text(
                text = "默认",
                fontSize = 9.5.sp,
                fontWeight = FontWeight.Medium,
                color = tokens.accent,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}
