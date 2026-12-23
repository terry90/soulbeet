package org.soulbeet.app

import android.content.Context
import android.content.res.Resources
import android.os.SystemClock
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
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
    private val isConnected: () -> Boolean,
    private val names: (FfiConnectState?) -> DeviceNames,
    scope: CoroutineScope,
    private val clock: () -> Long = SystemClock::elapsedRealtime,
) {
    private val saved = context?.getSharedPreferences("controlled_device", Context.MODE_PRIVATE)
    private val presses = Mutex()
    private var kept = emptySet<String>()
    private val deviceReach = DeviceReach(scope, ::isLost)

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
        hasScreen = true
        deviceReach.forget()
        save(player)
        ControlledPlayer.show(player)
    }

    /** No screen is there: a new process, or the app was closed. */
    fun goOnWithoutScreen(state: FfiConnectState?) {
        hasScreen = false
        val (deviceId, playback) = read() ?: return end()
        val platform = FfiDevicePlatform.entries.firstOrNull { it.name == saved?.getString("platform", null) }
        repository.setRemoteControlling(true)
        // The app was just closed: the notification goes on with what the screen knew.
        val known = ControlledPlayer.current.value?.takeIf { it.deviceId == deviceId }?.live
        val away = deviceReach.isAway(state, deviceId)
        show(
            deviceId, playback, platform ?: FfiDevicePlatform.WEB,
            known?.let { live(deviceId, it.volume, it.positionMs(), playback.isPlaying && !away) },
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
        deviceReach.forget()
        repository.setRemoteControlling(false)
        save(null)
        ControlledPlayer.show(null)
    }

    fun heard(state: FfiConnectState?) {
        val there = ControlledPlayer.current.value?.takeUnless { hasScreen } ?: return
        val before = there.playback
        if (deviceReach.isAway(state, there.deviceId)) {
            val stoodAt = there.live?.positionMs?.invoke() ?: 0L
            val live = there.live?.let { live(there.deviceId, it.volume, stoodAt, playing = false) }
            if (!there.away) show(there.deviceId, before, there.platform, live, away = true)
            return
        }
        val device = state?.devices?.firstOrNull { it.deviceId == there.deviceId } ?: return
        // It is back without a word about its music: it has none.
        val told = state.snapshotOf(there.deviceId)
        show(
            there.deviceId,
            before.copy(
                sourceLabel = names(state).of(device.deviceId, device.name),
                currentTrackId = told?.songId,
                title = told?.title.orEmpty(),
                artist = told?.artist.orEmpty(),
                coverArtId = told?.coverArtId ?: told?.songId,
                isPlaying = told?.isPlaying == true,
                isPendingDiscovery = told?.isPendingDiscovery == true,
                isStarred = told?.starred ?: (before.isStarred && before.currentTrackId == told?.songId),
                durationMs = told?.durationMs?.toLong() ?: 0L,
            ).withKept(kept),
            device.platform,
            live(
                there.deviceId, told?.volume ?: there.live?.volume ?: 1f,
                told?.positionMs?.toLong() ?: 0L, told?.isPlaying == true,
            ),
            away = false,
        )
    }

    fun heard(patch: FfiCurationPatch) {
        val there = ControlledPlayer.current.value?.takeUnless { hasScreen } ?: return
        val songId = patch.songId.trim()
        if (patch.kept == true || patch.starred == true) kept = kept + songId
        if (there.playback.currentTrackId != songId) return
        show(
            there.deviceId,
            there.playback.copy(isStarred = patch.starred ?: there.playback.isStarred).withKept(kept),
        )
    }

    private fun live(deviceId: String, volume: Float, positionMs: Long, playing: Boolean): ControlledPlayer.Live {
        val since = clock()
        return ControlledPlayer.Live(
            volume = volume,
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
        if (withTimeoutOrNull(PRESS_MS) { act() } != true) openNotReached(name)
    }

    fun openNotReached(deviceName: String) {
        val context = context ?: return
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
        // Two presses on the same song: the first one has decided.
        val shown = ControlledPlayer.current.value?.playback?.takeIf { it.currentTrackId == songId } ?: return true
        if (shown.isPendingDiscovery != song.isDiscovery || shown.isStarred != song.isStarred) return true
        val core = core() ?: return false
        val rowId = if (song.isDiscovery) {
            runCatching { core.listDiscoveryTriage(pendingOnly = true) }.getOrNull()?.firstOrNull { it.songId == songId }?.id
        } else {
            null
        }
        val change = when (decision) {
            SongDecision.KEEP -> FfiOutboxMutation.Keep(songId, rowId, targetFolderId = null)
            SongDecision.FAVORITE_AND_KEEP -> FfiOutboxMutation.Star(songId, rowId)
            SongDecision.FAVORITE ->
                if (song.isStarred) FfiOutboxMutation.Unstar(songId, null) else FfiOutboxMutation.Star(songId, rowId)
            // Without its row in Discovery the song is decided already.
            SongDecision.DROP -> FfiOutboxMutation.Drop(songId, rowId ?: return true, confirmDelete = false)
            SongDecision.REMOVE, SongDecision.RADIO -> return false
        }
        if (decision == SongDecision.DROP && !reach(deviceId) { it.removalsOf(songId) }) return false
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
            shown.copy(currentTrackId = null, title = "", artist = "", coverArtId = null, isPendingDiscovery = false),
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
        val mayBeBroken = isConnected()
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

    private fun save(player: ControlledPlayer?) {
        val edit = saved?.edit()?.clear() ?: return
        player?.playback?.let { shown ->
            edit.putString("id", player.deviceId)
                .putString("name", shown.sourceLabel)
                .putString("platform", player.platform.name)
                .putString("song", shown.currentTrackId)
                .putString("title", shown.title)
                .putString("artist", shown.artist)
                .putString("cover", shown.coverArtId)
                .putBoolean("playing", shown.isPlaying)
                .putBoolean("pending", shown.isPendingDiscovery)
                .putBoolean("starred", shown.isStarred)
                .putBoolean("drop", shown.librarySecondaryAction == LibrarySecondaryAction.DISLIKE_SKIP)
        }
        edit.apply()
    }

    private fun read(): Pair<String, MediaPlaybackUiState>? {
        val saved = saved ?: return null
        val id = saved.getString("id", null) ?: return null
        return id to MediaPlaybackUiState(
            currentTrackId = saved.getString("song", null),
            title = saved.getString("title", null).orEmpty(),
            artist = saved.getString("artist", null).orEmpty(),
            coverArtId = saved.getString("cover", null),
            isPlaying = saved.getBoolean("playing", false),
            isPendingDiscovery = saved.getBoolean("pending", false),
            isStarred = saved.getBoolean("starred", false),
            librarySecondaryAction =
                if (saved.getBoolean("drop", false)) LibrarySecondaryAction.DISLIKE_SKIP else LibrarySecondaryAction.START_RADIO,
            sourceLabel = saved.getString("name", null),
            isRemoteControlling = true,
        )
    }
}

internal fun ElsewhereAct.OnLockScreen.command(): FfiConnectCommand = when (this) {
    is ElsewhereAct.Play -> if (on) FfiConnectCommand.Play else FfiConnectCommand.Pause
    ElsewhereAct.Previous -> FfiConnectCommand.Previous
    is ElsewhereAct.SeekTo -> FfiConnectCommand.Seek(positionMs.coerceAtLeast(0L).toULong())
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
