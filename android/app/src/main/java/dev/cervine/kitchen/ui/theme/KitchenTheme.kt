package dev.cervine.kitchen.ui.theme

import android.content.Context
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.material3.LocalContentColor as M3LocalContentColor
import top.yukonga.miuix.kmp.theme.LocalContentColor as MiuixLocalContentColor
import top.yukonga.miuix.kmp.theme.MiuixTheme

@Immutable
data class KitchenAppearanceConfig(
    val themeId: CervineThemeId = CervineThemeId.GRAPHITE,
    val darkMode: CervineDarkMode = CervineDarkMode.SYSTEM,
    val backdropMode: CervineBackdropMode = CervineBackdropMode.FULL,
    val syncWidgets: Boolean = true,
)

val LocalKitchenColors = compositionLocalOf {
    KitchenTokenFactory.resolve(CervineThemeId.GRAPHITE, isDark = false)
}

val LocalBackdropTone = compositionLocalOf { CervineToneKind.IDLE }

@Composable
fun resolveDarkTheme(darkMode: CervineDarkMode): Boolean =
    darkMode.resolveDark(isSystemInDarkTheme())

/**
 * Reads Android 12+ (API 31+) Monet wallpaper dynamic accent pair (`system_accent1_200` for dark
 * and `system_accent1_600` for light). Returns null if unavailable or translucent.
 */
fun readDynamicAccentPair(context: Context): Pair<Int, Int>? = runCatching {
    val darkAccent = context.getColor(android.R.color.system_accent1_200)
    val lightAccent = context.getColor(android.R.color.system_accent1_600)
    if (CervineColorMath.alpha(darkAccent) < 0xFF || CervineColorMath.alpha(lightAccent) < 0xFF) {
        null
    } else {
        darkAccent to lightAccent
    }
}.getOrNull()

/**
 * Reads Android 12+ (API 31+) Monet accent triad (`accent1/2/3`) for the Dynamic Color theme swatch.
 */
fun readDynamicSwatchTriad(context: Context, dark: Boolean): Triple<Int, Int, Int>? = runCatching {
    val a1 = context.getColor(
        if (dark) android.R.color.system_accent1_300 else android.R.color.system_accent1_400,
    )
    val a2 = context.getColor(
        if (dark) android.R.color.system_accent2_300 else android.R.color.system_accent2_400,
    )
    val a3 = context.getColor(
        if (dark) android.R.color.system_accent3_300 else android.R.color.system_accent3_400,
    )
    if (CervineColorMath.alpha(a1) < 0xFF ||
        CervineColorMath.alpha(a2) < 0xFF ||
        CervineColorMath.alpha(a3) < 0xFF
    ) {
        null
    } else {
        Triple(a1, a2, a3)
    }
}.getOrNull()

private object KitchenDisplayFontCache {
    @Volatile
    private var cached: FontFamily? = null

    fun get(context: Context): FontFamily {
        cached?.let { return it }
        val loaded = runCatching {
            FontFamily(
                Font(
                    path = "fonts/google_sans_flex_display.ttf",
                    assetManager = (context.applicationContext ?: context).assets,
                    weight = FontWeight.SemiBold,
                ),
            )
        }.getOrDefault(FontFamily.SansSerif)
        cached = loaded
        return loaded
    }
}

@Composable
fun rememberKitchenDisplayFontFamily(): FontFamily {
    val context = LocalContext.current
    return remember(context) { KitchenDisplayFontCache.get(context) }
}

/**
 * Root theme host for Cervine Kitchen:
 * - OKLab-interpolated multi-theme token transitions (420ms FastOutSlowInEasing) across all 9 themes
 * - Default Warm Graphite workbench identity plus native Android 12+ Monet Dynamic Color
 * - Full Miuix 0.8.8 [MiuixTheme] color scheme for native HyperOS switches, sheets, and dialogs
 */
@Composable
fun CervineKitchenTheme(
    appearance: KitchenAppearanceConfig,
    backdropTone: CervineToneKind = CervineToneKind.IDLE,
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val systemDark = isSystemInDarkTheme()
    val isDark = appearance.darkMode.resolveDark(systemDark)
    val dynamicPair = remember(context, appearance.themeId, systemDark) {
        if (appearance.themeId == CervineThemeId.DYNAMIC) readDynamicAccentPair(context) else null
    }
    val seed = remember(appearance.themeId, dynamicPair) {
        CervineThemeEngine.resolveSeed(appearance.themeId, dynamicPair?.first, dynamicPair?.second)
    }
    val targetDerived = remember(seed, isDark) {
        CervineThemeEngine.deriveTokens(seed, isDark)
    }
    val backdropPalette = remember(seed, backdropTone, isDark) {
        CervineThemeEngine.deriveBackdropPalette(seed, backdropTone, isDark)
    }

    var previousDerived by remember { mutableStateOf(targetDerived) }
    var currentTarget by remember { mutableStateOf(targetDerived) }
    val progress = remember { Animatable(1f) }

    LaunchedEffect(targetDerived) {
        if (targetDerived == currentTarget) return@LaunchedEffect
        previousDerived = CervineThemeEngine.lerpTokens(previousDerived, currentTarget, progress.value)
        currentTarget = targetDerived
        progress.snapTo(0f)
        progress.animateTo(
            targetValue = 1f,
            animationSpec = tween(durationMillis = 420, easing = FastOutSlowInEasing),
        )
        previousDerived = currentTarget
    }

    val interpolated = CervineThemeEngine.lerpTokens(previousDerived, currentTarget, progress.value)
    val tokens = KitchenTokenFactory.fromDerived(interpolated, backdropPalette)
    val miuixColors = KitchenTokenFactory.toMiuixColors(interpolated)

    MiuixTheme(colors = miuixColors) {
        CompositionLocalProvider(
            LocalKitchenColors provides tokens,
            LocalBackdropTone provides backdropTone,
            MiuixLocalContentColor provides tokens.text,
            M3LocalContentColor provides tokens.text,
        ) {
            content()
        }
    }
}
