package org.soulbeet.app.ui.screens

import androidx.annotation.StringRes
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
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.CloudDownload
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.outlined.Album
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material.icons.outlined.LibraryMusic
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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.FirstBaseline
import androidx.compose.ui.layout.LastBaseline
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.disabled
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.CatalogSlot
import org.soulbeet.app.CatalogStates
import org.soulbeet.app.MUSICBRAINZ
import org.soulbeet.app.R
import org.soulbeet.app.cover
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.formatReleaseYear
import org.soulbeet.app.normalizeOwnershipToken
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.ClipPlace
import org.soulbeet.app.ui.components.ClipView
import org.soulbeet.app.ui.components.clipNotice
import org.soulbeet.app.ui.components.CloudPlay
import org.soulbeet.app.ui.components.DotsMenu
import org.soulbeet.app.ui.components.LocalCoverLoading
import org.soulbeet.app.ui.components.MenuEntry
import org.soulbeet.app.ui.components.PressPlace
import org.soulbeet.app.ui.components.SeamLightBar
import org.soulbeet.app.ui.components.SongGap
import org.soulbeet.app.ui.components.SongHeight
import org.soulbeet.app.ui.components.SongReach
import org.soulbeet.app.ui.components.TrackIndexCell
import org.soulbeet.app.ui.components.VinylCover
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.components.songRow
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import java.util.Locale
import org.soulbeet.app.ui.components.PlayButton
import org.soulbeet.app.ui.components.PlayDisc
import org.soulbeet.app.ui.components.PlayPill
import org.soulbeet.app.ui.components.PlaySize
import org.soulbeet.app.ui.components.isAimedAt
import org.soulbeet.app.ui.components.playName
import org.soulbeet.app.ui.components.playSign

@Composable
internal fun rememberCatalogStates(state: AppUiState): CatalogStates = remember(
    state.transferSnapshot, state.trackAcquireStates, state.albumDownloadStates, state.ownedRemoteTrackIds, state.albums,
) { state.catalogStates }

/** The songs among [rows] that can have a preview, by the key of their row. */
internal fun CatalogStates.clipKeys(rows: List<IndexedValue<FfiOnlineTrackMatch>>, rowKey: (Int, FfiOnlineTrackMatch) -> String): Map<Any, String> =
    rows.mapNotNull { (at, song) -> song.key?.takeIf { of(song) != CatalogSlot.Ready }?.let { rowKey(at, song) to it } }.toMap()

/**
 * What the rows and sheets of the catalog can do. Only a press on the slot and the entries named
 * Download ask for a download, everything else just shows something.
 */
internal class CatalogActions(
    val pressSong: (FfiOnlineTrackMatch) -> Unit = {},
    val pressAlbum: (FfiOnlineAlbumMatch) -> Unit = {},
    /** Plays an album of the library from its first song. */
    val playAlbum: (FfiOnlineAlbumMatch) -> Unit = {},
    /** Downloads a song, and plays it when true. */
    val getSong: (FfiOnlineTrackMatch, Boolean) -> Unit = { _, _ -> },
    val getAlbum: (FfiOnlineAlbumMatch) -> Unit = {},
    val chooseSong: (FfiOnlineTrackMatch) -> Unit = {},
    val chooseAlbum: (FfiOnlineAlbumMatch) -> Unit = {},
    val chooseEdition: (FfiOnlineAlbumMatch) -> Unit = {},
    val openSong: (FfiOnlineTrackMatch) -> Unit = {},
    val openAlbum: (FfiOnlineAlbumMatch) -> Unit = {},
    val openArtist: (FfiOnlineArtistMatch) -> Unit = {},
    /** The artist of a song or an album: id, name and catalog. */
    val openArtistNamed: (String?, String, String) -> Unit = { _, _, _ -> },
    val viewTransfers: () -> Unit = {},
    val checkFolder: () -> Unit = {},
    val openFolderSettings: () -> Unit = {},
) {
    /** The same, where [leave] hears first that another page covers this one. */
    fun leaving(leave: () -> Unit) = CatalogActions(
        pressSong, pressAlbum, playAlbum, getSong, getAlbum, chooseSong, chooseAlbum, chooseEdition,
        openSong = { leave(); openSong(it) },
        openAlbum = { leave(); openAlbum(it) },
        openArtist = { leave(); openArtist(it) },
        openArtistNamed = { id, name, provider -> leave(); openArtistNamed(id, name, provider) },
        viewTransfers, checkFolder, openFolderSettings,
    )
}

/** The kinds of release that have a tab on the page of an artist. */
internal enum class ReleaseKind(@StringRes val tab: Int) {
    ALBUM(R.string.android_library_cat_albums),
    EP(R.string.search_desktop_eps),
    SINGLE(R.string.search_desktop_singles),
    ;

    companion object {
        fun of(album: FfiOnlineAlbumMatch): ReleaseKind =
            album.releaseTypes.firstNotNullOfOrNull { type -> entries.find { it.name.equals(type.trim(), ignoreCase = true) } }
                ?: ALBUM
    }
}

/** What the catalog calls a release, in the language of the listener where it is a common kind. */
@Composable
private fun releaseWord(type: String): String = when (type.lowercase(Locale.ROOT)) {
    "album" -> stringResource(R.string.search_release_album)
    "ep" -> stringResource(R.string.search_release_ep)
    "single" -> stringResource(R.string.search_release_single)
    "compilation" -> stringResource(R.string.search_release_compilation)
    "live" -> stringResource(R.string.search_release_live)
    "remix" -> stringResource(R.string.search_release_remix)
    "soundtrack" -> stringResource(R.string.search_release_soundtrack)
    else -> type
}

/** Year and kind of a release. */
@Composable
internal fun releaseFacts(album: FfiOnlineAlbumMatch): List<String> =
    listOfNotNull(formatReleaseYear(album.releaseDate)) +
        album.releaseTypes.map { it.trim() }.filter { it.isNotEmpty() }.map { releaseWord(it) }.distinct()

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
        FolderCheck.MISSING -> link(R.string.search_folder_missing_short, R.string.search_open_settings, actions.openFolderSettings)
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
    listed: Boolean = false,
    returned: Boolean = false,
    clips: ClipView? = null,
    isPlaying: Boolean = false,
) {
    val variant = song.variantLabel?.trim()?.takeIf {
        it.isNotEmpty() && normalizeOwnershipToken(it) !in normalizeOwnershipToken(song.title)
    }
    val album = song.album.trim().takeIf { wide && number == null && it.isNotEmpty() }
    CatalogRow(
        title = song.title,
        artist = song.artist,
        line = listOfNotNull(song.artist, variant, album).joinToString(" · "),
        cover = song.cover(LocalCoverLoading.current.keepsCovers),
        slot = slot,
        isPlaying = isPlaying,
        isAlbum = false,
        canDownload = folder == FolderCheck.READY,
        onOpen = if (number == null) ({ actions.openSong(song) }) else null,
        onSlot = { actions.pressSong(song) },
        length = song.durationSecs.toLong().takeIf { wide && it > 0L }?.let(FormattingUtils::formatDurationSecs),
        number = number,
        returned = returned,
        openLabel = stringResource(R.string.search_see_album).takeIf { !song.albumId.isNullOrBlank() },
        notice = clipNotice(clips, song.key),
        beforeSlot = { ClipPlace(clips, song.key, song.title, isHere = slot == CatalogSlot.Ready) },
        modifier = modifier,
    ) {
        SongEntries(song, slot, folder, actions, listed, onAlbumPage = number != null)
    }
}

@Composable
internal fun CatalogAlbum(
    album: FfiOnlineAlbumMatch,
    slot: CatalogSlot,
    folder: FolderCheck,
    actions: CatalogActions,
    modifier: Modifier = Modifier,
    /** The page is the one of its artist, so the row says what kind of release it is. */
    ofArtist: Boolean = false,
    listed: Boolean = false,
    returned: Boolean = false,
    isPlaying: Boolean = false,
) {
    CatalogRow(
        title = album.title,
        artist = album.artist,
        line = (if (ofArtist) releaseFacts(album) else listOfNotNull(album.artist, formatReleaseYear(album.releaseDate)))
            .joinToString(" · "),
        cover = album.cover(LocalCoverLoading.current.keepsCovers),
        slot = slot,
        isPlaying = isPlaying,
        isAlbum = true,
        canDownload = folder == FolderCheck.READY,
        onOpen = { actions.openAlbum(album) },
        onSlot = { actions.pressAlbum(album) },
        returned = returned,
        openLabel = stringResource(R.string.search_see_album),
        modifier = modifier,
    ) {
        AlbumEntries(album, slot, folder, actions, listed, onAlbumPage = false)
    }
}

/** What the dots of a song offer, beside its row and on its page. */
@Composable
internal fun ColumnScope.SongEntries(
    song: FfiOnlineTrackMatch,
    slot: CatalogSlot,
    folder: FolderCheck,
    actions: CatalogActions,
    listed: Boolean,
    onAlbumPage: Boolean,
) {
    val held = slot is CatalogSlot.Getting || folder != FolderCheck.READY
    val isThere = slot is CatalogSlot.InTransfers
    TransferEntry(slot, listed, isAlbum = false, actions)
    if (slot != CatalogSlot.Ready && !isThere) {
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
    if (!isThere) MenuEntry(Icons.Filled.Tune, stringResource(R.string.search_pick_a_source), { actions.chooseSong(song) })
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
    listed: Boolean,
    onAlbumPage: Boolean,
) {
    val isThere = slot is CatalogSlot.InTransfers
    TransferEntry(slot, listed, isAlbum = true, actions)
    if (slot != CatalogSlot.Ready && !isThere) {
        MenuEntry(
            icon = Icons.Outlined.Download,
            label = stringResource(R.string.search_download_only),
            onClick = { actions.getAlbum(album) },
            hint = folderHint(folder),
            enabled = slot !is CatalogSlot.Getting && folder == FolderCheck.READY,
        )
    }
    if (!isThere) MenuEntry(Icons.Filled.Tune, stringResource(R.string.search_pick_a_source), { actions.chooseAlbum(album) })
    if (onAlbumPage || !album.mbid.isNullOrBlank()) {
        MenuEntry(
            icon = Icons.Outlined.LibraryMusic,
            label = stringResource(R.string.search_choose_edition_aria),
            onClick = { actions.chooseEdition(album) },
        )
    }
    if (!onAlbumPage) {
        MenuEntry(Icons.Outlined.Album, stringResource(R.string.search_see_album), { actions.openAlbum(album) })
    }
}

/** Why it is not there yet, in the words of Transfers. */
@Composable
internal fun slotReason(slot: CatalogSlot, isAlbum: Boolean): String? = when (slot) {
    is CatalogSlot.Failed -> slot.reason
    is CatalogSlot.InTransfers -> when {
        slot.reason != null -> slot.reason
        slot.needsMatch -> stringResource(R.string.downloads_state_needs_match)
        !slot.needsAttention -> null
        isAlbum -> stringResource(R.string.downloads_songs_not_listed_hint)
        else -> stringResource(R.string.downloads_song_not_listed_hint)
    }
    else -> null
}

/** Its reason, and the way to its transfer when there is one. */
@Composable
private fun TransferEntry(slot: CatalogSlot, listed: Boolean, isAlbum: Boolean, actions: CatalogActions) {
    slotReason(slot, isAlbum)?.let {
        Text(
            text = it,
            style = LocalSoulbeetTypography.current.bodySm.copy(fontSize = 13.sp, lineHeight = 18.sp),
            color = LocalSoulbeetColors.current.gold,
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp),
        )
    }
    if (slot is CatalogSlot.InTransfers || listed && (slot is CatalogSlot.Getting || slot is CatalogSlot.Failed)) {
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
    cover: Any?,
    slot: CatalogSlot,
    isPlaying: Boolean,
    isAlbum: Boolean,
    canDownload: Boolean,
    onOpen: (() -> Unit)?,
    onSlot: () -> Unit,
    modifier: Modifier = Modifier,
    length: String? = null,
    number: Int? = null,
    /** The listener comes back from the page it opened, so the page is where it was. */
    returned: Boolean = false,
    openLabel: String? = null,
    /** Stands in the place of [line] and of whatever the slot says. */
    notice: String? = null,
    beforeSlot: @Composable () -> Unit = { Spacer(Modifier.width(8.dp)) },
    entries: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val touches = remember { MutableInteractionSource() }
    val focus = remember { FocusRequester() }
    // Only what is there when the page comes back takes the focus.
    LaunchedEffect(Unit) { if (returned) focus.requestFocusIfPresent() }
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
                    else Modifier
                        .focusRequester(focus)
                        .clickable(
                            interactionSource = touches,
                            indication = null,
                            onClickLabel = openLabel,
                            onClick = onOpen,
                        ),
                )
                .padding(horizontal = SongReach, vertical = 8.dp),
        ) {
            if (number != null) {
                TrackIndexCell(number, textAlign = TextAlign.Start)
            } else {
                VinylCover(cover, size = 44.dp, shape = SoulbeetShapes.sm)
            }
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f).heightIn(min = 44.dp), verticalArrangement = Arrangement.Center) {
                Text(
                    text = title,
                    style = type.body,
                    color = colors.textPrimary,
                )
                // Large text gets two lines, kept in every state so the row never changes its height.
                val lines = if (LocalDensity.current.fontScale >= 1.3f) 2 else 1
                val words: @Composable (String, Modifier) -> Unit = { text, shown ->
                    Text(
                        text = text,
                        modifier = shown,
                        style = type.bodySm,
                        color = colors.textSecondary,
                        minLines = lines,
                        maxLines = lines,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Box(Modifier.fillMaxWidth()) {
                    Box(if (notice != null) Modifier.alpha(0f).clearAndSetSemantics {} else Modifier) {
                        SlotNote(slot, canDownload, lines) { words(line, Modifier) }
                    }
                    if (notice != null) {
                        // Over the line it stands for: letters of other scripts are higher and would move the title.
                        // The button says it to a screen reader.
                        words(
                            notice,
                            Modifier.matchParentSize().clearAndSetSemantics { testTag = "ClipNotice" }
                                .wrapContentHeight(unbounded = true),
                        )
                    }
                }
            }
            length?.let {
                Text(it, style = type.monoSm, color = colors.textMuted, modifier = Modifier.padding(horizontal = 4.dp))
            }
            beforeSlot()
            SlotAndDots(title, artist, slot, isPlaying, isAlbum, canDownload, onSlot, entries = entries)
        }
        SlotSeam(slot, Modifier.align(Alignment.BottomStart).padding(horizontal = SongReach))
    }
}

/** The Play button in the head of an album. [width] is its room, too little for the word when null. */
internal class MainPlay(val width: Dp?, val onPlay: () -> Unit)

/** The action slot and the dots, which end on the page margin. Their targets reach past it. */
@Composable
internal fun SlotAndDots(
    title: String,
    artist: String,
    slot: CatalogSlot,
    isPlaying: Boolean,
    isAlbum: Boolean,
    canDownload: Boolean,
    onSlot: () -> Unit,
    main: MainPlay? = null,
    entries: @Composable ColumnScope.() -> Unit,
) {
    Row(Modifier.reachesOver(end = 16.dp, vertical = 2.dp)) {
        // The room of Play is there before the album is, so that nothing moves when it comes.
        Box(Modifier.widthIn(min = main?.width ?: 48.dp), contentAlignment = Alignment.CenterEnd) {
            CatalogSlotButton(title, slot, isPlaying, isAlbum, canDownload, main, onSlot)
        }
        DotsMenu(
            label = stringResource(R.string.android_common_more_options_item_cd, title),
            title = title,
            subtitle = artist,
            named = true,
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
    isPlaying: Boolean,
    isAlbum: Boolean,
    canDownload: Boolean,
    main: MainPlay?,
    onPress: () -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val place = remember { PressPlace() }
    // Nothing starts without a folder, but what is here plays or leads to Transfers.
    val getting = slot is CatalogSlot.Getting
    val isHere = slot == CatalogSlot.Ready || slot is CatalogSlot.InTransfers
    val waits = getting || (!canDownload && !isHere)
    val name = when (slot) {
        CatalogSlot.Get ->
            stringResource(if (isAlbum) R.string.search_download_named else R.string.search_download_play_song, title)
        is CatalogSlot.Getting -> slot.percent?.takeUnless { slot.isOld }
            ?.let { stringResource(R.string.search_downloading_named_percent, title, it.toString()) }
            ?: stringResource(R.string.search_downloading_named, title)
        CatalogSlot.Choose -> stringResource(R.string.search_choose_source_named, title)
        is CatalogSlot.Failed -> stringResource(R.string.search_retry_named, title)
        is CatalogSlot.InTransfers -> stringResource(R.string.search_view_transfer) + ": " + title
        CatalogSlot.Ready -> playName(title, isPlaying)
    }
    if (main != null && slot == CatalogSlot.Ready) {
        val play = { if (place.press()) main.onPlay() }
        if (main.width != null) {
            PlayPill(stringResource(R.string.android_common_play), play)
        } else {
            PlayButton(playName(title, isPlaying = false), PlaySize.HEAD, play)
        }
        return
    }
    val presses = remember { MutableInteractionSource() }
    // A long press says what it does without doing it.
    TooltipBox(
        positionProvider = TooltipDefaults.rememberPlainTooltipPositionProvider(),
        tooltip = { PlainTooltip { Text(name) } },
        state = rememberTooltipState(),
    ) {
        IconButton(
            interactionSource = presses,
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
                is CatalogSlot.InTransfers -> Icons.Filled.CloudDownload
                // Nothing turns while nobody knows whether it still comes.
                is CatalogSlot.Getting -> Icons.Filled.CloudDownload.takeIf { slot.isOld && slot.percent == null }
                CatalogSlot.Ready -> null
            }
            when {
                slot == CatalogSlot.Ready ->
                    PlayDisc(PlaySize.ITEM, sign = playSign(isPlaying), isAimedAt = presses.isAimedAt())
                icon != null -> Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = when (slot) {
                        CatalogSlot.Get -> colors.leafText
                        is CatalogSlot.Getting -> colors.textSecondary
                        else -> colors.gold
                    },
                    modifier = Modifier.size(24.dp),
                )
                slot is CatalogSlot.Getting && slot.percent != null -> Text(
                    text = "${slot.percent}%",
                    style = type.monoSm,
                    color = if (slot.isOld) colors.textSecondary else colors.leafText,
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
internal fun SlotNote(slot: CatalogSlot, canDownload: Boolean, lines: Int = 1, artist: @Composable () -> Unit) {
    val colors = LocalSoulbeetColors.current
    when (slot) {
        CatalogSlot.Get, CatalogSlot.Ready -> artist()
        is CatalogSlot.Getting -> if (slot.isOld && slot.percent == null) {
            artist()
        } else if (slot.isOld) {
            Note(stringResource(R.string.downloads_last_update, slot.percent.toString()), colors.textSecondary, lines)
        } else {
            Note(stringResource(R.string.search_desktop_downloading), colors.leafText, lines)
        }
        CatalogSlot.Choose -> Note(stringResource(R.string.search_pick_a_source), colors.gold, lines)
        // Without a folder there is nothing to try again.
        is CatalogSlot.Failed -> Note(
            text = stringResource(R.string.search_download_failed),
            color = colors.gold,
            lines = lines,
            more = stringResource(R.string.android_common_retry).takeIf { canDownload },
        )
        is CatalogSlot.InTransfers -> Note(
            text = stringResource(if (slot.needsAttention) R.string.activity_badge_attention else R.string.downloads_state_imported),
            color = colors.gold,
            lines = lines,
        )
    }
}

/** [more] stands behind [text] only where that is one line and it fits whole. */
@Composable
private fun Note(text: String, color: Color, lines: Int, more: String? = null) {
    val style = LocalSoulbeetTypography.current.bodySm
    Layout(
        content = {
            Text(
                text = text,
                style = style,
                color = color,
                minLines = lines,
                maxLines = lines,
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
            ?.takeIf { first[FirstBaseline] == first[LastBaseline] && first.width + it.width <= constraints.maxWidth }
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
        SeamLightBar(active = !getting.isOld, modifier = modifier)
    } else {
        Box(modifier.fillMaxWidth()) {
            Box(
                Modifier
                    .fillMaxWidth(percent / 100f)
                    .height(2.dp)
                    .background(if (getting.isOld) SolidColor(colors.textMuted) else Brush.horizontalGradient(listOf(colors.accentSolid, colors.leafSolid))),
            )
        }
    }
}
