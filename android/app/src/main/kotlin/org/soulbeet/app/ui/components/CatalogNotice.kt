package org.soulbeet.app.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.outlined.Refresh
import androidx.compose.material.icons.outlined.Sensors
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import org.soulbeet.app.CatalogCard
import org.soulbeet.app.R
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.screens.pickText
import org.soulbeet.core.FfiCatalogEnd
import org.soulbeet.core.FfiCatalogGap
import org.soulbeet.core.FfiCatalogWhy
import org.soulbeet.media.R as MediaR

/** The one thing to do about it. */
internal sealed interface NoticeButton {
    val onClick: () -> Unit

    data class TryAgain(val working: Boolean, override val onClick: () -> Unit) : NoticeButton

    data class OpenSettings(override val onClick: () -> Unit) : NoticeButton
}

/** Another way to go on. */
internal data class NoticeLink(
    val word: String,
    /** It asks what the button asks, so only one of them works at a time. */
    val asks: Boolean = false,
    val working: Boolean = false,
    val onClick: () -> Unit,
)

/** One card for every way a question to the catalog or to the sources ends without rows. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun NoticeCard(
    title: String,
    detail: String? = null,
    modifier: Modifier = Modifier,
    /** With it the title can take the focus. */
    focus: FocusRequester? = null,
    /** Something could not be reached. */
    isAway: Boolean = false,
    button: NoticeButton? = null,
    links: List<NoticeLink> = emptyList(),
    /** Why nothing can be asked now. */
    held: String? = null,
    color: Color = LocalSoulbeetColors.current.surfaceLow,
) {
    val colors = LocalSoulbeetColors.current
    val isBusy = (button as? NoticeButton.TryAgain)?.working == true || links.any { it.working }
    val isLocked = isBusy || held != null
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = color,
        border = BorderStroke(1.dp, colors.borderSubtle),
        modifier = modifier.fillMaxWidth(),
    ) {
        // The room above and below the word of a link belongs to its target.
        Column(Modifier.padding(start = 15.dp, top = 15.dp, end = 15.dp, bottom = if (links.isEmpty()) 15.dp else 1.dp)) {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                if (isAway) {
                    Icon(Icons.Outlined.Sensors, contentDescription = null, Modifier.size(24.dp), tint = colors.gold)
                }
                Column(Modifier.weight(1f)) {
                    Text(
                        text = title,
                        style = pickText(16, 24f, FontWeight.SemiBold),
                        color = colors.textPrimary,
                        modifier = Modifier
                            .then(if (focus != null) Modifier.focusRequester(focus).focusable() else Modifier)
                            .semantics { heading() },
                    )
                    val sentence = pickText(13, 20f)
                    detail?.let { Text(it, style = sentence, color = colors.textSecondary) }
                    held?.let { Text(it, style = sentence, color = colors.textSecondary) }
                }
            }
            button?.let { MainButton(it, isLocked, isHeld = held != null) }
            if (links.isNotEmpty()) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(24.dp),
                    modifier = Modifier.padding(top = 2.dp),
                ) {
                    links.forEach { Link(it, isLocked) }
                }
            }
        }
    }
}

@Composable
private fun MainButton(button: NoticeButton, isLocked: Boolean, isHeld: Boolean) {
    val colors = LocalSoulbeetColors.current
    val isWorking = (button as? NoticeButton.TryAgain)?.working == true
    val isWaiting = isLocked && !isWorking && button is NoticeButton.TryAgain
    val busy = stringResource(R.string.android_common_loading)
    Button(
        // It keeps the focus while it waits.
        onClick = { if (!isLocked || button is NoticeButton.OpenSettings) button.onClick() },
        shape = SoulbeetShapes.full,
        colors = ButtonDefaults.buttonColors(containerColor = colors.leafSolid, contentColor = colors.leafInk),
        contentPadding = PaddingValues(horizontal = 20.dp),
        modifier = Modifier
            .padding(top = 14.dp)
            .heightIn(min = 48.dp)
            .alpha(if (isHeld) 0.5f else 1f)
            .semantics {
                if (isWorking) stateDescription = busy
                if (isHeld || isWaiting) disabled()
            },
    ) {
        if (button is NoticeButton.TryAgain) {
            Box(Modifier.size(18.dp), contentAlignment = Alignment.Center) {
                if (isWorking) {
                    CircularProgressIndicator(Modifier.size(16.dp), colors.leafInk, strokeWidth = 2.dp)
                } else {
                    Icon(Icons.Outlined.Refresh, contentDescription = null, Modifier.size(18.dp))
                }
            }
            Box(Modifier.width(8.dp))
        }
        Text(
            text = stringResource(if (button is NoticeButton.TryAgain) R.string.downloads_try_again else R.string.search_open_settings),
            style = pickText(15, 20f, FontWeight.SemiBold),
        )
    }
}

@Composable
private fun Link(link: NoticeLink, isLocked: Boolean) {
    val colors = LocalSoulbeetColors.current
    val busy = stringResource(R.string.android_common_loading)
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(
            contentAlignment = Alignment.CenterStart,
            modifier = Modifier
                .clip(SoulbeetShapes.sm)
                .clickable(role = Role.Button) { if (!(link.asks && isLocked)) link.onClick() }
                .heightIn(min = 48.dp)
                .semantics(mergeDescendants = true) {
                    if (link.working) stateDescription = busy else if (link.asks && isLocked) disabled()
                },
        ) {
            Text(link.word, style = pickText(15, 20f, FontWeight.SemiBold), color = colors.leafText)
        }
        if (link.working) {
            // In the gap to the next word, which stays where it is.
            Box(Modifier.size(0.dp).wrapContentSize(Alignment.CenterStart, unbounded = true)) {
                CircularProgressIndicator(Modifier.padding(start = 4.dp).size(16.dp), colors.leafText, strokeWidth = 2.dp)
            }
        }
    }
}

/** Below the rows, when a part of the page could not be asked for. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun MissedLine(words: String, isWorking: Boolean, onTryAgain: () -> Unit, onTrySources: () -> Unit) {
    FlowRow(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
        Text(
            text = words,
            style = pickText(14, 20f, FontWeight.Medium),
            color = LocalSoulbeetColors.current.textSecondary,
            modifier = Modifier.align(Alignment.CenterVertically),
        )
        val again = NoticeLink(
            word = stringResource(R.string.downloads_try_again),
            asks = true,
            working = isWorking,
            onClick = onTryAgain,
        )
        Link(again, isLocked = isWorking)
        Link(NoticeLink(stringResource(R.string.search_try_sources), onClick = onTrySources), isLocked = false)
    }
}

@Composable
internal fun gapWords(gap: FfiCatalogGap): String = stringResource(
    when (gap) {
        FfiCatalogGap.TRACKS -> R.string.search_gap_tracks
        FfiCatalogGap.ALBUMS -> R.string.search_gap_albums
        FfiCatalogGap.ARTISTS -> R.string.search_gap_artists
        FfiCatalogGap.TRACKS_ALBUMS -> R.string.search_gap_tracks_albums
        FfiCatalogGap.TRACKS_ARTISTS -> R.string.search_gap_tracks_artists
        FfiCatalogGap.ALBUMS_ARTISTS -> R.string.search_gap_albums_artists
    },
)

/** The title of the card, and the sentence under it. */
@Composable
internal fun catalogWords(end: FfiCatalogEnd, tab: SearchFilter): Pair<String, String?> = when (end.why) {
    FfiCatalogWhy.TIMED_OUT ->
        stringResource(R.string.search_catalog_too_long) to stringResource(R.string.search_catalog_retry_or_other, end.words)
    FfiCatalogWhy.FAILED ->
        stringResource(R.string.search_catalog_failed) to stringResource(R.string.search_catalog_retry_or_other, end.words)
    FfiCatalogWhy.SIGNED_OUT -> stringResource(R.string.errors_session_expired) to null
    FfiCatalogWhy.NOT_CONNECTED ->
        stringResource(MediaR.string.player_failed_no_server) to stringResource(R.string.search_catalog_connect)
    FfiCatalogWhy.NOT_THERE ->
        stringResource(R.string.search_catalog_not_there) to stringResource(R.string.search_catalog_not_there_detail, end.words)
    FfiCatalogWhy.NOTHING ->
        stringResource(R.string.search_catalog_none) to stringResource(R.string.search_catalog_none_detail, end.words)
    FfiCatalogWhy.ALL_OWNED -> stringResource(R.string.search_catalog_owned) to
        if (end.offersAll) null else stringResource(R.string.search_catalog_owned_detail, end.words)
    FfiCatalogWhy.OTHER_TAB -> {
        val title = when (tab) {
            SearchFilter.TRACKS -> R.string.search_catalog_none_tracks
            SearchFilter.ALBUMS -> R.string.search_catalog_none_albums
            SearchFilter.ARTISTS -> R.string.search_catalog_none_artists
            SearchFilter.ALL -> R.string.search_catalog_none
        }
        stringResource(title) to stringResource(R.string.search_catalog_other_tab, end.words)
    }
}

/** What a screen reader hears of it. */
private fun says(words: Pair<String, String?>): String = words.second?.let { "${words.first}. $it" } ?: words.first

/** Something could not be reached, and asking it again may help. */
internal val FfiCatalogWhy.canRetry: Boolean
    get() = this == FfiCatalogWhy.TIMED_OUT || this == FfiCatalogWhy.FAILED

/** The server has to be connected first. */
private val FfiCatalogWhy.needsServer: Boolean
    get() = this == FfiCatalogWhy.SIGNED_OUT || this == FfiCatalogWhy.NOT_CONNECTED

/** What was pressed in Search about the catalog: a button of the card, or a line below the rows. */
internal enum class CatalogPress { TRY_AGAIN, MUSICBRAINZ, DEFAULT, SHOW_ALL, MISSED_LINE, MUSICBRAINZ_LINE }

/** Whether the card has the button for [press]. */
internal fun CatalogCard.offers(press: CatalogPress): Boolean = when (press) {
    CatalogPress.TRY_AGAIN -> end.why.canRetry
    CatalogPress.MUSICBRAINZ -> end.offersMusicbrainz
    CatalogPress.DEFAULT -> offersDefault
    CatalogPress.SHOW_ALL -> end.offersAll
    CatalogPress.MISSED_LINE, CatalogPress.MUSICBRAINZ_LINE -> false
}

private val CatalogCard.offersDefault: Boolean
    get() = end.wasMusicbrainz && !end.why.canRetry && !end.why.needsServer && !end.offersAll

/** What the card of Search can do. */
class CatalogNoticeActions(
    val onTryAgain: () -> Unit,
    val onMusicBrainz: () -> Unit,
    /** Asks the usual catalog again after MusicBrainz alone was asked. */
    val onDefault: () -> Unit,
    /** Opens Sources with the words, without searching. */
    val onTrySources: () -> Unit,
    val onSettings: () -> Unit,
    val onShowAll: () -> Unit,
)

/** Stands where the catalog's rows would, below what the library has. */
@Composable
internal fun CatalogNotice(
    card: CatalogCard,
    tab: SearchFilter,
    actions: CatalogNoticeActions,
    focus: FocusRequester,
    modifier: Modifier = Modifier,
) {
    val end = card.end
    val (title, detail) = catalogWords(end, tab)
    val button = when {
        end.why.needsServer -> NoticeButton.OpenSettings(actions.onSettings)
        end.why.canRetry -> NoticeButton.TryAgain(card.asking && !card.askingMusicBrainz, actions.onTryAgain)
        else -> null
    }
    val musicBrainz = stringResource(R.string.search_musicbrainz)
    val links = listOfNotNull(
        NoticeLink(musicBrainz, asks = true, working = card.askingMusicBrainz, onClick = actions.onMusicBrainz)
            .takeIf { end.offersMusicbrainz },
        NoticeLink(stringResource(R.string.search_catalog_show_all), onClick = actions.onShowAll).takeIf { end.offersAll },
        NoticeLink(stringResource(R.string.search_desktop_return_default), asks = true, onClick = actions.onDefault)
            .takeIf { card.offersDefault },
        NoticeLink(stringResource(R.string.search_try_sources), onClick = actions.onTrySources)
            .takeUnless { end.why.needsServer || end.why == FfiCatalogWhy.OTHER_TAB },
    )
    NoticeCard(title, detail, modifier, focus, isAway = button != null, button = button, links = links)
}

/** The same for an album or artist of the catalog that did not open. */
@Composable
internal fun CatalogPageNotice(
    miss: FfiCatalogEnd,
    /** It is asked for again, and this stays until the answer is there. */
    asking: Boolean,
    onTryAgain: () -> Unit,
    onSettings: () -> Unit,
    modifier: Modifier = Modifier,
    /** For an edition that is gone while the album may still be there. */
    onOtherEditions: (() -> Unit)? = null,
) {
    val (title, words) = catalogWords(miss, SearchFilter.ALL)
    val detail = if (miss.why.canRetry) stringResource(R.string.search_catalog_retry, miss.words) else words
    Box(modifier) {
        NoticeCard(
            title = title,
            detail = detail,
            isAway = miss.why != FfiCatalogWhy.NOT_THERE,
            button = when {
                miss.why.needsServer -> NoticeButton.OpenSettings(onSettings)
                miss.why.canRetry -> NoticeButton.TryAgain(asking, onTryAgain)
                else -> null
            },
            links = listOfNotNull(
                onOtherEditions?.takeIf { miss.why == FfiCatalogWhy.NOT_THERE }
                    ?.let { NoticeLink(stringResource(R.string.search_other_editions), onClick = it) },
            ),
            color = LocalSoulbeetColors.current.surface,
        )
        SpokenEnd(says(title to detail).takeUnless { asking })
    }
}

/** How a search ended, for [SpokenEnd]. Null while the listener still waits for it. */
@Composable
internal fun catalogSpoken(isWaiting: Boolean, end: FfiCatalogEnd?, gap: FfiCatalogGap?, found: Int, tab: SearchFilter): String? = when {
    isWaiting -> null
    end != null -> says(catalogWords(end, tab))
    else -> {
        val matches = pluralStringResource(R.plurals.search_catalog_matches, found, found)
        listOfNotNull(stringResource(R.string.search_catalog_heading), matches, gap?.let { gapWords(it) }).joinToString(". ")
    }
}

/**
 * The first words about an answer stay as long as [question] does. A song that comes into the
 * library changes the rows below them, which is no news.
 */
@Composable
internal fun saidOnce(question: Any, words: String?): String? {
    val said = remember(question) { arrayOfNulls<String>(1) }
    if (said[0] == null) said[0] = words
    return said[0]
}

/**
 * Says once what [words] are. It is always there, since a reader hears only what changes, and empty
 * while something is asked, so that the same words are heard again.
 */
@Composable
internal fun SpokenEnd(words: String?) {
    Box(
        Modifier.size(1.dp).semantics {
            liveRegion = LiveRegionMode.Polite
            contentDescription = words.orEmpty()
        },
    )
}
