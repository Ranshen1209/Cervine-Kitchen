package dev.cervine.kitchen.ui.liquid

import android.graphics.RuntimeShader
import android.os.Build
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.isSpecified
import androidx.compose.ui.graphics.GraphicsLayerScope
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawscope.DrawScope
import com.kyant.backdrop.Backdrop
import com.kyant.backdrop.BackdropEffectScope
import com.kyant.backdrop.drawBackdrop
import com.kyant.backdrop.drawPlainBackdrop
import com.kyant.backdrop.highlight.Highlight
import com.kyant.backdrop.shadow.InnerShadow
import com.kyant.backdrop.shadow.Shadow

internal fun Float.isPositiveFinite(): Boolean = isFinite() && this > 0f

internal fun Float.isNonNegativeFinite(): Boolean = isFinite() && this >= 0f

@RequiresApi(Build.VERSION_CODES.TIRAMISU)
internal fun createSafeRuntimeShader(
    tag: String,
    name: String,
    sksl: String,
): RuntimeShader? = try {
    RuntimeShader(sksl)
} catch (error: Throwable) {
    Log.e(tag, "Failed to compile AGSL shader '$name'", error)
    null
}

internal inline fun <T> runSafeEffect(
    tag: String,
    name: String,
    block: () -> T,
): T? = try {
    block()
} catch (error: Throwable) {
    Log.e(tag, "Effect '$name' failed; degrading gracefully", error)
    null
}

internal fun resolveLiquidTabBarScale(
    widthPx: Float,
    pressProgress: Float,
    expandPx: Float,
): Float {
    if (!widthPx.isPositiveFinite() || !pressProgress.isFinite() || !expandPx.isNonNegativeFinite()) {
        return 1f
    }
    val p = pressProgress.coerceIn(0f, 1f)
    val target = 1f + expandPx / widthPx
    if (!target.isPositiveFinite()) return 1f
    val scale = 1f + (target - 1f) * p
    return if (scale.isPositiveFinite()) scale else 1f
}

internal fun resolveLiquidPillOffsetX(
    tabValue: Float,
    tabWidth: Float,
    tabsCount: Int,
    isLtr: Boolean,
    panelOffset: Float = 0f,
): Float {
    if (!tabValue.isFinite() || !tabWidth.isPositiveFinite() || tabsCount <= 0) {
        return if (panelOffset.isFinite()) panelOffset else 0f
    }
    val clampedValue = tabValue.coerceIn(0f, (tabsCount - 1).toFloat())
    val base = if (isLtr) {
        clampedValue * tabWidth
    } else {
        ((tabsCount - 1).toFloat() - clampedValue) * tabWidth
    }
    val safePanelOffset = if (panelOffset.isFinite()) panelOffset else 0f
    val total = base + safePanelOffset
    return if (total.isFinite()) total else 0f
}

internal data class InteractiveHighlightParams(
    val width: Float,
    val height: Float,
    val radius: Float,
    val clampedX: Float,
    val clampedY: Float,
)

internal fun resolveInteractiveHighlightParams(
    widthPx: Float,
    heightPx: Float,
    posX: Float,
    posY: Float,
): InteractiveHighlightParams? {
    if (!widthPx.isPositiveFinite() || !heightPx.isPositiveFinite()) return null
    val minDim = minOf(widthPx, heightPx)
    val radius = minDim * 1.5f
    if (!radius.isPositiveFinite()) return null
    val sx = if (posX.isFinite()) posX.coerceIn(0f, widthPx) else widthPx * 0.5f
    val sy = if (posY.isFinite()) posY.coerceIn(0f, heightPx) else heightPx * 0.5f
    return InteractiveHighlightParams(widthPx, heightPx, radius, sx, sy)
}

internal fun BackdropEffectScope.hasValidBackdropSize(): Boolean =
    size.isSpecified && size.width.isPositiveFinite() && size.height.isPositiveFinite() && density.isPositiveFinite()

internal fun BackdropEffectScope.applySafeBackdropEffects(
    tag: String,
    name: String,
    block: BackdropEffectScope.() -> Unit,
) {
    if (!hasValidBackdropSize()) {
        padding = 0f
        renderEffect = null
        return
    }
    try {
        block()
    } catch (error: Throwable) {
        Log.e(tag, "Backdrop effect '$name' failed", error)
        padding = 0f
        renderEffect = null
    }
}

fun Modifier.kitchenSafePlainBackdrop(
    backdrop: Backdrop,
    enabled: Boolean,
    tag: String,
    name: String,
    shape: () -> Shape = { RectangleShape },
    effects: BackdropEffectScope.() -> Unit,
    onDrawSurface: DrawScope.() -> Unit,
): Modifier {
    if (!enabled) return this.drawBehind(onDrawSurface)
    return this.drawPlainBackdrop(
        backdrop = backdrop,
        shape = shape,
        effects = { applySafeBackdropEffects(tag, name, effects) },
        onDrawSurface = onDrawSurface,
    )
}

fun Modifier.kitchenSafeBackdrop(
    backdrop: Backdrop,
    tag: String,
    name: String,
    shape: () -> Shape,
    effects: BackdropEffectScope.() -> Unit,
    highlight: (() -> Highlight?)? = { Highlight.Default },
    shadow: (() -> Shadow?)? = { Shadow.Default },
    innerShadow: (() -> InnerShadow?)? = null,
    layerBlock: (GraphicsLayerScope.() -> Unit)? = null,
    onDrawSurface: (DrawScope.() -> Unit)? = null,
): Modifier = this.drawBackdrop(
    backdrop = backdrop,
    shape = shape,
    effects = { applySafeBackdropEffects(tag, name, effects) },
    highlight = highlight,
    shadow = shadow,
    innerShadow = innerShadow,
    layerBlock = layerBlock,
    onDrawSurface = onDrawSurface,
)
