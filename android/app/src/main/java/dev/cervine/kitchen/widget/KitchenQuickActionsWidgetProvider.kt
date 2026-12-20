package dev.cervine.kitchen.widget

import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.Context
import android.os.Bundle

/**
 * 2x1 compact home-screen widget: Quick Firmware Import / Live Task Progress + Engineering Tools / Cancel.
 */
class KitchenQuickActionsWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(
        context: Context,
        appWidgetManager: AppWidgetManager,
        appWidgetIds: IntArray,
    ) {
        val rv = KitchenWidgetUpdater.buildQuick2x1Views(context)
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
