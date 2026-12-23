package org.soulbeet.app.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.soulbeet.app.CatalogEnd
import org.soulbeet.app.CatalogTrouble
import org.soulbeet.app.CatalogWhy
import org.soulbeet.app.R
import org.soulbeet.app.SearchFilter
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.screens.pickText
import org.soulbeet.core.FfiCatalogOutcome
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
    detail: String,
    modifier: Modifier = Modifier,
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
                        modifier = Modifier.semantics { heading() },
                    )
                    val sentence = pickText(13, 20f)
                    Text(detail, style = sentence, color = colors.textSecondary, maxLines = 3, overflow = TextOverflow.Ellipsis)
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
                if (isHeld) disabled()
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
            text = stringResource(if (button is NoticeButton.TryAgain) R.string.downloads_try_again else MediaR.string.search_open_settings),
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
                .semantics(mergeDescendants = true) { if (link.working) stateDescription = busy },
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

/** Title and sentence of the card, and what a screen reader hears. */
@Composable
internal fun catalogWords(why: CatalogWhy, tab: SearchFilter, query: String): Pair<String, String> = when (why) {
    is CatalogWhy.Missed -> when (why.trouble) {
        CatalogTrouble.TIMED_OUT ->
            stringResource(R.string.search_catalog_too_long) to stringResource(R.string.search_catalog_retry_or_other, query)
        CatalogTrouble.FAILED, CatalogTrouble.OFFLINE ->
            stringResource(R.string.search_catalog_failed) to stringResource(R.string.search_catalog_retry_or_other, query)
        CatalogTrouble.NOT_CONNECTED ->
            stringResource(MediaR.string.player_failed_no_server) to stringResource(R.string.search_catalog_connect)
        CatalogTrouble.NOT_THERE ->
            stringResource(R.string.search_catalog_not_there) to stringResource(R.string.search_catalog_not_there_detail, query)
    }
    is CatalogWhy.Empty -> when (why.outcome) {
        FfiCatalogOutcome.ALL_OWNED ->
            stringResource(R.string.search_catalog_owned) to stringResource(R.string.search_catalog_owned_detail, query)
        FfiCatalogOutcome.OTHER_TAB -> {
            val title = when (tab) {
                SearchFilter.TRACKS -> R.string.search_catalog_none_tracks
                SearchFilter.ALBUMS -> R.string.search_catalog_none_albums
                SearchFilter.ARTISTS -> R.string.search_catalog_none_artists
                SearchFilter.ALL -> R.string.search_catalog_none
            }
            stringResource(title) to stringResource(R.string.search_catalog_other_tab, query)
        }
        else -> stringResource(R.string.search_catalog_none) to stringResource(R.string.search_catalog_none_detail, query)
    }
}

/** What the card of Search can do. */
class CatalogNoticeActions(
    val onTryAgain: () -> Unit,
    val onMusicBrainz: () -> Unit,
    /** Asks the usual catalog again after MusicBrainz alone was asked. */
    val onDefault: () -> Unit,
    /** Opens Direct search with the words, without searching. */
    val onChooseSource: () -> Unit,
    val onSettings: () -> Unit,
    val onShowAll: () -> Unit,
)

/** Stands where the catalog's rows would, below what the library has. */
@Composable
internal fun CatalogNotice(end: CatalogEnd, tab: SearchFilter, query: String, actions: CatalogNoticeActions, modifier: Modifier = Modifier) {
    val (title, detail) = catalogWords(end.why, tab, query)
    val choose = NoticeLink(stringResource(R.string.search_choose_a_source), onClick = actions.onChooseSource)
    var button: NoticeButton? = null
    val links = when (val why = end.why) {
        is CatalogWhy.Missed -> if (why.trouble == CatalogTrouble.NOT_CONNECTED) {
            button = NoticeButton.OpenSettings(actions.onSettings)
            emptyList()
        } else {
            button = NoticeButton.TryAgain(end.asking && !end.askingMusicBrainz, actions.onTryAgain)
            val musicBrainz = stringResource(R.string.search_musicbrainz)
            listOfNotNull(
                NoticeLink(musicBrainz, asks = true, working = end.askingMusicBrainz, onClick = actions.onMusicBrainz)
                    .takeIf { end.offersMusicBrainz },
                choose,
            )
        }
        is CatalogWhy.Empty -> if (why.outcome == FfiCatalogOutcome.OTHER_TAB) {
            listOf(NoticeLink(stringResource(R.string.search_catalog_show_all), onClick = actions.onShowAll))
        } else {
            val back = stringResource(R.string.search_desktop_return_default)
            listOfNotNull(NoticeLink(back, asks = true, onClick = actions.onDefault).takeIf { end.wasMusicBrainz }, choose)
        }
    }
    NoticeCard(title, detail, modifier, isAway = end.why is CatalogWhy.Missed, button = button, links = links)
}

/** The same for an album or artist of the catalog that did not open. */
@Composable
internal fun CatalogPageNotice(
    trouble: CatalogTrouble,
    name: String,
    /** It is asked for again, and this stays until the answer is there. */
    asking: Boolean,
    onTryAgain: () -> Unit,
    onSettings: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val (title, words) = catalogWords(CatalogWhy.Missed(trouble), SearchFilter.ALL, name)
    val hasOwnWords = trouble == CatalogTrouble.NOT_THERE || trouble == CatalogTrouble.NOT_CONNECTED
    val detail = if (hasOwnWords) words else stringResource(R.string.search_catalog_retry, name)
    Box(modifier) {
        NoticeCard(
            title = title,
            detail = detail,
            isAway = trouble != CatalogTrouble.NOT_THERE,
            button = when (trouble) {
                CatalogTrouble.NOT_THERE -> null
                CatalogTrouble.NOT_CONNECTED -> NoticeButton.OpenSettings(onSettings)
                else -> NoticeButton.TryAgain(asking, onTryAgain)
            },
            color = LocalSoulbeetColors.current.surface,
        )
        SpokenEnd("$title. $detail".takeUnless { asking })
    }
}

/** How a search ended, for [SpokenEnd]. Null while the listener still waits for it. */
@Composable
internal fun catalogSpoken(isWaiting: Boolean, end: CatalogEnd?, found: Int, tab: SearchFilter, query: String): String? = when {
    isWaiting -> null
    end != null -> catalogWords(end.why, tab, query).let { (title, detail) -> "$title. $detail" }
    else -> {
        val matches = pluralStringResource(R.plurals.search_catalog_matches, found, found)
        "${stringResource(R.string.search_catalog_heading)}. $matches"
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
