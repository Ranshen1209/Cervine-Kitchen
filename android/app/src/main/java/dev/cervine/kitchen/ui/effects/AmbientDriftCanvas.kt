package dev.cervine.kitchen.ui.effects

import android.graphics.RuntimeShader
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.ImageBitmapConfig
import androidx.compose.ui.graphics.ShaderBrush
import androidx.compose.ui.graphics.drawscope.CanvasDrawScope
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.layer.CompositingStrategy as LayerCompositingStrategy
import androidx.compose.ui.graphics.layer.drawLayer
import androidx.compose.ui.graphics.rememberGraphicsLayer
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.LayoutDirection
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.currentStateAsState
import dev.cervine.kitchen.ui.theme.CervineBackdropMode
import dev.cervine.kitchen.ui.theme.LocalKitchenColors
import kotlin.math.ceil
import kotlin.math.cos
import kotlin.math.sin

private const val KITCHEN_AURORA_AGSL = """
uniform float2 uSize;
uniform float uViewport;
uniform float uTime;
uniform float uPulse;
uniform float uDark;
uniform float uIntensity;
uniform float uTopSpan;
layout(color) uniform half4 uBase;
layout(color) uniform half4 uVeilA;
layout(color) uniform half4 uVeilB;
layout(color) uniform half4 uVeilC;
layout(color) uniform half4 uVeilD;
layout(color) uniform half4 uGlow;

float bdHash(float2 p) {
    return fract(sin(dot(p, float2(12.9898, 78.233))) * 43758.5453);
}

float bdVeil(float2 p, float2 c, float2 r, float a) {
    float s = sin(a);
    float k = cos(a);
    float2 d = p - c;
    d = float2(k * d.x + s * d.y, k * d.y - s * d.x) / r;
    return exp(-dot(d, d));
}

float bdRibbon(float2 p, float y0, float amp, float freq, float width, float t, float ph) {
    float y = y0 + amp * sin(p.x * freq + t + ph) + amp * 0.45 * sin(p.x * freq * 1.9 - t * 0.7 + ph * 1.7);
    float d = (p.y - y) / width;
    return exp(-d * d);
}

float3 bdScreen(float3 base, float3 light, float w) {
    return 1.0 - (1.0 - base) * (1.0 - light * w);
}

half4 main(float2 fragCoord) {
    float yNorm = fragCoord.y / max(uSize.y, 1.0);
    float fadeEnd = min(uTopSpan * 1.55, 1.0);
    if (uTopSpan <= 0.55 && yNorm >= fadeEnd) {
        return half4(uBase.rgb, 1.0);
    }
    float span = max(uSize.y / max(uViewport, 1.0), 1.0);
    float grow = mix(1.0, span, 0.55);
    float ax = uSize.x / max(uViewport, 1.0);
    float2 p = fragCoord / max(uViewport, 1.0);
    float t = uTime;

    float2 q = p;
    q.x += 0.034 * sin(p.y * 3.6 / grow + t * 0.23) + 0.016 * sin(p.y * 8.4 / grow - t * 0.31);
    q.y += 0.028 * sin(p.x * 4.8 - t * 0.19) + 0.014 * sin(p.x * 10.6 + t * 0.27);

    float wA = bdVeil(q, float2(ax * 0.08 + 0.07 * sin(t * 0.11), 0.17 + 0.05 * cos(t * 0.09)),
        float2(0.46, 0.30), 0.55 + 0.18 * sin(t * 0.07));
    float wC = bdVeil(q, float2(ax * 0.96 + 0.04 * sin(t * 0.12), 0.10 + 0.04 * sin(t * 0.15)),
        float2(0.34, 0.26), -0.45);
    float wE = bdVeil(q, float2(ax * 0.50 + 0.08 * sin(t * 0.09 + 1.3), 0.27 + 0.04 * cos(t * 0.12)),
        float2(0.30, 0.15), -0.3 + 0.2 * sin(t * 0.05));
    float r1 = bdRibbon(q, 0.36, 0.05, 5.6, 0.060, t * 0.21, 0.0);
    float wB = bdVeil(q, float2(ax * 0.98 + 0.06 * cos(t * 0.13), 0.30 + span * 0.24 + 0.06 * sin(t * 0.10)),
        float2(0.40, 0.33) * grow, -0.65 + 0.12 * cos(t * 0.06));
    float wD = bdVeil(q, float2(ax * 0.04 + 0.05 * sin(t * 0.08), span * 0.80 + 0.05 * cos(t * 0.10)),
        float2(0.50, 0.34) * grow, 0.18);
    float r2 = bdRibbon(q, 0.20 + span * 0.46, 0.06 * grow, 4.4, 0.085 * grow, -t * 0.17, 2.1);

    float3 baseCol = float3(uBase.rgb);
    float3 col = baseCol;
    col = mix(col, float3(uVeilD.rgb), wD * float(uVeilD.a));
    col = mix(col, float3(uVeilC.rgb), wC * float(uVeilC.a));
    col = mix(col, float3(uVeilA.rgb), wA * float(uVeilA.a));
    col = mix(col, float3(uVeilB.rgb), wB * float(uVeilB.a));
    col = mix(col, float3(uVeilB.rgb), r2 * float(uVeilB.a) * 0.55);

    float breathe = 0.5 + 0.5 * sin(t * 1.4);
    float glow = float(uGlow.a) * (1.0 + uPulse * 0.35 * breathe);
    col = bdScreen(col, float3(uGlow.rgb), clamp(wE * glow + r1 * glow * 0.42, 0.0, 1.0));

    float fullBlend = smoothstep(0.55, 1.0, uTopSpan);
    float ambientFade = 1.0 - smoothstep(uTopSpan * 0.45, fadeEnd, yNorm);
    float verticalMask = mix(ambientFade, 1.0, fullBlend);
    col = mix(baseCol, col, clamp(uIntensity * verticalMask, 0.0, 1.0));

    float2 v = (p - float2(ax * 0.5, span * 0.5)) / float2(max(ax, 0.01), max(span, 0.01));
    float vig = smoothstep(0.35, 0.95, length(v * float2(1.25, 1.0)));
    col *= 1.0 - vig * mix(0.035, 0.22, uDark) * mix(0.35, 1.0, uIntensity) * verticalMask;

    float n = bdHash(fragCoord + fract(t) * 61.0) + bdHash(fragCoord * 1.37 + 17.0) - 1.0;
    col += (n / 255.0) * smoothstep(0.0, 0.05, verticalMask);
    return half4(half3(clamp(col, 0.0, 1.0)), 1.0);
}
"""

private object QuietBackdropCache {
    private val cache = object : LinkedHashMap<Long, ImageBitmap>(12, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<Long, ImageBitmap>?): Boolean = size > 12
    }

    fun get(
        base: Color,
        veilA: Color,
        veilB: Color,
        veilC: Color,
        glow: Color,
    ): ImageBitmap {
        val key = (base.toArgb().toLong() shl 32) xor
            (veilA.toArgb().toLong() and 0xFFFFFFFFL) xor
            (glow.toArgb().toLong().rotateLeft(13))
        synchronized(cache) {
            cache[key]?.let { return it }
        }
        val width = 180
        val height = 360
        val bmp = ImageBitmap(width, height, ImageBitmapConfig.Argb8888)
        val canvas = androidx.compose.ui.graphics.Canvas(bmp)
        CanvasDrawScope().draw(
            density = Density(1f, 1f),
            layoutDirection = LayoutDirection.Ltr,
            canvas = canvas,
            size = Size(width.toFloat(), height.toFloat()),
        ) {
            val w = size.width
            val h = size.height
            drawRect(base)
            fun quietVeil(color: Color, cx: Float, cy: Float, radius: Float, scale: Float) {
                val a = (color.alpha * scale).coerceIn(0f, 1f)
                drawRect(
                    Brush.radialGradient(
                        0f to color.copy(alpha = a),
                        0.5f to color.copy(alpha = a * 0.42f),
                        1f to Color.Transparent,
                        center = Offset(cx, cy),
                        radius = radius,
                    ),
                )
            }
            quietVeil(veilA, w * 0.12f, h * 0.14f, h * 0.38f, 0.44f)
            quietVeil(veilC, w * 0.92f, h * 0.10f, h * 0.30f, 0.36f)
            quietVeil(veilB, w * 0.85f, h * 0.42f, h * 0.32f, 0.24f)
            quietVeil(glow, w * 0.48f, h * 0.20f, h * 0.22f, 0.26f)
            drawRect(
                Brush.verticalGradient(
                    0f to Color.Transparent,
                    0.48f to base.copy(alpha = 0.55f),
                    0.85f to base.copy(alpha = 0.92f),
                    1f to base,
                ),
            )
        }
        synchronized(cache) {
            cache[key] = bmp
        }
        return bmp
    }
}

/**
 * Three-tier living aurora backdrop aligned with Cervine Settings:
 * - [CervineBackdropMode.FULL]: full-viewport half-res AGSL aurora field and ribbons
 * - [CervineBackdropMode.AMBIENT]: restrained upper-45% 60%-intensity slow-drift field
 * - [CervineBackdropMode.QUIET]: cached low-res static bitmap with zero ongoing shader frames
 */
@Composable
fun AmbientDriftCanvas(
    backdropMode: CervineBackdropMode,
    overlayBlocking: Boolean,
    pulse: Float = 0f,
    modifier: Modifier = Modifier,
) {
    val colors = LocalKitchenColors.current
    val context = LocalContext.current
    val lifecycleState by LocalLifecycleOwner.current.lifecycle.currentStateAsState()

    if (backdropMode == CervineBackdropMode.QUIET) {
        val staticBitmap = remember(colors.bg, colors.orb1, colors.orb2, colors.orb3, colors.glow) {
            QuietBackdropCache.get(colors.bg, colors.orb1, colors.orb2, colors.orb3, colors.glow)
        }
        Box(
            modifier = modifier
                .fillMaxSize()
                .drawBehind {
                    val w = size.width
                    val h = size.height
                    if (w <= 1f || h <= 1f || !w.isFinite() || !h.isFinite()) return@drawBehind
                    drawImage(
                        image = staticBitmap,
                        dstSize = IntSize(w.toInt().coerceAtLeast(1), h.toInt().coerceAtLeast(1)),
                        filterQuality = FilterQuality.Low,
                    )
                },
        )
        return
    }

    val spec = tween<Color>(durationMillis = 480, easing = FastOutSlowInEasing)
    val base by animateColorAsState(colors.bg, spec, label = "auroraBase")
    val veilA by animateColorAsState(colors.orb1, spec, label = "auroraVeilA")
    val veilB by animateColorAsState(colors.orb2, spec, label = "auroraVeilB")
    val veilC by animateColorAsState(colors.orb3, spec, label = "auroraVeilC")
    val veilD by animateColorAsState(colors.veilD, spec, label = "auroraVeilD")
    val glow by animateColorAsState(colors.glow, spec, label = "auroraGlow")

    val targetIntensity = if (backdropMode == CervineBackdropMode.FULL) 1f else 0.60f
    val targetTopSpan = if (backdropMode == CervineBackdropMode.FULL) 1f else 0.45f
    val intensity by animateFloatAsState(targetIntensity, tween(520, easing = FastOutSlowInEasing), label = "auroraIntensity")
    val topSpan by animateFloatAsState(targetTopSpan, tween(520, easing = FastOutSlowInEasing), label = "auroraTopSpan")
    val pulseLevel by animateFloatAsState(pulse.coerceIn(0f, 1f), tween(650), label = "auroraPulse")

    val powerSave = remember(lifecycleState) {
        runCatching { context.getSystemService(PowerManager::class.java)?.isPowerSaveMode == true }
            .getOrDefault(false)
    }
    val animDisabled = remember(lifecycleState) {
        runCatching {
            Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
        }.getOrDefault(false)
    }

    val shouldAnimate = !overlayBlocking &&
        !powerSave &&
        !animDisabled &&
        lifecycleState == Lifecycle.State.RESUMED

    val driftSpeed = if (backdropMode == CervineBackdropMode.FULL) {
        if (pulse > 0.5f) 1.35f else 0.85f
    } else {
        0.30f
    }

    var timeSec by remember { mutableFloatStateOf(17.5f) }

    LaunchedEffect(shouldAnimate, driftSpeed) {
        if (!shouldAnimate) return@LaunchedEffect
        var lastNs = withFrameNanos { it }
        val stepNs = if (pulse > 0.01f) 16_666_666L else 33_333_333L
        while (true) {
            withFrameNanos { now ->
                val dt = now - lastNs
                if (dt >= stepNs) {
                    val clampedDt = dt.coerceAtMost(120_000_000L)
                    timeSec += (clampedDt / 1_000_000_000f) * driftSpeed
                    lastNs = now
                }
            }
        }
    }

    val shader = remember {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            runCatching { RuntimeShader(KITCHEN_AURORA_AGSL) }.getOrNull()
        } else {
            null
        }
    }
    val shaderBrush = remember(shader) { shader?.let { ShaderBrush(it) } }
    val halfResLayer = if (shader != null) {
        rememberGraphicsLayer().apply {
            compositingStrategy = LayerCompositingStrategy.Offscreen
        }
    } else {
        null
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .graphicsLayer()
            .drawBehind {
                val w = size.width
                val h = size.height
                if (w <= 1f || h <= 1f || !w.isFinite() || !h.isFinite()) return@drawBehind

                val activeHeight = if (topSpan <= 0.55f) {
                    (h * (topSpan * 1.55f).coerceAtMost(1f)).coerceAtLeast(1f)
                } else {
                    h
                }

                val drewAgsl = if (
                    Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
                    shader != null &&
                    shaderBrush != null &&
                    halfResLayer != null
                ) {
                    runCatching {
                        val halfScale = 0.5f
                        val halfW = ceil(w * halfScale).toInt().coerceAtLeast(1)
                        val halfActiveH = ceil(activeHeight * halfScale).toInt().coerceAtLeast(1)
                        val viewport = maxOf(w, h) * halfScale
                        shader.setFloatUniform("uSize", w * halfScale, h * halfScale)
                        shader.setFloatUniform("uViewport", viewport)
                        shader.setFloatUniform("uTime", timeSec)
                        shader.setFloatUniform("uPulse", pulseLevel)
                        shader.setFloatUniform("uDark", if (colors.isDark) 1f else 0f)
                        shader.setFloatUniform("uIntensity", intensity)
                        shader.setFloatUniform("uTopSpan", topSpan)
                        shader.setColorUniform("uBase", base.toArgb())
                        shader.setColorUniform("uVeilA", veilA.toArgb())
                        shader.setColorUniform("uVeilB", veilB.toArgb())
                        shader.setColorUniform("uVeilC", veilC.toArgb())
                        shader.setColorUniform("uVeilD", veilD.toArgb())
                        shader.setColorUniform("uGlow", glow.toArgb())

                        halfResLayer.record(
                            density = this,
                            layoutDirection = layoutDirection,
                            size = IntSize(halfW, halfActiveH),
                        ) {
                            drawRect(shaderBrush)
                        }
                        val layerBottomPx = halfActiveH * 2f
                        if (layerBottomPx < h) {
                            val bottomStartY = (layerBottomPx - 1f).coerceIn(0f, h)
                            drawRect(
                                color = base,
                                topLeft = Offset(0f, bottomStartY),
                                size = Size(w, (h - bottomStartY).coerceAtLeast(0f)),
                            )
                        }
                        scale(scaleX = 2f, scaleY = 2f, pivot = Offset.Zero) {
                            drawLayer(halfResLayer)
                        }
                        true
                    }.getOrDefault(false)
                } else {
                    false
                }

                if (!drewAgsl) {
                    drawFallbackAurora(
                        base = base,
                        veilA = veilA,
                        veilB = veilB,
                        veilC = veilC,
                        veilD = veilD,
                        glow = glow,
                        time = timeSec,
                        intensity = intensity,
                    )
                }
            },
    )
}

private fun DrawScope.drawFallbackAurora(
    base: Color,
    veilA: Color,
    veilB: Color,
    veilC: Color,
    veilD: Color,
    glow: Color,
    time: Float,
    intensity: Float,
) {
    val w = size.width
    val h = size.height
    val span = maxOf(w, h)
    drawRect(base)

    fun veil(color: Color, cx: Float, cy: Float, radius: Float) {
        val a = (color.alpha * intensity).coerceIn(0f, 1f)
        drawRect(
            Brush.radialGradient(
                0f to color.copy(alpha = a),
                0.48f to color.copy(alpha = a * 0.48f),
                1f to Color.Transparent,
                center = Offset(cx, cy),
                radius = radius,
            ),
        )
    }

    veil(veilD, w * 0.08f + span * 0.03f * sin(time * 0.08f), h * 0.82f + span * 0.03f * cos(time * 0.10f), span * 0.50f)
    veil(veilC, w * 0.92f + span * 0.02f * sin(time * 0.12f), h * 0.12f + span * 0.02f * sin(time * 0.15f), span * 0.38f)
    veil(veilA, w * 0.14f + span * 0.04f * sin(time * 0.11f), h * 0.18f + span * 0.03f * cos(time * 0.09f), span * 0.48f)
    veil(veilB, w * 0.90f + span * 0.03f * cos(time * 0.13f), h * 0.68f + span * 0.04f * sin(time * 0.10f), span * 0.46f)
    veil(glow, w * 0.50f, h * 0.26f, span * 0.30f)
}
