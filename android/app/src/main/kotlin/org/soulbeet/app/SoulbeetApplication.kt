package org.soulbeet.app

import android.app.Activity
import android.app.Application
import android.content.res.Configuration
import android.os.Bundle
import androidx.glance.appwidget.updateAll
import coil.ImageLoader
import coil.ImageLoaderFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.data.ShareNotificationStateStore
import org.soulbeet.app.data.ShareNotificationWorkScheduler
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.WaitingRemovalStore
import org.soulbeet.app.widget.SoulbeetGlanceWidget
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.CastLibrary
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.PlaybackSessionRecovery
import org.soulbeet.media.ReplayGainMode
import org.soulbeet.media.SessionMaintenance
import org.soulbeet.media.SoulbeetHttp
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.ManualPinDownloads
import org.soulbeet.media.DiscoveryPlayWorker
import org.soulbeet.media.SoulbeetWorkScheduler
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger

/**
 * Application entry point wiring the single shared [SoulbeetCoreProvider] instance, Media3
 * repository preferences, application-scoped IO work, and periodic WorkManager sync across the
 * Compose phone UI, Android Auto, and background sync workers.
 */
class SoulbeetApplication : Application(), ImageLoaderFactory, SessionMaintenance, PlaybackSessionRecovery, CastLibrary {
    override fun newImageLoader(): ImageLoader = ImageLoader.Builder(this)
        .okHttpClient { SoulbeetHttp.default.newBuilder().build() }
        .withCatalogCovers(SoulbeetCoreProvider::getOrNull)
        .build()

    /**
     * Process-wide IO scope surviving individual Activity/ViewModel lifecycles so deferred outbox
     * commits (e.g. 5-second Undo flushes) never leak ad-hoc scopes or cancel mid-write.
     */
    val appScope: CoroutineScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    internal val signOut = SignOut(appScope)

    internal val sessions by lazy {
        SessionRenewal(preferencesStore, SoulbeetApiClient(), SoulbeetCoreProvider::getOrNull, { signOut.isRunning })
    }

    override suspend fun prepareSession(core: CoreClient) = sessions.prepareCore(core)

    override suspend fun recoverPlaybackSession(core: CoreClient, url: String, rejected: List<FfiHttpHeader>) =
        sessions.recoverPlaybackSession(core, url, rejected)

    private val castApi by lazy { SoulbeetApiClient().also { it.sessions = sessions } }

    private suspend fun castAccount(core: CoreClient) = preferencesStore.sessionSnapshot().also {
        check(!signOut.isRunning && core === SoulbeetCoreProvider.getOrNull() && !core.isOfflineOnly())
        check(it.isConfigured && !it.offlineOnly)
    }

    override suspend fun castUrl(core: CoreClient, song: String, raw: Boolean): String {
        val account = castAccount(core)
        val url = castApi.castUrl(account, song, raw)
        check(castAccount(core).account == account.account)
        return url
    }

    override suspend fun announceCast(core: CoreClient, song: String, playId: String): Boolean {
        val account = castAccount(core)
        val state = SoulbeetMediaRepository.shared.playbackState.value
        if (state.castName == null || !state.isPlaying || state.currentTrackId != song || state.activePlay?.playId != playId) return false
        castApi.askAs(account, "api/client/cast/playing", org.json.JSONObject().put("song_id", song)) { _, _ -> }
        return true
    }

    internal val listeningHistory = ListeningHistory()

    internal val waitingRemovals by lazy { WaitingRemovalStore(this) }

    val isAppInForeground: StateFlow<Boolean>
        get() = Companion.isAppInForeground

    lateinit var preferencesStore: AppPreferencesStore
        private set

    lateinit var shareNotificationStateStore: ShareNotificationStateStore
        private set

    lateinit var mediaBridge: MediaControllerBridge
        private set

    lateinit var connectController: SoulbeetConnectController
        private set

    private val startedActivities = AtomicInteger(0)

    @Volatile
    private var lastAutoLocaleBcp47: String? = null

    private val foregroundCallbacks = object : ActivityLifecycleCallbacks {
        override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) = Unit

        override fun onActivityStarted(activity: Activity) {
            val count = startedActivities.incrementAndGet()
            _isAppInForeground.value = count > 0
        }

        override fun onActivityResumed(activity: Activity) = Unit

        override fun onActivityPaused(activity: Activity) = Unit

        override fun onActivityStopped(activity: Activity) {
            val count = startedActivities.updateAndGet { current -> (current - 1).coerceAtLeast(0) }
            _isAppInForeground.value = count > 0
        }

        override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) = Unit

        override fun onActivityDestroyed(activity: Activity) = Unit
    }

    override fun onCreate() {
        super.onCreate()
        startedActivities.set(0)
        _isAppInForeground.value = false
        registerActivityLifecycleCallbacks(foregroundCallbacks)
        ShareNotificationManager.ensureChannel(this)

        preferencesStore = AppPreferencesStore(this)
        shareNotificationStateStore = ShareNotificationStateStore(this)
        mediaBridge = MediaControllerBridge(applicationContext)
        connectController = SoulbeetConnectController(
            appContext = applicationContext,
            appScope = appScope,
            mediaBridge = mediaBridge,
            mediaRepository = SoulbeetMediaRepository.shared,
            shareNotificationStateStore = shareNotificationStateStore,
        )

        connectController.goOnWithoutScreen()
        finishSignOut()

        SoulbeetCoreProvider.registerInitializer {
            initializeCoreFromPreferences()
        }

        // Enroll once on sign-in or upgrade, then check on resume and when leaving offline mode.
        appScope.launch {
            combine(preferencesStore.configFlow, SoulbeetCoreProvider.clients, isAppInForeground) { cfg, core, foreground ->
                if (cfg.isConfigured && !cfg.offlineOnly && core != null) {
                    Triple(cfg.renewalToken == null, core, foreground)
                } else null
            }.distinctUntilChanged().collect { active ->
                if (active != null) sessions.maintain()
            }
        }

        listeningHistory.observe(appScope)
        SoulbeetWidgetUpdater.startObserving(
            context = applicationContext,
            scope = appScope,
            isConfiguredFlow = preferencesStore.configFlow.map { it.isConfigured },
            repository = SoulbeetMediaRepository.shared,
        )

        appScope.launch {
            val client = SoulbeetCoreProvider.initializeOrNull() ?: return@launch
            runCatching {
                if (ManualPinDownloads.restore(client) && !client.isOfflineOnly()) {
                    SoulbeetWorkScheduler.enqueueManualPins(this@SoulbeetApplication, onlyIfIdle = true)
                }
            }.onFailure { android.util.Log.w("SoulbeetSync", "Could not resume downloads", it) }
        }
    }

    /** Takes up a sign-out that the last process did not live to end. */
    internal fun finishSignOut(api: () -> SoulbeetApiClient = { SoulbeetApiClient() }): Job = signOut.finish {
        val account = preferencesStore.leavingAccount() ?: return@finish
        connectController.controlled.forget()
        signOut.tellServer(api(), account)
        forgetAccount(this, preferencesStore, shareNotificationStateStore)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (LocalizedContext.readSavedLocaleTag(this) == null) {
            val osTag = newConfig.locales.takeIf { !it.isEmpty }?.get(0)?.toLanguageTag()
                ?: Locale.getDefault().toLanguageTag()
            val next = LocalizedContext.effectiveBcp47(this, osTag)
            val client = SoulbeetCoreProvider.getOrNull()
            val localeChanged = next != lastAutoLocaleBcp47 || (client != null && client.getActiveLocale() != next)
            lastAutoLocaleBcp47 = next
            if (localeChanged) {
                val localizedCtx = LocalizedContext.wrap(this, next)
                runCatching { ShareNotificationManager.ensureChannel(localizedCtx) }
                appScope.launch {
                    runCatching { SoulbeetGlanceWidget().updateAll(localizedCtx) }
                }
            }
            if (client != null && client.getActiveLocale() != next) {
                client.setActiveLocale(next)
                SoulbeetMediaRepository.shared.notifyLocaleChanged()
            }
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
        if (!snapshot.isConfigured) {
            SoulbeetMediaRepository.shared.clearEndlessSettings()
            SoulbeetCoreProvider.markUnconfigured()
            return@runCatching null
        }

        SoulbeetMediaRepository.shared.updateEndlessSettings(
            enabled = snapshot.endlessEnabled,
            feel = snapshot.endlessFeel,
            batchSize = snapshot.endlessBatchSize,
            triggerRemaining = snapshot.endlessTriggerRemaining,
            includeDiscovery = snapshot.endlessIncludeDiscovery,
        )

        val config = snapshot.toFfiClientConfig(this)
        val client = SoulbeetCoreProvider.open(config, preferencesStore.audioStorage) {
            SessionCoreClient(it, sessions)
        }
        client.setOfflineOnly(snapshot.offlineOnly)
        client.setActiveLocale(LocalizedContext.effectiveBcp47(this, snapshot.localePreference))

        val switchedAccount = runCatching {
            shareNotificationStateStore.ensureAccountScope(snapshot.serverUrl, snapshot.username)
        }.getOrDefault(false)
        if (switchedAccount) {
            runCatching { ShareNotificationManager.cancelAllShareNotifications(this) }
        }
        val notificationsEnabled = runCatching {
            shareNotificationStateStore.isNotificationsEnabled()
        }.getOrDefault(false)

        connectController.attachCore(client)
        if (!snapshot.offlineOnly) {
            // A sleeping phone can wake up with an expired access token. Renew before
            // the first online operation, without delaying a normal offline-capable start.
            if ((snapshot.sessionExpiresAtSeconds() ?: Long.MAX_VALUE) <= System.currentTimeMillis() / 1000) {
                sessions.maintain()
            }
            DiscoveryPlayWorker.recover(this, client)
            if (isAppInForeground.value || SoulbeetMediaRepository.shared.playbackState.value.isPlaying) {
                connectController.connectWsIfOnline(client, snapshot)
            }
            if (notificationsEnabled) {
                runCatching {
                    ShareNotificationWorkScheduler.schedulePeriodic(this)
                }
            } else {
                runCatching {
                    ShareNotificationWorkScheduler.cancel(this)
                }
            }
        } else {
            runCatching {
                ShareNotificationWorkScheduler.cancel(this)
            }
        }

        runCatching {
            SoulbeetWorkScheduler.schedulePeriodicSync(
                context = this,
                wifiOnlyAutoCache = snapshot.wifiOnlyAutoCache,
            )
        }
        client
    }.onFailure { error ->
        if (error is CancellationException) throw error
        // Avoid logging credentials or paths from native errors.
        val reason = when (error) {
            is org.soulbeet.core.FfiException.Migration -> error.detail
            else -> error.javaClass.simpleName
        }
        android.util.Log.e("SoulbeetBoot", "Could not open the saved library ($reason)")
    }.getOrNull()

    companion object {
        private val _isAppInForeground = MutableStateFlow(false)
        val isAppInForeground: StateFlow<Boolean> = _isAppInForeground.asStateFlow()

        internal fun setForegroundForTesting(inForeground: Boolean) {
            _isAppInForeground.value = inForeground
        }
    }
}
