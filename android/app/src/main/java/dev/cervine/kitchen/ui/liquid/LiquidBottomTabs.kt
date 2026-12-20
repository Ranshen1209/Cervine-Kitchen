package dev.cervine.kitchen.ui.liquid

import android.os.Build
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.EaseOut
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.isSpecified
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.util.fastCoerceIn
import androidx.compose.ui.util.fastRoundToInt
import androidx.compose.ui.util.lerp
import com.kyant.backdrop.Backdrop
import com.kyant.backdrop.backdrops.layerBackdrop
import com.kyant.backdrop.backdrops.rememberCombinedBackdrop
import com.kyant.backdrop.backdrops.rememberLayerBackdrop
import com.kyant.backdrop.effects.blur
import com.kyant.backdrop.effects.colorControls
import com.kyant.backdrop.effects.lens
import com.kyant.backdrop.highlight.Highlight
import com.kyant.backdrop.shadow.InnerShadow
import com.kyant.backdrop.shadow.Shadow
import com.kyant.shapes.Capsule
import dev.cervine.kitchen.ui.effects.kitchenClippedBorder
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.sign

private val LiquidPillCapsuleShape: Shape = Capsule()

internal val LocalLiquidBottomTabScale = staticCompositionLocalOf { { 1f } }

/** True when the tab content is rendering inside the active pill / optical lens pass. */
val LocalLiquidTabActiveLayer = staticCompositionLocalOf { false }

@Composable
fun RowScope.LiquidBottomTab(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    val scale = LocalLiquidBottomTabScale.current
    val inActiveLayer = LocalLiquidTabActiveLayer.current
    Column(
        modifier
            .clip(LiquidPillCapsuleShape)
            .then(
                if (!inActiveLayer) {
                    Modifier.clickable(
                        interactionSource = null,
                        indication = null,
                        role = Role.Tab,
                        onClick = onClick,
                    )
                } else {
                    Modifier
                },
            )
            .fillMaxHeight()
            .weight(1f)
            .graphicsLayer {
                val s = scale()
                scaleX = s
                scaleY = s
            },
        verticalArrangement = Arrangement.spacedBy(2f.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
        content = content,
    )
}

/**
 * Cervine Liquid Glass bottom tab bar powered by Kyant Backdrop 1.0.6 and Shapes 1.2.0.
 *
 * Single-pass 120Hz architecture:
 * - On tap transitions and at rest, the luminous clipped glass pill glides smoothly via
 *   [DampedDragAnimation.glideToValue] with zero press/lens swap and zero border flash.
 * - While actively pressing or dragging the active pill on API 33+, the outer frosted bar
 *   and single active-tab row are each recorded once into reusable [GraphicsLayer]s and
 *   composited into the optical refraction lens, eliminating redundant full-screen backdrop
 *   replays, secondary Gaussian blurs, and duplicate tab-row compositions.
 */
@Composable
fun LiquidBottomTabs(
    selectedTabIndex: () -> Int,
    onTabSelected: (index: Int) -> Unit,
    backdrop: Backdrop,
    tabsCount: Int,
    modifier: Modifier = Modifier,
    barHeight: Dp = 62f.dp,
    accentColor: Color,
    containerColor: Color,
    isLightTheme: Boolean,
    content: @Composable RowScope.() -> Unit,
) {
    val pillHeight = barHeight - 8f.dp
    val edgeHighlight = if (isLightTheme) Color(0xB3FFFFFF) else Color(0x28FFFFFF)
    val supportsLens = Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU

    BoxWithConstraints(
        modifier = modifier,
        contentAlignment = Alignment.CenterStart,
    ) {
        val density = LocalDensity.current
        val safeMaxWidth = constraints.maxWidth.coerceAtLeast(1)
        val safeTabsCount = tabsCount.coerceAtLeast(1)
        val tabWidth = with(density) {
            ((safeMaxWidth.toFloat() - 8f.dp.toPx()) / safeTabsCount).coerceAtLeast(1f)
        }

        val offsetAnimation = remember { Animatable(0f) }
        var dragOffsetAccum by remember { mutableFloatStateOf(0f) }
        var offsetSettleJob by remember { mutableStateOf<Job?>(null) }

        val isLtr = LocalLayoutDirection.current == LayoutDirection.Ltr
        val animationScope = rememberCoroutineScope()
        val activeSelectedIndex = selectedTabIndex().fastCoerceIn(0, safeTabsCount - 1)
        val currentSelectedIndex by rememberUpdatedState(activeSelectedIndex)
        val currentOnTabSelected by rememberUpdatedState(onTabSelected)
        val currentTabWidth by rememberUpdatedState(tabWidth)
        val currentIsLtr by rememberUpdatedState(isLtr)
        val currentTabsCount by rememberUpdatedState(safeTabsCount)
        val isDragActive = remember { mutableStateOf(false) }

        val panelOffset by remember(density, safeMaxWidth) {
            derivedStateOf {
                val raw = if (isDragActive.value) dragOffsetAccum else offsetAnimation.value
                val fraction = (raw / safeMaxWidth).fastCoerceIn(-1f, 1f)
                with(density) {
                    4f.dp.toPx() * fraction.sign * EaseOut.transform(abs(fraction))
                }
            }
        }

        val highlightHolder = remember { arrayOfNulls<InteractiveHighlight>(1) }

        val dampedDragAnimation = remember(animationScope, safeTabsCount) {
            DampedDragAnimation(
                animationScope = animationScope,
                initialValue = activeSelectedIndex.toFloat(),
                valueRange = 0f..(safeTabsCount - 1).toFloat(),
                visibilityThreshold = 0.001f,
                initialScale = 1f,
                pressedScale = 76f / 56f,
                onDragStarted = {
                    offsetSettleJob?.cancel()
                    offsetSettleJob = null
                    dragOffsetAccum = offsetAnimation.value
                    isDragActive.value = true
                    highlightHolder[0]?.setPressed(true)
                },
                onDragStopped = {
                    val startOffset = dragOffsetAccum
                    isDragActive.value = false
                    highlightHolder[0]?.setPressed(false)
                    val count = currentTabsCount
                    val targetIndex = targetValue.fastRoundToInt().fastCoerceIn(0, count - 1)
                    glideToValue(targetIndex.toFloat())
                    if (targetIndex != currentSelectedIndex) {
                        currentOnTabSelected(targetIndex)
                    }
                    offsetSettleJob?.cancel()
                    offsetSettleJob = animationScope.launch {
                        offsetAnimation.snapTo(startOffset)
                        offsetAnimation.animateTo(0f, spring(1f, 300f, 0.5f))
                    }
                },
                onDrag = { _, dragAmount ->
                    val width = currentTabWidth.coerceAtLeast(1f)
                    val maxIdx = (currentTabsCount - 1).toFloat()
                    updateValue(
                        (targetValue + dragAmount.x / width * if (currentIsLtr) 1f else -1f)
                            .fastCoerceIn(0f, maxIdx),
                    )
                    dragOffsetAccum += dragAmount.x
                },
            )
        }

        LaunchedEffect(activeSelectedIndex, dampedDragAnimation) {
            if (!isDragActive.value && abs(dampedDragAnimation.targetValue - activeSelectedIndex.toFloat()) > 0.001f) {
                dampedDragAnimation.glideToValue(activeSelectedIndex.toFloat())
            }
        }

        val interactiveHighlight = remember(animationScope, dampedDragAnimation) {
            InteractiveHighlight(
                animationScope = animationScope,
                position = { size, _ ->
                    val width = currentTabWidth
                    Offset(
                        resolveLiquidPillOffsetX(
                            tabValue = dampedDragAnimation.value,
                            tabWidth = width,
                            tabsCount = currentTabsCount,
                            isLtr = currentIsLtr,
                            panelOffset = panelOffset,
                        ) + width * 0.5f,
                        size.height / 2f,
                    )
                },
            )
        }
        highlightHolder[0] = interactiveHighlight

        val showOpticalLens by remember(dampedDragAnimation, offsetAnimation, supportsLens) {
            derivedStateOf {
                supportsLens && (
                    isDragActive.value ||
                        dampedDragAnimation.isLensActive ||
                        dampedDragAnimation.pressProgress > 0.001f ||
                        abs(offsetAnimation.value) > 0.5f
                    )
            }
        }

        val barGlassLayer = rememberGraphicsLayer()
        val tabsLayer = rememberGraphicsLayer()
        val barBackdrop = rememberLayerBackdrop {
            if (showOpticalLens) {
                drawLayer(barGlassLayer)
            }
        }
        val tabsBackdrop = rememberLayerBackdrop {
            if (showOpticalLens) {
                drawLayer(tabsLayer)
            }
        }
        val combinedBackdrop = rememberCombinedBackdrop(barBackdrop, tabsBackdrop)

        val idlePillFill = if (isLightTheme) {
            Color.White.copy(alpha = 0.80f)
        } else {
            Color.White.copy(alpha = 0.08f)
        }
        val idlePillTint = if (isLightTheme) {
            accentColor.copy(alpha = 0.14f)
        } else {
            accentColor.copy(alpha = 0.24f)
        }
        val idlePillBorder = if (isLightTheme) {
            accentColor.copy(alpha = 0.30f)
        } else {
            accentColor.copy(alpha = 0.46f)
        }

        // Layer 1a: Outer frosted liquid glass capsule surface (single backdrop blur pass, exported to barBackdrop when lens active)
        Box(
            Modifier
                .height(barHeight)
                .fillMaxWidth()
                .layerBackdrop(barBackdrop)
                .drawWithContent {
                    if (showOpticalLens) {
                        barGlassLayer.record { this@drawWithContent.drawContent() }
                        drawLayer(barGlassLayer)
                    } else {
                        drawContent()
                    }
                }
                .graphicsLayer {
                    translationX = panelOffset
                    val widthPx = if (size.isSpecified) size.width else 0f
                    val scale = resolveLiquidTabBarScale(
                        widthPx = widthPx,
                        pressProgress = dampedDragAnimation.pressProgress,
                        expandPx = 14f.dp.toPx(),
                    )
                    scaleX = scale
                    scaleY = scale
                }
                .kitchenSafeBackdrop(
                    backdrop = backdrop,
                    tag = "LiquidBottomTabs",
                    name = "tabs_bar",
                    shape = { LiquidPillCapsuleShape },
                    effects = {
                        colorControls(saturation = 1.2f)
                        blur(12f.dp.toPx())
                        if (supportsLens) {
                            lens(20f.dp.toPx(), 20f.dp.toPx())
                        }
                    },
                    onDrawSurface = { drawRect(containerColor) },
                )
                .clip(LiquidPillCapsuleShape)
                .kitchenClippedBorder(0.6.dp, edgeHighlight, LiquidPillCapsuleShape),
        )

        // Layer 1b: Interactive highlight glow + unselected tabs row punched around the active pill slot
        Box(
            Modifier
                .height(barHeight)
                .fillMaxWidth()
                .graphicsLayer {
                    translationX = panelOffset
                    val widthPx = if (size.isSpecified) size.width else 0f
                    val scale = resolveLiquidTabBarScale(
                        widthPx = widthPx,
                        pressProgress = dampedDragAnimation.pressProgress,
                        expandPx = 14f.dp.toPx(),
                    )
                    scaleX = scale
                    scaleY = scale
                }
                .clip(LiquidPillCapsuleShape)
                .then(interactiveHighlight.modifier)
                .padding(4f.dp),
            contentAlignment = Alignment.Center,
        ) {
            CompositionLocalProvider(LocalLiquidTabActiveLayer provides false) {
                Row(
                    Modifier
                        .fillMaxSize()
                        .drawWithContent {
                            val pillLeft = resolveLiquidPillOffsetX(
                                tabValue = dampedDragAnimation.value,
                                tabWidth = tabWidth,
                                tabsCount = safeTabsCount,
                                isLtr = isLtr,
                            )
                            clipRect(
                                left = pillLeft,
                                top = 0f,
                                right = pillLeft + tabWidth,
                                bottom = size.height,
                                clipOp = ClipOp.Difference,
                            ) {
                                this@drawWithContent.drawContent()
                            }
                        },
                    verticalAlignment = Alignment.CenterVertically,
                    content = content,
                )
            }
        }

        // Layer 2: Persistent luminous capsule pill (never swapped on tap; fades seamlessly under optical lens)
        Box(
            Modifier
                .padding(horizontal = 4f.dp)
                .graphicsLayer {
                    translationX = resolveLiquidPillOffsetX(
                        tabValue = dampedDragAnimation.value,
                        tabWidth = tabWidth,
                        tabsCount = safeTabsCount,
                        isLtr = isLtr,
                        panelOffset = panelOffset,
                    )
                    alpha = (1f - ((dampedDragAnimation.pressProgress - 0.5f) * 2f).fastCoerceIn(0f, 1f))
                    shape = LiquidPillCapsuleShape
                    clip = true
                }
                .background(idlePillFill)
                .background(idlePillTint)
                .kitchenClippedBorder(0.75.dp, idlePillBorder, LiquidPillCapsuleShape)
                .height(pillHeight)
                .fillMaxWidth(1f / safeTabsCount),
        )

        // Layer 3: Single active tab row (drawn clipped at rest, recorded once into tabsBackdrop during lens drag)
        CompositionLocalProvider(
            LocalLiquidBottomTabScale provides { lerp(1f, 1.14f, dampedDragAnimation.pressProgress) },
            LocalLiquidTabActiveLayer provides true,
        ) {
            Row(
                Modifier
                    .clearAndSetSemantics {}
                    .height(pillHeight)
                    .fillMaxWidth()
                    .layerBackdrop(tabsBackdrop)
                    .drawWithContent {
                        val idleAlpha = (1f - ((dampedDragAnimation.pressProgress - 0.5f) * 2f).fastCoerceIn(0f, 1f))
                        val padX = 4f.dp.toPx()
                        val pillLeft = padX + resolveLiquidPillOffsetX(
                            tabValue = dampedDragAnimation.value,
                            tabWidth = tabWidth,
                            tabsCount = safeTabsCount,
                            isLtr = isLtr,
                            panelOffset = panelOffset,
                        )
                        if (showOpticalLens) {
                            tabsLayer.record { this@drawWithContent.drawContent() }
                            if (idleAlpha > 0.001f) {
                                clipRect(
                                    left = pillLeft,
                                    top = 0f,
                                    right = pillLeft + tabWidth,
                                    bottom = size.height,
                                ) {
                                    drawLayer(tabsLayer)
                                }
                            }
                        } else {
                            clipRect(
                                left = pillLeft,
                                top = 0f,
                                right = pillLeft + tabWidth,
                                bottom = size.height,
                            ) {
                                this@drawWithContent.drawContent()
                            }
                        }
                    }
                    .graphicsLayer { translationX = panelOffset }
                    .padding(horizontal = 4f.dp),
                verticalAlignment = Alignment.CenterVertically,
                content = content,
            )
        }

        // Layer 4: Lightweight optical refraction lens pill sampling only pre-rendered barBackdrop + tabsBackdrop
        if (showOpticalLens) {
            Box(
                Modifier
                    .padding(horizontal = 4f.dp)
                    .graphicsLayer {
                        translationX = resolveLiquidPillOffsetX(
                            tabValue = dampedDragAnimation.value,
                            tabWidth = tabWidth,
                            tabsCount = safeTabsCount,
                            isLtr = isLtr,
                            panelOffset = panelOffset,
                        )
                    }
                    .kitchenSafeBackdrop(
                        backdrop = combinedBackdrop,
                        tag = "LiquidBottomTabs",
                        name = "tabs_pill",
                        shape = { LiquidPillCapsuleShape },
                        effects = {
                            lens(10f.dp.toPx(), 14f.dp.toPx(), chromaticAberration = true)
                        },
                        highlight = { Highlight.Default.copy(alpha = dampedDragAnimation.pressProgress) },
                        shadow = { Shadow(alpha = dampedDragAnimation.pressProgress) },
                        innerShadow = {
                            InnerShadow(radius = 8f.dp, alpha = dampedDragAnimation.pressProgress)
                        },
                        layerBlock = {
                            alpha = dampedDragAnimation.pressProgress.fastCoerceIn(0f, 1f)
                            scaleX = dampedDragAnimation.scaleX
                            scaleY = dampedDragAnimation.scaleY
                            val velocity = dampedDragAnimation.velocity / 10f
                            scaleX /= 1f - (velocity * 0.75f).fastCoerceIn(-0.2f, 0.2f)
                            scaleY *= 1f - (velocity * 0.25f).fastCoerceIn(-0.2f, 0.2f)
                        },
                        onDrawSurface = {
                            val glassAlpha = if (isLightTheme) 0.14f else 0.05f
                            drawRect(Color.White.copy(alpha = glassAlpha))
                            drawRect(accentColor.copy(alpha = if (isLightTheme) 0.10f else 0.18f))
                        },
                    )
                    .height(pillHeight)
                    .fillMaxWidth(1f / safeTabsCount),
            )
        }

        // Layer 5: Persistent single-recognizer gesture hit-target over the active pill
        Box(
            Modifier
                .padding(horizontal = 4f.dp)
                .graphicsLayer {
                    translationX = resolveLiquidPillOffsetX(
                        tabValue = dampedDragAnimation.value,
                        tabWidth = tabWidth,
                        tabsCount = safeTabsCount,
                        isLtr = isLtr,
                        panelOffset = panelOffset,
                    )
                }
                .then(dampedDragAnimation.modifier)
                .height(pillHeight)
                .fillMaxWidth(1f / safeTabsCount),
        )
    }
}
