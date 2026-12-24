package org.soulbeet.app

import android.os.SystemClock
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiTrack
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.SongDecisionLock
import org.soulbeet.media.leavesWithSeason
import org.soulbeet.media.waitsForDecision

/** What a press on the buttons of a song asks for. */
enum class SongDecision {
    /** A Discovery song leaves, with Undo. */
    DROP,

    /** A Discovery song stays and becomes a favorite. */
    FAVORITE_AND_KEEP,

    /** A Discovery song stays. */
    KEEP,

    /** A seasonal song joins the library and stays in its mix. */
    ADD_TO_LIBRARY,

    /** A song of the library, or of a seasonal mix, is to go. This only asks. */
    REMOVE,

    /** The heart of a song that is in the library, on or off. */
    FAVORITE,

    /** Starts the radio of the song. */
    RADIO,
    ;

    /** Afterwards the song is in the library. */
    val keeps: Boolean get() = this == KEEP || this == FAVORITE_AND_KEEP || this == ADD_TO_LIBRARY
}

/** A song as a place shows it. */
data class DecisionSong(
    val trackId: String,
    val title: String,
    val artist: String = "",
    val discoveryTrackId: String? = null,
    /** It waits for its decision. */
    val isDiscovery: Boolean = false,
    val isStarred: Boolean = false,
    /** It came with a seasonal mix and is not in the library yet. */
    val isSeasonal: Boolean = false,
) {
    /** Only such a song can go into a playlist: any other would leave it again. */
    val isInLibrary: Boolean get() = !isDiscovery && !isSeasonal

    val ids: Set<String> get() = setOfNotNull(trackId, discoveryTrackId).filterTo(HashSet()) { it.isNotBlank() }

    fun isSameAs(other: DecisionSong): Boolean = ids.any { it in other.ids }

    companion object {
        fun of(track: FfiTrack, discoveryTrackId: String? = null) = DecisionSong(
            trackId = track.id,
            title = track.title,
            artist = track.artistName,
            discoveryTrackId = discoveryTrackId,
            isDiscovery = track.waitsForDecision,
            isStarred = track.starred,
            isSeasonal = track.leavesWithSeason,
        )

        /** The song a player shows. */
        fun of(shown: MediaPlaybackUiState) = DecisionSong(
            trackId = shown.currentTrackId.orEmpty(),
            title = shown.title,
            artist = shown.artist,
            isDiscovery = shown.isPendingDiscovery,
            isStarred = shown.isStarred,
            isSeasonal = shown.isSeasonal,
        )

        /** A song that waits in Discovery. */
        fun of(pick: FfiDiscoveryTrack) = DecisionSong(
            trackId = pick.songId.orEmpty(),
            title = pick.title,
            artist = pick.artist,
            discoveryTrackId = pick.id,
            isDiscovery = true,
        )
    }
}

/** Why nothing can be decided about a song now. Its buttons stay in their places and keep the focus. */
enum class DecisionOff {
    /** It was dropped, and its device shows it until it has heard of it. */
    LEAVING,

    /** Its device cannot be reached. A press is handed on all the same: the answer says so. */
    AWAY,
}

/** The songs nothing can be decided about, by their IDs. */
data class DecisionsOff(val leaving: Set<String> = emptySet(), val away: Set<String> = emptySet()) {
    fun of(song: DecisionSong): DecisionOff? = when {
        song.ids.any { it in leaving } -> DecisionOff.LEAVING
        song.ids.any { it in away } -> DecisionOff.AWAY
        else -> null
    }
}

/** For the lists. The player knows its own state. */
val LocalDecisionsOff = compositionLocalOf { DecisionsOff() }

/** The song of the player, here or on the device under control. */
val AppUiState.playingSong: DecisionSong?
    get() {
        val shown = effectivePlayback
        val id = shown.currentTrackId ?: return null
        return DecisionSong.of(shown).copy(
            discoveryTrackId = effectiveDiscoveryInfo?.takeIf { it.songId == id }?.id,
            isSeasonal = shown.isSeasonal || isSeasonal(id),
        )
    }

/** The song came with a seasonal mix and is not in the library yet, as far as the screens know it. */
internal fun AppUiState.isSeasonal(songId: String): Boolean =
    songId !in keptSongs && findStarSource(songId)?.leavesWithSeason == true

/** The decisions that are being saved, and the approved time lock that all places share. */
class SongDecisions(
    private val now: () -> Long = SystemClock::elapsedRealtime,
    /** The one place where a decision becomes a change. */
    private val act: (DecisionSong, SongDecision) -> Unit,
) {
    private val lock = SongDecisionLock(now)
    private var running by mutableStateOf<Map<String, SongDecision>>(emptyMap())
    private var last: Pair<Set<String>, Long>? = null

    /** The song whose Drop the listener has just undone. */
    private var undone: Set<String> = emptySet()

    fun decide(song: DecisionSong, decision: SongDecision) = act(song, decision)

    /** Whether this decision about this song counts now. Buttons, swipes and menus all ask here. */
    fun takes(song: DecisionSong, decision: SongDecision): Boolean {
        return !isLocked || decision.keeps && song.ids.any { it in undone }
    }

    /**
     * Claims the song and closes the lock. False while an earlier decision about it is being saved or
     * while the lock is closed: then nothing may be sent. A Drop is over at once.
     */
    fun begin(song: DecisionSong, decision: SongDecision): Boolean {
        val ids = song.ids
        if (ids.isEmpty() || !takes(song, decision) || ids.any { it in running }) return false
        last = ids to now()
        closeLock()
        if (decision != SongDecision.DROP) running = running + ids.associateWith { decision }
        return true
    }

    fun end(song: DecisionSong) {
        running = running - song.ids
    }

    fun endAll() {
        running = emptyMap()
    }

    fun running(song: DecisionSong): SongDecision? = song.ids.firstNotNullOfOrNull { running[it] }

    /** A decision about the song was the last one here. */
    fun decidedLast(song: DecisionSong): Boolean = last?.first.orEmpty().any { it in song.ids }

    /** A song is in the lists again and has moved the rows below it, so no press counts for a moment. */
    fun cameBack() = closeLock()

    /** The listener took the Drop of this song back. Unlike anything else it can be kept at once. */
    fun undone(ids: Set<String>) {
        closeLock()
        undone = ids
    }

    private fun closeLock() {
        lock.close()
        undone = emptySet()
    }

    /**
     * A place that showed [before] shows [after]. Only a decision about one of them locks it: the next
     * song came, or a refused one came back.
     */
    fun placeChanged(before: DecisionSong, after: DecisionSong) {
        val (ids, at) = last ?: return
        val ago = now() - at
        val decided = before.ids.any { it in ids } && ago < NEXT_SONG_MS ||
            after.ids.any { it in ids } && ago < COMES_BACK_MS
        if (decided) closeLock()
    }

    /** Control of another device began or ended: another song stands in every place of the player. */
    fun playerChanged() = lock.close()

    /** The only question whether a press counts now, for every place in the app. */
    val isLocked: Boolean get() = lock.isClosed

    private companion object {
        const val NEXT_SONG_MS = 10_000L
        const val COMES_BACK_MS = 60_000L
    }
}

val LocalSongDecisions = staticCompositionLocalOf { SongDecisions { _, _ -> } }
