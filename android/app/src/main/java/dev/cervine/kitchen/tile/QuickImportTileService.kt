package dev.cervine.kitchen.tile

import android.app.PendingIntent
import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import dev.cervine.kitchen.CervineKitchenApp
import dev.cervine.kitchen.MainActivity
import dev.cervine.kitchen.data.KitchenPrefs
import dev.cervine.kitchen.ui.components.KitchenTab

/**
 * Quick Settings tile enabling one-tap firmware import into Cervine Kitchen or direct jump
 * to the active workspace while a long-running unpack/pack task is executing.
 */
class QuickImportTileService : TileService() {

    override fun onStartListening() {
        super.onStartListening()
        renderTile()
    }

    override fun onClick() {
        super.onClick()
        val repo = CervineKitchenApp.from(this).repository
        val running = repo.uiState.value.activeTask.running
        val intent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra(MainActivity.EXTRA_INITIAL_TAB, KitchenTab.WORKSPACE.ordinal)
            if (!running) {
                putExtra(MainActivity.EXTRA_QUICK_ACTION, MainActivity.QUICK_ACTION_IMPORT)
            }
        }
        launchActivityAndCollapse(intent, requestCode = if (running) 5301 else 5302)
    }

    private fun renderTile() {
        val tile = qsTile ?: return
        val repo = CervineKitchenApp.from(this).repository
        val st = repo.uiState.value
        val task = st.activeTask
        val activeProject = st.activeProject?.takeIf { it.isNotBlank() }
            ?: KitchenPrefs(this).loadWidgetSnapshot().activeProject

        tile.label = "导入固件"
        if (task.running) {
            tile.state = Tile.STATE_ACTIVE
            tile.subtitle = when {
                task.canceling -> "正在取消"
                task.progressPct != null -> "进度 ${task.progressPct}%"
                else -> task.stage.ifBlank { "处理中" }
            }
        } else {
            tile.state = Tile.STATE_INACTIVE
            tile.subtitle = activeProject.ifBlank { "导入 ROM 或镜像" }
        }
        tile.updateTile()
    }

    private fun launchActivityAndCollapse(intent: Intent, requestCode: Int) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val pi = PendingIntent.getActivity(
                this,
                requestCode,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            startActivityAndCollapse(pi)
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }
}
