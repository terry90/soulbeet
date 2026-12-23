package org.soulbeet.app.ui.screens

import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import org.soulbeet.app.PickNotice
import org.soulbeet.app.R
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.core.FfiManualReason
import org.soulbeet.core.FfiPickCard
import org.soulbeet.core.FfiPickHeading
import org.soulbeet.core.FfiPickLeftOut
import org.soulbeet.core.FfiPickMissing
import org.soulbeet.core.FfiPickNoAnswer
import org.soulbeet.core.FfiPickQueued
import org.soulbeet.core.FfiPickReason
import org.soulbeet.core.FfiPickResult
import org.soulbeet.core.FfiPickSongState
import org.soulbeet.core.FfiPickSort
import org.soulbeet.core.FfiPickView
import org.soulbeet.core.FfiPickWhy
import org.soulbeet.core.FfiTransferProblem

@StringRes
internal fun sortName(sort: FfiPickSort): Int = when (sort) {
    FfiPickSort.BEST_MATCH -> R.string.search_sort_recommended
    FfiPickSort.FASTEST -> R.string.search_sort_fastest
    FfiPickSort.MOST_TRACKS -> R.string.search_sort_most_tracks
    FfiPickSort.FREE_SLOT -> R.string.search_sort_free_slot
    FfiPickSort.LOSSLESS -> R.string.player_lossless
}

/** Why the app did not choose a source on its own. */
@Composable
internal fun manualReason(reason: FfiManualReason): String = when (reason) {
    is FfiManualReason.NoConfidentMatch -> stringResource(R.string.android_search_no_auto_match)
    is FfiManualReason.IncompleteAlbum -> {
        val expected = reason.expected.toInt()
        pluralStringResource(
            R.plurals.android_search_only_part_found, expected, expected, reason.found.toString(),
        )
    }
    is FfiManualReason.LossyOnly -> stringResource(R.string.android_search_only_lossy)
}

/** How many sources there are, and which service did not answer. */
@Composable
internal fun sourcesLine(view: FfiPickView): String =
    sourcesLine(view.sources.toInt(), view.unavailable.map { it.name })

@Composable
private fun sourcesLine(found: Int, unavailable: List<String>): String {
    val sources = pluralStringResource(R.plurals.search_n_sources, found, found)
    val missing = when (unavailable.size) {
        0 -> return sources
        1 -> stringResource(R.string.search_service_unavailable, unavailable.first())
        else -> pluralStringResource(R.plurals.search_services_unavailable, unavailable.size, unavailable.size)
    }
    return "$sources · $missing"
}

/** Everything that line can say once the search is over. */
@Composable
internal fun sourcesLines(view: FfiPickView): List<String> {
    val found = view.sources.toInt().coerceAtLeast(10)
    val lines = view.asked.map { sourcesLine(found, listOf(it)) }
    return if (view.asked.size > 1) lines + sourcesLine(found, view.asked) else lines
}

/** The songs another source is looked for, with the name of the only one marked by [name]. */
@Composable
internal fun forSongs(missing: FfiPickMissing, name: SpanStyle): AnnotatedString {
    val songs = missing.songs.toInt()
    val title = missing.title
        ?: return AnnotatedString(pluralStringResource(R.plurals.search_for_songs, songs, songs))
    val line = stringResource(R.string.search_for_song, title)
    val at = line.indexOf(title)
    return buildAnnotatedString {
        append(line)
        if (at >= 0) addStyle(name, at, at + title.length)
    }
}

@Composable
internal fun nothingFoundTitle(view: FfiPickView): String = stringResource(
    when (view.otherSource?.songs?.toInt()) {
        null -> R.string.search_no_results_found
        1 -> R.string.search_no_other_source_song
        else -> R.string.search_no_other_source_songs
    },
)

@Composable
internal fun nothingFoundDetail(view: FfiPickView): String? {
    val missing = view.otherSource
    if (missing != null) {
        val others = missing.othersQueued.toInt()
        if (others == 0) return null
        return pluralStringResource(R.plurals.search_others_queued, others, others)
    }
    return whyLeftOut(view)
}

@Composable
private fun whyLeftOut(view: FfiPickView): String? = when (view.leftOut) {
    FfiPickLeftOut.LOSSY -> stringResource(R.string.search_lossy_hidden_note)
    FfiPickLeftOut.NO_DIRECT_SEARCH -> stringResource(R.string.search_no_direct_source)
    FfiPickLeftOut.NONE_ON -> stringResource(R.string.search_no_source_on_detail)
    null -> null
}

/** Title and sentence of a page where nobody could say whether there are sources. An admin can switch one on. */
@Composable
internal fun noAnswerWords(view: FfiPickView, why: FfiPickNoAnswer, isAdmin: Boolean): Pair<String, String> {
    val title = when (why) {
        FfiPickNoAnswer.NONE_ON -> R.string.search_no_source_on
        FfiPickNoAnswer.NONE_FITS -> R.string.search_no_source_fits
        FfiPickNoAnswer.TIMED_OUT -> R.string.search_direct_too_long
        FfiPickNoAnswer.FAILED -> R.string.search_direct_failed
    }
    val detail = if (isAdmin && view.leftOut == FfiPickLeftOut.NONE_ON) {
        stringResource(R.string.search_no_source_on_admin)
    } else {
        whyLeftOut(view) ?: stringResource(R.string.search_direct_retry)
    }
    return stringResource(title) to detail
}

/** What a source has: the songs, when some are missing, the quality, the size and the speed. */
@Composable
internal fun sourceFacts(card: FfiPickCard): List<String> = listOfNotNull(
    card.expected?.takeIf { card.tracks < it }?.let { coverage(card) },
    card.quality.ifEmpty { null },
    sizeText(card.bytes),
    speedText(card),
)

@Composable
internal fun trackCount(tracks: UInt): String =
    pluralStringResource(R.plurals.android_plural_tracks, tracks.toInt(), tracks.toInt())

@Composable
internal fun coverage(card: FfiPickCard): String {
    val expected = card.expected?.toInt() ?: return trackCount(card.tracks)
    return pluralStringResource(R.plurals.search_coverage_of_tracks, expected, expected, card.tracks.toString())
}

@Composable
internal fun sizeText(bytes: ULong?): String? {
    val locale = LocalConfiguration.current.locales[0]
    return bytes?.takeIf { it > 0uL }?.let { FormattingUtils.formatSize(it.toLong(), locale) }
}

@Composable
internal fun speedText(card: FfiPickCard): String? = sizeText(card.speed)?.let { "$it/s" }

/** What became of a song, at the end of its row. Null while it can be ticked. */
@StringRes
internal fun songAnswer(state: FfiPickSongState): Int? = when (state) {
    FfiPickSongState.OPEN, FfiPickSongState.TICKED -> null
    FfiPickSongState.SENDING -> R.string.android_common_starting
    FfiPickSongState.QUEUED -> R.string.downloads_state_queued
    FfiPickSongState.ALREADY_DOWNLOADING -> R.string.search_state_already_downloading
    FfiPickSongState.NOT_CONFIRMED -> R.string.search_state_not_confirmed
    FfiPickSongState.NOT_SHARED -> R.string.search_state_not_shared
    FfiPickSongState.BUSY -> R.string.search_state_busy
    FfiPickSongState.NOT_SENT -> R.string.search_state_not_sent
}

internal fun isOnItsWay(state: FfiPickSongState): Boolean =
    state in setOf(FfiPickSongState.SENDING, FfiPickSongState.QUEUED, FfiPickSongState.ALREADY_DOWNLOADING)

@Composable
internal fun resultHeading(result: FfiPickResult): String {
    val songs = result.songs.toInt()
    val alone = result.queued == 0u
    val words = when (result.heading) {
        FfiPickHeading.NOTHING_QUEUED -> return stringResource(R.string.search_result_nothing_queued)
        FfiPickHeading.NEEDS_SOURCE ->
            if (alone) R.plurals.search_result_only_needs_source else R.plurals.search_result_needs_source
        FfiPickHeading.NOT_SENT ->
            if (alone) R.plurals.search_result_only_not_sent else R.plurals.search_result_not_sent
        FfiPickHeading.NOT_CONFIRMED ->
            if (alone) R.plurals.search_result_only_not_confirmed else R.plurals.search_result_not_confirmed
    }
    return if (alone) {
        pluralStringResource(words, songs, songs)
    } else {
        pluralStringResource(words, songs, songs, result.queued.toString())
    }
}

/** Every reason. The time to wait is left out where a screen reader would repeat it each second. */
@Composable
internal fun resultReasons(result: FfiPickResult, withWait: Boolean): String {
    val said = mutableListOf<String>()
    for (reason in result.reasons) {
        said += reasonText(reason)
        reason.wait?.takeIf { withWait }?.let { said += waitText(it.toInt()) }
    }
    return said.joinToString(" ")
}

@Composable
private fun reasonText(reason: FfiPickReason): String {
    val songs = reason.songs.toInt()
    val title = reason.title
    return when (val why = reason.why) {
        is FfiPickWhy.NotShared -> when (title) {
            null -> pluralStringResource(R.plurals.search_reason_not_shared_n, songs, songs)
            else -> stringResource(R.string.search_reason_not_shared, title)
        }
        is FfiPickWhy.Busy -> when (title) {
            null -> pluralStringResource(R.plurals.search_reason_busy_n, songs, songs)
            else -> stringResource(R.string.search_reason_busy, title)
        }
        is FfiPickWhy.MayBeOnItsWay -> when (title) {
            null -> pluralStringResource(R.plurals.search_reason_on_its_way_n, songs, songs)
            else -> stringResource(R.string.search_reason_on_its_way, title)
        }
        is FfiPickWhy.NeverArrived -> when (title) {
            null -> pluralStringResource(R.plurals.search_reason_never_arrived_n, songs, songs)
            else -> stringResource(R.string.search_reason_never_arrived, title)
        }
        is FfiPickWhy.OtherListener -> stringResource(R.string.errors_code_already_in_flight_other_user)
        is FfiPickWhy.Problem -> otherReason(title, songs, problemText(why.problem))
        is FfiPickWhy.Code -> otherReason(title, songs, failureText(why.code))
    }
}

@Composable
private fun otherReason(title: String?, songs: Int, @StringRes message: Int): String {
    val said = stringResource(message).trimEnd('.')
    return when (title) {
        null -> pluralStringResource(R.plurals.search_reason_other_n, songs, songs, said)
        else -> stringResource(R.string.search_reason_other, title, said)
    }
}

/** Why the server could not get something: in the words of Transfers, or where these are only general in those of the [code]. */
@StringRes
internal fun downloadFailure(code: String, problem: FfiTransferProblem): Int =
    codeText(code).takeIf { problem == FfiTransferProblem.DOWNLOAD_FAILED } ?: problemText(problem)

/** [downloadFailure] of an album. What Transfers says when nobody has something names a song. */
@StringRes
internal fun albumFailure(code: String, problem: FfiTransferProblem): Int =
    if (problem == FfiTransferProblem.NOT_FOUND) R.string.errors_code_search_no_results else downloadFailure(code, problem)

@StringRes
private fun failureText(code: String): Int = codeText(code) ?: R.string.errors_code_enqueue_failed

@StringRes
private fun codeText(code: String): Int? = when (code) {
    "invalid_input" -> R.string.errors_code_invalid_input
    "unknown_handle" -> R.string.errors_code_unknown_handle
    "expired_handle" -> R.string.errors_code_expired_handle
    "permission_not_granted" -> R.string.errors_code_permission_not_granted
    "folder_required" -> R.string.errors_code_folder_required
    "rate_limited" -> R.string.errors_code_rate_limited
    "backend_not_configured" -> R.string.errors_code_backend_not_configured
    "backend_unreachable" -> R.string.errors_code_backend_unreachable
    "backend_response_unreadable" -> R.string.errors_code_backend_response_unreadable
    "settings_unreadable" -> R.string.errors_code_settings_unreadable
    "search_lost" -> R.string.errors_code_search_lost
    "search_timeout" -> R.string.errors_code_search_timeout
    "search_rate_limited" -> R.string.errors_code_search_rate_limited
    "already_in_flight_other_user" -> R.string.errors_code_already_in_flight_other_user
    "already_in_flight_other_folder" -> R.string.errors_code_already_in_flight_other_folder
    "slskd_too_old" -> R.string.errors_code_slskd_too_old
    "import_target_unwritable" -> R.string.errors_code_import_target_unwritable
    "enqueue_failed" -> R.string.errors_code_enqueue_failed
    else -> null
}

@Composable
private fun waitText(seconds: Int): String = if (seconds <= 90) {
    pluralStringResource(R.plurals.search_reason_wait_seconds, seconds, seconds)
} else {
    val minutes = (seconds + 59) / 60
    pluralStringResource(R.plurals.search_reason_wait_minutes, minutes, minutes)
}

/** What a message says first, and below it. */
@Composable
internal fun noticeWords(notice: PickNotice): Pair<String, String?> = when (notice) {
    is PickNotice.Queued -> queuedWords(notice.songs)
    is PickNotice.Missing ->
        resultHeading(notice.result) to resultReasons(notice.result, withWait = false).ifEmpty { null }
}

@Composable
private fun queuedWords(done: FfiPickQueued): Pair<String, String?> {
    val queued = done.queued.toInt()
    val running = done.alreadyRunning.toInt().takeIf { it > 0 }
        ?.let { pluralStringResource(R.plurals.search_already_downloading, it, it) }
    if (queued == 0) return running.orEmpty() to null
    val message = done.album?.takeIf { queued > 1 }
        ?.let { pluralStringResource(R.plurals.search_queued_album_download, queued, queued, it) }
        ?: pluralStringResource(R.plurals.search_queued_n_download, queued, queued)
    val detail = when {
        running != null -> running
        done.services.size > 1 -> stringResource(R.string.search_sources_prefix, done.services.joinToString())
        else -> null
    }
    return message to detail
}
