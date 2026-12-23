package org.soulbeet.app

import org.soulbeet.core.FfiPickAction
import org.soulbeet.core.FfiPickAll
import org.soulbeet.core.FfiPickBar
import org.soulbeet.core.FfiPickCard
import org.soulbeet.core.FfiPickFound
import org.soulbeet.core.FfiPickHeading
import org.soulbeet.core.FfiPickLeftOut
import org.soulbeet.core.FfiPickMissing
import org.soulbeet.core.FfiPickNoAnswer
import org.soulbeet.core.FfiPickQueued
import org.soulbeet.core.FfiPickReason
import org.soulbeet.core.FfiPickResult
import org.soulbeet.core.FfiPickService
import org.soulbeet.core.FfiPickSong
import org.soulbeet.core.FfiPickSongState
import org.soulbeet.core.FfiPickSort
import org.soulbeet.core.FfiPickTarget
import org.soulbeet.core.FfiPickView
import org.soulbeet.core.FfiPickWhy
import org.soulbeet.core.NoPointer
import org.soulbeet.core.SourcePickHandle
import org.soulbeet.core.SourcePickListener

/** Stands in for the pages the core opens. */
internal class FakeSourcePicks {
    val opened = mutableListOf<FakeSourcePick>()

    fun open(target: FfiPickTarget, found: FfiPickFound?, listener: SourcePickListener): SourcePickHandle =
        FakeSourcePick(target, found, listener).also(opened::add)
}

internal class FakeSourcePick(
    val target: FfiPickTarget = driftwoodCodes,
    val found: FfiPickFound? = null,
    private val listener: SourcePickListener? = null,
    private var now: FfiPickView = pickView(),
) : SourcePickHandle(NoPointer) {
    val asked = mutableListOf<String>()
    /** The song that opened the choice of another source. */
    var opener = "Rust and Salt"
    var isClosed = false
        private set

    fun shows(view: FfiPickView) {
        now = view
        listener?.onChanged()
    }

    fun answers(view: FfiPickView, queued: FfiPickQueued? = null) {
        now = view
        listener?.onAnswered(queued)
    }

    /** Every press on the bar, and whether the next ones count. */
    val presses = mutableListOf<FfiPickAction>()
    var takesPresses = true

    private fun ask(what: String) {
        asked += what
    }

    override fun view() = now
    override fun openedAgain(found: FfiPickFound?) =
        ask(listOfNotNull("opened again", found?.searchId).joinToString(" for "))
    override fun cameIntoSight() = ask("in sight")
    override fun putAway() = ask("put away")
    override fun takesPress(action: FfiPickAction, heldMs: ULong): Boolean {
        presses += action
        return takesPresses
    }

    override fun toggleCard(card: String) = ask("card $card")
    override fun toggleSong(song: String) = ask("song $song")
    override fun toggleAll(card: String) = ask("all $card")
    override fun setSort(sort: FfiPickSort) = ask("sort $sort")
    override fun setService(service: String?) = ask("service $service")
    override fun askAgain(service: String) = ask("again $service")
    override fun searchAgain() = ask("search")
    override fun download() = ask("download")
    override fun retry() = ask("retry")
    override fun chooseOtherSource() = ask("other")
    override fun leaveOtherSource(): String? {
        ask("leave")
        return opener
    }

    override fun close() {
        isClosed = true
    }
}

internal val driftwoodCodes = FfiPickTarget.Album("mbid-driftwood", "Driftwood Codes", "Static Harbor")

private val Songs = listOf("Tidal Memory", "Rust and Salt", "Lighthouse Arithmetic")

internal fun pickSongs(vararg states: FfiPickSongState): List<FfiPickSong> = Songs.mapIndexed { nth, title ->
    val state = states.getOrElse(nth) { states.lastOrNull() ?: FfiPickSongState.OPEN }
    FfiPickSong(title, title, "0${nth + 1} $title.flac", 214u + nth.toUInt() * 31u, 34_600_000uL, state)
}

internal fun pickCard(
    service: String = "Soulseek",
    songs: List<FfiPickSong> = pickSongs(),
    open: Boolean = true,
    best: Boolean = false,
    all: FfiPickAll = when {
        songs.size == 1 || songs.none { it.state == FfiPickSongState.OPEN || it.state == FfiPickSongState.TICKED } ->
            FfiPickAll.NO_BOX
        songs.all { it.state == FfiPickSongState.TICKED } -> FfiPickAll.ALL
        songs.any { it.state == FfiPickSongState.TICKED } -> FfiPickAll.SOME
        else -> FfiPickAll.NONE
    },
    quality: String = "FLAC 16/44.1",
    bytes: ULong = 109_051_904uL,
    speed: ULong? = 3_040_870uL,
    credit: String? = null,
    page: String? = null,
    expected: UInt? = 3u,
) = FfiPickCard(
    key = service, title = "Driftwood Codes", artist = "Static Harbor", service = service, credit = credit,
    best = best, startsLossy = false, quality = quality, tracks = songs.size.toUInt(), expected = expected,
    bytes = bytes, speed = speed, owner = "prism", freeSlot = true, queue = null, page = page,
    open = open, all = all, songs = songs,
)

internal val archiveCard = pickCard(
    service = "Internet Archive", open = false, quality = "MP3 320", bytes = 29_360_128uL, speed = null,
    page = "https://archive.org/details/driftwood-codes",
)

internal fun pickView(
    cards: List<FfiPickCard> = listOf(pickCard(best = true), archiveCard),
    songs: Int = cards.sumOf { card -> card.songs.count { it.state == FfiPickSongState.TICKED } },
    bar: FfiPickBar = FfiPickBar.Choose(songs.toUInt(), listOf("Soulseek"), nameServices = false, folderMissing = false),
    unavailable: List<FfiPickService> = emptyList(),
    otherSource: FfiPickMissing? = null,
    searching: Boolean = false,
    nothingFound: Boolean = false,
    leftOut: FfiPickLeftOut? = null,
    noAnswer: FfiPickNoAnswer? = null,
    service: String? = null,
    activeFilters: Int = 0,
    earlier: List<FfiPickCard> = emptyList(),
    sending: Boolean = false,
    sources: Int = cards.size,
    hasOpenSongs: Boolean = sending || bar is FfiPickBar.Result,
) = FfiPickView(
    otherSource = otherSource, searching = searching, nothingFound = nothingFound, leftOut = leftOut,
    noAnswer = noAnswer,
    sources = sources.toUInt(), unavailable = unavailable, asked = listOf("Soulseek", "Internet Archive", "Qobuz"),
    hasOpenSongs = hasOpenSongs, sort = FfiPickSort.BEST_MATCH, service = service,
    services = listOf(FfiPickService("slskd", "Soulseek", 1u), FfiPickService("archive", "Internet Archive", 1u)),
    activeFilters = activeFilters.toUInt(), cards = cards, earlier = earlier, sending = sending, bar = bar,
)

internal fun pickResult(
    heading: FfiPickHeading,
    vararg reasons: FfiPickReason,
    queued: Int = 2,
    retry: Int = 0,
    wait: Int? = null,
    otherSource: Int = 0,
    transfers: Boolean = true,
) = FfiPickBar.Result(
    FfiPickResult(
        heading = heading, queued = queued.toUInt(), songs = reasons.sumOf { it.songs.toInt() }.toUInt(),
        reasons = reasons.toList(), retry = retry.toUInt(), wait = wait?.toUInt(),
        otherSource = otherSource.toUInt(), transfers = transfers,
    ),
)

internal fun pickReason(why: FfiPickWhy, title: String? = "Rust and Salt", songs: Int = 1, wait: Int? = null) =
    FfiPickReason(why, title, songs.toUInt(), wait?.toUInt())

/** Two songs are queued, and one is no longer shared. */
internal val oneNotShared = pickView(
    cards = listOf(
        pickCard(
            songs = pickSongs(FfiPickSongState.QUEUED, FfiPickSongState.NOT_SHARED, FfiPickSongState.QUEUED),
            best = true,
        ),
        archiveCard,
    ),
    bar = pickResult(FfiPickHeading.NEEDS_SOURCE, pickReason(FfiPickWhy.NotShared), otherSource = 1),
)

internal val allQueued =
    FfiPickQueued(3u, 0u, "Driftwood Codes", listOf("Soulseek"), listOf("t1", "t2", "t3"))
