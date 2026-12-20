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
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.isSpecified
import androidx.compose.ui.graphics.ClipOp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.graphicsLayer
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
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.drop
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
    Column(
        modifier
            .clip(LiquidPillCapsuleShape)
            .clickable(
                interactionSource = null,
                indication = null,
                role = Role.Tab,
                onClick = onClick,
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
 * Flicker-free architecture:
 * - On tap transitions and at rest, the luminous glass pill glides continuously behind the active
 *   tab layer with zero composition tree swaps.
 * - While actively pressing or dragging the pill on API 33+, activates real optical lens refraction
 *   with chromatic aberration over a clear glass tint so refracted labels stay crisp.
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
    val tabsBackdrop = rememberLayerBackdrop()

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
        val panelOffset by remember(density, safeMaxWidth) {
            derivedStateOf {
                val fraction = (offsetAnimation.value / safeMaxWidth).fastCoerceIn(-1f, 1f)
                with(density) {
                    4f.dp.toPx() * fraction.sign * EaseOut.transform(abs(fraction))
                }
            }
        }

        val isLtr = LocalLayoutDirection.current == LayoutDirection.Ltr
        val animationScope = rememberCoroutineScope()
        var currentIndex by remember { mutableIntStateOf(selectedTabIndex()) }
        val isDragActive = remember { mutableStateOf(false) }

        val dampedDragAnimation = remember(animationScope) {
            DampedDragAnimation(
                animationScope = animationScope,
                initialValue = selectedTabIndex().toFloat(),
                valueRange = 0f..(tabsCount - 1).toFloat(),
                visibilityThreshold = 0.001f,
                initialScale = 1f,
                pressedScale = 76f / 56f,
                onDragStarted = { isDragActive.value = true },
                onDragStopped = {
                    isDragActive.value = false
                    val targetIndex = targetValue.fastRoundToInt().fastCoerceIn(0, tabsCount - 1)
                    currentIndex = targetIndex
                    animateToValue(targetIndex.toFloat())
                    animationScope.launch {
                        offsetAnimation.animateTo(0f, spring(1f, 300f, 0.5f))
                    }
                },
                onDrag = { _, dragAmount ->
                    updateValue(
                        (targetValue + dragAmount.x / tabWidth * if (isLtr) 1f else -1f)
                            .fastCoerceIn(0f, (tabsCount - 1).toFloat()),
                    )
                    animationScope.launch {
                        offsetAnimation.snapTo(offsetAnimation.value + dragAmount.x)
                    }
                },
            )
        }

        LaunchedEffect(selectedTabIndex) {
            snapshotFlow { selectedTabIndex() }
                .collectLatest { index -> currentIndex = index }
        }
        LaunchedEffect(dampedDragAnimation) {
            snapshotFlow { currentIndex }
                .drop(1)
                .collectLatest { index ->
                    dampedDragAnimation.animateToValue(index.toFloat())
                    if (index != selectedTabIndex()) {
                        onTabSelected(index)
                    }
                }
        }

        val interactiveHighlight = remember(animationScope) {
            InteractiveHighlight(
                animationScope = animationScope,
                position = { size, _ ->
                    Offset(
                        if (isLtr) (dampedDragAnimation.value + 0.5f) * tabWidth + panelOffset
                        else size.width - (dampedDragAnimation.value + 0.5f) * tabWidth + panelOffset,
                        size.height / 2f,
                    )
                },
            )
        }

        val isPressOrDragLens by remember(dampedDragAnimation, offsetAnimation) {
            derivedStateOf {
                supportsLens && (
                    isDragActive.value ||
                        dampedDragAnimation.pressProgress > 0.005f ||
                        abs(dampedDragAnimation.scaleX - 1f) > 0.003f ||
                        abs(dampedDragAnimation.scaleY - 1f) > 0.003f ||
                        abs(offsetAnimation.value) > 0.5f
                    )
            }
        }
        val combinedBackdrop = rememberCombinedBackdrop(backdrop, tabsBackdrop)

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

        // Layer 1: Outer frosted liquid glass capsule housing unselected tabs
        Box(
            Modifier
                .graphicsLayer { translationX = panelOffset }
                .kitchenSafeBackdrop(
                    backdrop = backdrop,
                    tag = "LiquidBottomTabs",
                    name = "tabs_bar",
                    shape = { LiquidPillCapsuleShape },
                    effects = {
                        colorControls(saturation = 1.2f)
                        blur(16f.dp.toPx())
                        if (supportsLens) {
                            lens(22f.dp.toPx(), 22f.dp.toPx())
                        }
                    },
                    layerBlock = {
                        val widthPx = if (size.isSpecified) size.width else 0f
                        val scale = resolveLiquidTabBarScale(
                            widthPx = widthPx,
                            pressProgress = dampedDragAnimation.pressProgress,
                            expandPx = 14f.dp.toPx(),
                        )
                        scaleX = scale
                        scaleY = scale
                    },
                    onDrawSurface = { drawRect(containerColor) },
                )
                .kitchenClippedBorder(0.6.dp, edgeHighlight, LiquidPillCapsuleShape)
                .then(interactiveHighlight.modifier)
                .height(barHeight)
                .fillMaxWidth()
                .padding(4f.dp),
            contentAlignment = Alignment.Center,
        ) {
            CompositionLocalProvider(LocalLiquidTabActiveLayer provides false) {
                Row(
                    Modifier
                        .fillMaxSize()
                        .drawWithContent {
                            if (!isPressOrDragLens) {
                                val pillLeft = if (isLtr) {
                                    dampedDragAnimation.value * tabWidth
                                } else {
                                    size.width - (dampedDragAnimation.value + 1f) * tabWidth
                                }
                                clipRect(
                                    left = pillLeft,
                                    top = 0f,
                                    right = pillLeft + tabWidth,
                                    bottom = size.height,
                                    clipOp = ClipOp.Difference,
                                ) {
                                    this@drawWithContent.drawContent()
                                }
                            } else {
                                drawContent()
                            }
                        },
                    verticalAlignment = Alignment.CenterVertically,
                    content = content,
                )
            }
        }

        if (isPressOrDragLens) {
            CompositionLocalProvider(
                LocalLiquidBottomTabScale provides { lerp(1f, 1.18f, dampedDragAnimation.pressProgress) },
                LocalLiquidTabActiveLayer provides true,
            ) {
                Row(
                    Modifier
                        .clearAndSetSemantics {}
                        .alpha(0f)
                        .layerBackdrop(tabsBackdrop)
                        .graphicsLayer { translationX = panelOffset }
                        .kitchenSafeBackdrop(
                            backdrop = backdrop,
                            tag = "LiquidBottomTabs",
                            name = "tabs_lens_backing",
                            shape = { LiquidPillCapsuleShape },
                            effects = {
                                val progress = dampedDragAnimation.pressProgress
                                colorControls(saturation = 1.2f)
                                blur(14f.dp.toPx())
                                lens(22f.dp.toPx() * progress, 22f.dp.toPx() * progress)
                            },
                            highlight = { Highlight.Default.copy(alpha = dampedDragAnimation.pressProgress) },
                            onDrawSurface = { drawRect(containerColor) },
                        )
                        .then(interactiveHighlight.modifier)
                        .height(pillHeight)
                        .fillMaxWidth()
                        .padding(horizontal = 4f.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    content = content,
                )
            }

            Box(
                Modifier
                    .padding(horizontal = 4f.dp)
                    .graphicsLayer {
                        translationX =
                            if (isLtr) dampedDragAnimation.value * tabWidth + panelOffset
                            else if (size.isSpecified && size.width.isFinite()) {
                                size.width - (dampedDragAnimation.value + 1f) * tabWidth + panelOffset
                            } else {
                                panelOffset
                            }
                    }
                    .then(interactiveHighlight.gestureModifier)
                    .then(dampedDragAnimation.modifier)
                    .kitchenSafeBackdrop(
                        backdrop = combinedBackdrop,
                        tag = "LiquidBottomTabs",
                        name = "tabs_pill",
                        shape = { LiquidPillCapsuleShape },
                        effects = {
                            val progress = dampedDragAnimation.pressProgress
                            lens(10f.dp.toPx() * progress, 14f.dp.toPx() * progress, chromaticAberration = true)
                        },
                        highlight = { Highlight.Default.copy(alpha = dampedDragAnimation.pressProgress) },
                        shadow = { Shadow(alpha = dampedDragAnimation.pressProgress) },
                        innerShadow = {
                            val progress = dampedDragAnimation.pressProgress
                            InnerShadow(radius = 8f.dp * progress, alpha = progress)
                        },
                        layerBlock = {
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
                    .fillMaxWidth(1f / tabsCount),
            )
        } else {
            Box(
                Modifier
                    .padding(horizontal = 4f.dp)
                    .graphicsLayer {
                        translationX =
                            if (isLtr) dampedDragAnimation.value * tabWidth + panelOffset
                            else if (size.isSpecified && size.width.isFinite()) {
                                size.width - (dampedDragAnimation.value + 1f) * tabWidth + panelOffset
                            } else {
                                panelOffset
                            }
                    }
                    .background(idlePillFill, LiquidPillCapsuleShape)
                    .background(idlePillTint, LiquidPillCapsuleShape)
                    .kitchenClippedBorder(0.75.dp, idlePillBorder, LiquidPillCapsuleShape)
                    .height(pillHeight)
                    .fillMaxWidth(1f / tabsCount),
            )

            CompositionLocalProvider(LocalLiquidTabActiveLayer provides true) {
                Row(
                    Modifier
                        .clearAndSetSemantics {}
                        .height(pillHeight)
                        .fillMaxWidth()
                        .padding(horizontal = 4f.dp)
                        .drawWithContent {
                            val pillLeft = if (isLtr) {
                                dampedDragAnimation.value * tabWidth
                            } else {
                                size.width - (dampedDragAnimation.value + 1f) * tabWidth
                            }
                            clipRect(
                                left = pillLeft,
                                top = 0f,
                                right = pillLeft + tabWidth,
                                bottom = size.height,
                            ) {
                                this@drawWithContent.drawContent()
                            }
                        },
                    verticalAlignment = Alignment.CenterVertically,
                    content = content,
                )
            }

            Box(
                Modifier
                    .padding(horizontal = 4f.dp)
                    .graphicsLayer {
                        translationX =
                            if (isLtr) dampedDragAnimation.value * tabWidth + panelOffset
                            else if (size.isSpecified && size.width.isFinite()) {
                                size.width - (dampedDragAnimation.value + 1f) * tabWidth + panelOffset
                            } else {
                                panelOffset
                            }
                    }
                    .then(interactiveHighlight.gestureModifier)
                    .then(dampedDragAnimation.modifier)
                    .height(pillHeight)
                    .fillMaxWidth(1f / tabsCount),
            )
        }
    }
}
