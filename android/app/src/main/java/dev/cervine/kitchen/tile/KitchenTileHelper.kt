package dev.cervine.kitchen.tile

import android.app.StatusBarManager
import android.content.ComponentName
import android.content.Context
import android.graphics.drawable.Icon
import android.os.Build
import android.service.quicksettings.TileService
import androidx.annotation.DrawableRes

/**
 * Coordinates Quick Settings tile refreshes and one-tap tile pinning (API 33+).
 */
object KitchenTileHelper {

    fun requestSync(context: Context) {
        runCatching {
            TileService.requestListeningState(
                context,
                ComponentName(context, QuickImportTileService::class.java),
            )
        }
        runCatching {
            TileService.requestListeningState(
                context,
                ComponentName(context, QuickToolsTileService::class.java),
            )
        }
    }

    fun requestAddTile(
        context: Context,
        tileServiceClass: Class<out TileService>,
        label: String,
        @DrawableRes iconRes: Int,
        onResult: (String) -> Unit,
    ) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
            onResult("请在系统控制中心编辑页手动添加“$label”磁贴")
            return
        }
        val sbm = context.getSystemService(StatusBarManager::class.java)
        if (sbm == null) {
            onResult("当前系统不支持快捷添加磁贴")
            return
        }
        runCatching {
            sbm.requestAddTileService(
                ComponentName(context, tileServiceClass),
                label,
                Icon.createWithResource(context, iconRes),
                context.mainExecutor,
            ) { code ->
                val msg = when (code) {
                    StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ADDED -> "已将“$label”添加到控制中心"
                    StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_ALREADY_ADDED -> "“$label”已在控制中心中"
                    StatusBarManager.TILE_ADD_REQUEST_RESULT_TILE_NOT_ADDED -> "已取消添加“$label”"
                    StatusBarManager.TILE_ADD_REQUEST_ERROR_REQUEST_IN_PROGRESS -> "请先完成当前的磁贴添加弹窗"
                    StatusBarManager.TILE_ADD_REQUEST_ERROR_APP_NOT_IN_FOREGROUND -> "请保持应用在前台后重试"
                    else -> "请在控制中心编辑页手动添加“$label”"
                }
                onResult(msg)
            }
        }.onFailure {
            onResult("请在控制中心编辑页手动添加“$label”")
        }
    }
}
