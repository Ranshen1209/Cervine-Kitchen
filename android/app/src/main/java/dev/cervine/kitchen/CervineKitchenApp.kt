package dev.cervine.kitchen

import android.app.Application
import android.content.Context
import dev.cervine.kitchen.data.KitchenRepository
import dev.cervine.kitchen.service.KitchenNotifications

class CervineKitchenApp : Application() {
    lateinit var repository: KitchenRepository
        private set

    override fun onCreate() {
        super.onCreate()
        KitchenNotifications.ensureChannels(this)
        repository = KitchenRepository(this)
        repository.initialize()
    }

    override fun onTerminate() {
        if (::repository.isInitialized) {
            repository.shutdown()
        }
        super.onTerminate()
    }

    companion object {
        fun from(context: Context): CervineKitchenApp =
            context.applicationContext as CervineKitchenApp
    }
}
