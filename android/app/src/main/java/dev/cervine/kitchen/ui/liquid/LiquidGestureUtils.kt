package dev.cervine.kitchen.ui.liquid

import android.os.Build
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.geometry.isSpecified
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.input.pointer.AwaitPointerEventScope
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.PointerId
import androidx.compose.ui.input.pointer.PointerInputChange
import androidx.compose.ui.input.pointer.PointerInputScope
import androidx.compose.ui.input.pointer.changedToUpIgnoreConsumed
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.positionChange
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.util.fastFirstOrNull
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.android.awaitFrame
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.exp

// Adapted from Kyant0/AndroidLiquidGlass 1.0.6 (Apache-2.0) and tuned for 120/144Hz zero-jank dragging.
internal suspend fun PointerInputScope.inspectDragGestures(
    onDragStart: (down: PointerInputChange) -> Unit = {},
    onDragEnd: (change: PointerInputChange) -> Unit = {},
    onDragCancel: () -> Unit = {},
    onDrag: (change: PointerInputChange, dragAmount: Offset) -> Unit,
) {
    awaitEachGesture {
        val initialDown = awaitFirstDown(false, PointerEventPass.Initial)
        val down = awaitFirstDown(false)
        val drag = initialDown

        onDragStart(down)
        onDrag(drag, Offset.Zero)
        val upEvent = drag(
            pointerId = drag.id,
            onDrag = { change ->
                val delta = change.positionChange()
                if (delta != Offset.Zero) {
                    change.consume()
                    onDrag(change, delta)
                }
            },
        )
        if (upEvent == null) {
            onDragCancel()
        } else {
            onDragEnd(upEvent)
        }
    }
}

private suspend inline fun AwaitPointerEventScope.drag(
    pointerId: PointerId,
    onDrag: (PointerInputChange) -> Unit,
): PointerInputChange? {
    val isPointerUp = currentEvent.changes.fastFirstOrNull { it.id == pointerId }?.pressed != true
    if (isPointerUp) return null
    var pointer = pointerId
    while (true) {
        val change = awaitDragOrUp(pointer) ?: return null
        if (change.isConsumed) return null
        if (change.changedToUpIgnoreConsumed()) return change
        onDrag(change)
        pointer = change.id
    }
}

private suspend inline fun AwaitPointerEventScope.awaitDragOrUp(
    pointerId: PointerId,
): PointerInputChange? {
    var pointer = pointerId
    while (true) {
        val event = awaitPointerEvent()
        val dragEvent = event.changes.fastFirstOrNull { it.id == pointer } ?: return null
        if (dragEvent.changedToUpIgnoreConsumed()) {
            val otherDown = event.changes.fastFirstOrNull { it.pressed }
            if (otherDown == null) {
                return dragEvent
            } else {
                pointer = otherDown.id
            }
        } else if (dragEvent.previousPosition != dragEvent.position) {
            return dragEvent
        }
    }
}

internal class DampedDragAnimation(
    private val animationScope: CoroutineScope,
    val initialValue: Float,
    val valueRange: ClosedRange<Float>,
    val visibilityThreshold: Float,
    val initialScale: Float,
    val pressedScale: Float,
    val onDragStarted: DampedDragAnimation.(position: Offset) -> Unit,
    val onDragStopped: DampedDragAnimation.() -> Unit,
    val onDrag: DampedDragAnimation.(size: IntSize, dragAmount: Offset) -> Unit,
    private val onDragFrame: (DampedDragAnimation.() -> Unit)? = null,
) {
    private val valueAnimationSpec = spring(1f, 1000f, visibilityThreshold)
    private val velocityAnimationSpec = spring(0.65f, 360f, visibilityThreshold * 10f)
    private val pressProgressAnimationSpec = spring(1f, 1000f, 0.001f)
    private val pressScaleXAnimationSpec = spring(0.65f, 300f, 0.001f)
    private val pressScaleYAnimationSpec = spring(0.72f, 300f, 0.001f)
    // Critically damped release spring prevents underdamped zero-crossings around 1.0f.
    private val releaseScaleAnimationSpec = spring(1f, 520f, 0.001f)

    private val valueAnimation = Animatable(initialValue, visibilityThreshold)
    private val velocityAnimation = Animatable(0f, 5f)
    private val pressProgressAnimation = Animatable(0f, 0.001f)
    private val scaleXAnimation = Animatable(initialScale, 0.001f)
    private val scaleYAnimation = Animatable(initialScale, 0.001f)

    // Synchronous drag target prevents losing high-frequency touch deltas (240/480Hz) before coroutines start.
    @Volatile
    private var desiredTargetValue: Float = initialValue.coerceIn(valueRange)
    private var smoothedVelocity: Float = 0f

    private var pressJob: Job? = null
    private var releaseJob: Job? = null
    private var valueJob: Job? = null
    private var velocityJob: Job? = null
    private var dragTrackingJob: Job? = null

    var isLensActive: Boolean by mutableStateOf(false)
        private set

    val value: Float get() = valueAnimation.value
    val targetValue: Float get() = desiredTargetValue
    val pressProgress: Float get() = pressProgressAnimation.value
    val scaleX: Float get() = scaleXAnimation.value
    val scaleY: Float get() = scaleYAnimation.value
    val velocity: Float get() = velocityAnimation.value

    val modifier: Modifier = Modifier.pointerInput(Unit) {
        inspectDragGestures(
            onDragStart = { down ->
                onDragStarted(down.position)
                press()
            },
            onDragEnd = {
                onDragStopped()
                release()
            },
            onDragCancel = {
                onDragStopped()
                release()
            },
        ) { _, dragAmount ->
            onDrag(size, dragAmount)
        }
    }

    fun press() {
        releaseJob?.cancel()
        releaseJob = null
        pressJob?.cancel()
        valueJob?.cancel()
        valueJob = null
        velocityJob?.cancel()
        velocityJob = null
        desiredTargetValue = valueAnimation.value.coerceIn(valueRange)
        smoothedVelocity = 0f
        isLensActive = true
        startDragTrackingLoop()
        pressJob = animationScope.launch {
            coroutineScope {
                launch { pressProgressAnimation.animateTo(1f, pressProgressAnimationSpec) }
                launch { scaleXAnimation.animateTo(pressedScale, pressScaleXAnimationSpec) }
                launch { scaleYAnimation.animateTo(pressedScale, pressScaleYAnimationSpec) }
            }
        }
    }

    fun release() {
        dragTrackingJob?.cancel()
        dragTrackingJob = null
        pressJob?.cancel()
        pressJob = null
        releaseJob?.cancel()
        releaseJob = animationScope.launch {
            awaitFrame()
            val span = (valueRange.endInclusive - valueRange.start).coerceAtLeast(0f)
            val threshold = (span * 0.025f).coerceAtLeast(visibilityThreshold)
            if (abs(valueAnimation.value - desiredTargetValue) >= threshold) {
                snapshotFlow { valueAnimation.value }
                    .filter { abs(it - desiredTargetValue) < threshold }
                    .first()
            }
            coroutineScope {
                launch { pressProgressAnimation.animateTo(0f, pressProgressAnimationSpec) }
                launch { scaleXAnimation.animateTo(initialScale, releaseScaleAnimationSpec) }
                launch { scaleYAnimation.animateTo(initialScale, releaseScaleAnimationSpec) }
            }
            isLensActive = false
        }
    }

    fun updateValue(value: Float) {
        val clamped = value.coerceIn(valueRange)
        desiredTargetValue = clamped
        if (dragTrackingJob?.isActive == true) {
            // Single VSync frame loop consumes desiredTargetValue with zero per-event coroutine churn.
            return
        }
        valueJob?.cancel()
        valueJob = animationScope.launch {
            valueAnimation.animateTo(clamped, valueAnimationSpec)
        }
    }

    /**
     * Smoothly glides the active pill to [value] without engaging press/lens magnification.
     * Used for tap-to-switch transitions and post-drag settle targets so borders never flash.
     */
    fun glideToValue(value: Float) {
        dragTrackingJob?.cancel()
        dragTrackingJob = null
        val clamped = value.coerceIn(valueRange)
        desiredTargetValue = clamped
        valueJob?.cancel()
        valueJob = animationScope.launch {
            valueAnimation.animateTo(clamped, valueAnimationSpec)
        }
        if (velocity != 0f || smoothedVelocity != 0f) {
            smoothedVelocity = 0f
            velocityJob?.cancel()
            velocityJob = animationScope.launch {
                velocityAnimation.animateTo(0f, velocityAnimationSpec)
            }
        }
    }

    private fun startDragTrackingLoop() {
        dragTrackingJob?.cancel()
        dragTrackingJob = animationScope.launch {
            var lastFrameNs = 0L
            while (isActive) {
                val frameNs = withFrameNanos { it }
                if (lastFrameNs == 0L) {
                    lastFrameNs = frameNs
                    continue
                }
                val dt = ((frameNs - lastFrameNs) / 1_000_000_000f).coerceIn(0.001f, 0.05f)
                lastFrameNs = frameNs

                val current = valueAnimation.value
                val target = desiredTargetValue
                val diff = target - current
                val nextValue = if (abs(diff) <= visibilityThreshold) {
                    target
                } else {
                    // Tight critically damped exponential tracking: feels liquid yet glued to finger at 60-144Hz.
                    val alpha = 1f - exp(-42f * dt)
                    (current + diff * alpha).coerceIn(valueRange)
                }
                if (nextValue != current) {
                    valueAnimation.snapTo(nextValue)
                }
                updateVelocity(dt, current, nextValue)
                onDragFrame?.invoke(this@DampedDragAnimation)
            }
        }
    }

    private suspend fun updateVelocity(dt: Float, previousValue: Float, nextValue: Float) {
        val span = valueRange.endInclusive - valueRange.start
        if (span <= 0f) return
        val instantVelocity = ((nextValue - previousValue) / dt) / span
        val velAlpha = 1f - exp(-18f * dt)
        val nextVelocity = smoothedVelocity + (instantVelocity - smoothedVelocity) * velAlpha
        smoothedVelocity = if (abs(nextVelocity) < 0.005f) 0f else nextVelocity
        if (abs(smoothedVelocity - velocityAnimation.value) >= 0.005f || (smoothedVelocity == 0f && velocityAnimation.value != 0f)) {
            velocityAnimation.snapTo(smoothedVelocity)
        }
    }
}

internal class InteractiveHighlight(
    val animationScope: CoroutineScope,
    val position: (size: Size, offset: Offset) -> Offset = { _, offset -> offset },
) {
    private val pressProgressAnimationSpec = spring(0.65f, 360f, 0.001f)
    private val pressProgressAnimation = Animatable(0f, 0.001f)
    private var pressJob: Job? = null

    val pressProgress: Float get() = pressProgressAnimation.value

    private val shader = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        createSafeRuntimeShader(
            tag = "InteractiveHighlight",
            name = "tab_press_glow",
            sksl = """
uniform float2 size;
layout(color) uniform half4 color;
uniform float radius;
uniform float2 position;

half4 main(float2 coord) {
    float dist = distance(coord, position);
    float intensity = smoothstep(radius, radius * 0.5, dist);
    return color * intensity;
}""",
        )
    } else {
        null
    }

    private val cachedShaderBrush: ShaderBrush? = shader?.let { ShaderBrush(it) }

    fun setPressed(pressed: Boolean) {
        pressJob?.cancel()
        pressJob = animationScope.launch {
            pressProgressAnimation.animateTo(if (pressed) 1f else 0f, pressProgressAnimationSpec)
        }
    }

    val modifier: Modifier = Modifier.drawWithContent {
        val progress = pressProgressAnimation.value
        if (progress > 0f && size.isSpecified) {
            val activeShader = shader
            val activeBrush = cachedShaderBrush
            val drewShader = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU && activeShader != null && activeBrush != null) {
                val pos = position(size, Offset.Zero)
                val params = resolveInteractiveHighlightParams(size.width, size.height, pos.x, pos.y)
                if (params != null) {
                    runSafeEffect("InteractiveHighlight", "tab_press_glow_draw") {
                        drawRect(Color.White.copy(0.08f * progress), blendMode = BlendMode.Plus)
                        activeShader.setFloatUniform("size", params.width, params.height)
                        activeShader.setColorUniform("color", Color.White.copy(0.15f * progress).toArgb())
                        activeShader.setFloatUniform("radius", params.radius)
                        activeShader.setFloatUniform("position", params.clampedX, params.clampedY)
                        drawRect(activeBrush, blendMode = BlendMode.Plus)
                        true
                    } == true
                } else {
                    false
                }
            } else {
                false
            }
            if (!drewShader) {
                drawRect(Color.White.copy(0.25f * progress), blendMode = BlendMode.Plus)
            }
        }
        drawContent()
    }
}
