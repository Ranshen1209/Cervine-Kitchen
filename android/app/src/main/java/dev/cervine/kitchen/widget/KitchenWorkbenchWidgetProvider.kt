package dev.cervine.kitchen.widget

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.os.Bundle

/**
 * 4x2 Cervine-style Workbench widget: live project/storage header, live task/workspace status strip,
 * plus 3 symmetric quick-action cells (Import Firmware, Packaging Center / Cancel, Engineering Tools).
 */
class KitchenWorkbenchWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray,
    ) {
        val rv = KitchenWidgetUpdater.buildWorkbench4x2Views(context)
        for (id in appWidgetIds) {
            appWidgetManager.updateAppWidget(id, rv)
        }
    }

    override fun onAppWidgetOptionsChanged(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetId: Int,
        newOptions: Bundle,
    ) {
        onUpdate(context, appWidgetManager, intArrayOf(appWidgetId))
    }
}
