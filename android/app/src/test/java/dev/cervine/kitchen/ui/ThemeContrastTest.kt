package dev.cervine.kitchen.ui

import dev.cervine.kitchen.ui.theme.BRAND_ICON_BOTTOM
import dev.cervine.kitchen.ui.theme.BRAND_ICON_TOP
import dev.cervine.kitchen.ui.theme.BRAND_WARM_GRAPHITE_DARK
import dev.cervine.kitchen.ui.theme.BRAND_WARM_GRAPHITE_LIGHT
import dev.cervine.kitchen.ui.theme.CervineColorMath
import dev.cervine.kitchen.ui.theme.CervineThemeEngine
import dev.cervine.kitchen.ui.theme.CervineThemeId
import dev.cervine.kitchen.ui.theme.CervineToneKind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Exhaustive OKLab/OKLCH perceptual contrast, semantic hue isolation, ERROR grey-curtain,
 * and Warm Graphite default verification across all 9 Cervine Kitchen themes.
 */
class ThemeContrastTest {

    @Test
    fun allNineThemesIncludingWarmGraphiteAndNeonDynamicMeetWcagContrastAndHueIsolation() {
        val presetSeeds = CervineThemeId.presets.map { CervineThemeEngine.presetSeed(it) }
        val neonDynamicSeeds = listOf(
            CervineThemeEngine.dynamicSeed(0xFFFF00FF.toInt(), 0xFFFF00FF.toInt()),
            CervineThemeEngine.dynamicSeed(0xFF00FF00.toInt(), 0xFF00FF00.toInt()),
            CervineThemeEngine.dynamicSeed(0xFFFFFF00.toInt(), 0xFFFFFF00.toInt()),
            CervineThemeEngine.dynamicSeed(0xFFFF2200.toInt(), 0xFFFF2200.toInt()),
            CervineThemeEngine.dynamicSeed(0xFF0055FF.toInt(), 0xFF0055FF.toInt()),
        )

        for (dyn in neonDynamicSeeds) {
            assertTrue(CervineColorMath.rgbToOklch(dyn.accentDark).c <= CervineThemeEngine.DYNAMIC_MAX_CHROMA + 0.005f)
            assertTrue(CervineColorMath.rgbToOklch(dyn.accentLight).c <= CervineThemeEngine.DYNAMIC_MAX_CHROMA + 0.005f)
        }

        val allSeeds = presetSeeds + neonDynamicSeeds
        for (seed in allSeeds) {
            for (dark in listOf(false, true)) {
                val tokens = CervineThemeEngine.deriveTokens(seed, dark)
                val ctaRatio = CervineColorMath.contrastRatio(tokens.onCta, tokens.cta)
                assertTrue("${seed.id.id}/dark=$dark CTA contrast $ctaRatio < 4.5", ctaRatio >= 4.5f)

                val accentLch = CervineColorMath.rgbToOklch(tokens.accent)
                if (accentLch.c >= CervineThemeEngine.CHROMATIC_THRESHOLD) {
                    for ((name, semColor) in listOf(
                        "success" to tokens.success,
                        "warn" to tokens.warn,
                        "danger" to tokens.danger,
                        "info" to tokens.info,
                    )) {
                        val semLch = CervineColorMath.rgbToOklch(semColor)
                        if (semLch.c >= CervineThemeEngine.CHROMATIC_THRESHOLD) {
                            val gap = CervineColorMath.hueDistance(accentLch.hDeg, semLch.hDeg)
                            assertTrue("${seed.id.id}/dark=$dark $name hue gap $gap < 35", gap >= 35f)
                        }
                        assertTrue(
                            "${seed.id.id}/dark=$dark $name contrast < 4.5",
                            CervineColorMath.contrastRatio(semColor, tokens.overlaySolid) >= 4.5f,
                        )
                    }
                }

                for (tone in CervineToneKind.entries) {
                    val bp = CervineThemeEngine.deriveBackdropPalette(seed, tone, dark)
                    val worstBg = CervineThemeEngine.worstCaseBackdropSample(bp, dark)
                    val cardOverWorst = CervineColorMath.compositeOver(tokens.card, worstBg)
                    for (bg in listOf(tokens.base, tokens.overlaySolid, tokens.popupSolid, worstBg, cardOverWorst)) {
                        assertTrue(CervineColorMath.contrastRatio(tokens.ink, bg) >= 4.5f)
                        assertTrue(CervineColorMath.contrastRatio(tokens.inkSecondary, bg) >= 4.5f)
                        assertTrue(CervineColorMath.contrastRatio(tokens.inkTertiary, bg) >= 4.5f)
                    }
                    if (tone == CervineToneKind.ERROR) {
                        for (veil in listOf(bp.veilA, bp.veilC, bp.veilD)) {
                            assertTrue(CervineColorMath.rgbToOklch(veil).c <= 0.03f)
                        }
                    }
                }
            }

            val wp = CervineThemeEngine.deriveWidgetPalette(seed)
            assertTrue(CervineColorMath.contrastRatio(wp.lightInk, wp.lightBg) >= 7.0f)
            assertTrue(CervineColorMath.contrastRatio(wp.darkInk, wp.darkBg) >= 7.0f)
            assertTrue(CervineColorMath.contrastRatio(wp.lightInk, wp.lightTileBg) >= 7.0f)
            assertTrue(CervineColorMath.contrastRatio(wp.darkInk, wp.darkTileBg) >= 7.0f)
        }
    }

    @Test
    fun warmGraphiteIsDefaultAndBrandTokensMatchSpec() {
        assertEquals(9, CervineThemeId.entries.size)
        assertEquals(CervineThemeId.GRAPHITE, CervineThemeId.entries.first())
        assertEquals(CervineThemeId.GRAPHITE, CervineThemeId.presets.first())
        assertEquals(CervineThemeId.GRAPHITE, CervineThemeId.fromId(null))
        assertEquals(CervineThemeId.GRAPHITE, CervineThemeId.fromId("unknown"))
        assertEquals(CervineThemeId.GRAPHITE, CervineThemeId.fromId("warm-graphite"))
        assertEquals(BRAND_WARM_GRAPHITE_LIGHT, 0xFF555250.toInt())
        assertEquals(BRAND_WARM_GRAPHITE_DARK, 0xFF686460.toInt())
        assertEquals(BRAND_ICON_TOP to BRAND_ICON_BOTTOM, CervineThemeEngine.presetIconBgColors(CervineThemeId.GRAPHITE))

        val graphiteLight = CervineThemeEngine.deriveTokens(
            CervineThemeEngine.presetSeed(CervineThemeId.GRAPHITE),
            dark = false,
        )
        val graphiteDark = CervineThemeEngine.deriveTokens(
            CervineThemeEngine.presetSeed(CervineThemeId.GRAPHITE),
            dark = true,
        )
        assertEquals(0xFFFFFFFF.toInt(), graphiteLight.onCta)
        assertEquals(0xFFFFFFFF.toInt(), graphiteDark.onCta)
        assertTrue(CervineColorMath.contrastRatio(graphiteDark.onCta, graphiteDark.cta) >= 5.8f)

        val obsidianDark = CervineThemeEngine.deriveTokens(
            CervineThemeEngine.presetSeed(CervineThemeId.OBSIDIAN),
            dark = true,
        )
        assertEquals(0xFF141414.toInt(), obsidianDark.onCta)
        assertEquals(CervineThemeId.GLACIER, CervineThemeId.fromId("Azure"))
        assertEquals(CervineThemeId.PINE, CervineThemeId.fromId("Cervine"))
        assertEquals(CervineThemeId.PINE, CervineThemeId.fromId("River"))
        assertEquals(CervineThemeId.IRIS, CervineThemeId.fromId("Indigo"))
    }
}
