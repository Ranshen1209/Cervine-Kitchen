package dev.cervine.kitchen.ui.theme

import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cbrt
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt
import kotlin.math.sin

const val BRAND_WARM_GRAPHITE_LIGHT: Int = 0xFF555250.toInt()
const val BRAND_WARM_GRAPHITE_DARK: Int = 0xFF686460.toInt()
const val BRAND_ICON_TOP: Int = 0xFF64615E.toInt()
const val BRAND_ICON_BOTTOM: Int = 0xFF474443.toInt()

/**
 * Pure-JVM multi-theme color engine for Cervine Kitchen.
 *
 * Derives full UI tokens, AGSL 6-slot aurora palettes (including structural ERROR grey-veil),
 * Miuix surface tones, and widget palettes from compact hand-tuned [ThemeSeed] anchors using
 * OKLab/OKLCH perceptual color math, WCAG 2.1 contrast enforcement, and >= 35 deg semantic hue
 * isolation. Free of Android/Compose imports so JVM unit tests verify every preset and state.
 */
enum class CervineThemeId(
    val id: String,
    val label: String,
    val subtitle: String,
) {
    GRAPHITE("graphite", "暖石墨", "工作台默认"),
    DYNAMIC("dynamic", "动态色", "跟随壁纸"),
    PINE("pine", "松雾青", "经典默认"),
    GLACIER("glacier", "冰川蓝", "冷冽精密"),
    IRIS("iris", "暮丁香", "内敛科技"),
    TITANIUM("titanium", "钛蓝灰", "中性工业"),
    OBSIDIAN("obsidian", "曜石黑", "纯黑极简"),
    AMBER("amber", "蜜琥珀", "精密铜件"),
    TERRACOTTA("terracotta", "珊瑚陶", "低饱暖红");

    companion object {
        val presets: List<CervineThemeId> = listOf(
            GRAPHITE, PINE, GLACIER, IRIS, TITANIUM, OBSIDIAN, AMBER, TERRACOTTA,
        )
        val validIds: Set<String> = entries.mapTo(linkedSetOf()) { it.id }

        fun parseOrNull(raw: String?): CervineThemeId? =
            if (raw == null) null else entries.firstOrNull { it.id == raw }

        fun fromId(raw: String?): CervineThemeId {
            parseOrNull(raw)?.let { return it }
            return when (raw?.trim()?.lowercase()) {
                "warm-graphite", "warm_graphite", "stone" -> GRAPHITE
                "azure" -> GLACIER
                "cervine", "river" -> PINE
                "indigo" -> IRIS
                else -> GRAPHITE
            }
        }
    }
}

enum class CervineDarkMode(
    val id: String,
    val label: String,
) {
    SYSTEM("system", "跟随系统"),
    LIGHT("light", "浅色"),
    DARK("dark", "深色");

    fun resolveDark(systemDark: Boolean): Boolean = when (this) {
        SYSTEM -> systemDark
        LIGHT -> false
        DARK -> true
    }

    companion object {
        val validIds: Set<String> = entries.mapTo(linkedSetOf()) { it.id }

        fun parseOrNull(raw: String?): CervineDarkMode? =
            if (raw == null) null else entries.firstOrNull { it.id == raw }

        fun fromId(raw: String?): CervineDarkMode = parseOrNull(raw) ?: SYSTEM
    }
}

enum class CervineBackdropMode(
    val id: String,
    val label: String,
) {
    FULL("full", "完整"),
    AMBIENT("ambient", "环境"),
    QUIET("quiet", "静态");

    companion object {
        val validIds: Set<String> = entries.mapTo(linkedSetOf()) { it.id }

        fun parseOrNull(raw: String?): CervineBackdropMode? =
            if (raw == null) null else entries.firstOrNull { it.id == raw }

        fun fromId(raw: String?): CervineBackdropMode = parseOrNull(raw) ?: FULL
    }
}

enum class CervineToneKind {
    IDLE, CHECKING, READY, DOWNLOADING, INSTALLED, ERROR,
}

enum class OnCtaPolicy {
    ALWAYS_WHITE,
    INVERSE_ON_DARK,
}

data class VeilSeed(
    val veilA: Int,
    val veilB: Int,
    val veilC: Int,
    val veilD: Int,
    val glow: Int,
)

data class ThemeSeed(
    val id: CervineThemeId,
    val accentDark: Int,
    val accentLight: Int,
    val ctaDark: Int,
    val ctaLight: Int,
    val baseDark: Int,
    val baseLight: Int,
    val cardDark: Int,
    val cardLight: Int,
    val overlayDark: Int,
    val overlayLight: Int,
    val veilsDark: VeilSeed,
    val onCtaPolicy: OnCtaPolicy = OnCtaPolicy.ALWAYS_WHITE,
    val neutralChroma: Float = 0.015f,
    val neutralInfoOnMatch: Boolean = false,
)

data class ArgbBackdropPalette(
    val base: Int,
    val veilA: Int,
    val veilB: Int,
    val veilC: Int,
    val veilD: Int,
    val glow: Int,
)

data class DerivedSemanticColors(
    val success: Int,
    val successSoft: Int,
    val warn: Int,
    val warnSoft: Int,
    val danger: Int,
    val dangerSoft: Int,
    val info: Int,
    val infoSoft: Int,
)

data class DerivedThemeTokens(
    val themeId: CervineThemeId,
    val dark: Boolean,
    val base: Int,
    val ink: Int,
    val inkSecondary: Int,
    val inkTertiary: Int,
    val accent: Int,
    val accentSoft: Int,
    val cta: Int,
    val onCta: Int,
    val tonal: Int,
    val pressVeil: Int,
    val card: Int,
    val cardQuiet: Int,
    val cardTerminal: Int,
    val cardEdge: Int,
    val insetFill: Int,
    val hairline: Int,
    val track: Int,
    val codeFill: Int,
    val knob: Int,
    val success: Int,
    val successSoft: Int,
    val warn: Int,
    val warnSoft: Int,
    val danger: Int,
    val dangerSoft: Int,
    val info: Int,
    val infoSoft: Int,
    val overlaySolid: Int,
    val popupSolid: Int,
    val emblem: Int,
    val emblemMark: Int,
    val emblemShadow: Int,
    val primaryVariant: Int,
    val onPrimaryVariant: Int,
    val primaryContainer: Int,
    val disabledPrimary: Int,
    val secondary: Int,
    val secondaryVariant: Int,
    val secondaryContainer: Int,
    val tertiaryContainer: Int,
    val surfaceVariant: Int,
    val surfaceContainerHigh: Int,
    val surfaceContainerHighest: Int,
    val outline: Int,
    val windowDimming: Int,
    val sliderBackground: Int,
    val errorContainer: Int,
    val onError: Int,
)

data class WidgetPalettePair(
    val themeId: String,
    val isDynamic: Boolean,
    val lightBg: Int,
    val darkBg: Int,
    val lightTileBg: Int,
    val darkTileBg: Int,
    val lightBorder: Int,
    val darkBorder: Int,
    val lightInk: Int,
    val darkInk: Int,
    val lightInkSecondary: Int,
    val darkInkSecondary: Int,
    val lightInkTertiary: Int,
    val darkInkTertiary: Int,
    val lightAccent: Int,
    val darkAccent: Int,
    val lightAccentSoft: Int,
    val darkAccentSoft: Int,
    val lightOnCta: Int,
    val darkOnCta: Int,
    val lightCta: Int,
    val darkCta: Int,
    val lightGlow: Int,
    val darkGlow: Int,
    val lightWarn: Int,
    val darkWarn: Int,
    val lightDanger: Int,
    val darkDanger: Int,
    val lightTrack: Int,
    val darkTrack: Int,
    val lightHairline: Int,
    val darkHairline: Int,
)

data class Oklab(val l: Float, val a: Float, val b: Float)
data class Oklch(val l: Float, val c: Float, val hDeg: Float)

object CervineColorMath {
    fun alpha(argb: Int): Int = (argb ushr 24) and 0xFF
    fun red(argb: Int): Int = (argb ushr 16) and 0xFF
    fun green(argb: Int): Int = (argb ushr 8) and 0xFF
    fun blue(argb: Int): Int = argb and 0xFF

    fun argb(a: Int, r: Int, g: Int, b: Int): Int =
        ((a.coerceIn(0, 255) shl 24) or
            (r.coerceIn(0, 255) shl 16) or
            (g.coerceIn(0, 255) shl 8) or
            b.coerceIn(0, 255))

    fun withAlpha(rgb: Int, alpha: Int): Int = (alpha.coerceIn(0, 255) shl 24) or (rgb and 0x00FFFFFF)

    fun withAlphaFraction(rgb: Int, fraction: Float): Int =
        withAlpha(rgb, (fraction.coerceIn(0f, 1f) * 255f).roundToInt())

    private fun srgbChannelToLinear(c: Float): Float =
        if (c <= 0.04045f) c / 12.92f else ((c + 0.055f) / 1.055f).pow(2.4f)

    private fun linearToSrgbChannel(c: Float): Float {
        val clamped = c.coerceIn(0f, 1f)
        return if (clamped <= 0.0031308f) {
            12.92f * clamped
        } else {
            1.055f * clamped.pow(1f / 2.4f) - 0.055f
        }
    }

    fun relativeLuminance(argb: Int): Float {
        val r = srgbChannelToLinear(red(argb) / 255f)
        val g = srgbChannelToLinear(green(argb) / 255f)
        val b = srgbChannelToLinear(blue(argb) / 255f)
        return 0.2126f * r + 0.7152f * g + 0.0722f * b
    }

    fun compositeOver(fgArgb: Int, bgArgb: Int): Int {
        val fa = alpha(fgArgb) / 255f
        if (fa >= 0.999f) return withAlpha(fgArgb, 0xFF)
        if (fa <= 0.001f) return withAlpha(bgArgb, 0xFF)
        val inv = 1f - fa
        val r = (red(fgArgb) * fa + red(bgArgb) * inv).roundToInt()
        val g = (green(fgArgb) * fa + green(bgArgb) * inv).roundToInt()
        val b = (blue(fgArgb) * fa + blue(bgArgb) * inv).roundToInt()
        return argb(0xFF, r, g, b)
    }

    fun contrastRatio(fgArgb: Int, bgArgb: Int): Float {
        val bgOpaque = withAlpha(bgArgb, 0xFF)
        val fgComposited = compositeOver(fgArgb, bgOpaque)
        val l1 = relativeLuminance(fgComposited)
        val l2 = relativeLuminance(bgOpaque)
        val lighter = max(l1, l2)
        val darker = min(l1, l2)
        return (lighter + 0.05f) / (darker + 0.05f)
    }

    fun rgbToOklab(argb: Int): Oklab {
        val r = srgbChannelToLinear(red(argb) / 255f)
        val g = srgbChannelToLinear(green(argb) / 255f)
        val b = srgbChannelToLinear(blue(argb) / 255f)

        val l = 0.4122214708f * r + 0.5363325363f * g + 0.0514459929f * b
        val m = 0.2119034982f * r + 0.6806995451f * g + 0.1073969566f * b
        val s = 0.0883024619f * r + 0.2817188376f * g + 0.6299787005f * b

        val lRoot = cbrt(l.toDouble()).toFloat()
        val mRoot = cbrt(m.toDouble()).toFloat()
        val sRoot = cbrt(s.toDouble()).toFloat()

        return Oklab(
            l = 0.2104542553f * lRoot + 0.7936177850f * mRoot - 0.0040720468f * sRoot,
            a = 1.9779984951f * lRoot - 2.4285922050f * mRoot + 0.4505937099f * sRoot,
            b = 0.0259040371f * lRoot + 0.7827717662f * mRoot - 0.8086757660f * sRoot,
        )
    }

    fun oklabToRgb(lab: Oklab, alpha: Int = 0xFF): Int {
        val lRoot = lab.l + 0.3963377774f * lab.a + 0.2158037573f * lab.b
        val mRoot = lab.l - 0.1055613458f * lab.a - 0.0638541728f * lab.b
        val sRoot = lab.l - 0.0894841775f * lab.a - 1.2914855480f * lab.b

        val l = lRoot * lRoot * lRoot
        val m = mRoot * mRoot * mRoot
        val s = sRoot * sRoot * sRoot

        val rLin = +4.0767416621f * l - 3.3077115913f * m + 0.2309699292f * s
        val gLin = -1.2684380046f * l + 2.6097574011f * m - 0.3413193965f * s
        val bLin = -0.0041960863f * l - 0.7034186147f * m + 1.7076147010f * s

        return argb(
            alpha,
            (linearToSrgbChannel(rLin) * 255f).roundToInt(),
            (linearToSrgbChannel(gLin) * 255f).roundToInt(),
            (linearToSrgbChannel(bLin) * 255f).roundToInt(),
        )
    }

    fun rgbToOklch(argb: Int): Oklch {
        val lab = rgbToOklab(argb)
        val c = hypot(lab.a.toDouble(), lab.b.toDouble()).toFloat()
        val hRad = atan2(lab.b.toDouble(), lab.a.toDouble())
        var hDeg = (hRad * 180.0 / PI).toFloat()
        if (hDeg < 0f) hDeg += 360f
        return Oklch(lab.l, c, hDeg)
    }

    fun oklchToRgb(lch: Oklch, alpha: Int = 0xFF): Int {
        val lClamped = lch.l.coerceIn(0f, 1f)
        val hRad = (lch.hDeg * PI / 180.0)
        val cosH = cos(hRad).toFloat()
        val sinH = sin(hRad).toFloat()

        fun inGamut(chroma: Float): Boolean {
            val a = chroma * cosH
            val b = chroma * sinH
            val lRoot = lClamped + 0.3963377774f * a + 0.2158037573f * b
            val mRoot = lClamped - 0.1055613458f * a - 0.0638541728f * b
            val sRoot = lClamped - 0.0894841775f * a - 1.2914855480f * b
            val l = lRoot * lRoot * lRoot
            val m = mRoot * mRoot * mRoot
            val s = sRoot * sRoot * sRoot
            val rLin = +4.0767416621f * l - 3.3077115913f * m + 0.2309699292f * s
            val gLin = -1.2684380046f * l + 2.6097574011f * m - 0.3413193965f * s
            val bLin = -0.0041960863f * l - 0.7034186147f * m + 1.7076147010f * s
            return rLin in -0.001f..1.001f && gLin in -0.001f..1.001f && bLin in -0.001f..1.001f
        }

        val targetC = lch.c.coerceAtLeast(0f)
        val resolvedC = if (inGamut(targetC)) {
            targetC
        } else {
            var lo = 0f
            var hi = targetC
            repeat(12) {
                val mid = (lo + hi) * 0.5f
                if (inGamut(mid)) lo = mid else hi = mid
            }
            lo
        }
        return oklabToRgb(Oklab(lClamped, resolvedC * cosH, resolvedC * sinH), alpha)
    }

    fun mixOklab(fromArgb: Int, toArgb: Int, fraction: Float): Int {
        val t = fraction.coerceIn(0f, 1f)
        if (t <= 0f) return fromArgb
        if (t >= 1f) return toArgb
        val aLab = rgbToOklab(fromArgb)
        val bLab = rgbToOklab(toArgb)
        val aAlpha = alpha(fromArgb)
        val bAlpha = alpha(toArgb)
        val mixedAlpha = (aAlpha + (bAlpha - aAlpha) * t).roundToInt()
        return oklabToRgb(
            Oklab(
                l = aLab.l + (bLab.l - aLab.l) * t,
                a = aLab.a + (bLab.a - aLab.a) * t,
                b = aLab.b + (bLab.b - aLab.b) * t,
            ),
            mixedAlpha,
        )
    }

    fun normalizeHue(deg: Float): Float {
        var h = deg % 360f
        if (h < 0f) h += 360f
        return h
    }

    fun hueDistance(h1: Float, h2: Float): Float {
        val d = abs(normalizeHue(h1) - normalizeHue(h2))
        return if (d > 180f) 360f - d else d
    }

    fun adjustLightness(argb: Int, deltaL: Float): Int {
        val lch = rgbToOklch(argb)
        return oklchToRgb(lch.copy(l = (lch.l + deltaL).coerceIn(0f, 1f)), alpha(argb))
    }

    fun scaleChroma(argb: Int, scale: Float, maxChroma: Float = 0.35f): Int {
        val lch = rgbToOklch(argb)
        return oklchToRgb(
            lch.copy(c = (lch.c * scale).coerceIn(0f, maxChroma)),
            alpha(argb),
        )
    }

    /**
     * Adjusts foreground OKLCH lightness monotonically until WCAG contrast against all
     * [backgrounds] is at least [minRatio].
     */
    fun ensureContrast(
        fgArgb: Int,
        backgrounds: List<Int>,
        minRatio: Float,
        preferLighter: Boolean,
    ): Int {
        val alphaVal = alpha(fgArgb)
        fun ok(candidate: Int): Boolean =
            backgrounds.all { bg -> contrastRatio(withAlpha(candidate, alphaVal), bg) >= minRatio }

        if (ok(fgArgb)) return fgArgb
        val lch = rgbToOklch(fgArgb)
        var best = fgArgb
        val step = if (preferLighter) 0.015f else -0.015f
        var l = lch.l
        for (i in 1..64) {
            l = (l + step).coerceIn(0.02f, 0.99f)
            val candidate = oklchToRgb(lch.copy(l = l), alphaVal)
            best = candidate
            if (ok(candidate)) return candidate
            if (l <= 0.02f || l >= 0.99f) break
        }
        return best
    }
}

object CervineThemeEngine {
    const val MIN_CONTRAST_RATIO = 4.5f
    const val MIN_SEMANTIC_HUE_GAP_DEG = 35f
    const val CHROMATIC_THRESHOLD = 0.035f
    const val DYNAMIC_MAX_CHROMA = 0.12f

    private const val SEM_SUCCESS_DARK = 0xFF4CC38A.toInt()
    private const val SEM_SUCCESS_LIGHT = 0xFF1E7A50.toInt()
    private const val SEM_WARN_DARK = 0xFFE8B04A.toInt()
    private const val SEM_WARN_LIGHT = 0xFF8F5A00.toInt()
    private const val SEM_DANGER_DARK = 0xFFF0606A.toInt()
    private const val SEM_DANGER_LIGHT = 0xFFB3261E.toInt()
    private const val SEM_INFO_DARK = 0xFF7AB0E0.toInt()
    private const val SEM_INFO_LIGHT = 0xFF2B5F94.toInt()

    private val PRESET_SEEDS: Map<CervineThemeId, ThemeSeed> = mapOf(
        CervineThemeId.GRAPHITE to ThemeSeed(
            id = CervineThemeId.GRAPHITE,
            accentDark = 0xFFD4CEC8.toInt(),
            accentLight = BRAND_WARM_GRAPHITE_LIGHT,
            ctaDark = BRAND_WARM_GRAPHITE_DARK,
            ctaLight = BRAND_WARM_GRAPHITE_LIGHT,
            baseDark = 0xFF0A0909.toInt(),
            baseLight = 0xFFF4F3F1.toInt(),
            cardDark = 0xFF171615.toInt(),
            cardLight = 0xFFFCFBF9.toInt(),
            overlayDark = 0xFF1E1C1B.toInt(),
            overlayLight = 0xFFF7F5F3.toInt(),
            veilsDark = VeilSeed(
                veilA = 0xEB57534F.toInt(),
                veilB = 0x804A4644.toInt(),
                veilC = 0xDC625B54.toInt(),
                veilD = 0xEB1C1A19.toInt(),
                glow = 0x48D8D1CA.toInt(),
            ),
            neutralChroma = 0.008f,
        ),
        CervineThemeId.PINE to ThemeSeed(
            id = CervineThemeId.PINE,
            accentDark = 0xFF93D9C4.toInt(),
            accentLight = 0xFF1F6A56.toInt(),
            ctaDark = 0xFF247A64.toInt(),
            ctaLight = 0xFF1F6A56.toInt(),
            baseDark = 0xFF070A0C.toInt(),
            baseLight = 0xFFF2F6F5.toInt(),
            cardDark = 0xFF121A1D.toInt(),
            cardLight = 0xFFFBFDFC.toInt(),
            overlayDark = 0xFF10191B.toInt(),
            overlayLight = 0xFFF3F9F7.toInt(),
            veilsDark = VeilSeed(
                veilA = 0xF21E6A5A.toInt(),
                veilB = 0x8C1F5A6A.toInt(),
                veilC = 0xE636684A.toInt(),
                veilD = 0xEB17222A.toInt(),
                glow = 0x529ADFCB.toInt(),
            ),
            neutralChroma = 0.014f,
        ),
        CervineThemeId.GLACIER to ThemeSeed(
            id = CervineThemeId.GLACIER,
            accentDark = 0xFFA3CCF2.toInt(),
            accentLight = 0xFF22609F.toInt(),
            ctaDark = 0xFF2D6CAE.toInt(),
            ctaLight = 0xFF22609F.toInt(),
            baseDark = 0xFF05080D.toInt(),
            baseLight = 0xFFF1F5FA.toInt(),
            cardDark = 0xFF101823.toInt(),
            cardLight = 0xFFFAFCFE.toInt(),
            overlayDark = 0xFF141E2C.toInt(),
            overlayLight = 0xFFF3F7FC.toInt(),
            veilsDark = VeilSeed(
                veilA = 0xF21D4E84.toInt(),
                veilB = 0x8C1F6078.toInt(),
                veilC = 0xE62F4384.toInt(),
                veilD = 0xEB182130.toInt(),
                glow = 0x52AED5F6.toInt(),
            ),
            neutralChroma = 0.015f,
            neutralInfoOnMatch = true,
        ),
        CervineThemeId.IRIS to ThemeSeed(
            id = CervineThemeId.IRIS,
            accentDark = 0xFFCDBFE8.toInt(),
            accentLight = 0xFF5E4B8C.toInt(),
            ctaDark = 0xFF6E5A9E.toInt(),
            ctaLight = 0xFF5E4B8C.toInt(),
            baseDark = 0xFF09080C.toInt(),
            baseLight = 0xFFF6F4F8.toInt(),
            cardDark = 0xFF17141D.toInt(),
            cardLight = 0xFFFDFBFE.toInt(),
            overlayDark = 0xFF1D1925.toInt(),
            overlayLight = 0xFFF8F5FA.toInt(),
            veilsDark = VeilSeed(
                veilA = 0xF24D3D78.toInt(),
                veilB = 0x8C3A4372.toInt(),
                veilC = 0xE66B4370.toInt(),
                veilD = 0xEB1F1B27.toInt(),
                glow = 0x52D6C9EE.toInt(),
            ),
            neutralChroma = 0.014f,
        ),
        CervineThemeId.TITANIUM to ThemeSeed(
            id = CervineThemeId.TITANIUM,
            accentDark = 0xFFC4CFDA.toInt(),
            accentLight = 0xFF3B4756.toInt(),
            ctaDark = 0xFF4A5867.toInt(),
            ctaLight = 0xFF3B4756.toInt(),
            baseDark = 0xFF08090B.toInt(),
            baseLight = 0xFFEFF2F5.toInt(),
            cardDark = 0xFF16191D.toInt(),
            cardLight = 0xFFFCFDFE.toInt(),
            overlayDark = 0xFF1B1F24.toInt(),
            overlayLight = 0xFFF4F7F9.toInt(),
            veilsDark = VeilSeed(
                veilA = 0xEB3A4857.toInt(),
                veilB = 0x802E4048.toInt(),
                veilC = 0xDC4B4A48.toInt(),
                veilD = 0xEB1A1D22.toInt(),
                glow = 0x45D2DBE4.toInt(),
            ),
            neutralChroma = 0.007f,
        ),
        CervineThemeId.OBSIDIAN to ThemeSeed(
            id = CervineThemeId.OBSIDIAN,
            accentDark = 0xFFF2F2F2.toInt(),
            accentLight = 0xFF141414.toInt(),
            ctaDark = 0xFFECECEC.toInt(),
            ctaLight = 0xFF141414.toInt(),
            baseDark = 0xFF020202.toInt(),
            baseLight = 0xFFF5F5F5.toInt(),
            cardDark = 0xFF111111.toInt(),
            cardLight = 0xFFFFFFFF.toInt(),
            overlayDark = 0xFF161616.toInt(),
            overlayLight = 0xFFFAFAFA.toInt(),
            veilsDark = VeilSeed(
                veilA = 0xDC2A2A2A.toInt(),
                veilB = 0x731F2226.toInt(),
                veilC = 0xCC2A2724.toInt(),
                veilD = 0xE6121212.toInt(),
                glow = 0x38EDEDED.toInt(),
            ),
            onCtaPolicy = OnCtaPolicy.INVERSE_ON_DARK,
            neutralChroma = 0.0f,
        ),
        CervineThemeId.AMBER to ThemeSeed(
            id = CervineThemeId.AMBER,
            accentDark = 0xFFEBC48E.toInt(),
            accentLight = 0xFF8A5518.toInt(),
            ctaDark = 0xFF9A6224.toInt(),
            ctaLight = 0xFF8A5518.toInt(),
            baseDark = 0xFF0B0907.toInt(),
            baseLight = 0xFFF8F6F1.toInt(),
            cardDark = 0xFF1C1813.toInt(),
            cardLight = 0xFFFFFDF8.toInt(),
            overlayDark = 0xFF241F17.toInt(),
            overlayLight = 0xFFFBF6EC.toInt(),
            veilsDark = VeilSeed(
                veilA = 0xE67C5524.toInt(),
                veilB = 0x8070432A.toInt(),
                veilC = 0xD95A4A3C.toInt(),
                veilD = 0xEB221B14.toInt(),
                glow = 0x4DF2D29E.toInt(),
            ),
            neutralChroma = 0.015f,
        ),
        CervineThemeId.TERRACOTTA to ThemeSeed(
            id = CervineThemeId.TERRACOTTA,
            accentDark = 0xFFEDB4A4.toInt(),
            accentLight = 0xFF9C4537.toInt(),
            ctaDark = 0xFFA9503F.toInt(),
            ctaLight = 0xFF9C4537.toInt(),
            baseDark = 0xFF0C0808.toInt(),
            baseLight = 0xFFF9F5F3.toInt(),
            cardDark = 0xFF1D1615.toInt(),
            cardLight = 0xFFFFFBFA.toInt(),
            overlayDark = 0xFF261C1A.toInt(),
            overlayLight = 0xFFFCF5F2.toInt(),
            veilsDark = VeilSeed(
                veilA = 0xE67C3E33.toInt(),
                veilB = 0x806A3A4C.toInt(),
                veilC = 0xD96E4E44.toInt(),
                veilD = 0xEB241A1A.toInt(),
                glow = 0x4DF0BCAC.toInt(),
            ),
            neutralChroma = 0.014f,
        ),
    )

    private val PRESET_ICON_BGS: Map<CervineThemeId, Pair<Int, Int>> = mapOf(
        CervineThemeId.GRAPHITE to (BRAND_ICON_TOP to BRAND_ICON_BOTTOM),
        CervineThemeId.PINE to (0xFF2A7A66.toInt() to 0xFF1F5F52.toInt()),
        CervineThemeId.GLACIER to (0xFF3672B0.toInt() to 0xFF2A5F98.toInt()),
        CervineThemeId.IRIS to (0xFF6B5B95.toInt() to 0xFF574779.toInt()),
        CervineThemeId.TITANIUM to (0xFF56626F.toInt() to 0xFF47525F.toInt()),
        CervineThemeId.OBSIDIAN to (0xFF2A2A2A.toInt() to 0xFF111111.toInt()),
        CervineThemeId.AMBER to (0xFFA06A2C.toInt() to 0xFF8F5A20.toInt()),
        CervineThemeId.TERRACOTTA to (0xFFB05A48.toInt() to 0xFFA04A3B.toInt()),
    )

    fun presetIconBgColors(themeId: CervineThemeId): Pair<Int, Int> =
        PRESET_ICON_BGS[themeId] ?: PRESET_ICON_BGS.getValue(CervineThemeId.GRAPHITE)

    fun presetSeed(themeId: CervineThemeId): ThemeSeed =
        PRESET_SEEDS[themeId] ?: PRESET_SEEDS.getValue(CervineThemeId.GRAPHITE)

    /**
     * Builds a clamped dynamic [ThemeSeed] from Android Monet wallpaper colors (`system_accent1_200`
     * and `system_accent1_600`). Chroma is capped at [DYNAMIC_MAX_CHROMA] so neon wallpapers stay
     * restrained and readable.
     */
    fun dynamicSeed(accentDarkSource: Int, accentLightSource: Int): ThemeSeed {
        val rawDark = CervineColorMath.rgbToOklch(accentDarkSource)
        val rawLight = CervineColorMath.rgbToOklch(accentLightSource)
        val hue = if (rawLight.c >= 0.01f) rawLight.hDeg else rawDark.hDeg
        val chromaDark = rawDark.c.coerceIn(0.02f, DYNAMIC_MAX_CHROMA * 0.85f)
        val chromaLight = rawLight.c.coerceIn(0.02f, DYNAMIC_MAX_CHROMA)
        val accentDark = CervineColorMath.oklchToRgb(Oklch(0.83f, chromaDark, hue))
        val accentLightRaw = CervineColorMath.oklchToRgb(Oklch(0.47f, chromaLight, hue))
        val accentLight = CervineColorMath.ensureContrast(
            accentLightRaw,
            listOf(0xFFFFFFFF.toInt(), 0xFFF4F6F8.toInt()),
            MIN_CONTRAST_RATIO,
            preferLighter = false,
        )
        val ctaDarkRaw = CervineColorMath.oklchToRgb(Oklch(0.51f, chromaLight * 0.92f, hue))
        val ctaDark = CervineColorMath.ensureContrast(
            ctaDarkRaw,
            listOf(0xFFFFFFFF.toInt()),
            MIN_CONTRAST_RATIO,
            preferLighter = false,
        )
        val baseDark = CervineColorMath.oklchToRgb(Oklch(0.135f, min(chromaDark, 0.012f), hue))
        val baseLight = CervineColorMath.oklchToRgb(Oklch(0.968f, min(chromaLight, 0.008f), hue))
        val cardDark = CervineColorMath.oklchToRgb(Oklch(0.215f, min(chromaDark, 0.020f), hue))
        val cardLight = CervineColorMath.oklchToRgb(Oklch(0.992f, min(chromaLight, 0.005f), hue))
        val overlayDark = CervineColorMath.oklchToRgb(Oklch(0.240f, min(chromaDark, 0.022f), hue))
        val overlayLight = CervineColorMath.oklchToRgb(Oklch(0.980f, min(chromaLight, 0.010f), hue))

        val veilChroma = min(chromaLight * 0.85f, 0.095f)
        val veilA = CervineColorMath.oklchToRgb(Oklch(0.43f, veilChroma, hue), 0xEE)
        val veilB = CervineColorMath.oklchToRgb(Oklch(0.41f, veilChroma * 0.88f, CervineColorMath.normalizeHue(hue + 25f)), 0x88)
        val veilC = CervineColorMath.oklchToRgb(Oklch(0.39f, veilChroma * 0.85f, CervineColorMath.normalizeHue(hue - 30f)), 0xE0)
        val veilD = CervineColorMath.oklchToRgb(Oklch(0.25f, min(veilChroma * 0.45f, 0.03f), hue), 0xEB)
        val glow = CervineColorMath.withAlpha(accentDark, 0x4D)

        return ThemeSeed(
            id = CervineThemeId.DYNAMIC,
            accentDark = accentDark,
            accentLight = accentLight,
            ctaDark = ctaDark,
            ctaLight = accentLight,
            baseDark = baseDark,
            baseLight = baseLight,
            cardDark = cardDark,
            cardLight = cardLight,
            overlayDark = overlayDark,
            overlayLight = overlayLight,
            veilsDark = VeilSeed(veilA, veilB, veilC, veilD, glow),
            neutralChroma = min(chromaLight * 0.16f, 0.015f),
            neutralInfoOnMatch = CervineColorMath.hueDistance(hue, CervineColorMath.rgbToOklch(SEM_INFO_DARK).hDeg) < MIN_SEMANTIC_HUE_GAP_DEG,
        )
    }

    fun resolveSeed(
        themeId: CervineThemeId,
        dynamicDarkAccent: Int? = null,
        dynamicLightAccent: Int? = null,
    ): ThemeSeed = if (themeId == CervineThemeId.DYNAMIC && dynamicDarkAccent != null && dynamicLightAccent != null) {
        dynamicSeed(dynamicDarkAccent, dynamicLightAccent)
    } else if (themeId == CervineThemeId.DYNAMIC) {
        presetSeed(CervineThemeId.GRAPHITE)
    } else {
        presetSeed(themeId)
    }

    fun deriveBackdropPalette(
        seed: ThemeSeed,
        tone: CervineToneKind,
        dark: Boolean,
    ): ArgbBackdropPalette {
        val base = if (dark) seed.baseDark else seed.baseLight
        val raw = seed.veilsDark

        // Structural ERROR veil: desaturate theme veils to 15% chroma and render a focused danger band.
        if (tone == CervineToneKind.ERROR) {
            val dangerBand = if (dark) 0xFF8C2A34.toInt() else 0xFFE6A8AE.toInt()
            val dangerGlow = if (dark) 0x4AF0606A.toInt() else 0x70F5C4C9.toInt()
            return if (dark) {
                val greyBase = CervineColorMath.scaleChroma(base, 0.15f)
                val vA = CervineColorMath.withAlpha(CervineColorMath.scaleChroma(raw.veilA, 0.15f), 0xD8)
                val vC = CervineColorMath.withAlpha(CervineColorMath.scaleChroma(raw.veilC, 0.15f), 0xCC)
                val vD = CervineColorMath.withAlpha(CervineColorMath.scaleChroma(raw.veilD, 0.15f), 0xE6)
                val vB = CervineColorMath.withAlpha(dangerBand, 0x8C)
                ArgbBackdropPalette(greyBase, vA, vB, vC, vD, dangerGlow)
            } else {
                val greyBase = CervineColorMath.scaleChroma(base, 0.15f)
                val greyVeilA = CervineColorMath.mixOklab(greyBase, CervineColorMath.scaleChroma(raw.veilA, 0.15f), 0.24f)
                val greyVeilC = CervineColorMath.mixOklab(greyBase, CervineColorMath.scaleChroma(raw.veilC, 0.15f), 0.20f)
                val greyVeilD = CervineColorMath.mixOklab(greyBase, CervineColorMath.scaleChroma(raw.veilD, 0.15f), 0.18f)
                val band = CervineColorMath.mixOklab(greyBase, dangerBand, 0.58f)
                ArgbBackdropPalette(
                    base = greyBase,
                    veilA = CervineColorMath.withAlpha(greyVeilA, 0xE6),
                    veilB = CervineColorMath.withAlpha(band, 0xE6),
                    veilC = CervineColorMath.withAlpha(greyVeilC, 0xDC),
                    veilD = CervineColorMath.withAlpha(greyVeilD, 0xD8),
                    glow = dangerGlow,
                )
            }
        }

        val tunedDark = when (tone) {
            CervineToneKind.IDLE -> raw
            CervineToneKind.CHECKING -> VeilSeed(
                veilA = CervineColorMath.adjustLightness(raw.veilA, 0.03f),
                veilB = CervineColorMath.adjustLightness(raw.veilB, 0.04f),
                veilC = raw.veilC,
                veilD = raw.veilD,
                glow = CervineColorMath.withAlpha(raw.glow, 0x5E),
            )
            CervineToneKind.READY -> VeilSeed(
                veilA = CervineColorMath.adjustLightness(raw.veilA, 0.08f),
                veilB = CervineColorMath.adjustLightness(raw.veilB, 0.05f),
                veilC = CervineColorMath.adjustLightness(raw.veilC, 0.03f),
                veilD = raw.veilD,
                glow = CervineColorMath.withAlpha(raw.glow, 0x66),
            )
            CervineToneKind.DOWNLOADING -> VeilSeed(
                veilA = CervineColorMath.adjustLightness(raw.veilA, 0.05f),
                veilB = CervineColorMath.adjustLightness(raw.veilB, 0.06f),
                veilC = raw.veilC,
                veilD = raw.veilD,
                glow = CervineColorMath.withAlpha(raw.glow, 0x5C),
            )
            CervineToneKind.INSTALLED -> {
                val successTint = SEM_SUCCESS_DARK
                VeilSeed(
                    veilA = CervineColorMath.mixOklab(raw.veilA, successTint, 0.12f),
                    veilB = CervineColorMath.mixOklab(raw.veilB, successTint, 0.12f),
                    veilC = raw.veilC,
                    veilD = raw.veilD,
                    glow = CervineColorMath.withAlpha(CervineColorMath.mixOklab(raw.glow, successTint, 0.12f), 0x58),
                )
            }
            CervineToneKind.ERROR -> raw
        }

        if (dark) {
            return ArgbBackdropPalette(
                base = base,
                veilA = tunedDark.veilA,
                veilB = tunedDark.veilB,
                veilC = tunedDark.veilC,
                veilD = tunedDark.veilD,
                glow = tunedDark.glow,
            )
        }

        val baseLightL = CervineColorMath.rgbToOklch(base).l
        val toneChromaBoost = when (tone) {
            CervineToneKind.READY -> 0.006f
            CervineToneKind.CHECKING, CervineToneKind.DOWNLOADING -> 0.003f
            else -> 0f
        }
        val readyLightDelta = if (tone == CervineToneKind.READY) -0.008f else 0f

        fun deriveLightVeil(
            darkVeil: Int,
            targetL: Float,
            outAlpha: Int,
            isVeilB: Boolean = false,
            isVeilD: Boolean = false,
        ): Int {
            val darkOklch = CervineColorMath.rgbToOklch(darkVeil)
            if (isVeilD) {
                val chromaD = when (seed.id) {
                    CervineThemeId.OBSIDIAN -> 0f
                    CervineThemeId.GRAPHITE -> 0.008f
                    else -> 0.012f
                }
                return CervineColorMath.oklchToRgb(Oklch(targetL, chromaD, darkOklch.hDeg), outAlpha)
            }
            val (c, h) = when (seed.id) {
                CervineThemeId.OBSIDIAN -> if (isVeilB) 0.006f to 235f else 0f to darkOklch.hDeg
                CervineThemeId.GRAPHITE ->
                    (darkOklch.c * 0.65f + toneChromaBoost * 0.25f).coerceIn(0.008f, 0.018f) to darkOklch.hDeg
                CervineThemeId.TITANIUM ->
                    (darkOklch.c * 0.60f + toneChromaBoost * 0.35f).coerceIn(0.018f, 0.028f) to darkOklch.hDeg
                else ->
                    (darkOklch.c * 0.60f + toneChromaBoost).coerceIn(0.030f, 0.075f) to darkOklch.hDeg
            }
            return CervineColorMath.oklchToRgb(Oklch(targetL, c, h), outAlpha)
        }

        val glowBase = if (tone == CervineToneKind.INSTALLED) {
            CervineColorMath.mixOklab(seed.accentLight, SEM_SUCCESS_LIGHT, 0.12f)
        } else {
            seed.accentLight
        }
        val lightGlow = CervineColorMath.withAlphaFraction(glowBase, 0.08f)
        val veilDL = (baseLightL - 0.015f).coerceIn(0.88f, 0.96f)
        return ArgbBackdropPalette(
            base = base,
            veilA = deriveLightVeil(tunedDark.veilA, 0.885f + readyLightDelta, 0xF0),
            veilB = deriveLightVeil(tunedDark.veilB, 0.905f, 0xE6, isVeilB = true),
            veilC = deriveLightVeil(tunedDark.veilC, 0.870f, 0xEC),
            veilD = deriveLightVeil(tunedDark.veilD, veilDL, 0xE0, isVeilD = true),
            glow = lightGlow,
        )
    }

    /**
     * Computes an upper-bound (dark mode) or brightest-wash (light mode) backdrop sample used by
     * contrast verification so three-step inks stay readable even on the brightest aurora frame.
     */
    fun worstCaseBackdropSample(palette: ArgbBackdropPalette, dark: Boolean): Int {
        val step1 = CervineColorMath.compositeOver(
            CervineColorMath.withAlphaFraction(palette.veilA, (CervineColorMath.alpha(palette.veilA) / 255f) * 0.68f),
            palette.base,
        )
        return CervineColorMath.compositeOver(
            CervineColorMath.withAlphaFraction(palette.glow, (CervineColorMath.alpha(palette.glow) / 255f) * (if (dark) 0.45f else 0.72f)),
            step1,
        )
    }

    fun deriveSemantics(
        seed: ThemeSeed,
        accentArgb: Int,
        dark: Boolean,
        checkBackgrounds: List<Int>,
    ): DerivedSemanticColors {
        val accentLch = CervineColorMath.rgbToOklch(accentArgb)
        val accentChromatic = accentLch.c >= CHROMATIC_THRESHOLD

        fun resolveSemantic(
            baseColor: Int,
            preferredAvoidHue: Float,
            allowNeutralDrop: Boolean = false,
            inkNeutralFallback: Int = 0,
        ): Int {
            var candidate = baseColor
            val semLch = CervineColorMath.rgbToOklch(baseColor)
            if (accentChromatic && semLch.c >= CHROMATIC_THRESHOLD) {
                val gap = CervineColorMath.hueDistance(accentLch.hDeg, semLch.hDeg)
                if (gap < MIN_SEMANTIC_HUE_GAP_DEG) {
                    if (allowNeutralDrop && inkNeutralFallback != 0) {
                        return CervineColorMath.ensureContrast(
                            inkNeutralFallback,
                            checkBackgrounds,
                            MIN_CONTRAST_RATIO,
                            preferLighter = dark,
                        )
                    }
                    var targetHue = preferredAvoidHue
                    if (CervineColorMath.hueDistance(accentLch.hDeg, targetHue) < MIN_SEMANTIC_HUE_GAP_DEG + 3f) {
                        val deltaPos = CervineColorMath.normalizeHue(semLch.hDeg - accentLch.hDeg)
                        targetHue = if (deltaPos <= 180f) {
                            CervineColorMath.normalizeHue(accentLch.hDeg + MIN_SEMANTIC_HUE_GAP_DEG + 4f)
                        } else {
                            CervineColorMath.normalizeHue(accentLch.hDeg - (MIN_SEMANTIC_HUE_GAP_DEG + 4f))
                        }
                    }
                    val boostedChroma = (semLch.c * 1.22f).coerceAtMost(0.24f)
                    candidate = CervineColorMath.oklchToRgb(
                        Oklch(
                            l = semLch.l,
                            c = boostedChroma,
                            hDeg = targetHue,
                        ),
                    )
                }
            }
            return CervineColorMath.ensureContrast(
                candidate,
                checkBackgrounds,
                MIN_CONTRAST_RATIO,
                preferLighter = dark,
            )
        }

        val softAlpha = if (dark) 0x24 else 0x1C
        val neutralInfo = if (dark) 0xFFB8C4D0.toInt() else 0xFF3E4E5E.toInt()

        val success = resolveSemantic(
            baseColor = if (dark) SEM_SUCCESS_DARK else SEM_SUCCESS_LIGHT,
            preferredAvoidHue = 152f,
        )
        val warn = resolveSemantic(
            baseColor = if (dark) SEM_WARN_DARK else SEM_WARN_LIGHT,
            preferredAvoidHue = 96f,
        )
        val danger = resolveSemantic(
            baseColor = if (dark) SEM_DANGER_DARK else SEM_DANGER_LIGHT,
            preferredAvoidHue = 356f,
        )
        val info = resolveSemantic(
            baseColor = if (dark) SEM_INFO_DARK else SEM_INFO_LIGHT,
            preferredAvoidHue = 212f,
            allowNeutralDrop = seed.neutralInfoOnMatch,
            inkNeutralFallback = neutralInfo,
        )

        return DerivedSemanticColors(
            success = success,
            successSoft = CervineColorMath.withAlpha(success, softAlpha),
            warn = warn,
            warnSoft = CervineColorMath.withAlpha(warn, softAlpha),
            danger = danger,
            dangerSoft = CervineColorMath.withAlpha(danger, softAlpha),
            info = info,
            infoSoft = CervineColorMath.withAlpha(info, softAlpha),
        )
    }

    fun deriveTokens(seed: ThemeSeed, dark: Boolean): DerivedThemeTokens {
        val base = if (dark) seed.baseDark else seed.baseLight
        val accentRaw = if (dark) seed.accentDark else seed.accentLight
        val ctaRaw = if (dark) seed.ctaDark else seed.ctaLight
        val cardSolid = if (dark) seed.cardDark else seed.cardLight
        val overlaySolid = if (dark) seed.overlayDark else seed.overlayLight
        val popupSolid = if (dark) {
            CervineColorMath.adjustLightness(overlaySolid, 0.03f)
        } else {
            0xFFFFFFFF.toInt()
        }

        val card = CervineColorMath.withAlpha(cardSolid, if (dark) 0x94 else 0xBD)
        val cardQuiet = CervineColorMath.withAlpha(cardSolid, if (dark) 0xDE else 0xF0)
        val cardTerminalSolid = if (dark) {
            CervineColorMath.mixOklab(base, cardSolid, 0.55f)
        } else {
            CervineColorMath.mixOklab(overlaySolid, 0xFFFFFFFF.toInt(), 0.35f)
        }
        val cardTerminal = CervineColorMath.withAlpha(cardTerminalSolid, 0xF5)

        val accentHue = CervineColorMath.rgbToOklch(accentRaw).hDeg
        val inkChroma = seed.neutralChroma.coerceIn(0f, 0.02f)

        val backdropWorst = CervineToneKind.entries.map { tone ->
            worstCaseBackdropSample(deriveBackdropPalette(seed, tone, dark), dark)
        }
        val cardExpressiveOverWorst = backdropWorst.map { bg -> CervineColorMath.compositeOver(card, bg) }
        val textSurfaces = buildList {
            add(base)
            add(cardSolid)
            add(overlaySolid)
            add(popupSolid)
            addAll(backdropWorst)
            addAll(cardExpressiveOverWorst)
        }

        val inkRaw = if (dark) {
            CervineColorMath.oklchToRgb(Oklch(0.958f, inkChroma * 0.55f, accentHue))
        } else {
            CervineColorMath.oklchToRgb(Oklch(0.185f, inkChroma * 1.15f, accentHue))
        }
        val ink = CervineColorMath.ensureContrast(inkRaw, textSurfaces, 7.0f, preferLighter = dark)

        val inkSecBase = if (dark) {
            CervineColorMath.oklchToRgb(Oklch(0.835f, inkChroma * 0.55f, accentHue))
        } else {
            CervineColorMath.oklchToRgb(Oklch(0.325f, inkChroma * 1.0f, accentHue))
        }
        val inkSecondary = CervineColorMath.ensureContrast(inkSecBase, textSurfaces, 5.2f, preferLighter = dark)

        val inkTerBase = if (dark) {
            CervineColorMath.oklchToRgb(Oklch(0.755f, inkChroma * 0.50f, accentHue))
        } else {
            CervineColorMath.oklchToRgb(Oklch(0.425f, inkChroma * 0.85f, accentHue))
        }
        val inkTertiary = CervineColorMath.ensureContrast(inkTerBase, textSurfaces, MIN_CONTRAST_RATIO, preferLighter = dark)

        val onCta = if (dark && seed.onCtaPolicy == OnCtaPolicy.INVERSE_ON_DARK) {
            0xFF141414.toInt()
        } else {
            0xFFFFFFFF.toInt()
        }
        val cta = CervineColorMath.ensureContrast(
            ctaRaw,
            listOf(onCta),
            MIN_CONTRAST_RATIO,
            preferLighter = (dark && seed.onCtaPolicy == OnCtaPolicy.INVERSE_ON_DARK),
        )
        val accent = CervineColorMath.ensureContrast(
            accentRaw,
            listOf(cardSolid, overlaySolid, popupSolid),
            MIN_CONTRAST_RATIO,
            preferLighter = dark,
        )

        val semantics = deriveSemantics(
            seed = seed,
            accentArgb = accent,
            dark = dark,
            checkBackgrounds = listOf(cardSolid, overlaySolid, popupSolid),
        )

        val insetFill = if (dark) {
            CervineColorMath.adjustLightness(cardSolid, 0.045f)
        } else {
            CervineColorMath.mixOklab(base, overlaySolid, 0.45f)
        }
        val cardEdge = if (dark) 0x16FFFFFF else 0xCCFFFFFF.toInt()
        val hairline = if (dark) 0x16FFFFFF else CervineColorMath.withAlpha(ink, 0x18)
        val track = if (dark) 0x14FFFFFF else CervineColorMath.withAlpha(ink, 0x12)
        val codeFill = if (dark) 0x1EFFFFFF else CervineColorMath.withAlpha(ink, 0x16)
        val tonal = if (dark) 0x1CFFFFFF else 0xA8FFFFFF.toInt()
        val pressVeil = if (dark) 0x14FFFFFF else CervineColorMath.withAlpha(ink, 0x0F)
        val knob = if (dark) 0x2EFFFFFF else 0xFFFFFFFF.toInt()

        val emblem = if (dark) {
            CervineColorMath.mixOklab(0xFFECEFED.toInt(), accent, 0.08f)
        } else {
            0xFFFFFFFF.toInt()
        }
        val emblemMark = if (dark) {
            if (seed.id == CervineThemeId.OBSIDIAN) 0xFF1A1A1A.toInt() else CervineColorMath.adjustLightness(cta, -0.07f)
        } else {
            accent
        }
        val emblemShadow = if (dark) 0x47000000 else CervineColorMath.withAlpha(ink, 0x2E)

        val primaryContainer = if (dark) {
            CervineColorMath.mixOklab(cardSolid, cta, 0.24f)
        } else {
            CervineColorMath.mixOklab(0xFFFFFFFF.toInt(), accent, 0.16f)
        }
        val disabledPrimary = if (dark) {
            CervineColorMath.mixOklab(cardSolid, cta, 0.34f)
        } else {
            CervineColorMath.mixOklab(0xFFFFFFFF.toInt(), cta, 0.42f)
        }
        val primaryVariant = if (dark) accent else CervineColorMath.adjustLightness(cta, -0.06f)
        val onPrimaryVariant = if (dark) base else 0xFFFFFFFF.toInt()
        val secondary = if (dark) {
            CervineColorMath.adjustLightness(overlaySolid, 0.08f)
        } else {
            CervineColorMath.mixOklab(base, accent, 0.06f)
        }
        val secondaryVariant = if (dark) {
            CervineColorMath.adjustLightness(overlaySolid, 0.05f)
        } else {
            CervineColorMath.mixOklab(base, accent, 0.04f)
        }
        val secondaryContainer = if (dark) {
            CervineColorMath.adjustLightness(overlaySolid, 0.03f)
        } else {
            CervineColorMath.mixOklab(overlaySolid, base, 0.50f)
        }
        val tertiaryContainer = if (dark) {
            CervineColorMath.adjustLightness(overlaySolid, 0.01f)
        } else {
            CervineColorMath.mixOklab(overlaySolid, 0xFFFFFFFF.toInt(), 0.35f)
        }
        val surfaceVariant = if (dark) secondaryContainer else CervineColorMath.mixOklab(base, accent, 0.05f)
        val surfaceContainerHigh = if (dark) {
            CervineColorMath.adjustLightness(popupSolid, 0.03f)
        } else {
            CervineColorMath.mixOklab(overlaySolid, base, 0.35f)
        }
        val surfaceContainerHighest = if (dark) {
            CervineColorMath.adjustLightness(popupSolid, 0.07f)
        } else {
            CervineColorMath.mixOklab(base, accent, 0.08f)
        }
        val outline = if (dark) 0x24FFFFFF else CervineColorMath.withAlpha(ink, 0x24)
        val windowDimming = if (dark) 0x6603080A else 0x4D061210
        val sliderBackground = if (dark) {
            CervineColorMath.adjustLightness(popupSolid, 0.06f)
        } else {
            CervineColorMath.mixOklab(base, accent, 0.14f)
        }
        val errorContainer = if (dark) {
            CervineColorMath.mixOklab(cardSolid, semantics.danger, 0.22f)
        } else {
            CervineColorMath.mixOklab(0xFFFFFFFF.toInt(), semantics.danger, 0.12f)
        }
        val onError = if (dark) 0xFF280908.toInt() else 0xFFFFFFFF.toInt()

        return DerivedThemeTokens(
            themeId = seed.id,
            dark = dark,
            base = base,
            ink = ink,
            inkSecondary = inkSecondary,
            inkTertiary = inkTertiary,
            accent = accent,
            accentSoft = CervineColorMath.withAlpha(accent, if (dark) 0x24 else 0x1C),
            cta = cta,
            onCta = onCta,
            tonal = tonal,
            pressVeil = pressVeil,
            card = card,
            cardQuiet = cardQuiet,
            cardTerminal = cardTerminal,
            cardEdge = cardEdge,
            insetFill = insetFill,
            hairline = hairline,
            track = track,
            codeFill = codeFill,
            knob = knob,
            success = semantics.success,
            successSoft = semantics.successSoft,
            warn = semantics.warn,
            warnSoft = semantics.warnSoft,
            danger = semantics.danger,
            dangerSoft = semantics.dangerSoft,
            info = semantics.info,
            infoSoft = semantics.infoSoft,
            overlaySolid = overlaySolid,
            popupSolid = popupSolid,
            emblem = emblem,
            emblemMark = emblemMark,
            emblemShadow = emblemShadow,
            primaryVariant = primaryVariant,
            onPrimaryVariant = onPrimaryVariant,
            primaryContainer = primaryContainer,
            disabledPrimary = disabledPrimary,
            secondary = secondary,
            secondaryVariant = secondaryVariant,
            secondaryContainer = secondaryContainer,
            tertiaryContainer = tertiaryContainer,
            surfaceVariant = surfaceVariant,
            surfaceContainerHigh = surfaceContainerHigh,
            surfaceContainerHighest = surfaceContainerHighest,
            outline = outline,
            windowDimming = windowDimming,
            sliderBackground = sliderBackground,
            errorContainer = errorContainer,
            onError = onError,
        )
    }

    fun lerpTokens(from: DerivedThemeTokens, to: DerivedThemeTokens, fraction: Float): DerivedThemeTokens {
        val t = fraction.coerceIn(0f, 1f)
        if (t <= 0f) return from
        if (t >= 1f) return to
        fun m(a: Int, b: Int) = CervineColorMath.mixOklab(a, b, t)
        return DerivedThemeTokens(
            themeId = to.themeId,
            dark = to.dark,
            base = m(from.base, to.base),
            ink = m(from.ink, to.ink),
            inkSecondary = m(from.inkSecondary, to.inkSecondary),
            inkTertiary = m(from.inkTertiary, to.inkTertiary),
            accent = m(from.accent, to.accent),
            accentSoft = m(from.accentSoft, to.accentSoft),
            cta = m(from.cta, to.cta),
            onCta = m(from.onCta, to.onCta),
            tonal = m(from.tonal, to.tonal),
            pressVeil = m(from.pressVeil, to.pressVeil),
            card = m(from.card, to.card),
            cardQuiet = m(from.cardQuiet, to.cardQuiet),
            cardTerminal = m(from.cardTerminal, to.cardTerminal),
            cardEdge = m(from.cardEdge, to.cardEdge),
            insetFill = m(from.insetFill, to.insetFill),
            hairline = m(from.hairline, to.hairline),
            track = m(from.track, to.track),
            codeFill = m(from.codeFill, to.codeFill),
            knob = m(from.knob, to.knob),
            success = m(from.success, to.success),
            successSoft = m(from.successSoft, to.successSoft),
            warn = m(from.warn, to.warn),
            warnSoft = m(from.warnSoft, to.warnSoft),
            danger = m(from.danger, to.danger),
            dangerSoft = m(from.dangerSoft, to.dangerSoft),
            info = m(from.info, to.info),
            infoSoft = m(from.infoSoft, to.infoSoft),
            overlaySolid = m(from.overlaySolid, to.overlaySolid),
            popupSolid = m(from.popupSolid, to.popupSolid),
            emblem = m(from.emblem, to.emblem),
            emblemMark = m(from.emblemMark, to.emblemMark),
            emblemShadow = m(from.emblemShadow, to.emblemShadow),
            primaryVariant = m(from.primaryVariant, to.primaryVariant),
            onPrimaryVariant = m(from.onPrimaryVariant, to.onPrimaryVariant),
            primaryContainer = m(from.primaryContainer, to.primaryContainer),
            disabledPrimary = m(from.disabledPrimary, to.disabledPrimary),
            secondary = m(from.secondary, to.secondary),
            secondaryVariant = m(from.secondaryVariant, to.secondaryVariant),
            secondaryContainer = m(from.secondaryContainer, to.secondaryContainer),
            tertiaryContainer = m(from.tertiaryContainer, to.tertiaryContainer),
            surfaceVariant = m(from.surfaceVariant, to.surfaceVariant),
            surfaceContainerHigh = m(from.surfaceContainerHigh, to.surfaceContainerHigh),
            surfaceContainerHighest = m(from.surfaceContainerHighest, to.surfaceContainerHighest),
            outline = m(from.outline, to.outline),
            windowDimming = m(from.windowDimming, to.windowDimming),
            sliderBackground = m(from.sliderBackground, to.sliderBackground),
            errorContainer = m(from.errorContainer, to.errorContainer),
            onError = m(from.onError, to.onError),
        )
    }

    fun deriveWidgetPalette(seed: ThemeSeed): WidgetPalettePair {
        val light = deriveTokens(seed, dark = false)
        val dark = deriveTokens(seed, dark = true)
        return WidgetPalettePair(
            themeId = seed.id.id,
            isDynamic = seed.id == CervineThemeId.DYNAMIC,
            lightBg = CervineColorMath.withAlpha(seed.cardLight, 0xFA),
            darkBg = CervineColorMath.withAlpha(seed.cardDark, 0xF5),
            lightTileBg = CervineColorMath.adjustLightness(seed.overlayLight, -0.045f),
            darkTileBg = CervineColorMath.adjustLightness(seed.cardDark, 0.065f),
            lightBorder = CervineColorMath.withAlpha(light.ink, 0x1A),
            darkBorder = 0x22FFFFFF,
            lightInk = light.ink,
            darkInk = dark.ink,
            lightInkSecondary = light.inkSecondary,
            darkInkSecondary = dark.inkSecondary,
            lightInkTertiary = light.inkTertiary,
            darkInkTertiary = dark.inkTertiary,
            lightAccent = light.accent,
            darkAccent = dark.accent,
            lightAccentSoft = CervineColorMath.withAlpha(light.accent, 0x26),
            darkAccentSoft = CervineColorMath.withAlpha(dark.accent, 0x32),
            lightOnCta = light.onCta,
            darkOnCta = dark.onCta,
            lightCta = light.cta,
            darkCta = dark.cta,
            lightGlow = CervineColorMath.withAlpha(light.accent, 0x24),
            darkGlow = CervineColorMath.withAlpha(dark.accent, 0x24),
            lightWarn = light.warn,
            darkWarn = dark.warn,
            lightDanger = light.danger,
            darkDanger = dark.danger,
            lightTrack = CervineColorMath.withAlpha(light.ink, 0x1A),
            darkTrack = 0x26FFFFFF,
            lightHairline = CervineColorMath.withAlpha(light.ink, 0x16),
            darkHairline = 0x14FFFFFF,
        )
    }
}
