package dev.cervine.kitchen.service

import android.app.Notification
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.ServiceCompat
import dev.cervine.kitchen.CervineKitchenApp
import dev.cervine.kitchen.data.ActiveTaskState
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.launch

/**
 * Foreground service keeping user-initiated ROM unpack/pack/convert/import/export tasks
 * alive across app switches and lock screens, holding a 20-minute bounded PARTIAL_WAKE_LOCK
 * only while a task is actively running, and stopping automatically once idle.
 */
class KitchenForegroundService : Service() {
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var observeJob: Job? = null
    private var lastStartId: Int = 0
    private var wakeLock: PowerManager.WakeLock? = null
    private var isForeground: Boolean = false
    private var lastNotifMs: Long = 0L
    private var lastNotifPct: Int? = null
    private var lastStage: String = ""
    private var lastCanceling: Boolean = false

    override fun onCreate() {
        super.onCreate()
        KitchenNotifications.ensureChannels(this)
        val pm = getSystemService(PowerManager::class.java)
        wakeLock = pm?.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, WAKE_LOCK_TAG)?.apply {
            setReferenceCounted(false)
        }
        // Do NOT collect idle state or call stopSelf() in onCreate() before onStartCommand()
        // invokes startForeground(); on Android 12-16 that triggers
        // ForegroundServiceDidNotStartInTimeException when fast tasks finish quickly.
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        lastStartId = startId
        val repo = CervineKitchenApp.from(this).repository
        val task = repo.uiState.value.activeTask
        // Always satisfy Android's startForegroundService() -> startForeground() contract first,
        // even if a fast task has already completed before onStartCommand() was dispatched.
        promoteToForeground(KitchenNotifications.buildActiveTaskNotification(this, task))
        recordNotifSnapshot(task)
        if (task.running) {
            acquireWakeLock()
            ensureObservingRepositoryState()
            return START_NOT_STICKY
        }
        releaseWakeLock()
        stopForegroundSafely()
        stopSelf(startId)
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        val nm = getSystemService(NotificationManager::class.java)
        nm?.cancel(KitchenNotifications.NOTIF_ID_ACTIVE_TASK)
        releaseWakeLock()
        observeJob = null
        serviceScope.cancel()
        super.onDestroy()
    }

    private fun ensureObservingRepositoryState() {
        if (observeJob?.isActive == true) return
        val repo = CervineKitchenApp.from(this).repository
        val nm = getSystemService(NotificationManager::class.java)
        observeJob = serviceScope.launch {
            repo.uiState.collectLatest { st ->
                val task = st.activeTask
                if (!task.running) {
                    releaseWakeLock()
                    nm?.cancel(KitchenNotifications.NOTIF_ID_ACTIVE_TASK)
                    stopForegroundSafely()
                    stopSelf(lastStartId)
                    return@collectLatest
                }

                acquireWakeLock()
                if (!isForeground) {
                    val notif = KitchenNotifications.buildActiveTaskNotification(
                        this@KitchenForegroundService,
                        task,
                    )
                    promoteToForeground(notif)
                    recordNotifSnapshot(task)
                } else if (shouldPublishTick(task)) {
                    val notif = KitchenNotifications.buildActiveTaskNotification(
                        this@KitchenForegroundService,
                        task,
                    )
                    nm?.notify(KitchenNotifications.NOTIF_ID_ACTIVE_TASK, notif)
                    recordNotifSnapshot(task)
                }
            }
        }
    }

    private fun shouldPublishTick(task: ActiveTaskState): Boolean {
        val now = System.currentTimeMillis()
        if (lastNotifMs == 0L) return true
        if (task.canceling != lastCanceling) return true
        if (task.stage != lastStage) return true
        val pct = task.progressPct
        if (pct != null && pct >= 99 && pct != lastNotifPct) return true
        return now - lastNotifMs >= NOTIF_THROTTLE_MS
    }

    private fun recordNotifSnapshot(task: ActiveTaskState) {
        lastNotifMs = System.currentTimeMillis()
        lastNotifPct = task.progressPct
        lastStage = task.stage
        lastCanceling = task.canceling
    }

    private fun promoteToForeground(notification: Notification) {
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE
        } else {
            0
        }
        ServiceCompat.startForeground(
            this,
            KitchenNotifications.NOTIF_ID_ACTIVE_TASK,
            notification,
            type,
        )
        isForeground = true
    }

    private fun stopForegroundSafely() {
        if (isForeground) {
            ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
            isForeground = false
        }
        lastNotifMs = 0L
        lastNotifPct = null
        lastStage = ""
        lastCanceling = false
    }

    private fun acquireWakeLock() {
        runCatching {
            if (wakeLock?.isHeld == false) {
                wakeLock?.acquire(WAKE_LOCK_TIMEOUT_MS)
            }
        }
    }

    private fun releaseWakeLock() {
        runCatching {
            if (wakeLock?.isHeld == true) {
                wakeLock?.release()
            }
        }
    }

    companion object {
        const val ACTION_START = "dev.cervine.kitchen.action.START"
        private const val WAKE_LOCK_TAG = "CervineKitchen::ActiveTask"
        private const val WAKE_LOCK_TIMEOUT_MS = 20 * 60 * 1000L
        private const val NOTIF_THROTTLE_MS = 250L

        fun start(context: Context) {
            runCatching {
                val intent = Intent(context, KitchenForegroundService::class.java)
                    .setAction(ACTION_START)
                context.startForegroundService(intent)
            }
        }
    }
}
