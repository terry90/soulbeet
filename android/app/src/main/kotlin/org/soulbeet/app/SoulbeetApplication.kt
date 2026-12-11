package org.soulbeet.app

import android.app.Application
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.ReplayGainMode
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.SoulbeetWorkScheduler

/**
 * Application entry point wiring the single shared [SoulbeetCoreProvider] instance, Media3
 * repository preferences, application-scoped IO work, and periodic WorkManager sync across the
 * Compose phone UI, Android Auto, and background sync workers.
 */
class SoulbeetApplication : Application() {

    /**
     * Process-wide IO scope surviving individual Activity/ViewModel lifecycles so deferred outbox
     * commits (e.g. 5-second Undo flushes) never leak ad-hoc scopes or cancel mid-write.
     */
    val appScope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    lateinit var preferencesStore: AppPreferencesStore
        private set

    lateinit var mediaBridge: MediaControllerBridge
        private set

    lateinit var connectController: SoulbeetConnectController
        private set

    override fun onCreate() {
        super.onCreate()
        preferencesStore = AppPreferencesStore(this)
        mediaBridge = MediaControllerBridge(applicationContext)
        connectController = SoulbeetConnectController(
            appContext = applicationContext,
            appScope = appScope,
            mediaBridge = mediaBridge,
            mediaRepository = SoulbeetMediaRepository.shared,
        )

        SoulbeetCoreProvider.registerInitializer {
            initializeCoreFromPreferences()
        }

        SoulbeetWidgetUpdater.startObserving(
            context = applicationContext,
            scope = appScope,
            isConfiguredFlow = preferencesStore.configFlow.map { it.isConfigured },
            repository = SoulbeetMediaRepository.shared,
        )

        appScope.launch {
            SoulbeetCoreProvider.awaitOrNull()
        }
    }

    private suspend fun initializeCoreFromPreferences() = runCatching {
        val snapshot = preferencesStore.getSnapshot()
        SoulbeetMediaRepository.shared.setOfflineOnly(snapshot.offlineOnly)
        SoulbeetMediaRepository.shared.setLibrarySecondaryAction(snapshot.librarySecondaryAction)
        SoulbeetMediaRepository.shared.setQualityProfileKey(snapshot.qualityProfileKey)
        SoulbeetMediaRepository.shared.setReplayGainMode(
            ReplayGainMode.fromStorageKey(snapshot.replayGainMode),
        )
        SoulbeetMediaRepository.shared.setReplayGainPreampDb(snapshot.replayGainPreampDb)
        SoulbeetMediaRepository.shared.updateEndlessSettings(
            enabled = snapshot.endlessEnabled,
            feel = snapshot.endlessFeel,
            batchSize = snapshot.endlessBatchSize,
            triggerRemaining = snapshot.endlessTriggerRemaining,
            includeDiscovery = snapshot.endlessIncludeDiscovery,
        )

        if (!snapshot.isConfigured) {
            SoulbeetCoreProvider.markUnconfigured()
            return@runCatching null
        }

        val config = snapshot.toFfiClientConfig(this)
        val client = SoulbeetCoreProvider.open(config)
        client.setOfflineOnly(snapshot.offlineOnly)

        connectController.attachCore(client)
        if (!snapshot.offlineOnly) {
            connectController.connectWsIfOnline(client, snapshot)
        }

        runCatching {
            SoulbeetWorkScheduler.schedulePeriodicSync(
                context = this,
                wifiOnlyAutoCache = snapshot.wifiOnlyAutoCache,
                qualityProfile = snapshot.qualityProfileKey,
            )
        }
        client
    }.getOrNull()
}
