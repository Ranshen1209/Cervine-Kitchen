package dev.cervine.kitchen.ui.effects

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithCache
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.isSimple
import androidx.compose.ui.geometry.isSpecified
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.kyant.backdrop.Backdrop
import com.kyant.backdrop.effects.blur
import com.kyant.backdrop.effects.colorControls
import com.kyant.shapes.RoundedRectangle
import dev.cervine.kitchen.ui.liquid.kitchenSafePlainBackdrop
import dev.cervine.kitchen.ui.theme.LocalKitchenColors

/**
 * Provides the full-bleed ambient canvas Backdrop so floating surfaces inside tabs can combine
 * it with their local scrolling list LayerBackdrop for GPU Gaussian glassmorphism.
 */
val LocalAmbientBackdrop = compositionLocalOf<Backdrop?> { null }

/**
 * Unified G2 continuous-corner geometry constants aligned with Cervine Settings.
 */
object KitchenDesignTokens {
    val CARD_RADIUS: Dp = 22.dp
    val FLOATING_RADIUS: Dp = 20.dp
    val BUTTON_RADIUS: Dp = 16.dp
    val COMPACT_BUTTON_RADIUS: Dp = 12.dp
    val INSET_RADIUS: Dp = 12.dp
    val BADGE_RADIUS: Dp = 8.dp
    val CARD_BORDER_WIDTH: Dp = 0.6.dp
    val HAIRLINE_WIDTH: Dp = 0.5.dp
}

val KitchenCardShape: Shape = RoundedRectangle(KitchenDesignTokens.CARD_RADIUS)
val KitchenFloatingShape: Shape = RoundedRectangle(KitchenDesignTokens.FLOATING_RADIUS)
val KitchenButtonShape: Shape = RoundedRectangle(KitchenDesignTokens.BUTTON_RADIUS)
val KitchenCompactButtonShape: Shape = RoundedRectangle(KitchenDesignTokens.COMPACT_BUTTON_RADIUS)
val KitchenInsetShape: Shape = RoundedRectangle(KitchenDesignTokens.INSET_RADIUS)
val KitchenBadgeShape: Shape = RoundedRectangle(KitchenDesignTokens.BADGE_RADIUS)

/**
 * Zero-bitmap clipped inner border: stroking the outline at `2 * width` while clipped to the
 * identical G2 curve renders an exact `width`-wide crisp inner edge without `Modifier.border`'s
 * Alpha8 offscreen mask bitmap.
 */
fun Modifier.kitchenClippedBorder(
    width: Dp,
    color: Color,
    shape: Shape,
): Modifier = this.drawWithCache {
    val strokePx = width.toPx()
    val outline = if (
        strokePx.isFinite() && strokePx > 0f &&
        color.alpha > 0.001f &&
        size.isSpecified &&
        size.width.isFinite() && size.width > 0f &&
        size.height.isFinite() && size.height > 0f
    ) {
        shape.createOutline(size, layoutDirection, this)
    } else {
        null
    }
    if (outline == null) {
        onDrawWithContent { drawContent() }
    } else {
        val stroke = Stroke(width = strokePx * 2f)
        val cachedPath = when (outline) {
            is Outline.Generic -> outline.path
            is Outline.Rounded -> if (outline.roundRect.isSimple) null else Path().apply { addRoundRect(outline.roundRect) }
            is Outline.Rectangle -> null
        }
        onDrawWithContent {
            drawContent()
            when {
                cachedPath != null -> drawPath(path = cachedPath, color = color, style = stroke)
                outline is Outline.Rounded -> {
                    val rr = outline.roundRect
                    drawRoundRect(
                        color = color,
                        topLeft = Offset(rr.left, rr.top),
                        size = Size(rr.width, rr.height),
                        cornerRadius = rr.topLeftCornerRadius,
                        style = stroke,
                    )
                }
                outline is Outline.Rectangle -> drawRect(
                    color = color,
                    topLeft = outline.rect.topLeft,
                    size = outline.rect.size,
                    style = stroke,
                )
            }
        }
    }
}

/**
 * GPU-blurred floating frosted glass card for overlays sitting above scrolling content
 * (for example docked progress or command bars). Uses 20dp G2 squircles and RenderEffect blur.
 */
@Composable
fun KitchenFrostedGlassCard(
    backdrop: Backdrop?,
    modifier: Modifier = Modifier,
    cornerRadius: Dp = KitchenDesignTokens.FLOATING_RADIUS,
    blurDp: Dp? = null,
    contentPadding: PaddingValues = PaddingValues(12.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    val c = LocalKitchenColors.current
    val shape: Shape = if (cornerRadius == KitchenDesignTokens.FLOATING_RADIUS) {
        KitchenFloatingShape
    } else {
        RoundedRectangle(cornerRadius)
    }
    val effectiveBlur = blurDp ?: c.floatBlurDp.dp
    val surfaceTint = if (backdrop != null) {
        if (c.isDark) c.floatSolid.copy(alpha = 0.72f) else c.floatSolid.copy(alpha = 0.76f)
    } else {
        c.floatSolid
    }
    val shadowElev = if (c.isDark) 12.dp else 7.dp

    val bgModifier = if (backdrop != null) {
        Modifier
            .shadow(
                elevation = shadowElev,
                shape = shape,
                ambientColor = Color.Black.copy(alpha = if (c.isDark) 0.32f else 0.10f),
                spotColor = Color.Black.copy(alpha = if (c.isDark) 0.38f else 0.14f),
            )
            .clip(shape)
            .kitchenSafePlainBackdrop(
                backdrop = backdrop,
                enabled = true,
                tag = "KitchenFrostedGlassCard",
                name = "floating_card_blur",
                shape = { shape },
                effects = {
                    colorControls(saturation = 1.15f)
                    blur(effectiveBlur.toPx())
                },
                onDrawSurface = {
                    drawRect(surfaceTint)
                    if (c.crystalSheen.alpha > 0.001f) {
                        drawRect(
                            brush = Brush.verticalGradient(
                                colors = listOf(c.crystalSheen, Color.Transparent),
                                startY = 0f,
                                endY = minOf(size.height, 40.dp.toPx()),
                            ),
                        )
                    }
                },
            )
            .kitchenClippedBorder(width = KitchenDesignTokens.CARD_BORDER_WIDTH, color = c.cardEdge, shape = shape)
    } else {
        Modifier
            .shadow(
                elevation = shadowElev,
                shape = shape,
                ambientColor = Color.Black.copy(alpha = 0.14f),
                spotColor = Color.Black.copy(alpha = 0.18f),
            )
            .clip(shape)
            .background(surfaceTint, shape)
            .kitchenClippedBorder(width = KitchenDesignTokens.CARD_BORDER_WIDTH, color = c.cardEdge, shape = shape)
    }

    Box(modifier = modifier.fillMaxWidth().then(bgModifier)) {
        Column(modifier = Modifier.fillMaxWidth().padding(contentPadding), content = content)
    }
}

/**
 * Borderless soft tonal inset panel (`insetFill` + 12dp G2 corners).
 */
@Composable
fun KitchenInsetPanel(
    modifier: Modifier = Modifier,
    cornerRadius: Dp = KitchenDesignTokens.INSET_RADIUS,
    fillColor: Color = LocalKitchenColors.current.insetFill,
    borderColor: Color = Color.Transparent,
    contentPadding: PaddingValues = PaddingValues(14.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    val shape = if (cornerRadius == KitchenDesignTokens.INSET_RADIUS) {
        KitchenInsetShape
    } else {
        RoundedRectangle(cornerRadius)
    }
    Column(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(fillColor, shape)
            .then(
                if (borderColor.alpha > 0.001f) {
                    Modifier.kitchenClippedBorder(width = 0.75.dp, color = borderColor, shape = shape)
                } else {
                    Modifier
                },
            )
            .padding(contentPadding),
        content = content,
    )
}
