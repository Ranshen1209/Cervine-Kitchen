package dev.cervine.kitchen.tile

import android.app.PendingIntent
import android.content.Intent
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import dev.cervine.kitchen.MainActivity
import dev.cervine.kitchen.ui.components.KitchenTab

/**
 * Quick Settings tile opening Cervine Kitchen directly to the standalone Engineering Tools tab.
 */
class QuickToolsTileService : TileService() {

    override fun onStartListening() {
        super.onStartListening()
        renderTile()
    }

    override fun onClick() {
        super.onClick()
        val intent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra(MainActivity.EXTRA_INITIAL_TAB, KitchenTab.TOOLS.ordinal)
            putExtra(MainActivity.EXTRA_QUICK_ACTION, MainActivity.QUICK_ACTION_TOOLS)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val pi = PendingIntent.getActivity(
                this,
                5303,
                intent,
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
            startActivityAndCollapse(pi)
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }

    private fun renderTile() {
        val tile = qsTile ?: return
        tile.label = "工程工具"
        tile.state = Tile.STATE_INACTIVE
        tile.subtitle = "探测与镜像处理"
        tile.updateTile()
    }
}
