package org.soulbeet.app

import android.content.Context
import androidx.work.WorkManager
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.DiscoveryCacheStore
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.data.ShareNotificationStateStore
import org.soulbeet.app.data.ShareNotificationWorkScheduler
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.deleteCoreStore
import org.soulbeet.app.ui.LocaleManager
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.media.DiscoveryPlayWorker
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.SoulbeetWorkScheduler
import java.io.File

/** Runs a sign-out to its end, also when the screen it was asked for on is gone. */
internal class SignOut(private val scope: CoroutineScope) {
    /** From the press until the account is gone. Whatever still arrives for it counts no more. */
    @Volatile
    var isRunning = false
        private set

    @Volatile
    private var job: Job? = null

    /** False while one is running already. [run] has to follow at once. */
    fun begin(): Boolean {
        if (isRunning) return false
        isRunning = true
        return true
    }

    /** [ended] gets what [steps] answered, once the next account may come. */
    fun <T> run(steps: suspend () -> T, ended: (T) -> Unit): Job =
        scope.launch(Dispatchers.Main.immediate) {
            val answer = try {
                steps()
            } finally {
                isRunning = false
            }
            ended(answer)
        }.also { job = it }

    /** Does the rest for a process that was gone too early. */
    fun finish(steps: suspend () -> Unit): Job = scope.launch { steps() }.also { job = it }

    /** The next account waits for this. */
    suspend fun awaitEnd() {
        job?.join()
    }

    /** The account ends here whether or not the server can be reached. */
    suspend fun tellServer(api: SoulbeetApiClient, account: PersistedAppConfig) {
        val told = scope.launch { api.logout(account) }
        withTimeoutOrNull(STEP_LIMIT_MS) { told.join() }
    }

    companion object {
        const val STEP_LIMIT_MS = 5_000L
    }
}

/** Takes everything of the account off this device. The library has to be closed. */
internal suspend fun forgetAccount(
    context: Context,
    prefs: AppPreferencesStore,
    notifications: ShareNotificationStateStore,
    ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    cancelNotificationWork: () -> Unit = { ShareNotificationWorkScheduler.cancel(context) },
) = withContext(ioDispatcher) {
    runCatching {
        val works = WorkManager.getInstance(context)
        works.cancelUniqueWork(SoulbeetWorkScheduler.WORK_PERIODIC_SYNC)
        works.cancelUniqueWork(SoulbeetWorkScheduler.WORK_PERIODIC_AUTO_CACHE)
        works.cancelUniqueWork(SoulbeetWorkScheduler.WORK_IMMEDIATE_OUTBOX_DRAIN)
        works.cancelAllWorkByTag(SoulbeetWorkScheduler.TAG_OUTBOX_RETRY)
        works.cancelAllWorkByTag(DiscoveryPlayWorker.TAG)
        works.cancelUniqueWork(SoulbeetWorkScheduler.WORK_MANUAL_PINS)
        works.cancelAllWorkByTag(SoulbeetWorkScheduler.TAG_PIN_RETRY)
    }
    runCatching { cancelNotificationWork() }
    runCatching { ShareNotificationManager.cancelAllShareNotifications(context) }
    runCatching { notifications.clearForSignOut() }

    deleteCoreStore(context)
    for (cache in listOf(File(context.filesDir, "audio_cache"), File(context.cacheDir, "cover_art"))) {
        runCatching { cache.listFiles()?.forEach { it.deleteRecursively() } }
    }
    runCatching { DiscoveryCacheStore(context).clear() }

    // Last of what is stored. Until then the next start does all of this again.
    runCatching { prefs.clearSession() }
    SoulbeetMediaRepository.shared.clearEndlessSettings()
    // Before the widget, which speaks the language of the device again.
    LocaleManager.applyAppLocale(context = context, tag = null, ioDispatcher = ioDispatcher)
    SoulbeetWidgetUpdater.clearToSignedOut(context)
}
