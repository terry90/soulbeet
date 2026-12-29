package org.soulbeet.app

import android.content.Context
import android.content.res.Resources
import android.os.SystemClock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.app.widget.openPlayerIntent
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiCurationPatch
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPlaybackSnapshot
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.ElsewhereAct
import org.soulbeet.media.ElsewherePlayback
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SoulbeetMediaRepository
import org.soulbeet.media.SoulbeetWorkScheduler
import org.soulbeet.media.isSeasonal
import org.soulbeet.media.leavesWithSeason

/** A broadcast has ten seconds for everything. */
private const val PRESS_MS = 8_000L

/**
 * The device under control and what plays there, kept outside the screens: Android may end the app at any
 * time while the music in the living room plays on. While a screen is there it says what is shown and
 * its buttons are the ones of the app. Without one the device is asked and told from here.
 */
internal class ControlledDevice(
    private val context: Context?,
    private val repository: SoulbeetMediaRepository,
    private val core: suspend () -> CoreClient?,
    /** The devices as the server tells them, or null when none of them is as asked for in time. */
    private val room: suspend (ready: (FfiConnectState) -> Boolean) -> FfiConnectState?,
    private val connectState: () -> FfiConnectState?,
    private val left: LeftDevices,
    private val ownDeviceId: () -> String,
    private val names: (FfiConnectState?) -> DeviceNames,
    private val scope: CoroutineScope,
    private val clock: () -> Long = SystemClock::elapsedRealtime,
) {
    private val saved = context?.getSharedPreferences("controlled_device", Context.MODE_PRIVATE)
    private val presses = Mutex()
    private var kept = emptySet<String>()
    private var written: Map<String, Any?>? = null
    private val deviceReach = DeviceReach(scope, ::isLost, ::heard)
    private var askedAbout: String? = null
    private var query: Job? = null

    @Volatile
    private var hasScreen = false

    private val _words = MutableStateFlow<UiNotice?>(null)

    /** What happened while the app was closed. The next screen says it. */
    val words: StateFlow<UiNotice?> = _words.asStateFlow()

    fun wordsShown() {
        _words.value = null
    }

    /** The screen says what it controls. Null when this phone plays for itself again. */
    fun showOnScreen(player: ControlledPlayer?) {
        if (!hasScreen && player == null) repository.setRemoteControlling(false)
        if (player == null) ControlledPlayer.showNotReached(false)
        hasScreen = true
        askedAbout = null
        query?.cancel()
        deviceReach.forget()
        save(player)
        ControlledPlayer.show(player)
    }

    /** No screen is there: a new process, or the app was closed. */
    fun goOnWithoutScreen(state: FfiConnectState?) {
        hasScreen = false
        val (deviceId, playback, platform) = try {
            read()
        } catch (_: ClassCastException) {
            null
        } ?: return end()
        repository.setRemoteControlling(true)
        // The app was just closed: the notification goes on with what the screen knew.
        val known = ControlledPlayer.current.value?.takeIf { it.deviceId == deviceId }?.live
        val away = deviceReach.isAway(state, deviceId)
        show(
            deviceId, playback, platform ?: FfiDevicePlatform.WEB,
            known?.let { live(deviceId, it.volume, it.positionMs(), playback.isPlaying && !away, it.muted) },
            away,
        )
    }

    /** The device that is controlled while no screen is there. */
    val followed: String? get() = ControlledPlayer.current.value?.deviceId?.takeUnless { hasScreen }

    /** The music has arrived on another device. False when a screen takes the controls there. */
    fun follow(move: DeviceMove, state: FfiConnectState?): Boolean {
        val to = move.to?.takeUnless { hasScreen } ?: return false
        repository.setRemoteControlling(true)
        val sent = MediaPlaybackUiState(
            currentTrackId = move.songId, title = move.title.orEmpty(), isPlaying = move.playing,
            sourceLabel = names(state).of(to.deviceId, to.name), isRemoteControlling = true,
        )
        val platform = state?.devices?.firstOrNull { it.deviceId == to.deviceId }?.platform ?: FfiDevicePlatform.WEB
        show(to.deviceId, sent, platform, live = null, away = false)
        if (state?.snapshotOf(to.deviceId) != null) heard(state)
        return true
    }

    /** Music that starts on this phone ends control, as in the app. */
    fun playsHere() {
        if (!hasScreen && ControlledPlayer.current.value != null) end()
    }

    private fun isLost() {
        val name = ControlledPlayer.current.value?.takeUnless { hasScreen }?.playback?.sourceLabel ?: return
        end()
        _words.value = context?.let { UiNotice(LocalizedContext.wrapSaved(it).getString(R.string.player_connect_lost, name)) }
    }

    private fun end() {
        ControlledPlayer.current.value?.let { left.leave(connectState(), ownDeviceId(), it.deviceId) }
        letGo()
    }

    /** It belongs to an account that is signed out. */
    fun forget() {
        letGo()
        kept = emptySet()
        _words.value = null
    }

    private fun letGo() {
        askedAbout = null
        query?.cancel()
        deviceReach.forget()
        repository.setRemoteControlling(false)
        ControlledPlayer.showNotReached(false)
        save(null)
        ControlledPlayer.show(null)
    }

    private fun setNotReached(value: Boolean) {
        ControlledPlayer.showNotReached(value)
        if (!value) _words.value = null
        save(ControlledPlayer.current.value)
    }

    fun heard(state: FfiConnectState?) {
        if (!hasScreen) left.hear(state)
        val there = ControlledPlayer.current.value ?: return
        if (state?.takeIf { it.connected }?.snapshotOf(there.deviceId) != null) setNotReached(false)
        if (hasScreen) return
        val before = there.playback
        if (deviceReach.isAway(state, there.deviceId)) {
            val stoodAt = there.live?.positionMs?.invoke() ?: 0L
            val live = there.live?.let { live(there.deviceId, it.volume, stoodAt, playing = false, muted = it.muted) }
            if (!there.away) show(there.deviceId, before, there.platform, live, away = true)
            return
        }
        val device = state?.devices?.firstOrNull { it.deviceId == there.deviceId } ?: return
        // It is back without a word about its music: it has none.
        val told = state.snapshotOf(there.deviceId)
        val isSeasonal = before.isSeasonal && before.currentTrackId == told?.songId
        show(
            there.deviceId,
            before.copy(
                sourceLabel = names(state).of(device.deviceId, device.name),
                currentTrackId = told?.songId,
                title = told?.title.orEmpty(),
                artist = told?.artist.orEmpty(),
                coverArtId = told?.coverArtId ?: told?.songId,
                isPlaying = told?.isPlaying == true,
                isPendingDiscovery = !isSeasonal && told?.isPendingDiscovery == true,
                isSeasonal = isSeasonal,
                isStarred = told?.starred ?: (before.isStarred && before.currentTrackId == told?.songId),
                durationMs = told?.durationMs?.toLong() ?: 0L,
            ).withKept(kept),
            device.platform,
            live(
                there.deviceId, told?.volume ?: there.live?.volume ?: 1f,
                told?.positionMs?.toLong() ?: 0L, told?.isPlaying == true, told?.muted ?: false,
            ),
            away = false,
        )
        told?.songId?.let(::askIfSeasonal)
    }

    fun synced() {
        val there = ControlledPlayer.current.value?.takeUnless { hasScreen } ?: return
        askedAbout = null
        there.playback.currentTrackId?.let(::askIfSeasonal)
    }

    /** The device does not say it. The library here knows the songs of a seasonal mix. */
    private fun askIfSeasonal(songId: String) {
        if (songId == askedAbout || songId in kept) return
        val before = ControlledPlayer.current.value ?: return
        askedAbout = songId
        query?.cancel()
        query = scope.launch {
            val isSeasonal = runCatching {
                val library = core() ?: return@launch
                val track = library.getTrack(songId)
                when {
                    track?.isDiscovery == true -> track.leavesWithSeason
                    track != null && !before.playback.isPendingDiscovery && !before.playback.isSeasonal -> false
                    else -> library.listDiscoveryTriage(pendingOnly = true)
                        .firstOrNull { it.songId == songId }?.isSeasonal ?: track?.leavesWithSeason
                }
            }.getOrNull() ?: return@launch
            val there = ControlledPlayer.current.value?.takeUnless { hasScreen } ?: return@launch
            if (there.deviceId != before.deviceId || there.playback.currentTrackId != songId ||
                there.playback.isSeasonal == isSeasonal || !isActive
            ) return@launch
            if (!isSeasonal && there.playback.isSeasonal) kept = kept + songId
            val waits = there.playback.isPendingDiscovery && !isSeasonal
            show(there.deviceId, there.playback.copy(isPendingDiscovery = waits, isSeasonal = isSeasonal).withKept(kept))
        }
    }

    fun heard(patch: FfiCurationPatch) {
        val there = ControlledPlayer.current.value?.takeUnless { hasScreen } ?: return
        val songId = patch.songId.trim()
        if (patch.dropped == true) {
            // The player can keep reporting this song while it finishes.
            repository.songIsGone(songId)
            return
        }
        if (patch.kept == true || patch.starred == true) kept = kept + songId
        if (there.playback.currentTrackId != songId) return
        show(there.deviceId, there.playback.copy(isStarred = patch.starred ?: there.playback.isStarred).withKept(kept))
    }

    private fun live(deviceId: String, volume: Float, positionMs: Long, playing: Boolean, muted: Boolean): ControlledPlayer.Live {
        val since = clock()
        return ControlledPlayer.Live(
            volume = volume,
            muted = muted,
            positionMs = { if (playing) positionMs + clock() - since else positionMs },
            send = { act -> press { reach(deviceId) { listOf(act.command()) } } },
        )
    }

    private fun show(
        deviceId: String,
        playback: MediaPlaybackUiState,
        platform: FfiDevicePlatform = ControlledPlayer.current.value?.platform ?: FfiDevicePlatform.WEB,
        live: ControlledPlayer.Live? = ControlledPlayer.current.value?.live,
        away: Boolean = ControlledPlayer.current.value?.away == true,
    ) {
        val player = ControlledPlayer(
            deviceId = deviceId,
            playback = playback,
            playPause = { on -> press { playPause(deviceId, on) } },
            next = { press { next(deviceId, playback) } },
            decide = { song, decision -> press { decide(deviceId, song, decision) } },
            platform = platform,
            away = away,
            live = live,
        )
        save(player)
        ControlledPlayer.show(player)
    }

    /** One after the other. What cannot be done changes nothing, and the app opens and says so. */
    private suspend fun press(act: suspend () -> Boolean) = presses.withLock {
        val name = ControlledPlayer.current.value?.playback?.sourceLabel.orEmpty()
        if (withTimeoutOrNull(PRESS_MS) { act() } == true) setNotReached(false) else openNotReached(name)
    }

    /** Android may refuse to open the app a few seconds after the press, so the widget says it as well. */
    suspend fun openNotReached(deviceName: String) {
        setNotReached(true)
        val context = context ?: return
        SoulbeetWidgetUpdater.pushCurrentStateOnce(context)
        val words = LocalizedContext.wrapSaved(context).getString(R.string.player_connect_not_reached, deviceName)
        _words.value = UiNotice(words, isError = true)
        context.startActivity(openPlayerIntent(context, hasSong = true))
    }

    private suspend fun playPause(deviceId: String, on: Boolean) = reach(deviceId) { now ->
        if (now.isPlaying == on) emptyList() else listOf(ElsewhereAct.Play(on).command())
    }

    /** Skips the song that was seen, never the one after it. */
    private suspend fun next(deviceId: String, seen: MediaPlaybackUiState) = reach(deviceId) { now ->
        if (now.songId == seen.currentTrackId) listOf(FfiConnectCommand.Next) else emptyList()
    }

    private suspend fun decide(deviceId: String, song: DecisionSong, decision: SongDecision): Boolean {
        val songId = song.trackId
        if (songId in repository.goneSongIds.value) return true
        // Two presses on the same song: the first one has decided.
        val shown = ControlledPlayer.current.value?.playback?.takeIf { it.currentTrackId == songId } ?: return true
        if (shown.isPendingDiscovery != song.isDiscovery || shown.isStarred != song.isStarred) return true
        val core = core() ?: return false
        val rowId = if (song.isDiscovery) {
            val pick = runCatching { core.listDiscoveryTriage(pendingOnly = true) }.getOrNull()?.firstOrNull { it.songId == songId }
            // The row may have arrived after the old device offered Keep and Drop.
            if (pick?.isSeasonal == true) {
                synced()
                return true
            }
            pick?.id
        } else {
            null
        }
        val change = when (decision) {
            SongDecision.KEEP, SongDecision.ADD_TO_LIBRARY -> FfiOutboxMutation.Keep(songId, rowId, targetFolderId = null)
            SongDecision.FAVORITE_AND_KEEP -> FfiOutboxMutation.Star(songId, rowId)
            SongDecision.FAVORITE ->
                if (song.isStarred) FfiOutboxMutation.Unstar(songId, null) else FfiOutboxMutation.Star(songId, rowId)
            // Without its row in Discovery the song is decided already.
            SongDecision.DROP -> FfiOutboxMutation.Drop(songId, rowId ?: return true, confirmDelete = false)
            SongDecision.REMOVE, SongDecision.RADIO -> return false
        }
        if (decision == SongDecision.DROP && !reach(deviceId) { it.removalsOf(songId) }) return false
        // A confirmed removal can arrive while waiting for the core or the device.
        if (songId in repository.goneSongIds.value) return true
        if (runCatching { core.enqueueMutation(change) }.isFailure) return false
        context?.let { runCatching { SoulbeetWorkScheduler.enqueueImmediateOutboxDrain(it) } }
        if (decision == SongDecision.DROP) leaves(deviceId, songId) else heard(change.asPatch(songId))
        return true
    }

    /** The dropped song is not shown any more, also when the device has not said yet what comes next. */
    private fun leaves(deviceId: String, songId: String) {
        val shown = ControlledPlayer.current.value?.playback?.takeIf { it.currentTrackId == songId } ?: return
        show(
            deviceId,
            shown.copy(
                currentTrackId = null, title = "", artist = "", coverArtId = null,
                isPendingDiscovery = false, isSeasonal = false,
            ),
        )
    }

    private fun FfiOutboxMutation.asPatch(songId: String) = FfiCurationPatch(
        songId = songId,
        starred = (this is FfiOutboxMutation.Star).takeIf { it || this is FfiOutboxMutation.Unstar },
        rating = null,
        dropped = false,
        kept = this is FfiOutboxMutation.Keep,
    )

    /**
     * Sends [commands] for what plays there now. A connection that broke while the app slept takes a
     * command and loses it, so an old one counts only when the device answers.
     */
    private suspend fun reach(
        deviceId: String,
        commands: (now: FfiPlaybackSnapshot) -> List<FfiConnectCommand>,
    ): Boolean {
        val mayBeBroken = connectState()?.connected == true
        val before = room { it.snapshotOf(deviceId) != null } ?: return false
        val now = before.snapshotOf(deviceId) ?: return false
        val send = commands(now)
        if (send.isEmpty()) {
            heard(before)
            return true
        }
        val core = core() ?: return false
        if (runCatching { send.forEach { core.connectSendCommand(deviceId, it) } }.isFailure) return false
        val after = room { state -> state.snapshotOf(deviceId)?.let { it != now } == true }
        heard(after)
        return after != null || !mayBeBroken
    }

    @Synchronized
    private fun save(player: ControlledPlayer?) {
        val entry = player?.playback?.let { shown ->
            mapOf(
                "id" to player.deviceId,
                "name" to shown.sourceLabel,
                "platform" to player.platform.name,
                "song" to shown.currentTrackId,
                "title" to shown.title,
                "artist" to shown.artist,
                "cover" to shown.coverArtId,
                "playing" to shown.isPlaying,
                "pending" to shown.isPendingDiscovery,
                "seasonal" to shown.isSeasonal,
                "starred" to shown.isStarred,
                "drop" to (shown.librarySecondaryAction == LibrarySecondaryAction.DISLIKE_SKIP),
                "not_reached" to ControlledPlayer.notReached.value,
            )
        }.orEmpty()
        if (entry == written) return
        written = entry
        val edit = saved?.edit()?.clear() ?: return
        for ((key, value) in entry) {
            if (value is Boolean) edit.putBoolean(key, value) else edit.putString(key, value as String?)
        }
        edit.apply()
    }

    private fun read(): Triple<String, MediaPlaybackUiState, FfiDevicePlatform?>? {
        val saved = saved ?: return null
        val id = saved.getString("id", null) ?: return null
        val playback = MediaPlaybackUiState(
            currentTrackId = saved.getString("song", null),
            title = saved.getString("title", null).orEmpty(),
            artist = saved.getString("artist", null).orEmpty(),
            coverArtId = saved.getString("cover", null),
            isPlaying = saved.getBoolean("playing", false),
            isPendingDiscovery = saved.getBoolean("pending", false),
            isSeasonal = saved.getBoolean("seasonal", false),
            isStarred = saved.getBoolean("starred", false),
            librarySecondaryAction =
                if (saved.getBoolean("drop", false)) LibrarySecondaryAction.DISLIKE_SKIP else LibrarySecondaryAction.START_RADIO,
            sourceLabel = saved.getString("name", null),
            isRemoteControlling = true,
        )
        val platform = saved.getString("platform", null)
        ControlledPlayer.showNotReached(saved.getBoolean("not_reached", false))
        return Triple(id, playback, FfiDevicePlatform.entries.firstOrNull { it.name == platform })
    }
}

internal fun ElsewhereAct.OnLockScreen.command(): FfiConnectCommand = when (this) {
    is ElsewhereAct.Play -> if (on) FfiConnectCommand.Play else FfiConnectCommand.Pause
    ElsewhereAct.Previous -> FfiConnectCommand.Previous
    is ElsewhereAct.SeekTo -> FfiConnectCommand.Seek(positionMs.coerceAtLeast(0L).toULong())
    is ElsewhereAct.Mute -> FfiConnectCommand.SetMute(muted)
    is ElsewhereAct.Volume -> FfiConnectCommand.SetVolume(volume.coerceIn(0f, 1f))
}

/** What the notification shows of it, null while nobody knows what plays there. */
internal fun ControlledPlayer.inNotification(res: Resources, run: (suspend () -> Unit) -> Unit): ElsewherePlayback? {
    val live = live ?: return null
    val place = res.playsThere(shortName(playback.sourceLabel.orEmpty()), playback.isPlaying, away, playback.hasMusic)
    val song = playback.copy(isPlaying = playback.isPlaying && !away)
    return ElsewherePlayback(
        song = if (song.hasMusic) song else song.copy(title = place),
        line = if (song.hasMusic) listOf(place, song.artist).filter { it.isNotBlank() }.joinToString(" · ") else "",
        volume = live.volume,
        muted = live.muted,
        positionMs = live.positionMs,
        act = { act ->
            run {
                when (act) {
                    is ElsewhereAct.OnLockScreen -> live.send(act)
                    ElsewhereAct.Next -> next()
                    ElsewhereAct.Keep -> decide(DecisionSong.of(playback), SongDecision.KEEP)
                    ElsewhereAct.Drop -> decide(DecisionSong.of(playback), SongDecision.DROP)
                    ElsewhereAct.Favorite -> decide(DecisionSong.of(playback), SongDecision.FAVORITE)
                }
            }
        },
    )
}
