package dev.cervine.kitchen.widget

import android.annotation.SuppressLint
import android.app.AppOpsManager
import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.res.ColorStateList
import android.net.Uri
import android.os.Bundle
import android.os.Process
import android.provider.Settings
import android.widget.RemoteViews
import androidx.annotation.IdRes
import dev.cervine.kitchen.CervineKitchenApp
import dev.cervine.kitchen.MainActivity
import dev.cervine.kitchen.R
import dev.cervine.kitchen.data.KitchenPrefs
import dev.cervine.kitchen.service.KitchenActionReceiver
import dev.cervine.kitchen.ui.components.KitchenTab
import dev.cervine.kitchen.ui.components.formatBytes
import dev.cervine.kitchen.ui.theme.BRAND_WARM_GRAPHITE_DARK
import dev.cervine.kitchen.ui.theme.BRAND_WARM_GRAPHITE_LIGHT
import dev.cervine.kitchen.ui.theme.CervineDarkMode
import dev.cervine.kitchen.ui.theme.CervineThemeEngine
import dev.cervine.kitchen.ui.theme.CervineThemeId
import dev.cervine.kitchen.ui.theme.WidgetPalettePair
import dev.cervine.kitchen.ui.theme.readDynamicAccentPair
import kotlin.math.roundToInt

sealed class PinWidgetOutcome {
    data class Dispatched(val beforeCount: Int) : PinWidgetOutcome()
    data object NeedHyperOsShortcutPermission : PinWidgetOutcome()
    data object Unsupported : PinWidgetOutcome()
}

/**
 * Renders live repository state (with cold-start SharedPreferences snapshot fallback) into both
 * Cervine-style home screen widgets (2x1 Quick Actions and 4x2 Workbench).
 *
 * Uses API 31+ dual day/night `RemoteViews.setColorStateList(..., "setImageTintList" / "setTextColor")`
 * so every shape background, vector icon, and TextView receives coherent OKLab theme colors and
 * switches seamlessly with system dark/light mode.
 */
object KitchenWidgetUpdater {

    fun refreshAll(context: Context) {
        val mgr = AppWidgetManager.getInstance(context) ?: return
        val quickIds = mgr.getAppWidgetIds(ComponentName(context, KitchenQuickActionsWidgetProvider::class.java))
        if (quickIds.isNotEmpty()) {
            val rv = buildQuick2x1Views(context)
            quickIds.forEach { mgr.updateAppWidget(it, rv) }
        }
        val workbenchIds = mgr.getAppWidgetIds(ComponentName(context, KitchenWorkbenchWidgetProvider::class.java))
        if (workbenchIds.isNotEmpty()) {
            val rv = buildWorkbench4x2Views(context)
            workbenchIds.forEach { mgr.updateAppWidget(it, rv) }
        }
    }

    fun countWidgets(context: Context, providerClass: Class<*>): Int {
        val mgr = AppWidgetManager.getInstance(context) ?: return 0
        return runCatching { mgr.getAppWidgetIds(ComponentName(context, providerClass)).size }.getOrDefault(0)
    }

    @SuppressLint("PrivateApi")
    fun isMiuiOrHyperOs(): Boolean {
        fun prop(key: String): String = runCatching {
            val cls = Class.forName("android.os.SystemProperties")
            val get = cls.getMethod("get", String::class.java, String::class.java)
            (get.invoke(null, key, "") as? String)?.trim().orEmpty()
        }.getOrDefault("")
        return prop("ro.mi.os.version.name").isNotEmpty() || prop("ro.miui.ui.version.name").isNotEmpty()
    }

    /**
     * Checks Xiaomi HyperOS / MIUI AppOp 10017 (OP_INSTALL_SHORTCUT / 桌面快捷方式).
     * Non-Xiaomi ROMs always return true without touching private AppOps codes.
     */
    fun isHyperOsShortcutPermissionGranted(context: Context): Boolean {
        if (!isMiuiOrHyperOs()) return true
        return runCatching {
            val appOps = context.getSystemService(Context.APP_OPS_SERVICE) as? AppOpsManager ?: return true
            val method = AppOpsManager::class.java.getMethod(
                "checkOpNoThrow",
                Int::class.javaPrimitiveType,
                Int::class.javaPrimitiveType,
                String::class.java,
            )
            val mode = method.invoke(appOps, OP_MIUI_INSTALL_SHORTCUT, Process.myUid(), context.packageName) as? Int
            mode == AppOpsManager.MODE_ALLOWED
        }.getOrDefault(true)
    }

    fun openAppPermissionSettings(context: Context): Boolean {
        if (isMiuiOrHyperOs()) {
            val directOtherPerms = Intent("miui.intent.action.APP_PERM_EDITOR").apply {
                setClassName(
                    "com.miui.securitycenter",
                    "com.miui.permcenter.permissions.PermissionsEditorActivity",
                )
                putExtra("extra_pkgname", context.packageName)
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            if (runCatching { context.startActivity(directOtherPerms); true }.getOrDefault(false)) {
                return true
            }
            val miuiIntent = Intent("miui.intent.action.APP_PERM_EDITOR").apply {
                putExtra("extra_pkgname", context.packageName)
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            if (runCatching { context.startActivity(miuiIntent); true }.getOrDefault(false)) {
                return true
            }
        }
        val details = Intent(
            Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
            Uri.fromParts("package", context.packageName, null),
        ).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return runCatching { context.startActivity(details); true }.getOrDefault(false)
    }

    fun requestPinWidget(
        context: Context,
        providerClass: Class<*>,
        label: String,
    ): PinWidgetOutcome {
        val mgr = AppWidgetManager.getInstance(context) ?: return PinWidgetOutcome.Unsupported
        if (!mgr.isRequestPinAppWidgetSupported) return PinWidgetOutcome.Unsupported
        if (!isHyperOsShortcutPermissionGranted(context)) {
            return PinWidgetOutcome.NeedHyperOsShortcutPermission
        }
        val provider = ComponentName(context, providerClass)
        val beforeCount = runCatching { mgr.getAppWidgetIds(provider).size }.getOrDefault(0)
        val previewViews = when (providerClass) {
            KitchenQuickActionsWidgetProvider::class.java -> buildQuick2x1Views(context)
            else -> buildWorkbench4x2Views(context)
        }
        val extras = Bundle().apply {
            putParcelable(AppWidgetManager.EXTRA_APPWIDGET_PREVIEW, previewViews)
        }
        val successPi = PendingIntent.getBroadcast(
            context,
            5400 + (providerClass.simpleName.hashCode() and 0xFF),
            Intent(context, KitchenActionReceiver::class.java).apply {
                action = KitchenActionReceiver.ACTION_WIDGET_PINNED
                putExtra(KitchenActionReceiver.EXTRA_WIDGET_LABEL, label)
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val ok = runCatching {
            mgr.requestPinAppWidget(provider, extras, successPi)
        }.getOrDefault(false)
        return if (ok) PinWidgetOutcome.Dispatched(beforeCount) else PinWidgetOutcome.Unsupported
    }

    const val OP_MIUI_INSTALL_SHORTCUT = 10017
    private const val BRAND_MARK_WHITE = 0xFFFFFFFF.toInt()

    private data class ResolvedWidgetTheme(
        val darkMode: CervineDarkMode,
        val palette: WidgetPalettePair,
        val lightSuccess: Int,
        val darkSuccess: Int,
    )

    internal fun resolveColorPair(darkMode: CervineDarkMode, light: Int, dark: Int): Pair<Int, Int> = when (darkMode) {
        CervineDarkMode.SYSTEM -> light to dark
        CervineDarkMode.LIGHT -> light to light
        CervineDarkMode.DARK -> dark to dark
    }

    private fun RemoteViews.applyDualImg(@IdRes id: Int, darkMode: CervineDarkMode, light: Int, dark: Int) {
        val (l, d) = resolveColorPair(darkMode, light, dark)
        setColorStateList(id, "setImageTintList", ColorStateList.valueOf(l), ColorStateList.valueOf(d))
    }

    private fun RemoteViews.applyDualText(@IdRes id: Int, darkMode: CervineDarkMode, light: Int, dark: Int) {
        val (l, d) = resolveColorPair(darkMode, light, dark)
        setColorStateList(id, "setTextColor", ColorStateList.valueOf(l), ColorStateList.valueOf(d))
    }

    private fun RemoteViews.applySurfaceShell(darkMode: CervineDarkMode, palette: WidgetPalettePair) {
        applyDualImg(R.id.w_card_bg, darkMode, palette.lightBg, palette.darkBg)
    }

    private fun RemoteViews.applyHyperOsVisualHeightTrim(context: Context, verticalDp: Float) {
        if (!isMiuiOrHyperOs()) return
        val padPx = (verticalDp * context.resources.displayMetrics.density).roundToInt().coerceAtLeast(0)
        setViewPadding(android.R.id.background, 0, padPx, 0, padPx)
    }

    private fun resolveWidgetTheme(context: Context): ResolvedWidgetTheme {
        val appearance = KitchenPrefs(context).loadAppearance()
        val effectiveTheme = if (appearance.syncWidgets) appearance.themeId else CervineThemeId.GRAPHITE
        val dynPair = if (effectiveTheme == CervineThemeId.DYNAMIC) readDynamicAccentPair(context) else null
        val seed = CervineThemeEngine.resolveSeed(effectiveTheme, dynPair?.first, dynPair?.second)
        val palette = CervineThemeEngine.deriveWidgetPalette(seed)
        val lightTokens = CervineThemeEngine.deriveTokens(seed, dark = false)
        val darkTokens = CervineThemeEngine.deriveTokens(seed, dark = true)
        return ResolvedWidgetTheme(
            darkMode = appearance.darkMode,
            palette = palette,
            lightSuccess = lightTokens.success,
            darkSuccess = darkTokens.success,
        )
    }

    internal fun buildQuick2x1Views(context: Context): RemoteViews {
        val rv = RemoteViews(context.packageName, R.layout.widget_kitchen_quick_2x1)
        val repo = CervineKitchenApp.from(context).repository
        val st = repo.uiState.value
        val task = st.activeTask
        val running = task.running && !task.finishing
        val wt = resolveWidgetTheme(context)
        val dm = wt.darkMode
        val p = wt.palette

        rv.applySurfaceShell(dm, p)

        // Tile 1: Quick Import / Live Task Progress
        rv.applyDualImg(
            R.id.w_quick_import_bg,
            dm,
            if (running) p.lightAccentSoft else p.lightTileBg,
            if (running) p.darkAccentSoft else p.darkTileBg,
        )
        rv.applyDualImg(R.id.w_quick_import_icon, dm, p.lightAccent, p.darkAccent)
        rv.applyDualText(
            R.id.w_quick_import_label,
            dm,
            if (running) p.lightAccent else p.lightInk,
            if (running) p.darkAccent else p.darkInk,
        )
        rv.setTextViewText(
            R.id.w_quick_import_label,
            if (running) {
                task.progressPct?.let { "处理 $it%" } ?: "处理中"
            } else {
                "导入固件"
            },
        )
        rv.setOnClickPendingIntent(
            R.id.w_quick_import,
            if (running) {
                openTabPi(context, tabIndex = KitchenTab.WORKSPACE.ordinal, requestCode = 5101)
            } else {
                openQuickActionPi(
                    context = context,
                    tabIndex = KitchenTab.WORKSPACE.ordinal,
                    quickAction = MainActivity.QUICK_ACTION_IMPORT,
                    requestCode = 5102,
                )
            },
        )

        // Tile 2: Engineering Tools / Cancel Active Task
        rv.applyDualImg(R.id.w_quick_tools_bg, dm, p.lightTileBg, p.darkTileBg)
        rv.setImageViewResource(
            R.id.w_quick_tools_icon,
            if (running) R.drawable.ic_widget_stop else R.drawable.ic_widget_tools,
        )
        rv.applyDualImg(
            R.id.w_quick_tools_icon,
            dm,
            if (running) p.lightDanger else p.lightAccent,
            if (running) p.darkDanger else p.darkAccent,
        )
        rv.applyDualText(
            R.id.w_quick_tools_label,
            dm,
            if (running) p.lightDanger else p.lightInk,
            if (running) p.darkDanger else p.darkInk,
        )
        rv.setTextViewText(
            R.id.w_quick_tools_label,
            when {
                running && task.canceling -> "取消中"
                running -> "取消任务"
                else -> "工程工具"
            },
        )
        rv.setOnClickPendingIntent(
            R.id.w_quick_tools,
            if (running) {
                KitchenActionReceiver.cancelPendingIntent(context, task.taskId)
            } else {
                openTabPi(context, tabIndex = KitchenTab.TOOLS.ordinal, requestCode = 5104)
            },
        )

        return rv
    }

    internal fun buildWorkbench4x2Views(context: Context): RemoteViews {
        val rv = RemoteViews(context.packageName, R.layout.widget_kitchen_workbench_4x2)
        val repo = CervineKitchenApp.from(context).repository
        val st = repo.uiState.value
        val task = st.activeTask
        val running = task.running && !task.finishing
        val snap = KitchenPrefs(context).loadWidgetSnapshot()

        val useLive = st.initialized
        val activeProject = if (useLive) st.activeProject.orEmpty() else snap.activeProject
        val liveDeviceName = st.projectDetail?.device?.let { d ->
            d.marketName?.takeIf { it.isNotBlank() }
                ?: d.model?.takeIf { it.isNotBlank() }
                ?: d.device?.takeIf { it.isNotBlank() }
        }.orEmpty()
        val deviceName = if (useLive) liveDeviceName else snap.deviceName
        val partitionCount = if (useLive) st.partitions.size else snap.partitionCount
        val outputCount = if (useLive) st.outputFiles.size else snap.outputCount
        val availableBytes = if (useLive && st.storage.availableBytes > 0L) {
            st.storage.availableBytes
        } else {
            snap.availableBytes
        }

        val wt = resolveWidgetTheme(context)
        val dm = wt.darkMode
        val p = wt.palette

        rv.applySurfaceShell(dm, p)
        // Standard Android 4x2 container on HyperOS is ~22dp taller than MiuiWidgetContainer;
        // subtle 10dp top/bottom inset aligns visual card height 1:1 with Cervine widgets.
        rv.applyHyperOsVisualHeightTrim(context, verticalDp = 10f)
        rv.applyDualImg(R.id.w_brand_bg, dm, BRAND_WARM_GRAPHITE_LIGHT, BRAND_WARM_GRAPHITE_DARK)
        rv.applyDualImg(R.id.w_brand_mark, dm, BRAND_MARK_WHITE, BRAND_MARK_WHITE)
        rv.applyDualImg(R.id.w_btn_refresh_bg, dm, p.lightTileBg, p.darkTileBg)
        rv.applyDualImg(R.id.w_btn_refresh_icon, dm, p.lightInkSecondary, p.darkInkSecondary)
        rv.applyDualText(R.id.w_title, dm, p.lightInk, p.darkInk)
        rv.applyDualText(R.id.w_subtitle, dm, p.lightInkTertiary, p.darkInkTertiary)
        rv.applyDualImg(R.id.w_act_import_icon, dm, p.lightAccent, p.darkAccent)
        rv.applyDualImg(R.id.w_act_tools_icon, dm, p.lightAccent, p.darkAccent)

        val title = activeProject.ifBlank { "Cervine Kitchen" }
        val subtitle = when {
            activeProject.isNotBlank() && availableBytes > 0L ->
                "$partitionCount 个分区 · 可用 ${formatBytes(availableBytes)}"
            activeProject.isNotBlank() && deviceName.isNotBlank() ->
                deviceName
            activeProject.isNotBlank() ->
                "$partitionCount 个分区 · $outputCount 项可导出"
            deviceName.isNotBlank() ->
                deviceName
            availableBytes > 0L ->
                "可用 ${formatBytes(availableBytes)}"
            else ->
                "离线 ROM 工作台"
        }
        rv.setTextViewText(R.id.w_title, title)
        rv.setTextViewText(R.id.w_subtitle, subtitle)

        val hasError = !task.lastError.isNullOrBlank() || !st.initError.isNullOrBlank()
        rv.applyDualImg(
            R.id.w_status_dot,
            dm,
            when {
                hasError -> p.lightDanger
                running -> p.lightAccent
                else -> wt.lightSuccess
            },
            when {
                hasError -> p.darkDanger
                running -> p.darkAccent
                else -> wt.darkSuccess
            },
        )

        rv.setOnClickPendingIntent(
            R.id.w_header_area,
            openTabPi(context, tabIndex = KitchenTab.WORKSPACE.ordinal, requestCode = 5201),
        )
        rv.setOnClickPendingIntent(
            R.id.w_btn_refresh,
            broadcastPi(context, KitchenActionReceiver.ACTION_REFRESH_WIDGETS, requestCode = 5202),
        )

        // Middle live status strip: Running Progress > Error > Active Project > Idle
        when {
            running -> {
                rv.applyDualImg(R.id.w_status_strip_bg, dm, p.lightAccentSoft, p.darkAccentSoft)
                rv.applyDualText(R.id.w_strip_label, dm, p.lightAccent, p.darkAccent)
                rv.applyDualText(R.id.w_strip_value, dm, p.lightAccent, p.darkAccent)
                val stripLabel = when {
                    task.canceling -> "取消中"
                    task.progressPct != null -> "${task.progressPct}%"
                    else -> "运行中"
                }
                val stripValue = task.message.ifBlank {
                    task.stage.ifBlank { task.title.ifBlank { "正在处理镜像" } }
                }
                rv.setTextViewText(R.id.w_strip_label, stripLabel)
                rv.setTextViewText(R.id.w_strip_value, stripValue)
                rv.setOnClickPendingIntent(
                    R.id.w_status_strip,
                    openTabPi(context, tabIndex = KitchenTab.WORKSPACE.ordinal, requestCode = 5203),
                )
            }

            !task.lastError.isNullOrBlank() -> {
                rv.applyDualImg(R.id.w_status_strip_bg, dm, p.lightTileBg, p.darkTileBg)
                rv.applyDualText(R.id.w_strip_label, dm, p.lightDanger, p.darkDanger)
                rv.applyDualText(R.id.w_strip_value, dm, p.lightInk, p.darkInk)
                rv.setTextViewText(R.id.w_strip_label, "异常")
                rv.setTextViewText(R.id.w_strip_value, task.lastError)
                rv.setOnClickPendingIntent(
                    R.id.w_status_strip,
                    openTabPi(context, tabIndex = KitchenTab.WORKSPACE.ordinal, requestCode = 5204),
                )
            }

            activeProject.isNotBlank() -> {
                rv.applyDualImg(R.id.w_status_strip_bg, dm, p.lightTileBg, p.darkTileBg)
                rv.applyDualText(R.id.w_strip_label, dm, p.lightInkTertiary, p.darkInkTertiary)
                rv.applyDualText(R.id.w_strip_value, dm, p.lightInk, p.darkInk)
                rv.setTextViewText(R.id.w_strip_label, "工作区")
                rv.setTextViewText(R.id.w_strip_value, "$partitionCount 个分区  $outputCount 项可导出")
                rv.setOnClickPendingIntent(
                    R.id.w_status_strip,
                    openTabPi(context, tabIndex = KitchenTab.WORKSPACE.ordinal, requestCode = 5205),
                )
            }

            else -> {
                rv.applyDualImg(R.id.w_status_strip_bg, dm, p.lightTileBg, p.darkTileBg)
                rv.applyDualText(R.id.w_strip_label, dm, p.lightInkTertiary, p.darkInkTertiary)
                rv.applyDualText(R.id.w_strip_value, dm, p.lightInk, p.darkInk)
                rv.setTextViewText(R.id.w_strip_label, "待命")
                rv.setTextViewText(R.id.w_strip_value, "导入固件包或打开工程工具")
                rv.setOnClickPendingIntent(
                    R.id.w_status_strip,
                    openTabPi(context, tabIndex = KitchenTab.WORKSPACE.ordinal, requestCode = 5206),
                )
            }
        }

        // Bottom 3 Action Cells
        // Cell 1: Import Firmware / Live Progress
        rv.applyDualImg(
            R.id.w_act_import_bg,
            dm,
            if (running) p.lightAccentSoft else p.lightTileBg,
            if (running) p.darkAccentSoft else p.darkTileBg,
        )
        rv.applyDualText(
            R.id.w_act_import_label,
            dm,
            if (running) p.lightAccent else p.lightInk,
            if (running) p.darkAccent else p.darkInk,
        )
        rv.setTextViewText(
            R.id.w_act_import_label,
            if (running) {
                task.progressPct?.let { "进度 $it%" } ?: "处理中"
            } else {
                "导入固件"
            },
        )
        rv.setOnClickPendingIntent(
            R.id.w_act_import,
            if (running) {
                openTabPi(context, tabIndex = KitchenTab.WORKSPACE.ordinal, requestCode = 5210)
            } else {
                openQuickActionPi(
                    context = context,
                    tabIndex = KitchenTab.WORKSPACE.ordinal,
                    quickAction = MainActivity.QUICK_ACTION_IMPORT,
                    requestCode = 5211,
                )
            },
        )

        // Cell 2: Packaging Center / Cancel Active Task
        rv.applyDualImg(R.id.w_act_pack_bg, dm, p.lightTileBg, p.darkTileBg)
        rv.setImageViewResource(
            R.id.w_act_pack_icon,
            if (running) R.drawable.ic_widget_stop else R.drawable.ic_widget_pack,
        )
        rv.applyDualImg(
            R.id.w_act_pack_icon,
            dm,
            if (running) p.lightDanger else p.lightAccent,
            if (running) p.darkDanger else p.darkAccent,
        )
        rv.applyDualText(
            R.id.w_act_pack_label,
            dm,
            if (running) p.lightDanger else p.lightInk,
            if (running) p.darkDanger else p.darkInk,
        )
        rv.setTextViewText(
            R.id.w_act_pack_label,
            when {
                running && task.canceling -> "取消中"
                running -> "取消任务"
                else -> "打包中心"
            },
        )
        rv.setOnClickPendingIntent(
            R.id.w_act_pack,
            if (running) {
                KitchenActionReceiver.cancelPendingIntent(context, task.taskId)
            } else {
                openTabPi(context, tabIndex = KitchenTab.PACKAGING.ordinal, requestCode = 5213)
            },
        )

        // Cell 3: Engineering Tools
        rv.applyDualImg(R.id.w_act_tools_bg, dm, p.lightTileBg, p.darkTileBg)
        rv.applyDualText(R.id.w_act_tools_label, dm, p.lightInk, p.darkInk)
        rv.setOnClickPendingIntent(
            R.id.w_act_tools,
            openTabPi(context, tabIndex = KitchenTab.TOOLS.ordinal, requestCode = 5214),
        )

        return rv
    }

    private fun openTabPi(context: Context, tabIndex: Int, requestCode: Int): PendingIntent =
        PendingIntent.getActivity(
            context,
            requestCode,
            Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
                putExtra(MainActivity.EXTRA_INITIAL_TAB, tabIndex)
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

    private fun openQuickActionPi(
        context: Context,
        tabIndex: Int,
        quickAction: String,
        requestCode: Int,
    ): PendingIntent = PendingIntent.getActivity(
        context,
        requestCode,
        Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra(MainActivity.EXTRA_INITIAL_TAB, tabIndex)
            putExtra(MainActivity.EXTRA_QUICK_ACTION, quickAction)
        },
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    private fun broadcastPi(context: Context, action: String, requestCode: Int): PendingIntent =
        PendingIntent.getBroadcast(
            context,
            requestCode,
            Intent(context, KitchenActionReceiver::class.java).setAction(action),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
}
