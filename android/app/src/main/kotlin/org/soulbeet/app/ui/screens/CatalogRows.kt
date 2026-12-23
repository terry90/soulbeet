package org.soulbeet.app.ui.screens

import androidx.compose.foundation.LocalIndication
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.indication
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.PlayArrow
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.PlainTooltip
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TooltipBox
import androidx.compose.material3.TooltipDefaults
import androidx.compose.material3.rememberTooltipState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.AlbumDownloadState
import org.soulbeet.app.AppUiState
import org.soulbeet.app.MUSICBRAINZ
import org.soulbeet.app.R
import org.soulbeet.app.TrackAcquireState
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.formatReleaseYear
import org.soulbeet.app.normalizeOwnershipToken
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.CloudPlay
import org.soulbeet.app.ui.components.DotsMenu
import org.soulbeet.app.ui.components.MenuEntry
import org.soulbeet.app.ui.components.MenuTitle
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.SeamLightBar
import org.soulbeet.app.ui.components.SongGap
import org.soulbeet.app.ui.components.SongHeight
import org.soulbeet.app.ui.components.SongReach
import org.soulbeet.app.ui.components.TrackIndexCell
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.app.ui.components.songRow
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import java.util.Locale
import org.soulbeet.media.R as MediaR

/** What stands in the action slot of a row of the catalog. */
internal sealed interface CatalogSlot {
    /** A cloud for a song, an arrow for an album. */
    data object Get : CatalogSlot

    data class Getting(val percent: Int? = null) : CatalogSlot

    /** Several sources were found and none is clearly the right one. */
    data object Choose : CatalogSlot

    data class Failed(val reason: String? = null) : CatalogSlot

    /** It is in the library now. */
    data object Ready : CatalogSlot
}

/** Puts together what the app knows of its downloads, so a song has one state wherever it is shown. */
internal class CatalogStates(private val state: AppUiState) {
    // A song may come with its album or from a page of sources, without a request of its own.
    private val coming by lazy(LazyThreadSafetyMode.NONE) {
        state.transferSnapshot?.items.orEmpty().filter { it.isActive }.associateBy { songToken(it.artist, it.title) }
    }

    fun of(song: FfiOnlineTrackMatch): CatalogSlot = when (val known = state.effectiveTrackAcquireState(song)) {
        is TrackAcquireState.InFlight -> CatalogSlot.Getting(known.percent)
        is TrackAcquireState.InLibrary -> CatalogSlot.Ready
        is TrackAcquireState.NeedsManualChoice -> CatalogSlot.Choose
        is TrackAcquireState.Failed -> CatalogSlot.Failed(known.message)
        is TrackAcquireState.NeedsAttention, TrackAcquireState.Imported -> CatalogSlot.Failed()
        null -> coming[songToken(song.artist, song.title)]
            ?.let { CatalogSlot.Getting(it.progress.toInt().takeIf { percent -> percent in 1..99 }) }
            ?: CatalogSlot.Get
    }

    fun of(album: FfiOnlineAlbumMatch): CatalogSlot = when (val known = state.effectiveAlbumDownloadState(album)) {
        is AlbumDownloadState.InFlight ->
            CatalogSlot.Getting(known.progress?.toInt()?.takeIf { percent -> percent in 1..99 })
        is AlbumDownloadState.InLibrary -> CatalogSlot.Ready
        is AlbumDownloadState.NeedsManualChoice -> CatalogSlot.Choose
        is AlbumDownloadState.Failed -> CatalogSlot.Failed(known.message)
        is AlbumDownloadState.NeedsAttention, is AlbumDownloadState.Imported -> CatalogSlot.Failed()
        null -> CatalogSlot.Get
    }

    private fun songToken(artist: String, title: String) =
        normalizeOwnershipToken(artist) to normalizeOwnershipToken(title)
}

@Composable
internal fun rememberCatalogStates(state: AppUiState): CatalogStates = remember(
    state.transferSnapshot, state.trackAcquireStates, state.albumDownloadStates, state.ownedRemoteTrackIds, state.albums,
) { CatalogStates(state) }

/**
 * What the rows and sheets of the catalog can do. Only a press on the slot and the entries named
 * Download ask for a download, everything else just shows something.
 */
internal class CatalogActions(
    val pressSong: (FfiOnlineTrackMatch) -> Unit = {},
    val pressAlbum: (FfiOnlineAlbumMatch) -> Unit = {},
    /** Downloads a song, and plays it when true. */
    val getSong: (FfiOnlineTrackMatch, Boolean) -> Unit = { _, _ -> },
    val getAlbum: (FfiOnlineAlbumMatch) -> Unit = {},
    val chooseSong: (FfiOnlineTrackMatch) -> Unit = {},
    val chooseAlbum: (FfiOnlineAlbumMatch) -> Unit = {},
    val openSong: (FfiOnlineTrackMatch) -> Unit = {},
    val openAlbum: (FfiOnlineAlbumMatch) -> Unit = {},
    val openArtist: (FfiOnlineArtistMatch) -> Unit = {},
    /** The artist of a song or an album: id, name and catalog. */
    val openArtistNamed: (String?, String, String) -> Unit = { _, _, _ -> },
    val viewTransfers: () -> Unit = {},
    val checkFolder: () -> Unit = {},
    val openFolderSettings: () -> Unit = {},
)

internal fun providerName(provider: String): String = when (provider.trim().lowercase(Locale.ROOT)) {
    MUSICBRAINZ -> "MusicBrainz"
    "deezer" -> "Deezer"
    else -> provider.trim()
}

/** The name of a part of the results, with what belongs to it in small letters. */
@Composable
internal fun SearchHeading(
    title: String,
    modifier: Modifier = Modifier,
    note: String? = null,
    /** With it the title can take the focus. */
    focus: FocusRequester? = null,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    Row(modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(
            text = title,
            style = type.titleMd.copy(lineHeight = 24.sp),
            color = colors.textPrimary,
            modifier = Modifier
                .alignByBaseline()
                .then(if (focus != null) Modifier.focusRequester(focus).focusable() else Modifier)
                .semantics { heading() },
        )
        note?.let {
            Text(
                text = it,
                style = type.bodySm,
                color = colors.textMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.alignByBaseline(),
            )
        }
    }
}

/** `Tracks` or `Albums` over the rows of a part. */
@Composable
internal fun CatalogSubheading(title: String, legend: @Composable () -> Unit = {}) {
    Row(
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = title,
            style = LocalSoulbeetTypography.current.body.copy(
                fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.SemiBold,
            ),
            color = LocalSoulbeetColors.current.textPrimary,
            modifier = Modifier.semantics { heading() },
        )
        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) { legend() }
    }
}

/** Says what the cloud of the songs does, or why nothing can be downloaded. */
@Composable
internal fun CatalogLegend(
    folder: FolderCheck,
    actions: CatalogActions,
    /** Over songs. The arrow of the albums needs no words. */
    songs: Boolean = true,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val link: @Composable (Int, Int, () -> Unit) -> Unit = { why, help, onClick ->
        TextButton(
            onClick = onClick,
            shape = SoulbeetShapes.sm,
            // Two lines fit into the row, so nothing below moves.
            contentPadding = PaddingValues(horizontal = 12.dp),
            modifier = Modifier.reachesOver(end = 12.dp).heightIn(min = 48.dp),
        ) {
            Column(horizontalAlignment = Alignment.End) {
                Text(stringResource(why), style = type.bodySm, color = colors.textSecondary, textAlign = TextAlign.End)
                Text(
                    text = stringResource(help),
                    style = type.bodySm.copy(fontWeight = FontWeight.SemiBold),
                    color = colors.leafText,
                    textAlign = TextAlign.End,
                )
            }
        }
    }
    when (folder) {
        FolderCheck.READY -> if (songs) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(CloudPlay, contentDescription = null, tint = colors.leafText, modifier = Modifier.size(16.dp))
                Text(
                    text = stringResource(R.string.search_download_play),
                    style = type.bodySm,
                    color = colors.textSecondary,
                    modifier = Modifier.weight(1f, fill = false),
                )
            }
        }
        FolderCheck.CHECKING -> Text(
            text = stringResource(R.string.search_checking_folder),
            style = type.bodySm,
            color = colors.textMuted,
            textAlign = TextAlign.End,
        )
        FolderCheck.UNKNOWN -> link(R.string.search_folder_unknown_short, R.string.android_common_try_again, actions.checkFolder)
        FolderCheck.MISSING -> link(R.string.search_folder_missing_short, MediaR.string.search_open_settings, actions.openFolderSettings)
    }
}

/** A song of the catalog. On the page of its album it has a [number] in the place of the cover. */
@Composable
internal fun CatalogSong(
    song: FfiOnlineTrackMatch,
    slot: CatalogSlot,
    folder: FolderCheck,
    actions: CatalogActions,
    modifier: Modifier = Modifier,
    wide: Boolean = false,
    number: Int? = null,
) {
    val variant = song.variantLabel?.trim()?.takeIf {
        it.isNotEmpty() && normalizeOwnershipToken(it) !in normalizeOwnershipToken(song.title)
    }
    val album = song.album.trim().takeIf { wide && number == null && it.isNotEmpty() }
    CatalogRow(
        title = song.title,
        artist = song.artist,
        line = listOfNotNull(song.artist, variant, album).joinToString(" · "),
        imageUrl = song.coverUrl,
        slot = slot,
        isAlbum = false,
        canDownload = folder == FolderCheck.READY,
        onOpen = if (number == null) ({ actions.openSong(song) }) else null,
        onSlot = { actions.pressSong(song) },
        length = song.durationSecs.toLong().takeIf { wide && it > 0L }?.let(FormattingUtils::formatDurationSecs),
        number = number,
        modifier = modifier,
    ) {
        SongEntries(song, slot, folder, actions, onAlbumPage = number != null)
    }
}

@Composable
internal fun CatalogAlbum(
    album: FfiOnlineAlbumMatch,
    slot: CatalogSlot,
    folder: FolderCheck,
    actions: CatalogActions,
    modifier: Modifier = Modifier,
) {
    CatalogRow(
        title = album.title,
        artist = album.artist,
        line = listOfNotNull(album.artist, formatReleaseYear(album.releaseDate)).joinToString(" · "),
        imageUrl = album.coverUrl,
        slot = slot,
        isAlbum = true,
        canDownload = folder == FolderCheck.READY,
        onOpen = { actions.openAlbum(album) },
        onSlot = { actions.pressAlbum(album) },
        modifier = modifier,
    ) {
        AlbumEntries(album, slot, folder, actions, onAlbumPage = false)
    }
}

/** What the dots of a song offer, beside its row and on its page. */
@Composable
internal fun ColumnScope.SongEntries(
    song: FfiOnlineTrackMatch,
    slot: CatalogSlot,
    folder: FolderCheck,
    actions: CatalogActions,
    onAlbumPage: Boolean,
) {
    val held = slot is CatalogSlot.Getting || folder != FolderCheck.READY
    TransferEntry(slot, actions)
    if (slot != CatalogSlot.Ready) {
        MenuEntry(
            icon = CloudPlay,
            label = stringResource(R.string.search_download_play),
            onClick = { actions.getSong(song, true) },
            hint = folderHint(folder),
            enabled = !held,
        )
        MenuEntry(
            icon = Icons.Outlined.Download,
            label = stringResource(R.string.search_download_only),
            onClick = { actions.getSong(song, false) },
            enabled = !held,
        )
    }
    MenuEntry(Icons.Filled.Tune, stringResource(R.string.search_pick_a_source), { actions.chooseSong(song) })
    if (!onAlbumPage && !song.albumId.isNullOrBlank()) {
        MenuEntry(Icons.Outlined.Album, stringResource(R.string.search_see_album), { actions.openSong(song) })
    }
}

/** What the dots of an album offer, beside its row and on its page. */
@Composable
internal fun ColumnScope.AlbumEntries(
    album: FfiOnlineAlbumMatch,
    slot: CatalogSlot,
    folder: FolderCheck,
    actions: CatalogActions,
    onAlbumPage: Boolean,
) {
    TransferEntry(slot, actions)
    if (slot != CatalogSlot.Ready) {
        MenuEntry(
            icon = Icons.Outlined.Download,
            label = stringResource(R.string.search_download_only),
            onClick = { actions.getAlbum(album) },
            hint = folderHint(folder),
            enabled = slot !is CatalogSlot.Getting && folder == FolderCheck.READY,
        )
    }
    MenuEntry(Icons.Filled.Tune, stringResource(R.string.search_pick_a_source), { actions.chooseAlbum(album) })
    if (!onAlbumPage) {
        MenuEntry(Icons.Outlined.Album, stringResource(R.string.search_see_album), { actions.openAlbum(album) })
    }
}

/** Why it failed, and the way to its transfer. */
@Composable
private fun TransferEntry(slot: CatalogSlot, actions: CatalogActions) {
    if (slot is CatalogSlot.Failed) slot.reason?.let { MenuTitle(it) }
    if (slot is CatalogSlot.Getting || slot is CatalogSlot.Failed) {
        MenuEntry(Icons.Filled.CloudDownload, stringResource(R.string.search_view_transfer), actions.viewTransfers)
    }
}

@Composable
private fun folderHint(folder: FolderCheck): String? =
    if (folder == FolderCheck.MISSING) stringResource(R.string.search_no_folder_download) else null

/** Everything on it but the slot only opens something. The slot alone downloads. */
@Composable
private fun CatalogRow(
    title: String,
    artist: String,
    line: String,
    imageUrl: String?,
    slot: CatalogSlot,
    isAlbum: Boolean,
    canDownload: Boolean,
    onOpen: (() -> Unit)?,
    onSlot: () -> Unit,
    modifier: Modifier = Modifier,
    length: String? = null,
    number: Int? = null,
    entries: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val touches = remember { MutableInteractionSource() }
    Box(modifier.songRow(SongGap, last = false).fillMaxWidth()) {
        // The surface is a layer of its own, so it does not cut off the dots that reach past it.
        Box(Modifier.matchParentSize().clip(SoulbeetShapes.sm).indication(touches, LocalIndication.current))
        Row(
            verticalAlignment = Alignment.CenterVertically,
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = SongHeight)
                .then(
                    if (onOpen == null) Modifier
                    else Modifier.clickable(interactionSource = touches, indication = null, onClick = onOpen),
                )
                .padding(horizontal = SongReach, vertical = 8.dp),
        ) {
            if (number != null) {
                TrackIndexCell(number)
            } else {
                RemoteArtwork(
                    imageUrl = imageUrl,
                    fallbackTitle = title,
                    size = 44.dp,
                    shape = SoulbeetShapes.sm,
                    preferMusicIcon = true,
                )
            }
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f).heightIn(min = 44.dp), verticalArrangement = Arrangement.Center) {
                Text(
                    text = title,
                    style = type.body,
                    color = colors.textPrimary,
                )
                SlotNote(slot) {
                    Text(
                        text = line,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            length?.let {
                Text(it, style = type.monoSm, color = colors.textMuted, modifier = Modifier.padding(horizontal = 4.dp))
            }
            Spacer(Modifier.width(8.dp))
            SlotAndDots(title, artist, slot, isAlbum, canDownload, onSlot, entries)
        }
        SlotSeam(slot, Modifier.align(Alignment.BottomStart).padding(horizontal = SongReach))
    }
}

/** The action slot and the dots, which end on the page margin. Their targets reach past it. */
@Composable
internal fun SlotAndDots(
    title: String,
    artist: String,
    slot: CatalogSlot,
    isAlbum: Boolean,
    canDownload: Boolean,
    onSlot: () -> Unit,
    entries: @Composable ColumnScope.() -> Unit,
) {
    Row(Modifier.reachesOver(end = 16.dp, vertical = 2.dp)) {
        CatalogSlotButton(title, slot, isAlbum, canDownload, onSlot)
        DotsMenu(
            label = stringResource(R.string.android_common_more_options_item_cd, title),
            title = title,
            subtitle = artist,
            tint = LocalSoulbeetColors.current.textMuted,
            dotsToEnd = 16.dp,
            content = entries,
        )
    }
}

/** The only place that downloads. It stays where it is while what it does changes. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CatalogSlotButton(
    title: String,
    slot: CatalogSlot,
    isAlbum: Boolean,
    canDownload: Boolean,
    onPress: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val place = remember { PressPlace() }
    // Nothing starts without a folder, but what is in the library plays.
    val getting = slot is CatalogSlot.Getting
    val waits = getting || (!canDownload && slot != CatalogSlot.Ready)
    val name = when (slot) {
        CatalogSlot.Get ->
            stringResource(if (isAlbum) R.string.search_download_named else R.string.search_download_play_song, title)
        is CatalogSlot.Getting ->
            listOfNotNull(stringResource(R.string.search_downloading_named, title), slot.percent?.let { "$it%" })
                .joinToString(", ")
        CatalogSlot.Choose -> "${stringResource(R.string.search_pick_a_source)}: $title"
        is CatalogSlot.Failed -> "${stringResource(R.string.android_common_retry)}: $title"
        CatalogSlot.Ready -> stringResource(R.string.player_play_track_aria, title)
    }
    // A long press says what it does without doing it.
    TooltipBox(
        positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
        tooltip = { PlainTooltip { Text(name) } },
        state = rememberTooltipState(),
    ) {
        IconButton(
            onClick = {
                // Play may come under the finger that pressed the cloud a second time.
                if (place.press() && !waits) onPress()
            },
            modifier = Modifier
                .size(48.dp)
                .alpha(if (waits && !getting) 0.4f else 1f)
                .semantics {
                    contentDescription = name
                    if (waits) disabled()
                },
        ) {
            val icon = when (slot) {
                CatalogSlot.Get -> if (isAlbum) Icons.Outlined.Download else CloudPlay
                CatalogSlot.Choose -> Icons.Filled.Tune
                is CatalogSlot.Failed -> Icons.Filled.Refresh
                CatalogSlot.Ready -> Icons.Filled.PlayArrow
                is CatalogSlot.Getting -> null
            }
            when {
                icon != null -> Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = if (slot == CatalogSlot.Choose || slot is CatalogSlot.Failed) colors.gold else colors.leafText,
                    modifier = Modifier.size(24.dp),
                )
                slot is CatalogSlot.Getting && slot.percent != null -> Text(
                    text = "${slot.percent}%",
                    style = type.monoSm,
                    color = colors.leafText,
                    maxLines = 1,
                    softWrap = false,
                )
                else -> CircularProgressIndicator(
                    color = colors.leafText,
                    strokeWidth = 2.dp,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

/** What the slot is doing, in the place of the artist. */
@Composable
internal fun SlotNote(slot: CatalogSlot, artist: @Composable () -> Unit) {
    val colors = LocalSoulbeetColors.current
    when (slot) {
        CatalogSlot.Get, CatalogSlot.Ready -> artist()
        is CatalogSlot.Getting -> Note(stringResource(R.string.search_desktop_downloading), colors.leafText)
        CatalogSlot.Choose -> Note(stringResource(R.string.search_pick_a_source), colors.gold)
        is CatalogSlot.Failed ->
            Note(stringResource(R.string.search_download_failed), colors.gold, stringResource(R.string.android_common_retry))
    }
}

/** [more] stands behind [text] only where it fits whole. */
@Composable
private fun Note(text: String, color: Color, more: String? = null) {
    val style = LocalSoulbeetTypography.current.bodySm
    Layout(
        content = {
            Text(
                text = text,
                style = style,
                color = color,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
            )
            more?.let {
                Text(" · $it", style = style, color = color, maxLines = 1, modifier = Modifier.clearAndSetSemantics {})
            }
        },
    ) { words, constraints ->
        val first = words[0].measure(constraints.copy(minWidth = 0))
        val second = words.getOrNull(1)?.measure(Constraints())
            ?.takeIf { first.width + it.width <= constraints.maxWidth }
        layout(first.width + (second?.width ?: 0), first.height) {
            first.placeRelative(0, 0)
            second?.placeRelative(first.width, 0)
        }
    }
}

/** Runs along the lower edge while something is on its way, and takes no room. */
@Composable
internal fun SlotSeam(slot: CatalogSlot, modifier: Modifier = Modifier) {
    val getting = slot as? CatalogSlot.Getting ?: return
    val colors = LocalSoulbeetColors.current
    val percent = getting.percent
    if (percent == null) {
        SeamLightBar(active = true, modifier = modifier)
    } else {
        Box(modifier.fillMaxWidth()) {
            Box(
                Modifier
                    .fillMaxWidth(percent / 100f)
                    .height(2.dp)
                    .background(Brush.horizontalGradient(listOf(colors.accentSolid, colors.leafSolid))),
            )
        }
    }
}
