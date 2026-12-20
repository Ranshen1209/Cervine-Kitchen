package dev.cervine.kitchen.ui.effects

import android.graphics.BlendMode as AndroidBlendMode
import android.graphics.RenderEffect as AndroidRenderEffect
import android.graphics.RuntimeShader
import android.graphics.Shader
import android.os.Build
import androidx.annotation.RequiresApi
import kotlin.math.roundToInt
import kotlin.math.sqrt

/**
 * 3-band cascaded AGSL progressive vertical Gaussian blur (API 33+) matching Cervine UI spec,
 * with graceful RenderEffect Gaussian blur fallback on Android 12 (API 31-32).
 */
private const val TOP_PROGRESSIVE_BLUR_AGSL = """
uniform shader content;
uniform float height;
uniform float fadeStart;
uniform float fadeEnd;
uniform float band;

half4 main(float2 coord) {
    if (coord.y < 0.0 || coord.y >= fadeEnd || coord.y > height) {
        return half4(0.0);
    }
    float span = max(fadeEnd - fadeStart, 1.0);
    float u = clamp((fadeEnd - coord.y) / span, 0.0, 1.0);

    float b1 = smoothstep(0.00, 0.34, u);
    float b2 = smoothstep(0.24, 0.60, u);
    float b3 = smoothstep(0.46, 0.88, u);

    float w1 = b1 * (1.0 - b2);
    float w2 = b1 * b2 * (1.0 - b3);
    float w3 = b1 * b2 * b3;

    float w = band < 1.5 ? w1 : (band < 2.5 ? w2 : w3);
    if (w <= 0.001) {
        return half4(0.0);
    }
    return content.eval(coord) * half(w);
}
"""

private data class BlurCacheKey(
    val heightInt: Int,
    val fadeStartInt: Int,
    val fadeEndInt: Int,
    val densityBucket: Int,
)

class ProgressiveTopBlurHolder {
    private var lastKey: BlurCacheKey? = null
    private var cachedEffect: AndroidRenderEffect? = null

    fun resolve(heightPx: Float, fadeStartPx: Float, fadeEndPx: Float, density: Float): AndroidRenderEffect? {
        if (!heightPx.isFinite() || !fadeStartPx.isFinite() || !fadeEndPx.isFinite() || !density.isFinite()) {
            return null
        }
        if (heightPx < 4f || fadeEndPx <= fadeStartPx + 1f || density <= 0.1f) {
            return null
        }

        val key = BlurCacheKey(
            heightInt = heightPx.roundToInt().coerceAtLeast(4),
            fadeStartInt = fadeStartPx.roundToInt().coerceAtLeast(0),
            fadeEndInt = fadeEndPx.roundToInt().coerceAtLeast(4),
            densityBucket = (density * 100f).roundToInt(),
        )
        if (key == lastKey) return cachedEffect

        val built = runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                buildAgslProgressiveBlur(key, density)
            } else {
                buildApi31Blur(density)
            }
        }.getOrNull()

        lastKey = key
        cachedEffect = built
        return built
    }

    private fun buildApi31Blur(density: Float): AndroidRenderEffect {
        val radius = (18f * density).coerceIn(4f, 64f)
        return AndroidRenderEffect.createBlurEffect(radius, radius, Shader.TileMode.CLAMP)
    }

    @RequiresApi(Build.VERSION_CODES.TIRAMISU)
    private fun buildAgslProgressiveBlur(key: BlurCacheKey, density: Float): AndroidRenderEffect? {
        val r1 = (4.0f * density).coerceIn(1.5f, 40f)
        val r2 = (10.5f * density).coerceIn(r1 + 0.5f, 72f)
        val r3 = (20.0f * density).coerceIn(r2 + 0.5f, 110f)

        val r2Delta = sqrt((r2 * r2 - r1 * r1).coerceAtLeast(0.01f))
        val r3Delta = sqrt((r3 * r3 - r2 * r2).coerceAtLeast(0.01f))

        fun bandShader(bandId: Float): AndroidRenderEffect {
            val shader = RuntimeShader(TOP_PROGRESSIVE_BLUR_AGSL)
            shader.setFloatUniform("height", key.heightInt.toFloat())
            shader.setFloatUniform("fadeStart", key.fadeStartInt.toFloat())
            shader.setFloatUniform("fadeEnd", key.fadeEndInt.toFloat())
            shader.setFloatUniform("band", bandId)
            return AndroidRenderEffect.createRuntimeShaderEffect(shader, "content")
        }

        val blur1 = AndroidRenderEffect.createBlurEffect(r1, r1, Shader.TileMode.CLAMP)
        val blur2 = AndroidRenderEffect.createChainEffect(
            AndroidRenderEffect.createBlurEffect(r2Delta, r2Delta, Shader.TileMode.CLAMP),
            blur1,
        )
        val blur3 = AndroidRenderEffect.createChainEffect(
            AndroidRenderEffect.createBlurEffect(r3Delta, r3Delta, Shader.TileMode.CLAMP),
            blur2,
        )

        val part1 = AndroidRenderEffect.createChainEffect(bandShader(1f), blur1)
        val part2 = AndroidRenderEffect.createChainEffect(bandShader(2f), blur2)
        val part3 = AndroidRenderEffect.createChainEffect(bandShader(3f), blur3)

        val sum12 = AndroidRenderEffect.createBlendModeEffect(part1, part2, AndroidBlendMode.PLUS)
        return AndroidRenderEffect.createBlendModeEffect(sum12, part3, AndroidBlendMode.PLUS)
    }
}
