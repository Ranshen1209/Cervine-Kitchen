package dev.cervine.kitchen.service

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import dev.cervine.kitchen.CervineKitchenApp
import dev.cervine.kitchen.tile.KitchenTileHelper
import dev.cervine.kitchen.widget.KitchenWidgetUpdater

/**
 * Handles interactive notification action buttons and home-screen widget broadcasts without opening the UI.
 */
class KitchenActionReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent?) {
        val action = intent?.action ?: return
        val repo = CervineKitchenApp.from(context).repository
        when (action) {
            ACTION_CANCEL_TASK -> {
                val extraTaskId = intent.getStringExtra(EXTRA_TASK_ID) ?: return
                val currentActiveTaskId = repo.uiState.value.activeTask.takeIf { it.running }?.taskId
                if (extraTaskId == currentActiveTaskId) repo.cancelTask(extraTaskId)
            }

            ACTION_REFRESH_WIDGETS -> {
                repo.refreshAll(silent = true)
                runCatching { KitchenWidgetUpdater.refreshAll(context) }
                runCatching { KitchenTileHelper.requestSync(context) }
            }

            ACTION_WIDGET_PINNED -> {
                val label = intent.getStringExtra(EXTRA_WIDGET_LABEL).orEmpty().ifBlank { "小组件" }
                repo.notifyWidgetPinned(label)
            }
        }
    }

    companion object {
        const val EXTRA_TASK_ID = "extra_task_id"

        fun cancelPendingIntent(context: Context, taskId: String): PendingIntent =
            PendingIntent.getBroadcast(
                context,
                taskId.hashCode(),
                Intent(context, KitchenActionReceiver::class.java).apply {
                    action = ACTION_CANCEL_TASK
                    // Extras alone do not participate in PendingIntent identity.
                    identifier = taskId
                    putExtra(EXTRA_TASK_ID, taskId)
                },
                PendingIntent.FLAG_IMMUTABLE,
            )

        const val ACTION_CANCEL_TASK = "dev.cervine.kitchen.action.CANCEL_TASK"
        const val ACTION_REFRESH_WIDGETS = "dev.cervine.kitchen.action.REFRESH_WIDGETS"
        const val ACTION_WIDGET_PINNED = "dev.cervine.kitchen.action.WIDGET_PINNED"
        const val EXTRA_WIDGET_LABEL = "extra_widget_label"
    }
}
