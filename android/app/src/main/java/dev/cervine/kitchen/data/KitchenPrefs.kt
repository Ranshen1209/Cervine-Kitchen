package dev.cervine.kitchen.data

import android.content.Context
import dev.cervine.kitchen.ui.theme.CervineBackdropMode
import dev.cervine.kitchen.ui.theme.CervineDarkMode
import dev.cervine.kitchen.ui.theme.CervineThemeId
import dev.cervine.kitchen.ui.theme.KitchenAppearanceConfig

data class WidgetSnapshot(
    val activeProject: String = "",
    val deviceName: String = "",
    val partitionCount: Int = 0,
    val outputCount: Int = 0,
    val availableBytes: Long = 0L,
    val usedBytes: Long = 0L,
)

class KitchenPrefs(context: Context) {
    private val prefs = context.applicationContext.getSharedPreferences(
        PREFS_NAME,
        Context.MODE_PRIVATE,
    )

    fun loadAppearance(): KitchenAppearanceConfig {
        val themeId = CervineThemeId.fromId(
            prefs.getString(KEY_THEME_ID, CervineThemeId.GRAPHITE.id),
        )
        val darkMode = CervineDarkMode.fromId(
            prefs.getString(KEY_DARK_MODE, CervineDarkMode.SYSTEM.id),
        )
        val backdropMode = CervineBackdropMode.fromId(
            prefs.getString(KEY_BACKDROP_MODE, CervineBackdropMode.FULL.id),
        )
        val syncWidgets = prefs.getBoolean(KEY_SYNC_WIDGETS, true)
        return KitchenAppearanceConfig(
            themeId = themeId,
            darkMode = darkMode,
            backdropMode = backdropMode,
            syncWidgets = syncWidgets,
        )
    }

    fun saveAppearance(config: KitchenAppearanceConfig) {
        prefs.edit()
            .putString(KEY_THEME_ID, config.themeId.id)
            .putString(KEY_DARK_MODE, config.darkMode.id)
            .putString(KEY_BACKDROP_MODE, config.backdropMode.id)
            .putBoolean(KEY_SYNC_WIDGETS, config.syncWidgets)
            .apply()
    }

    fun loadWidgetSnapshot(): WidgetSnapshot = WidgetSnapshot(
        activeProject = prefs.getString(KEY_SNAP_ACTIVE_PROJECT, "").orEmpty(),
        deviceName = prefs.getString(KEY_SNAP_DEVICE_NAME, "").orEmpty(),
        partitionCount = prefs.getInt(KEY_SNAP_PARTITION_COUNT, 0).coerceAtLeast(0),
        outputCount = prefs.getInt(KEY_SNAP_OUTPUT_COUNT, 0).coerceAtLeast(0),
        availableBytes = prefs.getLong(KEY_SNAP_AVAILABLE_BYTES, 0L).coerceAtLeast(0L),
        usedBytes = prefs.getLong(KEY_SNAP_USED_BYTES, 0L).coerceAtLeast(0L),
    )

    fun saveWidgetSnapshot(snapshot: WidgetSnapshot) {
        prefs.edit()
            .putString(KEY_SNAP_ACTIVE_PROJECT, snapshot.activeProject)
            .putString(KEY_SNAP_DEVICE_NAME, snapshot.deviceName)
            .putInt(KEY_SNAP_PARTITION_COUNT, snapshot.partitionCount.coerceAtLeast(0))
            .putInt(KEY_SNAP_OUTPUT_COUNT, snapshot.outputCount.coerceAtLeast(0))
            .putLong(KEY_SNAP_AVAILABLE_BYTES, snapshot.availableBytes.coerceAtLeast(0L))
            .putLong(KEY_SNAP_USED_BYTES, snapshot.usedBytes.coerceAtLeast(0L))
            .apply()
    }

    /**
     * Returns configured max threads (`0` means auto mobile conservative default `clamp(cores/2, 2, 4)`).
     */
    fun loadMaxThreads(): Int = prefs.getInt(KEY_MAX_THREADS, 0).coerceIn(0, MAX_THREAD_CAP)

    fun saveMaxThreads(threads: Int) {
        prefs.edit()
            .putInt(KEY_MAX_THREADS, threads.coerceIn(0, MAX_THREAD_CAP))
            .apply()
    }

    fun loadLastUpdateCheckMs(): Long = prefs.getLong(KEY_LAST_UPDATE_CHECK_MS, 0L)

    fun saveLastUpdateCheckMs(ms: Long) {
        prefs.edit().putLong(KEY_LAST_UPDATE_CHECK_MS, ms).apply()
    }

    fun loadSkippedUpdateVersion(): String = prefs.getString(KEY_SKIPPED_UPDATE_VERSION, "").orEmpty()

    fun saveSkippedUpdateVersion(version: String) {
        prefs.edit().putString(KEY_SKIPPED_UPDATE_VERSION, version).apply()
    }

    companion object {
        const val PREFS_NAME = "cervine_kitchen_prefs"
        private const val KEY_THEME_ID = "appearance_theme_id"
        private const val KEY_DARK_MODE = "appearance_dark_mode"
        private const val KEY_BACKDROP_MODE = "appearance_backdrop_mode"
        private const val KEY_SYNC_WIDGETS = "appearance_sync_widgets"
        private const val KEY_MAX_THREADS = "engine_max_threads"
        private const val KEY_SNAP_ACTIVE_PROJECT = "widget_snap_active_project"
        private const val KEY_SNAP_DEVICE_NAME = "widget_snap_device_name"
        private const val KEY_SNAP_PARTITION_COUNT = "widget_snap_partition_count"
        private const val KEY_SNAP_OUTPUT_COUNT = "widget_snap_output_count"
        private const val KEY_SNAP_AVAILABLE_BYTES = "widget_snap_available_bytes"
        private const val KEY_SNAP_USED_BYTES = "widget_snap_used_bytes"
        private const val KEY_LAST_UPDATE_CHECK_MS = "app_update_last_check_ms"
        private const val KEY_SKIPPED_UPDATE_VERSION = "app_update_skipped_version"
        const val MAX_THREAD_CAP = 16

        fun recommendedAutoThreads(
            cores: Int = Runtime.getRuntime().availableProcessors(),
        ): Int = (cores.coerceAtLeast(1) / 2).coerceIn(2, 4)
    }
}
