package org.soulbeet.app.ui.screens

import android.content.res.Resources
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.error
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.R
import org.soulbeet.app.data.ImportBlocker
import org.soulbeet.app.data.ImportFailure
import org.soulbeet.app.data.ImportRefusal
import org.soulbeet.app.data.PlaylistImportEnd
import org.soulbeet.app.data.PlaylistImportResultUi
import org.soulbeet.app.data.PlaylistReviewUi
import org.soulbeet.app.data.RefusedSongUi
import org.soulbeet.app.data.ReviewStage
import org.soulbeet.app.data.ReviewTotals
import org.soulbeet.app.data.ShareCaptureController
import org.soulbeet.app.data.ShareCaptureUiState
import org.soulbeet.app.data.SharePreviewTrackUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ChangingWords

/** What a listener can do in a playlist import. */
data class PlaylistImportActions(
    val editLink: () -> Unit = {},
    val changeLink: (String) -> Unit = {},
    val readLink: () -> Unit = {},
    val rename: (String) -> Unit = {},
    val toggle: (Int) -> Unit = {},
    val toggleAll: () -> Unit = {},
    val import: () -> Unit = {},
    val checkAgain: () -> Unit = {},
    val openRefused: () -> Unit = {},
    val backToResult: () -> Unit = {},
    val retry: () -> Unit = {},
    val viewActivity: () -> Unit = {},
)

/** What a notice says of an import that ended after its sheet was closed. */
internal fun PlaylistImportEnd.notice(resources: Resources): String = answer.fold(
    onSuccess = { done ->
        if (done.refused > 0) {
            resources.getQuantityString(
                R.plurals.playlists_review_toast_refused,
                done.refused,
                done.refused,
                done.playlistName,
            )
        } else {
            resources.getString(
                R.string.library_imported_playlist_toast,
                done.playlistName,
                done.alreadyInLibrary.toString(),
                (done.queuedForDownload + done.alreadyRunning).toString(),
            )
        }
    },
    onFailure = {
        val text = when (ImportFailure.of(it)) {
            ImportFailure.NO_ANSWER -> R.string.playlists_review_toast_unknown
            else -> R.string.playlists_review_toast_failed
        }
        resources.getString(text, playlistName)
    },
)

private val Side = 20.dp

/**
 * The link, the review of its songs, then what became of them. The link takes the height it needs,
 * all that follows has the whole sheet, so nothing in it moves.
 */
@Composable
internal fun ColumnScope.PlaylistImportContent(
    state: ShareCaptureUiState,
    actions: PlaylistImportActions,
    onClose: () -> Unit,
) {
    val review = state.review
    val title = if (state.isImport) R.string.playlists_import_title else R.string.android_share_send_to
    BoxWithConstraints(Modifier.weight(1f, fill = !state.isEditingLink)) {
        val wide = maxWidth - Side * 2 >= 300.dp
        Column(Modifier.fillMaxWidth()) {
            Head(
                title = review?.result?.playlistName ?: stringResource(title),
                source = if (state.isEditingLink) null else sourceLine(state),
                onBack = when {
                    state.isResolving -> actions.editLink
                    review?.stage == ReviewStage.CHOOSING && !review.locked -> actions.editLink
                    review?.stage == ReviewStage.REFUSED -> actions.backToResult
                    else -> null
                },
                onClose = onClose,
            )
            LazyColumn(
                modifier = Modifier.weight(1f, fill = !state.isEditingLink),
                contentPadding = PaddingValues(start = Side, end = Side, top = if (state.isEditingLink) 16.dp else 0.dp, bottom = 16.dp),
            ) {
                when {
                    state.isEditingLink -> item { LinkField(state, actions) }
                    review == null -> greyRows()
                    review.stage == ReviewStage.RESULT -> item { ResultView(review, actions) }
                    review.stage == ReviewStage.REFUSED || review.stage == ReviewStage.RETRYING ->
                        refusedSongs(review, actions, wide)
                    else -> songs(review, actions, wide)
                }
            }
            if (state.isEditingLink) {
                FootRoom(Modifier.padding(horizontal = Side))
            } else {
                HorizontalDivider(color = LocalSoulbeetColors.current.borderSubtle)
                Column(Modifier.padding(horizontal = Side).then(FootPadding)) {
                    when {
                        review == null -> ImportFoot(null, actions)
                        review.stage == ReviewStage.RESULT -> ResultFoot(actions, onClose)
                        review.stage == ReviewStage.CHOOSING || review.stage == ReviewStage.IMPORTING ->
                            ImportFoot(review, actions)
                        review.result?.canRetry == true -> RetryFoot(review, actions)
                        else -> ResultFoot(actions, onClose)
                    }
                }
            }
        }
    }
}

private val FootPadding = Modifier.padding(top = 12.dp, bottom = 20.dp)

/** As high as the foot of a review, so that a second tap on a button above it never lands on Import. */
@Composable
internal fun FootRoom(modifier: Modifier = Modifier) {
    Column(modifier.padding(top = 1.dp).then(FootPadding).alpha(0f).clearAndSetSemantics {}) {
        ImportFoot(null, PlaylistImportActions())
    }
}

@Composable
private fun sourceLine(state: ShareCaptureUiState): String {
    val collection = state.review?.collection ?: return state.rawText
    val count = collection.tracks.size
    val songs = if (collection.truncatedNote == null) {
        pluralStringResource(R.plurals.playlists_review_songs, count, count)
    } else {
        pluralStringResource(R.plurals.playlists_review_first_songs, count, count)
    }
    return "${ShareCaptureController.friendlyPlatformLabel(collection.platform)} · $songs"
}

@Composable
private fun Head(title: String, source: String?, onBack: (() -> Unit)?, onClose: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val sourceStyle = type.bodySm.copy(fontFeatureSettings = "tnum")
    Box(Modifier.padding(horizontal = Side)) {
        Column(Modifier.fillMaxWidth().padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(
                text = title,
                style = type.titleMd,
                color = colors.textPrimary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(end = CloseSize).semantics { heading() },
            )
            if (source != null) {
                val above = with(LocalDensity.current) { 16.dp + type.titleMd.lineHeight.toDp() }
                val down = (CloseSize - above).coerceAtLeast(0.dp)
                // As high as the target of Back, so that no song scrolls under it.
                Row(Modifier.heightIn(min = down + 48.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(
                        text = source,
                        style = sourceStyle,
                        color = colors.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f),
                    )
                    if (onBack != null) BackWord(onBack, down)
                }
            }
        }
        // The cross, not its target, ends where the rows do.
        IconButton(onClick = onClose, modifier = Modifier.align(Alignment.TopEnd).offset(x = 17.dp).size(CloseSize)) {
            Icon(
                imageVector = Icons.Filled.Close,
                contentDescription = stringResource(R.string.android_common_close),
                tint = colors.textSecondary,
            )
        }
    }
}

private val CloseSize = 48.dp

/** One step back, a word on the line it stands in. Its target starts [down] below that line's top, under Close. */
@Composable
private fun BackWord(onClick: () -> Unit, down: Dp) {
    Box(
        modifier = Modifier
            .layout { measurable, constraints ->
                val target = measurable.measure(constraints.copy(minWidth = 48.dp.roundToPx(), minHeight = 48.dp.roundToPx(), maxHeight = Constraints.Infinity))
                layout(target.width, 0) { target.place(0, down.roundToPx()) }
            }
            .clickable(role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.TopEnd,
    ) {
        Text(
            text = stringResource(R.string.modal_back),
            style = buttonText().copy(fontSize = 13.sp, lineHeight = 18.sp),
            color = LocalSoulbeetColors.current.textSecondary,
            modifier = Modifier.offset(y = -down),
        )
    }
}

@Composable
private fun Field(
    value: String,
    label: String,
    onChange: (String) -> Unit,
    enabled: Boolean = true,
    placeholder: String = "",
    error: String? = null,
    keyboard: KeyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
    onGo: (() -> Unit)? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Text(label, style = type.bodySm, color = colors.textSecondary, modifier = Modifier.clearAndSetSemantics {})
    Spacer(Modifier.height(4.dp))
    BasicTextField(
        value = value,
        onValueChange = onChange,
        enabled = enabled,
        singleLine = true,
        textStyle = type.body.copy(
            color = if (enabled) colors.textPrimary else colors.textSecondary,
            fontWeight = FontWeight.Normal,
        ),
        cursorBrush = SolidColor(colors.leafSolid),
        keyboardOptions = keyboard,
        keyboardActions = KeyboardActions(onGo = { onGo?.invoke() }),
        modifier = Modifier
            .fillMaxWidth()
            .semantics {
                contentDescription = label
                if (error != null) error(error)
            },
        decorationBox = { text ->
            Box(
                modifier = Modifier
                    .height(48.dp)
                    .clip(RoundedCornerShape(8.dp))
                    .background(colors.sunken)
                    .border(
                        1.dp,
                        if (error != null) colors.crimsonText else colors.borderDefault,
                        RoundedCornerShape(8.dp),
                    )
                    .padding(horizontal = 14.dp),
                contentAlignment = Alignment.CenterStart,
            ) {
                if (value.isEmpty()) {
                    Text(placeholder, style = type.body, fontWeight = FontWeight.Normal, color = colors.textMuted, maxLines = 1)
                }
                text()
            }
        },
    )
}

@Composable
private fun LinkField(state: ShareCaptureUiState, actions: PlaylistImportActions) {
    val colors = LocalSoulbeetColors.current
    val wrong = state.linkFailure?.takeIf { it.isLinkWrong }?.let { linkFailureLine(it) }
    Column {
        Field(
            value = state.rawText,
            label = stringResource(R.string.playlists_url_label),
            onChange = actions.changeLink,
            placeholder = stringResource(R.string.playlists_url_placeholder),
            error = wrong,
            keyboard = KeyboardOptions(
                autoCorrectEnabled = false,
                keyboardType = KeyboardType.Uri,
                imeAction = ImeAction.Go,
            ),
            onGo = actions.readLink,
        )
        Spacer(Modifier.height(12.dp))
        val hint = stringResource(R.string.playlists_public_only_hint)
        val failure = state.linkFailure?.let { linkFailureLine(it) }
        SteadyLine(
            text = failure ?: hint,
            color = if (failure == null) colors.textMuted else colors.crimsonText,
            all = listOf(hint) + ImportFailure.entries.map { linkFailureLine(it) },
        )
        Spacer(Modifier.height(16.dp))
        val again = stringResource(R.string.android_common_try_again)
        val preview = stringResource(R.string.playlists_preview_btn)
        MainButton(
            text = if (state.linkFailure?.isLinkWrong == false) again else preview,
            onClick = actions.readLink,
            enabled = state.rawText.isNotBlank(),
            others = listOf(again, preview),
            wide = false,
        )
    }
}

/** Why a link could not be read. */
@Composable
internal fun linkFailureLine(failure: ImportFailure): String = stringResource(
    when {
        failure.isLinkWrong -> R.string.playlists_review_link_unusable
        failure == ImportFailure.SERVICE_AWAY -> R.string.playlists_review_link_away
        failure == ImportFailure.NO_ANSWER -> R.string.errors_server_unreachable
        else -> R.string.errors_try_again
    },
)

private fun LazyListScope.greyRows() {
    item {
        val label = stringResource(R.string.playlists_checking_library)
        Column(Modifier.clearAndSetSemantics { contentDescription = label }) {
            Field(value = "", label = stringResource(R.string.playlists_name_label), onChange = {}, enabled = false)
            Spacer(Modifier.height(8.dp))
            Box(Modifier.height(48.dp), contentAlignment = Alignment.CenterStart) { Bone(88.dp, 12.dp) }
            HorizontalDivider(color = LocalSoulbeetColors.current.borderSubtle)
        }
    }
    val widths = listOf(150.dp, 196.dp, 124.dp, 172.dp, 138.dp)
    items(widths) { width ->
        Row(
            modifier = Modifier.height(56.dp).clearAndSetSemantics {},
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Bone(20.dp, 20.dp)
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Bone(width, 12.dp)
                Bone(92.dp, 10.dp)
            }
        }
    }
}

@Composable
private fun Bone(width: Dp, height: Dp) {
    Box(
        Modifier
            .size(width, height)
            .clip(RoundedCornerShape(4.dp))
            .background(LocalSoulbeetColors.current.surfaceHighest),
    )
}

private fun LazyListScope.songs(review: PlaylistReviewUi, actions: PlaylistImportActions, wide: Boolean) {
    item(key = "name") {
        val taken = stringResource(R.string.playlists_review_name_taken)
        val blank = stringResource(R.string.playlists_enter_name)
        Column {
            Field(
                value = review.name,
                label = stringResource(R.string.playlists_name_label),
                onChange = actions.rename,
                enabled = !review.locked,
                placeholder = stringResource(R.string.playlists_name_placeholder),
                error = when (review.blocker) {
                    ImportBlocker.NAME -> blank
                    ImportBlocker.NAME_TAKEN -> taken
                    else -> null
                },
            )
            CountRow(review.chosen.size, review.locked, actions.toggleAll)
        }
    }
    itemsIndexed(review.collection.tracks, key = { _, track -> track.index }) { nth, track ->
        SongRow(
            track = track,
            wide = wide,
            ticked = track.index in review.chosen,
            locked = review.locked,
            state = stateOf(track),
            note = if (track.matchStatus == "fuzzy" && !track.lookupFailed) {
                stringResource(R.string.playlists_review_match_note, track.matchedLabel ?: "?")
            } else {
                null
            },
            last = nth == review.collection.tracks.lastIndex,
            onToggle = { actions.toggle(track.index) },
        )
    }
}

/** How a song's row reads: what importing does with it. */
@Composable
private fun stateOf(track: SharePreviewTrackUi): Pair<String, Color> {
    val colors = LocalSoulbeetColors.current
    return when {
        track.lookupFailed -> stringResource(R.string.playlists_review_state_unchecked) to colors.gold
        track.matchStatus == "in_library" -> stringResource(R.string.playlists_review_state_library) to colors.leafText
        track.matchStatus == "fuzzy" -> stringResource(R.string.playlists_review_state_match) to colors.gold
        else -> stringResource(R.string.playlists_review_state_download) to colors.textSecondary
    }
}

/** How many are picked, and the one button that picks all or none. */
@Composable
private fun CountRow(picked: Int, locked: Boolean, onToggleAll: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val clear = stringResource(R.string.playlists_review_clear)
    val all = stringResource(R.string.playlists_review_select_all)
    Row(
        modifier = Modifier.padding(top = 8.dp).fillMaxWidth().heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            text = pluralStringResource(R.plurals.playlists_review_selected, picked, picked),
            style = type.bodySm.copy(fontSize = 14.sp, lineHeight = 20.sp, fontFeatureSettings = "tnum"),
            fontWeight = FontWeight.SemiBold,
            color = colors.textPrimary,
            modifier = Modifier.weight(1f),
        )
        QuietButton(if (picked > 0) clear else all, onToggleAll, enabled = !locked, small = true, others = listOf(clear, all))
    }
    HorizontalDivider(color = colors.borderSubtle)
}

/** One song. The whole row ticks it; without a tick it only tells. */
@Composable
private fun SongRow(
    track: SharePreviewTrackUi,
    wide: Boolean,
    ticked: Boolean?,
    locked: Boolean,
    state: Pair<String, Color>?,
    note: String?,
    last: Boolean,
    onToggle: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val word: @Composable () -> Unit = {
        state?.let { (word, color) ->
            Text(word, style = type.bodySm, fontWeight = FontWeight.Medium, color = color)
        }
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 56.dp)
            .then(
                if (ticked == null) {
                    Modifier.semantics(mergeDescendants = true) {}
                } else {
                    Modifier.toggleable(ticked, enabled = !locked, role = Role.Checkbox) { onToggle() }
                },
            )
            .padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        if (ticked != null) Tick(ticked, Modifier.alpha(if (locked) 0.45f else 1f))
        Column(Modifier.weight(1f)) {
            Text(
                text = track.title,
                style = type.body.copy(lineHeight = 20.sp),
                fontWeight = FontWeight.SemiBold,
                color = colors.textPrimary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            Text(track.artist, style = type.bodySm, color = colors.textMuted, maxLines = 2, overflow = TextOverflow.Ellipsis)
            if (!wide) word()
            if (note != null) Text(note, style = type.bodySm, color = colors.gold)
        }
        if (wide) word()
    }
    if (!last) HorizontalDivider(color = colors.borderSubtle)
}

@Composable
private fun Tick(ticked: Boolean, modifier: Modifier = Modifier) {
    val colors = LocalSoulbeetColors.current
    val shape = RoundedCornerShape(6.dp)
    Box(
        modifier = modifier
            .size(20.dp)
            .then(
                if (ticked) {
                    Modifier.background(colors.leafSolid, shape)
                } else {
                    Modifier.border(1.5.dp, colors.textMuted, shape)
                },
            ),
        contentAlignment = Alignment.Center,
    ) {
        if (ticked) {
            Icon(Icons.Filled.Check, contentDescription = null, tint = colors.leafInk, modifier = Modifier.size(16.dp))
        }
    }
}

/** Read out as soon as an import ended. */
@Composable
private fun Announced(text: String) {
    Text(
        text = text,
        style = LocalSoulbeetTypography.current.body.copy(lineHeight = 20.sp, fontFeatureSettings = "tnum"),
        fontWeight = FontWeight.SemiBold,
        color = LocalSoulbeetColors.current.textPrimary,
        modifier = Modifier.semantics {
            heading()
            liveRegion = LiveRegionMode.Polite
        },
    )
}

@Composable
private fun ResultView(review: PlaylistReviewUi, actions: PlaylistImportActions) {
    val result = review.result ?: return
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val digits = type.bodySm.copy(fontFeatureSettings = "tnum")
    Column {
        Announced(
            if (result.started == 0) {
                stringResource(R.string.playlists_review_none_started)
            } else {
                pluralStringResource(R.plurals.playlists_review_started, result.total, result.total, result.started)
            },
        )
        val facts = facts(result)
        if (facts.isNotEmpty()) {
            Text(facts, style = digits, color = colors.textSecondary, modifier = Modifier.padding(top = 4.dp))
        }
        if (result.refused > 0) {
            Column(
                Modifier
                    .padding(top = 16.dp)
                    .fillMaxWidth()
                    .background(colors.surface, RoundedCornerShape(12.dp))
                    .border(1.dp, colors.borderDefault, RoundedCornerShape(12.dp))
                    .padding(14.dp),
            ) {
                Text(
                    text = pluralStringResource(R.plurals.playlists_review_refused, result.refused, result.refused),
                    style = digits,
                    fontWeight = FontWeight.SemiBold,
                    color = colors.gold,
                )
                val hint = listOfNotNull(
                    pluralStringResource(R.plurals.playlists_review_refused_hint, result.refused)
                        .takeIf { result.refusedSongs.isNotEmpty() },
                    stringResource(R.string.playlists_review_others_continue).takeIf { result.started > 0 },
                )
                if (hint.isNotEmpty()) {
                    Text(
                        hint.joinToString(" "),
                        style = type.bodySm,
                        color = colors.textSecondary,
                        modifier = Modifier.padding(top = 4.dp),
                    )
                }
                if (result.refusedSongs.isNotEmpty()) {
                    Spacer(Modifier.height(12.dp))
                    MainButton(
                        text = pluralStringResource(R.plurals.playlists_review_open_refused, result.refused),
                        onClick = actions.openRefused,
                    )
                }
            }
        }
    }
}

@Composable
private fun facts(result: PlaylistImportResultUi): String = listOfNotNull(
    stringResource(R.string.playlists_review_fact_library, result.owned).takeIf { result.owned > 0 },
    stringResource(R.string.playlists_review_fact_queued, result.queued).takeIf { result.queued > 0 },
    stringResource(R.string.playlists_review_fact_running, result.running).takeIf { result.running > 0 },
).joinToString(" · ")

private fun LazyListScope.refusedSongs(review: PlaylistReviewUi, actions: PlaylistImportActions, wide: Boolean) {
    val result = review.result ?: return
    item(key = "refused") {
        Column {
            Announced(pluralStringResource(R.plurals.playlists_review_refused, result.refused, result.refused))
            if (review.trouble == ImportFailure.GONE) {
                Text(
                    text = stringResource(R.string.playlists_review_retry_gone),
                    style = LocalSoulbeetTypography.current.bodySm,
                    color = LocalSoulbeetColors.current.crimsonText,
                    modifier = Modifier
                        .padding(top = 4.dp)
                        .semantics { liveRegion = LiveRegionMode.Polite },
                )
            }
            if (result.canRetry) CountRow(review.again.size, review.locked, actions.toggleAll)
        }
    }
    itemsIndexed(result.refusedSongs, key = { _, song -> song.position }) { nth, song ->
        SongRow(
            track = song.track,
            wide = wide,
            ticked = (song.position in review.again).takeIf { song.canRetry },
            locked = review.locked,
            state = null,
            note = reasonOf(song),
            last = nth == result.refusedSongs.lastIndex,
            onToggle = { actions.toggle(song.position) },
        )
    }
}

@Composable
private fun reasonOf(song: RefusedSongUi): String = stringResource(
    when (song.reason) {
        ImportRefusal.DOWNLOAD_LIMIT -> R.string.playlists_review_reason_limit
        ImportRefusal.LIBRARY_CHECK -> R.string.playlists_review_reason_library
        ImportRefusal.OTHER -> R.string.playlists_review_reason_other
    },
)

@Composable
private fun totalsLine(totals: ReviewTotals): String = listOfNotNull(
    stringResource(R.string.playlists_review_total_library, totals.inLibrary).takeIf { totals.inLibrary > 0 },
    stringResource(R.string.playlists_review_total_download, totals.toDownload).takeIf { totals.toDownload > 0 },
    pluralStringResource(R.plurals.playlists_review_total_possible, totals.possible, totals.possible)
        .takeIf { totals.possible > 0 },
    stringResource(R.string.playlists_review_total_unchecked, totals.unchecked).takeIf { totals.unchecked > 0 },
).joinToString(" · ")

@Composable
private fun blockerLine(blocker: ImportBlocker): String = stringResource(
    when (blocker) {
        ImportBlocker.LIBRARY_UNCHECKED -> R.string.playlists_review_library_away
        ImportBlocker.FOLDER -> R.string.playlists_folder_missing_banner
        ImportBlocker.NAME -> R.string.playlists_enter_name
        ImportBlocker.NAME_TAKEN -> R.string.playlists_review_name_taken
        ImportBlocker.NO_SONGS -> R.string.playlists_select_one_track
    },
)

/** Looking again can help. */
private val ImportBlocker.canCheck: Boolean
    get() = this == ImportBlocker.LIBRARY_UNCHECKED || this == ImportBlocker.FOLDER

/** The totals and the one button. Null while the link is read. */
@Composable
private fun ImportFoot(review: PlaylistReviewUi?, actions: PlaylistImportActions) {
    val colors = LocalSoulbeetColors.current
    val importing = review?.stage == ReviewStage.IMPORTING
    val checking = review == null || review.checking
    val blocker = review?.blocker.takeIf { !importing && !checking }
    val again = stringResource(R.string.playlists_review_check_again)
    val noAnswer = stringResource(R.string.playlists_review_no_answer)
    val failed = stringResource(R.string.playlists_review_failed)
    val (text, color) = when {
        checking -> stringResource(R.string.playlists_checking_library) to colors.textSecondary
        blocker != null -> blockerLine(blocker) to colors.gold
        review?.trouble == ImportFailure.NO_ANSWER -> noAnswer to colors.crimsonText
        review?.trouble != null -> failed to colors.crimsonText
        else -> totalsLine(review?.totals ?: ReviewTotals()) to colors.textSecondary
    }
    SteadyLine(
        text = text,
        color = color,
        all = ImportBlocker.entries.map { if (it.canCheck) "${blockerLine(it)} $again" else blockerLine(it) } + noAnswer + failed,
        action = again.takeIf { blocker?.canCheck == true },
        onClick = actions.checkAgain,
    )
    Spacer(Modifier.height(8.dp))
    val picked = review?.chosen?.size ?: 0
    MainButton(
        text = when {
            importing -> stringResource(R.string.playlists_importing)
            review?.trouble == ImportFailure.NO_ANSWER -> again
            picked == 0 -> stringResource(R.string.playlists_review_import_none)
            else -> pluralStringResource(R.plurals.playlists_review_import, picked, picked)
        },
        onClick = actions.import,
        enabled = !importing && !checking && blocker == null,
        busy = importing,
    )
}

@Composable
private fun RetryFoot(review: PlaylistReviewUi, actions: PlaylistImportActions) {
    val colors = LocalSoulbeetColors.current
    val retrying = review.stage == ReviewStage.RETRYING
    val note = stringResource(R.string.playlists_review_retry_note)
    val failed = stringResource(R.string.playlists_review_retry_failed)
    SteadyLine(
        text = if (review.trouble == null) note else failed,
        color = if (review.trouble == null) colors.textSecondary else colors.crimsonText,
        all = listOf(note, failed),
    )
    Spacer(Modifier.height(8.dp))
    val picked = review.again.size
    MainButton(
        text = when {
            retrying -> stringResource(R.string.playlists_review_retrying)
            picked == 0 -> stringResource(R.string.playlists_review_retry_none)
            else -> pluralStringResource(R.plurals.playlists_review_retry, picked, picked)
        },
        onClick = actions.retry,
        enabled = !retrying && picked > 0,
        busy = retrying,
    )
}

@Composable
private fun ResultFoot(actions: PlaylistImportActions, onClose: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        QuietButton(stringResource(R.string.android_common_done), onClose)
        SecondButton(stringResource(R.string.playlists_view_activity), actions.viewActivity)
    }
}

@Composable
private fun buttonText(): TextStyle = LocalSoulbeetTypography.current.body.copy(
    fontWeight = FontWeight.SemiBold,
    lineHeight = 20.sp,
    fontFeatureSettings = "tnum",
)

/** Fills its line unless it is not [wide]: then it is as wide as the longest of [others]. */
@Composable
internal fun MainButton(
    text: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
    busy: Boolean = false,
    others: List<String> = emptyList(),
    wide: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    val solid = enabled || busy
    Box(
        modifier = Modifier
            .then(if (wide) Modifier.fillMaxWidth() else Modifier)
            .heightIn(min = 48.dp)
            .clip(SoulbeetShapes.full)
            .background(if (solid) colors.leafSolid else colors.surfaceHighest)
            .clickable(enabled = solid, role = Role.Button) { if (!busy) onClick() }
            .padding(horizontal = if (wide) 16.dp else 20.dp),
        contentAlignment = Alignment.Center,
    ) {
        CompositionLocalProvider(LocalContentColor provides if (solid) colors.leafInk else colors.textMuted) {
            ChangingWords(others, text, working = text.takeIf { busy }, style = buttonText())
        }
    }
}

@Composable
internal fun SecondButton(text: String, onClick: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Box(
        modifier = Modifier
            .heightIn(min = 48.dp)
            .clip(SoulbeetShapes.full)
            .background(colors.surfaceHighest)
            .border(1.dp, colors.borderDefault, SoulbeetShapes.full)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 20.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(text, style = buttonText(), color = colors.textPrimary)
    }
}

/** A word that acts, 48 high, as wide as the longest of [others]. */
@Composable
private fun QuietButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    small: Boolean = false,
    others: List<String> = emptyList(),
) {
    val style = if (small) buttonText().copy(fontSize = 13.sp, lineHeight = 18.sp) else buttonText()
    Box(
        modifier = modifier
            .heightIn(min = 48.dp)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .alpha(if (enabled) 1f else 0.45f),
        contentAlignment = Alignment.CenterEnd,
    ) {
        CompositionLocalProvider(LocalContentColor provides LocalSoulbeetColors.current.textSecondary) {
            ChangingWords(others, text, style = style, contentAlignment = Alignment.CenterEnd)
        }
    }
}

/** One line above a button, as high as the longest of [all], so that no change moves the list. */
@Composable
private fun SteadyLine(
    text: String,
    color: Color,
    all: List<String>,
    action: String? = null,
    onClick: () -> Unit = {},
) {
    val colors = LocalSoulbeetColors.current
    val style = LocalSoulbeetTypography.current.bodySm.copy(fontFeatureSettings = "tnum")
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .then(if (action != null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier),
        contentAlignment = Alignment.CenterStart,
    ) {
        all.distinct().forEach { Text(it, style = style, modifier = Modifier.alpha(0f).clearAndSetSemantics {}) }
        Text(
            text = buildAnnotatedString {
                append(text)
                if (action != null) {
                    append(" ")
                    withStyle(
                        SpanStyle(
                            color = colors.textPrimary,
                            fontWeight = FontWeight.SemiBold,
                            textDecoration = TextDecoration.Underline,
                        ),
                    ) { append(action) }
                }
            },
            style = style,
            color = color,
            modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
        )
    }
}
