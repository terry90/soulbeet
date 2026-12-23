package org.soulbeet.app.data

import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportTags
import org.soulbeet.core.FfiMatchCandidate
import org.soulbeet.core.FfiMatchChoices
import org.soulbeet.core.FfiMatchKind

/** So many matches show at once. */
private const val ALL_SHOWN_UP_TO = 6

/** So many show before a longer list is asked for whole. */
private const val FIRST_SHOWN = 5

/** The matches of one kept import on its card. */
data class MatchPickerUiState(
    /** Null until its matches were found once. */
    val draft: MatchDraft? = null,
    val isOpen: Boolean = false,
    val isFinding: Boolean = false,
    /** Why the ones in sight did not load again. */
    val reloadRefusal: String? = null,
)

/** Names a match wherever it stands in the list. */
data class MatchKey(val dataSource: String, val id: String)

val FfiMatchCandidate.key get() = MatchKey(dataSource, id)

/** The ways to import inside the picker. An answer belongs to the button that asked. */
enum class ImportWay {
    /** One of the matches. */
    MATCH,

    /** A MusicBrainz link. */
    LINK,

    /** Tags typed by hand. */
    TAGS,

    /** Every track of an album by itself. */
    SEPARATELY,
    ;

    companion object {
        /** Null for what the row around the picker asks for. */
        fun of(choice: FfiImportChoice): ImportWay? = when (choice) {
            is FfiImportChoice.Candidate -> MATCH
            is FfiImportChoice.MusicBrainz -> LINK
            is FfiImportChoice.AsIsWithTags -> TAGS
            FfiImportChoice.AsSingletons -> SEPARATELY
            FfiImportChoice.Auto, FfiImportChoice.AsIs -> null
        }
    }
}

/**
 * What a listener has in front of them for one kept import. It is theirs: loading the matches
 * again, a refusal or closing the picker takes nothing of it away. It ends with its import: the
 * songs of an album that was split have the names of its files, and nothing was chosen for them.
 * `lib/shared/src/matching.rs` has the same rules for the web and the desktop app.
 */
data class MatchDraft(
    val found: FfiMatchChoices,
    val tags: FfiImportTags = found.tags,
    val picked: MatchKey? = null,
    val link: String = "",
    /** Whether a long list shows whole. */
    val showsAll: Boolean = false,
    /** Whether the other ways to import show. */
    val waysOpen: Boolean = false,
    /** The one of them that is open. */
    val openWay: ImportWay? = null,
    /** The way the last answer is about. Null when the row around the picker asked. */
    val asked: ImportWay? = null,
    /** The server took an import of it. What it finds next is for another one. */
    val isSent: Boolean = false,
) {
    /** The matches in sight, in the order of the server. */
    val shown: List<FfiMatchCandidate>
        get() = found.candidates.run { if (showsAll || size <= ALL_SHOWN_UP_TO) this else take(FIRST_SHOWN) }

    /** Whether the matches come from more than one source, so each names its own. */
    val mixesSources: Boolean get() = found.candidates.distinctBy { it.dataSource }.size > 1

    /** The way the picker is about. */
    val lead: ImportWay
        get() = when {
            found.candidates.isNotEmpty() -> ImportWay.MATCH
            found.missingTags -> ImportWay.TAGS
            else -> ImportWay.LINK
        }

    /** The ways below it. */
    val otherWays: List<ImportWay>
        get() = listOf(ImportWay.LINK, ImportWay.TAGS).filter { it != lead } +
            listOfNotNull(ImportWay.SEPARATELY.takeIf { found.canSeparate })

    /** Whether the last answer is about a way that is not here any more, as the matches are gone. */
    val hasLostWay: Boolean get() = asked != null && asked != lead && asked !in otherWays

    /**
     * The way whose button says that an import is on its way: the one that asked while it is in
     * sight, else the one the picker is about.
     */
    val workingWay: ImportWay
        get() = asked?.takeIf { waysOpen && (it == ImportWay.SEPARATELY || it == openWay) } ?: lead

    /** Takes the matches that were loaded again. */
    fun refill(again: FfiMatchChoices): MatchDraft {
        if (isSent || again.kind != found.kind) return of(again)
        val index = picked?.let { key -> again.candidates.indexOfFirst { it.key == key } }
        val isPickGone = index == -1
        val next = copy(
            found = again,
            picked = picked.takeUnless { isPickGone },
            asked = if (isPickGone) ImportWay.MATCH else asked,
        )
        return next.copy(
            // What is picked is never out of sight.
            showsAll = showsAll || (index ?: 0) >= next.shown.size && index != null && !isPickGone,
            openWay = openWay.takeIf { it != next.lead },
        )
    }

    fun toggleWay(way: ImportWay) = copy(openWay = way.takeIf { it != openWay })

    /** What this way would import, once it has what it needs. */
    fun choice(way: ImportWay): FfiImportChoice? = when (way) {
        ImportWay.MATCH -> picked?.let { FfiImportChoice.Candidate(it.dataSource, it.id) }
        ImportWay.LINK -> link.filled()?.let { FfiImportChoice.MusicBrainz(it) }
        ImportWay.TAGS -> tagChoice()
        ImportWay.SEPARATELY -> FfiImportChoice.AsSingletons
    }

    /** Whether every way would import what it would with [other]. */
    fun importsTheSameAs(other: MatchDraft) =
        ImportWay.entries.none { it != ImportWay.SEPARATELY && choice(it) != other.choice(it) }

    private fun tagChoice(): FfiImportChoice? {
        val artist = tags.artist.filled() ?: return null
        val album = tags.album?.filled()
        val year = tags.year?.filled()
        return when (found.kind) {
            FfiMatchKind.ALBUM -> album?.let { FfiImportChoice.AsIsWithTags(artist, "", it, artist, year) }
            FfiMatchKind.TRACK ->
                tags.title.filled()?.let { FfiImportChoice.AsIsWithTags(artist, it, album, null, year) }
        }
    }

    companion object {
        /** The draft for the first matches of a download. */
        fun of(found: FfiMatchChoices): MatchDraft {
            val hasUntaggedMatches = found.missingTags && found.candidates.isNotEmpty()
            return MatchDraft(found, waysOpen = hasUntaggedMatches, openWay = ImportWay.TAGS.takeIf { hasUntaggedMatches })
        }
    }
}

private fun String.filled(): String? = trim().ifEmpty { null }
