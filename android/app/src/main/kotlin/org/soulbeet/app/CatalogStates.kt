package org.soulbeet.app

import org.soulbeet.app.data.allowsChanges
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiStanding
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState
import org.soulbeet.core.FfiWaiting

/** What stands in the action slot of a row of the catalog. */
sealed interface CatalogSlot {
    /** A cloud for a song, an arrow for an album. */
    data object Get : CatalogSlot

    /** [isOld] while the list of transfers is not up to date, so nobody knows how far it is by now. */
    data class Getting(val percent: Int? = null, val isOld: Boolean = false) : CatalogSlot

    /** Several sources were found and none is clearly the right one. */
    data object Choose : CatalogSlot

    data class Failed(val reason: String? = null) : CatalogSlot

    /** Downloaded, and Transfers says what is left to do. Another download would bring it twice. */
    data class InTransfers(
        val needsAttention: Boolean,
        val needsMatch: Boolean = false,
        /** Said in place of the words of Transfers. */
        val reason: String? = null,
    ) : CatalogSlot

    /** It is in the library now. */
    data object Ready : CatalogSlot
}

/** How far the own request is, `Asked` of `lib/shared/src/standing.rs`. */
internal enum class Asked { NO, RUNNING, SENT, CHOOSE, FAILED }

/**
 * Where the songs and albums of the catalog stand. What the transfers mean for them is worked out in
 * the core, and comes with every list of them.
 */
internal class CatalogStates(private val state: AppUiState) {
    private val transfers = state.transferSnapshot
    private val isListOld = transfers?.freshness == FfiFreshness.STALE
    private val isListKnown = transfers?.freshness?.allowsChanges == true
    private val library: Map<String, FfiAlbum> by lazy(LazyThreadSafetyMode.PUBLICATION) {
        // With the most songs, when the library has more editions of it.
        buildMap {
            for (album in state.albums) {
                val key = album.libraryKey ?: continue
                if (album.songCount > (get(key)?.songCount ?: -1L)) put(key, album)
            }
        }
    }

    /** What the server lists as waiting for a source, also when it was asked for before the app started. */
    private val waiting: Map<Pair<Boolean, String?>, FfiWaiting> by lazy(LazyThreadSafetyMode.PUBLICATION) {
        transfers.waiting.associateBy { (it.target is FfiPickTarget.Album) to it.nameKey }
    }

    fun waiting(song: FfiOnlineTrackMatch): FfiWaiting? = song.nameKey?.let { waiting[false to it] }

    fun waiting(album: FfiOnlineAlbumMatch): FfiWaiting? = album.nameKey?.let { waiting[true to it] }

    fun of(song: FfiOnlineTrackMatch): CatalogSlot {
        val request = state.trackAcquireStates[acquireTrackKey(song)]
        val own = files(song)
        val isRunning = request is TrackAcquireState.InFlight
        // Its request is over. Without the list nobody can say that its files are gone, and nobody
        // ever can for one whose end was missed.
        val isLeft = request is TrackAcquireState.NeedsAttention && own == null &&
            (!isListKnown || request.request.isUnconfirmed)
        // While it runs its files only say how far it is, because only the request says when it can play.
        val shows = { files: FfiStanding -> files is FfiStanding.Getting || files.isLeft && !(isRunning && files == FfiStanding.Imported) }
        return catalogSlot(
            asked = when (request) {
                is TrackAcquireState.InFlight -> Asked.RUNNING
                is TrackAcquireState.NeedsManualChoice -> Asked.CHOOSE
                is TrackAcquireState.Failed -> Asked.FAILED
                is TrackAcquireState.NeedsAttention -> Asked.SENT
                is TrackAcquireState.InLibrary -> Asked.NO
                null -> if (waiting(song) != null) Asked.CHOOSE else Asked.NO
            },
            own = if (isLeft) FfiStanding.NotShown else own?.takeIf(shows),
            named = named(song)?.takeIf(shows),
            inLibrary = songId(song) != null,
            reason = (request as? TrackAcquireState.Failed)?.message,
            doubt = (request as? TrackAcquireState.NeedsAttention)?.doubt?.takeIf { isLeft },
        ).asOfTheList()
    }

    fun of(album: FfiOnlineAlbumMatch): CatalogSlot {
        val request = state.albumDownloadStates[albumDownloadKey(album)]
        val hasWhole = hasWhole(album)
        return catalogSlot(
            asked = when (request) {
                is AlbumDownloadState.InFlight -> if (request.isSettled && (isListKnown || hasWhole)) Asked.SENT else Asked.RUNNING
                is AlbumDownloadState.NeedsManualChoice -> Asked.CHOOSE
                is AlbumDownloadState.Failed -> Asked.FAILED
                null -> if (waiting(album) != null) Asked.CHOOSE else Asked.NO
            },
            own = files(album),
            named = named(album),
            inLibrary = hasWhole,
            reason = (request as? AlbumDownloadState.Failed)?.message,
        ).asOfTheList()
    }

    private fun CatalogSlot.asOfTheList(): CatalogSlot =
        if (this is CatalogSlot.Getting && percent != null && isListOld) copy(isOld = true) else this

    private fun files(song: FfiOnlineTrackMatch) = state.trackAcquireStates[acquireTrackKey(song)]?.request
        ?.let { transfers?.standing(it.jobId, it.batchId, it.trackedTransferKeys) }

    private fun files(album: FfiOnlineAlbumMatch) = state.albumDownloadStates[albumDownloadKey(album)]?.request
        ?.let { transfers?.standing(null, it.batchId, it.trackedTransferKeys) }

    private fun named(song: FfiOnlineTrackMatch) = song.nameKey?.let { transfers?.onItsWay?.songs?.get(it) }
        ?: when (state.listedSongs[acquireTrackKey(song)]) {
            FfiTransferState.NEEDS_ATTENTION -> FfiStanding.NotShown
            FfiTransferState.NEEDS_MATCH -> FfiStanding.NeedsMatch
            FfiTransferState.IMPORTED -> FfiStanding.Imported
            else -> null
        }

    private fun named(album: FfiOnlineAlbumMatch) = album.nameKey?.let { transfers?.onItsWay?.albums?.get(it) }
        ?: FfiStanding.NotShown.takeIf { albumDownloadKey(album) in state.missedAlbums }

    /** Whether Transfers has anything to show for it. */
    fun isListed(song: FfiOnlineTrackMatch): Boolean = (files(song) ?: named(song)) != null

    fun isListed(album: FfiOnlineAlbumMatch): Boolean = (files(album) ?: named(album)) != null

    /** The song of the library that [song] became or always was. */
    fun songId(song: FfiOnlineTrackMatch): String? {
        val key = acquireTrackKey(song)
        val id = (state.trackAcquireStates[key] as? TrackAcquireState.InLibrary)?.songId ?: state.ownedRemoteTrackIds[key]
        return id?.takeIf { it.isNotBlank() }
    }

    /** What the library has of [album], even when it is only a song of it. */
    fun inLibrary(album: FfiOnlineAlbumMatch): FfiAlbum? = album.libraryKey?.let(library::get)

    /** Whether nothing of [album] is left to download. */
    fun hasWhole(album: FfiOnlineAlbumMatch): Boolean {
        val songs = inLibrary(album)?.songCount ?: return false
        return songs > 0L && songs >= (album.trackCount?.toLong() ?: 0L)
    }
}

/**
 * The order of `decide` in `lib/shared/src/standing.rs`, whose tests read the same table of cases. [own] is
 * what the files of the own request say, [named] what anything of the same name does.
 */
internal fun catalogSlot(
    asked: Asked,
    own: FfiStanding?,
    named: FfiStanding?,
    inLibrary: Boolean,
    reason: String? = null,
    doubt: String? = null,
): CatalogSlot = when {
    own is FfiStanding.Getting -> CatalogSlot.Getting(own.percent?.toInt())
    named is FfiStanding.Getting -> CatalogSlot.Getting(named.percent?.toInt())
    asked == Asked.RUNNING && own == null && (inLibrary || named?.isLeft != true) -> CatalogSlot.Getting()
    inLibrary || own == FfiStanding.Ready -> CatalogSlot.Ready
    own?.isLeft == true -> CatalogSlot.InTransfers(own != FfiStanding.Imported, own == FfiStanding.NeedsMatch, doubt)
    named?.isLeft == true -> CatalogSlot.InTransfers(named != FfiStanding.Imported, named == FfiStanding.NeedsMatch)
    asked == Asked.CHOOSE -> CatalogSlot.Choose
    asked == Asked.FAILED || own is FfiStanding.Failed -> CatalogSlot.Failed(reason)
    else -> CatalogSlot.Get
}

/** Downloaded with something left to do, `Standing::InTransfers`. */
internal val FfiStanding.isLeft: Boolean
    get() = this == FfiStanding.NeedsMatch || this == FfiStanding.NotShown || this == FfiStanding.Imported

/** What the files of a request say together. Null when the list has none of them. */
internal fun FfiTransferSnapshot.standing(jobId: String?, batchId: String?, files: Set<String>): FfiStanding? {
    val known = onItsWay?.requests ?: return null
    val sent = if (files.isEmpty()) null else items.firstOrNull { it.item in files || it.id in files }
    return listOfNotNull(jobId, batchId, sent?.batchId, sent?.item).firstNotNullOfOrNull(known::get)
}
