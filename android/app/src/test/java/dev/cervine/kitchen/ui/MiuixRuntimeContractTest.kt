package dev.cervine.kitchen.ui

import androidx.activity.ComponentActivity
import androidx.activity.ComponentDialog
import androidx.navigationevent.NavigationEventDispatcherOwner
import androidx.navigationevent.compose.LocalNavigationEventDispatcherOwner
import dev.cervine.kitchen.MainActivity
import dev.cervine.kitchen.ui.liquid.resolveLiquidPillOffsetX
import dev.cervine.kitchen.ui.screens.KitchenToolKind
import dev.cervine.kitchen.ui.screens.ToolPickRequest
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import dev.cervine.kitchen.ui.theme.CervineDarkMode
import dev.cervine.kitchen.widget.KitchenWidgetUpdater
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/**
 * Automated P0 regression gate verifying AndroidX / Miuix 0.8.8 window contracts,
 * dynamic WindowDialog / WindowBottomSheet show bindings, zero emoji / forbidden symbol hygiene,
 * KitchenButton TextAutoSize, Settings non-ellipsize rule, and Warm Graphite brand assets.
 */
class MiuixRuntimeContractTest {

    @Test
    fun componentActivityAndMainActivityProvideNavigationEventDispatcherOwner() {
        assertTrue(
            "ComponentActivity must implement NavigationEventDispatcherOwner (requires activity-compose >= 1.12.x)",
            NavigationEventDispatcherOwner::class.java.isAssignableFrom(ComponentActivity::class.java),
        )
        assertTrue(
            "MainActivity must inherit NavigationEventDispatcherOwner",
            NavigationEventDispatcherOwner::class.java.isAssignableFrom(MainActivity::class.java),
        )
        assertNotNull(
            "ComponentActivity must declare initializeViewTreeOwners()",
            ComponentActivity::class.java.getMethod("initializeViewTreeOwners"),
        )
    }

    @Test
    fun composeDialogWindowProvidesNavigationEventDispatcherOwner() {
        assertTrue(
            "ComponentDialog must implement NavigationEventDispatcherOwner so WindowBottomSheet and WindowDialog never crash",
            NavigationEventDispatcherOwner::class.java.isAssignableFrom(ComponentDialog::class.java),
        )
        assertNotNull(
            "ComponentDialog must declare initializeViewTreeOwners()",
            ComponentDialog::class.java.getMethod("initializeViewTreeOwners"),
        )
        val dialogWrapperClass = Class.forName("androidx.compose.ui.window.DialogWrapper")
        assertTrue(
            "Compose DialogWrapper must extend ComponentDialog to inherit NavigationEventDispatcherOwner",
            ComponentDialog::class.java.isAssignableFrom(dialogWrapperClass),
        )
        assertTrue(
            "Compose DialogWrapper must satisfy NavigationEventDispatcherOwner",
            NavigationEventDispatcherOwner::class.java.isAssignableFrom(dialogWrapperClass),
        )
    }

    @Test
    fun navigationEventAndMiuixEntryPointsResolveOnClasspath() {
        assertNotNull(LocalNavigationEventDispatcherOwner)
        assertNotNull(Class.forName("androidx.navigationevent.ViewTreeNavigationEventDispatcherOwner"))
        val requiredMiuixClasses = listOf(
            "top.yukonga.miuix.kmp.extra.WindowBottomSheetKt",
            "top.yukonga.miuix.kmp.extra.WindowDialogKt",
            "top.yukonga.miuix.kmp.extra.BottomSheetContentLayoutKt",
            "top.yukonga.miuix.kmp.extra.DialogContentLayoutKt",
            "top.yukonga.miuix.kmp.basic.SwitchKt",
            "top.yukonga.miuix.kmp.basic.ButtonKt",
            "top.yukonga.miuix.kmp.theme.MiuixThemeKt",
        )
        for (fqcn in requiredMiuixClasses) {
            assertNotNull("Missing required Miuix class $fqcn", Class.forName(fqcn))
        }
    }

    @Test
    fun miuixWindowsAlwaysDriveShowDynamically() {
        val srcRoot = resolveAppMainDir("java")
        val violations = mutableListOf<String>()
        val hardcodedShow = Regex(
            """Window(?:Dialog|BottomSheet)\s*\([^)]*\bshow\s*=\s*true\b""",
            RegexOption.DOT_MATCHES_ALL,
        )
        srcRoot.walkTopDown().filter { it.isFile && it.extension == "kt" }.forEach { file ->
            val content = file.readText(Charsets.UTF_8)
            if (hardcodedShow.containsMatchIn(content)) {
                violations += file.relativeTo(srcRoot).path
            }
        }
        assertTrue(
            "Miuix WindowDialog/WindowBottomSheet must bind dynamic `show` state (never hardcoded `show = true`): $violations",
            violations.isEmpty(),
        )
    }

    @Test
    fun sourceTreeContainsZeroEmojiOrForbiddenSymbols() {
        val srcRoot = resolveAppMainDir("java")
        val violations = mutableListOf<String>()
        srcRoot.walkTopDown().filter { it.isFile && it.extension == "kt" }.forEach { file ->
            val content = file.readText(Charsets.UTF_8)
            var idx = 0
            while (idx < content.length) {
                val cp = content.codePointAt(idx)
                val forbidden = cp in 0x1F000..0x1FFFF ||
                    cp in 0x2600..0x27BF ||
                    cp == 0xFE0F ||
                    cp == 0x200D ||
                    cp == 0x300C || cp == 0x300D ||
                    cp == 0x300E || cp == 0x300F ||
                    cp == 0x3010 || cp == 0x3011
                if (forbidden) {
                    violations += "${file.relativeTo(srcRoot).path}:U+${cp.toString(16).uppercase()}"
                    break
                }
                idx += Character.charCount(cp)
            }
        }
        assertTrue(
            "Kotlin sources must contain zero emoji or forbidden decorative symbols: $violations",
            violations.isEmpty(),
        )
    }

    @Test
    fun kitchenButtonUsesTextAutoSizeAndSettingsNeverEllipsizesDetails() {
        val componentsSrc = File(
            resolveAppMainDir("java"),
            "dev/cervine/kitchen/ui/components/KitchenComponents.kt",
        ).readText(Charsets.UTF_8)
        val buttonBlock = componentsSrc
            .substringAfter("fun KitchenButton(")
            .substringBefore("fun KitchenIconButton(")
        assertTrue(
            "KitchenButton must use TextAutoSize.StepBased so compact labels never clip",
            buttonBlock.contains("TextAutoSize.StepBased"),
        )

        val settingsSrc = File(
            resolveAppMainDir("java"),
            "dev/cervine/kitchen/ui/screens/SettingsTabScreen.kt",
        ).readText(Charsets.UTF_8)
        assertTrue(
            "SettingsTabScreen must not truncate technical paths or detail values with TextOverflow.Ellipsis",
            !settingsSrc.contains("TextOverflow.Ellipsis"),
        )
    }

    @Test
    fun displayFontAndWarmGraphiteLauncherAssetsExist() {
        val fontFile = File(resolveAppMainDir("assets"), "fonts/google_sans_flex_display.ttf")
        assertTrue("Display font asset missing: ${fontFile.absolutePath}", fontFile.isFile)
        assertTrue("Display font asset unexpectedly small: ${fontFile.length()}", fontFile.length() > 10_000L)

        val launcherBg = File(resolveAppMainDir("res"), "drawable/ic_launcher_background.xml")
        assertTrue("Launcher background drawable missing: ${launcherBg.absolutePath}", launcherBg.isFile)
        val xml = launcherBg.readText(Charsets.UTF_8)
        assertTrue("Launcher background must contain Warm Graphite start #64615E", xml.contains("#64615E", ignoreCase = true))
        assertTrue("Launcher background must contain Warm Graphite end #474443", xml.contains("#474443", ignoreCase = true))
    }

    @Test
    fun widgetsUseImageTintListNeverSetColorFilterAndCoverAllViews() {
        val updaterFile = File(resolveAppMainDir("java"), "dev/cervine/kitchen/widget/KitchenWidgetUpdater.kt")
        val updaterSrc = updaterFile.readText(Charsets.UTF_8)

        assertTrue(
            "RemoteViews must use setImageTintList (never setColorFilter, which is ignored by GradientDrawable android:tint)",
            !updaterSrc.contains("\"setColorFilter\""),
        )
        assertTrue(
            "KitchenWidgetUpdater must apply API 31+ dual ColorStateList via setImageTintList",
            updaterSrc.contains("\"setImageTintList\""),
        )
        assertTrue(
            "KitchenWidgetUpdater must apply API 31+ dual ColorStateList via setTextColor",
            updaterSrc.contains("\"setTextColor\""),
        )

        val layoutDir = File(resolveAppMainDir("res"), "layout")
        val idPattern = Regex("""<(ImageView|TextView)\b[^>]*android:id="@\+id/(w_[a-z0-9_]+)"""", RegexOption.DOT_MATCHES_ALL)
        val missing = mutableListOf<String>()
        for (layoutName in listOf("widget_kitchen_quick_2x1.xml", "widget_kitchen_workbench_4x2.xml")) {
            val xml = File(layoutDir, layoutName).readText(Charsets.UTF_8)
            for (match in idPattern.findAll(xml)) {
                val tag = match.groupValues[1]
                val viewId = match.groupValues[2]
                val expectedHelper = if (tag == "ImageView") "applyDualImg" else "applyDualText"
                val callRegex = Regex("""$expectedHelper\s*\(\s*R\.id\.$viewId\b""")
                if (!callRegex.containsMatchIn(updaterSrc)) {
                    missing += "$layoutName:$tag:$viewId (expected $expectedHelper)"
                }
            }
        }
        assertTrue(
            "Every widget ImageView/TextView must be dynamically themed via applyDualImg/applyDualText: $missing",
            missing.isEmpty(),
        )
    }

    @Test
    fun widgetDarkModeColorPairRespectsSystemLightAndDark() {
        val light = 0xFFF8F6F3.toInt()
        val dark = 0xFF171615.toInt()
        assertEquals(light to dark, KitchenWidgetUpdater.resolveColorPair(CervineDarkMode.SYSTEM, light, dark))
        assertEquals(light to light, KitchenWidgetUpdater.resolveColorPair(CervineDarkMode.LIGHT, light, dark))
        assertEquals(dark to dark, KitchenWidgetUpdater.resolveColorPair(CervineDarkMode.DARK, light, dark))
    }

    @Test
    fun widgetReceiversDoNotTriggerHyperOsCloudStoreBlock() {
        val manifest = File(resolveAppMainDir("res").parentFile, "AndroidManifest.xml").readText(Charsets.UTF_8)
        for (receiver in listOf(".widget.KitchenQuickActionsWidgetProvider", ".widget.KitchenWorkbenchWidgetProvider")) {
            val blockMatch = Regex(
                """<receiver[^>]*android:name="${Regex.escape(receiver)}"[\s\S]*?</receiver>""",
            ).find(manifest)
            assertNotNull("Missing widget receiver $receiver in AndroidManifest.xml", blockMatch)
            val block = blockMatch!!.value
            assertTrue(
                "$receiver must not declare miuiWidget=true without ROM PersonalAssistant registration (triggers HyperOS cloud store block)",
                !block.contains("""android:name="miuiWidget""""),
            )
        }
    }

    @Test
    fun pendingToolRequestsRestoreEveryParameter() {
        for (tool in KitchenToolKind.entries) {
            val request = ToolPickRequest(tool, false, "remove_forceencrypt", 8192L, 1, "custom.img")
            assertEquals(request, Json.decodeFromString<ToolPickRequest>(Json.encodeToString(request)))
        }
    }

    @Test
    fun workspacePartitionKeyIncludesLocationKindAndExactFileName() {
        val workspace = File(resolveAppMainDir("java"), "dev/cervine/kitchen/ui/screens/WorkspaceTabScreen.kt")
        val key = """key = { entry -> "${'$'}{entry.resolvedStage}:${'$'}{entry.inOutput}:${'$'}{entry.kind}:${'$'}{entry.fileName}" }"""
        assertTrue(workspace.readText().contains(key))
    }

    @Test
    fun notificationPermissionAndDebugShortcutTargetsAreDeclared() {
        val main = resolveAppMainDir("res").parentFile!!
        val manifest = File(main, "AndroidManifest.xml").readText()
        assertTrue(manifest.contains("""<uses-permission android:name="android.permission.POST_PROMOTED_NOTIFICATIONS""""))
        val shortcuts = File(main.parentFile, "debug/res/xml/shortcuts.xml").readText()
        assertEquals(2, shortcuts.split("""android:targetPackage="dev.cervine.kitchen.debug"""").size - 1)
    }

    @Test
    fun quickSettingsTilesAreDeclaredWithPermission() {
        val manifest = File(resolveAppMainDir("res").parentFile, "AndroidManifest.xml").readText(Charsets.UTF_8)
        for (service in listOf(".tile.QuickImportTileService", ".tile.QuickToolsTileService")) {
            val blockMatch = Regex(
                """<service[^>]*android:name="${Regex.escape(service)}"[\s\S]*?</service>""",
            ).find(manifest)
            assertNotNull("Missing Quick Settings tile service $service in AndroidManifest.xml", blockMatch)
            val block = blockMatch!!.value
            assertTrue(
                "$service must declare an active tile",
                Regex("""android:name="android.service.quicksettings.ACTIVE_TILE"\s+android:value="true"""").containsMatchIn(block),
            )
            assertTrue(
                "$service must declare android.permission.BIND_QUICK_SETTINGS_TILE",
                block.contains("""android:permission="android.permission.BIND_QUICK_SETTINGS_TILE""""),
            )
            assertTrue(
                "$service must declare android.service.quicksettings.action.QS_TILE intent-filter",
                block.contains("""android:name="android.service.quicksettings.action.QS_TILE""""),
            )
        }
    }

    @Test
    fun liquidBottomTabsTapGlideIsFlickerFreeAndUsesClippedBorders() {
        assertEquals(0f, resolveLiquidPillOffsetX(0f, 90f, 4, isLtr = true), 0.001f)
        assertEquals(270f, resolveLiquidPillOffsetX(3f, 90f, 4, isLtr = true), 0.001f)
        assertEquals(270f, resolveLiquidPillOffsetX(0f, 90f, 4, isLtr = false), 0.001f)
        assertEquals(0f, resolveLiquidPillOffsetX(3f, 90f, 4, isLtr = false), 0.001f)
        assertEquals(95f, resolveLiquidPillOffsetX(1f, 90f, 4, isLtr = true, panelOffset = 5f), 0.001f)

        val liquidDir = File(resolveAppMainDir("java"), "dev/cervine/kitchen/ui/liquid")
        val tabsSrc = File(liquidDir, "LiquidBottomTabs.kt").readText(Charsets.UTF_8)
        val gestureSrc = File(liquidDir, "LiquidGestureUtils.kt").readText(Charsets.UTF_8)

        assertTrue(
            "LiquidBottomTabs must glide tabs via glideToValue without press/lens tree swap",
            tabsSrc.contains("dampedDragAnimation.glideToValue(") && !tabsSrc.contains("animateToValue("),
        )
        assertTrue(
            "LiquidBottomTabs must not branch idle pill and gesture overlay behind if/else lens toggle",
            !tabsSrc.contains("isPressOrDragLens"),
        )
        assertTrue(
            "LiquidBottomTabs must use rememberUpdatedState to avoid stale tab callbacks",
            tabsSrc.contains("rememberUpdatedState(onTabSelected)"),
        )
        assertTrue(
            "LiquidBottomTabs must clip capsule borders so kitchenClippedBorder stays crisp",
            tabsSrc.contains(".clip(LiquidPillCapsuleShape)\n                .kitchenClippedBorder(") &&
                tabsSrc.contains("clip = true"),
        )
        assertTrue(
            "DampedDragAnimation must use a critically damped release scale spring (dampingRatio = 1f) to prevent bounce flicker",
            gestureSrc.contains("private val releaseScaleAnimationSpec = spring(1f,"),
        )
        assertTrue(
            "DampedDragAnimation.glideToValue must not invoke press() or release()",
            !gestureSrc.substringAfter("fun glideToValue(").substringBefore("private fun updateVelocity").contains("press()"),
        )
        assertTrue(
            "LiquidBottomTabs must reuse barBackdrop + tabsBackdrop without a redundant tabs_lens_backing full-screen blur pass",
            !tabsSrc.contains("tabs_lens_backing") && tabsSrc.contains("rememberCombinedBackdrop(barBackdrop, tabsBackdrop)"),
        )
        assertTrue(
            "DampedDragAnimation must track drag target synchronously via VSync loop without per-touch coroutine churn",
            gestureSrc.contains("private var desiredTargetValue") && gestureSrc.contains("withFrameNanos"),
        )
        assertTrue(
            "InteractiveHighlight must cache ShaderBrush instead of allocating per frame",
            gestureSrc.contains("cachedShaderBrush") && !gestureSrc.contains("drawRect(ShaderBrush("),
        )
    }

    private fun resolveAppMainDir(subDir: String): File {
        val direct = File("src/main/$subDir")
        if (direct.isDirectory) return direct
        val fromRoot = File("app/src/main/$subDir")
        if (fromRoot.isDirectory) return fromRoot
        throw AssertionError("Could not locate app src/main/$subDir from ${File("").absolutePath}")
    }
}
