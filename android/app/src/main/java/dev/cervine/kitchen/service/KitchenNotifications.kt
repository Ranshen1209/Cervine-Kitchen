package dev.cervine.kitchen.service

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.os.Build
import android.os.Bundle
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import dev.cervine.kitchen.MainActivity
import dev.cervine.kitchen.R
import dev.cervine.kitchen.data.ActiveTaskState
import dev.cervine.kitchen.ui.theme.BRAND_WARM_GRAPHITE_LIGHT
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

/**
 * Notification channels and builders for Cervine Kitchen:
 * 1. `kitchen_active_task` (IMPORTANCE_LOW): ongoing ROM unpack/pack/convert/import/export progress
 *    with Warm Graphite brand accent, tap to open MainActivity, and instant cancel action button.
 * 2. `kitchen_task_result` (IMPORTANCE_DEFAULT): completion or failure summary notification.
 */
object KitchenNotifications {
    const val CHANNEL_ACTIVE_TASK = "kitchen_active_task"
    const val CHANNEL_TASK_RESULT = "kitchen_task_result"

    const val NOTIF_ID_ACTIVE_TASK = 5101
    const val NOTIF_ID_TASK_RESULT = 5102

    private const val EXTRA_REQUEST_PROMOTED_ONGOING = "android.requestPromotedOngoing"
    private const val EXTRA_SHORT_CRITICAL_TEXT = "android.shortCriticalText"
    private const val EXTRA_MIUI_FOCUS_PARAM = "miui.focus.param"
    private const val EXTRA_MIUI_FOCUS_PICS = "miui.focus.pics"
    private const val PIC_BRAND_KEY = "miui.focus.pic_brand"

    fun ensureChannels(context: Context) {
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        val activeChannel = NotificationChannel(
            CHANNEL_ACTIVE_TASK,
            "ROM 任务实时进度",
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = "实时展示镜像导入、解包、打包、格式转换与导出的进度，支持一键取消"
            setShowBadge(false)
        }
        val resultChannel = NotificationChannel(
            CHANNEL_TASK_RESULT,
            "任务完成与异常提醒",
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = "ROM 处理任务完成、取消或发生异常时的结果摘要通知"
        }
        nm.createNotificationChannels(listOf(activeChannel, resultChannel))
    }

    fun buildActiveTaskNotification(
        context: Context,
        task: ActiveTaskState,
    ): Notification {
        val openPi = openMainPendingIntent(context, requestCode = 5101)
        val cancelPi = PendingIntent.getBroadcast(
            context,
            5102,
            Intent(context, KitchenActionReceiver::class.java).apply {
                action = KitchenActionReceiver.ACTION_CANCEL_TASK
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val pct = task.progressPct?.coerceIn(0, 100)
        val indeterminate = pct == null
        val baseTitle = task.title.ifBlank { "Cervine Kitchen 任务" }
        val title = when {
            task.canceling -> "正在取消: $baseTitle"
            pct != null -> "$baseTitle ($pct%)"
            else -> baseTitle
        }
        val contentText = buildString {
            if (task.stage.isNotBlank()) {
                append(task.stage)
            }
            if (task.message.isNotBlank() && task.message != task.stage) {
                if (isNotEmpty()) append(" - ")
                append(task.message)
            }
            if (isEmpty()) {
                append("正在执行本地处理...")
            }
        }
        val shortChip = when {
            task.canceling -> "取消中"
            pct != null -> "$pct%"
            task.stage.isNotBlank() -> task.stage.take(8)
            else -> "处理中"
        }

        val builder = NotificationCompat.Builder(context, CHANNEL_ACTIVE_TASK)
            .setSmallIcon(R.drawable.ic_notification_deer)
            .setColor(BRAND_WARM_GRAPHITE_LIGHT)
            .setContentTitle(title)
            .setContentText(contentText)
            .setOngoing(true)
            .setSilent(true)
            .setOnlyAlertOnce(true)
            .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .setProgress(100, pct ?: 0, indeterminate)
            .setContentIntent(openPi)

        if (!task.canceling) {
            builder.addAction(0, "取消任务", cancelPi)
        }

        applyLiveIslandExtras(
            context = context,
            builder = builder,
            title = title,
            content = contentText,
            shortText = shortChip,
            progressPct = pct,
        )

        return builder.build()
    }

    fun notifyTaskFinished(
        context: Context,
        title: String,
        summary: String,
        success: Boolean,
        canceled: Boolean = false,
    ) {
        if (!canPostNotifications(context)) return
        ensureChannels(context)
        val nm = context.getSystemService(NotificationManager::class.java) ?: return
        val openPi = openMainPendingIntent(context, requestCode = 5110)

        val notifTitle = when {
            canceled -> "任务已取消: $title"
            success -> "任务已完成: $title"
            else -> "任务执行失败: $title"
        }
        val notifBody = summary.ifBlank {
            when {
                canceled -> "当前任务已按请求中止"
                success -> "点击返回 Cervine Kitchen 查看工作区产物"
                else -> "点击打开日志抽屉查看详细错误原因"
            }
        }

        val notif = NotificationCompat.Builder(context, CHANNEL_TASK_RESULT)
            .setSmallIcon(R.drawable.ic_notification_deer)
            .setColor(BRAND_WARM_GRAPHITE_LIGHT)
            .setContentTitle(notifTitle)
            .setContentText(notifBody)
            .setStyle(NotificationCompat.BigTextStyle().bigText(notifBody))
            .setAutoCancel(true)
            .setContentIntent(openPi)
            .build()
        nm.notify(NOTIF_ID_TASK_RESULT, notif)
    }

    fun canPostNotifications(context: Context): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.POST_NOTIFICATIONS,
            ) == PackageManager.PERMISSION_GRANTED
        } else {
            true
        }
    }

    private fun openMainPendingIntent(context: Context, requestCode: Int): PendingIntent =
        PendingIntent.getActivity(
            context,
            requestCode,
            Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

    private fun applyLiveIslandExtras(
        context: Context,
        builder: NotificationCompat.Builder,
        title: String,
        content: String,
        shortText: String,
        progressPct: Int?,
    ) {
        val extras = Bundle()
        if (Build.VERSION.SDK_INT >= 36) {
            extras.putBoolean(EXTRA_REQUEST_PROMOTED_ONGOING, true)
            extras.putString(EXTRA_SHORT_CRITICAL_TEXT, shortText)
        }
        if (isMiuiOrHyperOs()) {
            extras.putString(
                EXTRA_MIUI_FOCUS_PARAM,
                buildHyperOsIslandJson(
                    title = title,
                    content = content,
                    shortText = shortText,
                    progressPct = progressPct,
                ),
            )
            val pics = Bundle().apply {
                putParcelable(
                    PIC_BRAND_KEY,
                    Icon.createWithResource(context, R.drawable.ic_notification_deer),
                )
            }
            extras.putBundle(EXTRA_MIUI_FOCUS_PICS, pics)
        }
        if (!extras.isEmpty) {
            builder.addExtras(extras)
        }
    }

    private fun buildHyperOsIslandJson(
        title: String,
        content: String,
        shortText: String,
        progressPct: Int?,
    ): String {
        val ticker = "Cervine Kitchen $shortText"
        val json = buildJsonObject {
            putJsonObject("param_v2") {
                put("protocol", 1)
                put("enableFloat", false)
                put("updatable", true)
                put("ticker", ticker)
                put("aodTitle", title)
                putJsonObject("baseInfo") {
                    put("type", 2)
                    put("title", title)
                    put("content", content)
                }
                if (progressPct != null) {
                    putJsonObject("progressInfo") {
                        put("progress", progressPct.coerceIn(0, 100))
                        put("colorReach", "#555250")
                        put("colorUnReach", "#33555250")
                    }
                }
                putJsonObject("param_island") {
                    put("islandProperty", 1)
                    putJsonObject("bigIslandArea") {
                        putJsonObject("imageTextInfoLeft") {
                            put("type", 1)
                            putJsonObject("picInfo") {
                                put("type", 1)
                                put("pic", PIC_BRAND_KEY)
                            }
                            putJsonObject("textInfo") {
                                put("title", "Cervine Kitchen")
                            }
                        }
                        putJsonObject("textInfo") {
                            put("title", shortText)
                            put("content", content)
                        }
                    }
                    putJsonObject("smallIslandArea") {
                        putJsonObject("picInfo") {
                            put("type", 1)
                            put("pic", PIC_BRAND_KEY)
                        }
                    }
                }
            }
        }
        return json.toString()
    }

    private fun isMiuiOrHyperOs(): Boolean {
        val brand = Build.BRAND.orEmpty()
        val manufacturer = Build.MANUFACTURER.orEmpty()
        return brand.equals("xiaomi", ignoreCase = true) ||
            brand.equals("redmi", ignoreCase = true) ||
            brand.equals("poco", ignoreCase = true) ||
            manufacturer.equals("xiaomi", ignoreCase = true)
    }
}
