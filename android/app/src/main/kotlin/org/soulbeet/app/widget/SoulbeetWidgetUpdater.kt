package org.soulbeet.app.widget

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.os.SystemClock
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.glance.appwidget.GlanceAppWidgetManager
import androidx.glance.appwidget.state.updateAppWidgetState
import androidx.glance.state.PreferencesGlanceStateDefinition
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.soulbeet.app.ControlledPlayer
import org.soulbeet.app.SoulbeetApplication
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.PlaybackFailure
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.PlaybackNotice
import org.soulbeet.media.SleepTimerMode
import org.soulbeet.media.SoulbeetMediaRepository
import java.io.File

/**
 * Widget-relevant slice of [MediaPlaybackUiState]. Deliberately omits 500ms `positionMs` ticks so
 * the 4x2 Home Screen widget updates strictly on track, play/pause, curation, or sleep-timer changes.
 */
data class WidgetPlaybackSnapshot(
    val isSignedIn: Boolean = false,
    val trackId: String = "",
    val title: String = "",
    val artist: String = "",
    val coverArtId: String = "",
    val coverArtPath: String = "",
    val isPlaying: Boolean = false,
    val isPendingDiscovery: Boolean = false,
    /** Its heart adds it to the library as well. */
    val isSeasonal: Boolean = false,
    val isStarred: Boolean = false,
    /** The listener chose 1★ & Skip, so a Discovery song has Drop beside Keep. */
    val offersDrop: Boolean = false,
    val sleepTimerBadge: String = "",
    val notice: PlaybackNotice? = null,
    /** The device under control that plays the song. Empty for this phone. */
    val deviceName: String = "",
    val devicePlatform: FfiDevicePlatform = FfiDevicePlatform.WEB,
    /** The phone looks for the device again. */
    val deviceAway: Boolean = false,
    /** The last press did not reach that device. */
    val notReached: Boolean = false,
)

object SoulbeetWidgetPrefs {
    val KEY_IS_SIGNED_IN: Preferences.Key<Boolean> = booleanPreferencesKey("widget_is_signed_in")
    val KEY_TRACK_ID: Preferences.Key<String> = stringPreferencesKey("widget_track_id")
    val KEY_TITLE: Preferences.Key<String> = stringPreferencesKey("widget_title")
    val KEY_ARTIST: Preferences.Key<String> = stringPreferencesKey("widget_artist")
    val KEY_COVER_ART_ID: Preferences.Key<String> = stringPreferencesKey("widget_cover_art_id")
    val KEY_COVER_ART_PATH: Preferences.Key<String> = stringPreferencesKey("widget_cover_art_path")
    val KEY_IS_PLAYING: Preferences.Key<Boolean> = booleanPreferencesKey("widget_is_playing")
    val KEY_IS_PENDING_DISCOVERY: Preferences.Key<Boolean> = booleanPreferencesKey("widget_is_pending_discovery")
    val KEY_IS_SEASONAL: Preferences.Key<Boolean> = booleanPreferencesKey("widget_is_seasonal")
    val KEY_IS_STARRED: Preferences.Key<Boolean> = booleanPreferencesKey("widget_is_starred")
    val KEY_OFFERS_DROP: Preferences.Key<Boolean> = booleanPreferencesKey("widget_offers_drop")
    val KEY_SLEEP_TIMER_BADGE: Preferences.Key<String> = stringPreferencesKey("widget_sleep_timer_badge")
    val KEY_NOTICE: Preferences.Key<String> = stringPreferencesKey("widget_notice")
    val KEY_DEVICE_NAME: Preferences.Key<String> = stringPreferencesKey("widget_device_name")
    val KEY_DEVICE_PLATFORM: Preferences.Key<String> = stringPreferencesKey("widget_device_platform")
    val KEY_DEVICE_AWAY: Preferences.Key<Boolean> = booleanPreferencesKey("widget_device_away")
    val KEY_NOT_REACHED: Preferences.Key<Boolean> = booleanPreferencesKey("widget_not_reached")

    private const val TRYING = "trying"
    private const val RETRYING = "retrying"

    fun noticeKey(notice: PlaybackNotice?): String = when (notice) {
        null -> ""
        PlaybackNotice.Trying -> TRYING
        PlaybackNotice.Retrying -> RETRYING
        is PlaybackNotice.Failed -> notice.cause.name
    }

    private fun notice(key: String?): PlaybackNotice? = when (key) {
        TRYING -> PlaybackNotice.Trying
        RETRYING -> PlaybackNotice.Retrying
        else -> PlaybackFailure.entries.firstOrNull { it.name == key }?.let(PlaybackNotice::Failed)
    }

    fun readSnapshot(prefs: Preferences): WidgetPlaybackSnapshot = WidgetPlaybackSnapshot(
        isSignedIn = prefs[KEY_IS_SIGNED_IN] ?: false,
        trackId = prefs[KEY_TRACK_ID].orEmpty(),
        title = prefs[KEY_TITLE].orEmpty(),
        artist = prefs[KEY_ARTIST].orEmpty(),
        coverArtId = prefs[KEY_COVER_ART_ID].orEmpty(),
        coverArtPath = prefs[KEY_COVER_ART_PATH].orEmpty(),
        isPlaying = prefs[KEY_IS_PLAYING] ?: false,
        isPendingDiscovery = prefs[KEY_IS_PENDING_DISCOVERY] ?: false,
        isSeasonal = prefs[KEY_IS_SEASONAL] ?: false,
        isStarred = prefs[KEY_IS_STARRED] ?: false,
        offersDrop = prefs[KEY_OFFERS_DROP] ?: false,
        sleepTimerBadge = prefs[KEY_SLEEP_TIMER_BADGE].orEmpty(),
        notice = notice(prefs[KEY_NOTICE]),
        deviceName = prefs[KEY_DEVICE_NAME].orEmpty(),
        devicePlatform = FfiDevicePlatform.entries.firstOrNull { it.name == prefs[KEY_DEVICE_PLATFORM] } ?: FfiDevicePlatform.WEB,
        deviceAway = prefs[KEY_DEVICE_AWAY] ?: false,
        notReached = prefs[KEY_NOT_REACHED] ?: false,
    )
}

/**
 * Event-driven bridge pushing distinct playback changes into Glance's
 * [PreferencesGlanceStateDefinition] with zero polling and downsampled `<= 256px` cover art.
 */
object SoulbeetWidgetUpdater {

    const val MAX_WIDGET_ART_EDGE_PX: Int = 256

    /** So long after a widget began to offer Drop for a song, a press there was meant for what stood there. */
    private const val DROP_WAITS_MS: Long = 1_000L

    @Volatile
    private var observerJob: Job? = null

    @Volatile
    private var dropDrawnAt: Long? = null

    @Volatile
    private var lastDrawn = WidgetPlaybackSnapshot()

    /** Whether a press on Drop in the widget counts now. */
    fun takesDrop(now: Long = SystemClock.elapsedRealtime()): Boolean =
        dropDrawnAt?.let { now - it >= DROP_WAITS_MS } ?: true

    /** Glance draws some time after it was asked to, so only the content itself knows when. */
    internal fun drawn(now: WidgetPlaybackSnapshot) {
        val before = lastDrawn
        lastDrawn = now
        val offered = before.offersDrop && before.isPendingDiscovery && before.trackId == now.trackId
        if (now.offersDrop && now.isPendingDiscovery && !offered) dropDrawnAt = SystemClock.elapsedRealtime()
    }

    fun mapPlaybackState(
        state: MediaPlaybackUiState,
        isSignedIn: Boolean,
        coverArtPath: String = "",
        notReached: Boolean = false,
    ): WidgetPlaybackSnapshot {
        val sleepBadge = when (state.sleepTimer.mode) {
            SleepTimerMode.OFF -> ""
            SleepTimerMode.END_OF_TRACK -> "END"
            SleepTimerMode.DURATION -> {
                val mins = ((state.sleepTimer.remainingSeconds.coerceAtLeast(1L) + 59L) / 60L)
                "${mins}m"
            }
        }
        return WidgetPlaybackSnapshot(
            isSignedIn = isSignedIn,
            trackId = state.currentTrackId.orEmpty(),
            title = state.title,
            artist = state.artist,
            coverArtId = state.coverArtId.orEmpty(),
            coverArtPath = coverArtPath,
            isPlaying = state.isPlaying,
            isPendingDiscovery = state.isPendingDiscovery,
            isSeasonal = state.isSeasonal,
            isStarred = state.isStarred,
            offersDrop = state.librarySecondaryAction == LibrarySecondaryAction.DISLIKE_SKIP,
            sleepTimerBadge = sleepBadge,
            notice = state.notice,
            deviceName = state.sourceLabel.orEmpty().takeIf { state.isRemoteControlling }.orEmpty(),
            notReached = notReached,
        )
    }

    internal fun resolveMergedSnapshot(
        existing: WidgetPlaybackSnapshot,
        incoming: WidgetPlaybackSnapshot,
        preserveTrackIfEmpty: Boolean,
    ): WidgetPlaybackSnapshot {
        // This phone cannot go on with a song that played on another device.
        val playedHere = existing.trackId.isNotBlank() && existing.deviceName.isBlank()
        if (preserveTrackIfEmpty && incoming.isSignedIn && incoming.trackId.isBlank() && playedHere) {
            return existing.copy(
                isSignedIn = true,
                isPlaying = false,
                offersDrop = incoming.offersDrop,
                sleepTimerBadge = "",
                notice = null,
                notReached = incoming.notReached,
            )
        }
        // A new process looks the cover up later.
        val sameCover = incoming.trackId == existing.trackId && incoming.coverArtId == existing.coverArtId
        return if (sameCover && incoming.coverArtPath.isBlank()) incoming.copy(coverArtPath = existing.coverArtPath) else incoming
    }

    fun startObserving(
        context: Context,
        scope: CoroutineScope,
        isConfiguredFlow: Flow<Boolean>,
        repository: SoulbeetMediaRepository = SoulbeetMediaRepository.shared,
    ) {
        if (observerJob?.isActive == true) return
        val appContext = context.applicationContext ?: context
        observerJob = scope.launch(Dispatchers.IO) {
            combine(
                isConfiguredFlow.distinctUntilChanged(),
                repository.playbackState,
                ControlledPlayer.current,
                ControlledPlayer.notReached,
            ) { isSignedIn, here, there, notReached ->
                shownPlayback(here, there)?.let {
                    mapPlaybackState(it, isSignedIn, coverPath(it, isSignedIn), notReached).on(there)
                }
            }
                .filterNotNull()
                .distinctUntilChanged()
                .collect { snapshot ->
                    pushSnapshot(
                        context = appContext,
                        snapshot = snapshot,
                        preserveTrackIfEmpty = snapshot.isSignedIn && snapshot.trackId.isBlank(),
                    )
                }
        }
    }

    private fun WidgetPlaybackSnapshot.on(there: ControlledPlayer?) =
        if (there == null) this
        else copy(isPlaying = isPlaying && !there.away, devicePlatform = there.platform, deviceAway = there.away)

    /** Null for the moment in which control begins and nobody knows yet what plays there. */
    internal fun shownPlayback(here: MediaPlaybackUiState, there: ControlledPlayer?): MediaPlaybackUiState? =
        there?.playback ?: here.takeUnless { it.isRemoteControlling }

    private suspend fun coverPath(state: MediaPlaybackUiState, isSignedIn: Boolean): String {
        val artId = state.coverArtId.orEmpty()
        if (!isSignedIn || artId.isBlank()) return ""
        return runCatching {
            val core = SoulbeetCoreProvider.getOrNull()
            // The player here fetches its covers itself.
            core?.coverArtLocalPathSync(artId) ?: core?.takeIf { state.isRemoteControlling }?.coverArtLocalPath(artId)
        }.getOrNull().orEmpty()
    }

    suspend fun pushCurrentStateOnce(
        context: Context,
        repository: SoulbeetMediaRepository = SoulbeetMediaRepository.shared,
    ) {
        val appContext = context.applicationContext ?: context
        val isSignedIn = runCatching {
            val app = appContext as? SoulbeetApplication
            if (app != null) {
                app.preferencesStore.getSnapshot().isConfigured
            } else {
                AppPreferencesStore(appContext).getSnapshot().isConfigured
            }
        }.getOrDefault(false)
        val there = ControlledPlayer.current.value
        val state = shownPlayback(repository.playbackState.value, there) ?: return
        val snapshot = mapPlaybackState(
            state = state,
            isSignedIn = isSignedIn,
            coverArtPath = coverPath(state, isSignedIn),
            notReached = ControlledPlayer.notReached.value,
        ).on(there)
        pushSnapshot(
            context = appContext,
            snapshot = snapshot,
            preserveTrackIfEmpty = snapshot.isSignedIn && snapshot.trackId.isBlank(),
        )
    }

    suspend fun pushSnapshot(
        context: Context,
        snapshot: WidgetPlaybackSnapshot,
        preserveTrackIfEmpty: Boolean = false,
    ) {
        withContext(Dispatchers.IO) {
            runCatching {
                val appContext = context.applicationContext ?: context
                val manager = GlanceAppWidgetManager(appContext)
                val ids = manager.getGlanceIds(SoulbeetGlanceWidget::class.java)
                if (ids.isEmpty()) return@runCatching
                val widget = SoulbeetGlanceWidget()
                for (id in ids) {
                    var changed = false
                    updateAppWidgetState(
                        context = appContext,
                        definition = PreferencesGlanceStateDefinition,
                        glanceId = id,
                    ) { prefs ->
                        val existing = SoulbeetWidgetPrefs.readSnapshot(prefs)
                        val effective = resolveMergedSnapshot(
                            existing = existing,
                            incoming = snapshot,
                            preserveTrackIfEmpty = preserveTrackIfEmpty,
                        )
                        if (effective == existing && prefs.contains(SoulbeetWidgetPrefs.KEY_IS_SIGNED_IN)) {
                            prefs
                        } else {
                            changed = true
                            prefs.toMutablePreferences().apply {
                                this[SoulbeetWidgetPrefs.KEY_IS_SIGNED_IN] = effective.isSignedIn
                                this[SoulbeetWidgetPrefs.KEY_TRACK_ID] = effective.trackId
                                this[SoulbeetWidgetPrefs.KEY_TITLE] = effective.title
                                this[SoulbeetWidgetPrefs.KEY_ARTIST] = effective.artist
                                this[SoulbeetWidgetPrefs.KEY_COVER_ART_ID] = effective.coverArtId
                                this[SoulbeetWidgetPrefs.KEY_COVER_ART_PATH] = effective.coverArtPath
                                this[SoulbeetWidgetPrefs.KEY_IS_PLAYING] = effective.isPlaying
                                this[SoulbeetWidgetPrefs.KEY_IS_PENDING_DISCOVERY] = effective.isPendingDiscovery
                                this[SoulbeetWidgetPrefs.KEY_IS_SEASONAL] = effective.isSeasonal
                                this[SoulbeetWidgetPrefs.KEY_IS_STARRED] = effective.isStarred
                                this[SoulbeetWidgetPrefs.KEY_OFFERS_DROP] = effective.offersDrop
                                this[SoulbeetWidgetPrefs.KEY_SLEEP_TIMER_BADGE] = effective.sleepTimerBadge
                                this[SoulbeetWidgetPrefs.KEY_NOTICE] = SoulbeetWidgetPrefs.noticeKey(effective.notice)
                                this[SoulbeetWidgetPrefs.KEY_DEVICE_NAME] = effective.deviceName
                                this[SoulbeetWidgetPrefs.KEY_DEVICE_PLATFORM] = effective.devicePlatform.name
                                this[SoulbeetWidgetPrefs.KEY_DEVICE_AWAY] = effective.deviceAway
                                this[SoulbeetWidgetPrefs.KEY_NOT_REACHED] = effective.notReached
                            }
                        }
                    }
                    if (changed) widget.update(appContext, id)
                }
            }
        }
    }

    suspend fun clearToSignedOut(context: Context) {
        pushSnapshot(
            context = context,
            snapshot = WidgetPlaybackSnapshot(isSignedIn = false),
            preserveTrackIfEmpty = false,
        )
    }

    /**
     * Loads and downsamples a cached cover art file so its longest edge never exceeds [maxEdgePx],
     * keeping `RemoteViews` Binder parcels far below Android's 1 MB transaction limit.
     */
    fun loadDownsampledCoverBitmap(
        coverArtPath: String?,
        maxEdgePx: Int = MAX_WIDGET_ART_EDGE_PX,
    ): Bitmap? {
        val cleanPath = coverArtPath?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        val file = File(cleanPath)
        if (!file.exists() || !file.isFile) return null
        return runCatching {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(file.absolutePath, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return@runCatching null

            val sampleSize = computeInSampleSize(
                srcWidth = bounds.outWidth,
                srcHeight = bounds.outHeight,
                maxEdgePx = maxEdgePx,
            )
            val decodeOpts = BitmapFactory.Options().apply {
                inSampleSize = sampleSize
                inPreferredConfig = Bitmap.Config.RGB_565
            }
            val decoded = BitmapFactory.decodeFile(file.absolutePath, decodeOpts) ?: return@runCatching null
            if (decoded.width > maxEdgePx || decoded.height > maxEdgePx) {
                val scale = maxEdgePx.toFloat() / maxOf(decoded.width, decoded.height).toFloat()
                val targetW = (decoded.width * scale).toInt().coerceAtLeast(1)
                val targetH = (decoded.height * scale).toInt().coerceAtLeast(1)
                val scaled = Bitmap.createScaledBitmap(decoded, targetW, targetH, true)
                if (scaled !== decoded) decoded.recycle()
                scaled
            } else {
                decoded
            }
        }.getOrNull()
    }

    internal fun computeInSampleSize(
        srcWidth: Int,
        srcHeight: Int,
        maxEdgePx: Int = MAX_WIDGET_ART_EDGE_PX,
    ): Int {
        var sample = 1
        var halfW = srcWidth / 2
        var halfH = srcHeight / 2
        while (halfW / sample >= maxEdgePx || halfH / sample >= maxEdgePx) {
            sample *= 2
        }
        return sample.coerceAtLeast(1)
    }
}
