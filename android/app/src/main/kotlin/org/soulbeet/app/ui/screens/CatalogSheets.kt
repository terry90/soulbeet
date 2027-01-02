package org.soulbeet.app.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.focusable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.soulbeet.app.AppUiState
import org.soulbeet.app.CatalogPage
import org.soulbeet.app.CatalogSlot
import org.soulbeet.app.R
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.RemoteArtistDetailUi
import org.soulbeet.app.RemoteSongDetailUi
import org.soulbeet.app.UiNotice
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.cover
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.data.FormattingUtils
import org.soulbeet.app.playsAlbum
import org.soulbeet.app.playsSong
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetShapes
import org.soulbeet.app.ui.components.CatalogPageNotice
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.LoadingSongRow
import org.soulbeet.app.ui.components.SheetList
import org.soulbeet.app.ui.components.SongGap
import org.soulbeet.app.ui.components.SongReach
import org.soulbeet.app.ui.components.TextTabs
import org.soulbeet.app.ui.components.LocalCoverLoading
import org.soulbeet.app.ui.components.PlayPillIcon
import org.soulbeet.app.ui.components.PlayPillSides
import org.soulbeet.app.ui.components.VinylCover
import org.soulbeet.app.ui.components.WidePage
import org.soulbeet.app.ui.components.canRetry
import org.soulbeet.app.ui.components.playWord
import org.soulbeet.app.ui.components.reachesOver
import org.soulbeet.app.ui.components.rememberClipView
import org.soulbeet.app.ui.components.requestFocusIfPresent
import org.soulbeet.app.ui.components.sheetSection
import org.soulbeet.app.ui.components.wordWidth
import org.soulbeet.app.ui.editionFacts
import org.soulbeet.core.FfiCatalogEnd
import org.soulbeet.core.FfiOnlineArtistMatch
import org.soulbeet.core.FfiOnlineTrackMatch

/** The page of the catalog that lies on top. Below it every other one stays as it was left. */
@Composable
internal fun CatalogPageSheet(
    pages: List<CatalogPage>,
    state: AppUiState,
    actions: CatalogActions,
    onBack: () -> Unit,
    onRetry: () -> Unit,
    onSettings: () -> Unit,
    onDismissNotice: () -> Unit = {},
    pickNotice: @Composable () -> Unit = {},
    onAlbumsSeen: (turn: Long) -> Unit = {},
    onShowLate: (turn: Long) -> Unit = {},
) {
    val left = rememberSaveableStateHolder()
    val page = pages.lastOrNull() ?: return
    val below = pages.getOrNull(pages.size - 2)?.name
    val back = {
        left.removeState(page.turn)
        onBack()
    }
    key(page.turn) {
        left.SaveableStateProvider(page.turn) {
            when (page) {
                is RemoteAlbumDetailUi ->
                    RemoteAlbumDetailSheet(page, state, actions, back, onRetry, onSettings, onDismissNotice, below, pickNotice)
                is RemoteArtistDetailUi ->
                    RemoteArtistDetailSheet(
                        page, state, actions, back, onRetry, onSettings, onDismissNotice, below, pickNotice,
                        onAlbumsSeen = { onAlbumsSeen(page.turn) },
                        onShowLate = { onShowLate(page.turn) },
                    )
                is RemoteSongDetailUi ->
                    RemoteSongSheet(page.song, state, actions, back, onDismissNotice, below, pickNotice)
            }
        }
    }
}

/** The artist in the head of a page, as the place it was left from. */
private const val ARTIST = "artist"

/** How a page was left, so that it is the same after what was opened on it. */
private class PagePlace(val list: LazyListState, val returnedTo: String?, private val opened: (String) -> Unit) {
    /** What [row] does, which is written down before another page covers this one. */
    fun actionsOf(row: String, actions: CatalogActions) = actions.leaving { opened(row) }
}

@Composable
private fun rememberPagePlace(): PagePlace {
    val list = rememberLazyListState()
    var openedBy by rememberSaveable { mutableStateOf<String?>(null) }
    val returnedTo = remember { openedBy }
    // Turning the phone later is no way back.
    LaunchedEffect(Unit) { openedBy = null }
    return remember(list) { PagePlace(list, returnedTo) { openedBy = it } }
}

private fun albumRow(at: Int, song: FfiOnlineTrackMatch) = "rad_${at}_${acquireTrackKey(song)}"

private fun topSongRow(at: Int, song: FfiOnlineTrackMatch) = "att_${at}_${acquireTrackKey(song)}"

/** An album of the catalog. Opening it only shows it. */
@Composable
internal fun RemoteAlbumDetailSheet(
    detail: RemoteAlbumDetailUi,
    state: AppUiState,
    actions: CatalogActions,
    onDismiss: () -> Unit,
    onRetry: () -> Unit,
    onSettings: () -> Unit,
    onDismissNotice: () -> Unit = {},
    /** The page it was opened from. */
    below: String? = null,
    pickNotice: @Composable () -> Unit = {},
) {
    val place = rememberPagePlace()
    val album = detail.album
    val states = rememberCatalogStates(state)
    val slot = states.of(album)
    val title = remember { FocusRequester() }
    val tryAgain = rememberTryAgain(detail.miss, detail.isLoading, title, onRetry)
    val artistId = album.artistId?.takeIf { it.isNotBlank() }
        ?: detail.tracks.firstNotNullOfOrNull { song -> song.artistId?.takeIf { it.isNotBlank() } }
    val songs = remember(detail.tracks, states) { states.clipKeys(detail.tracks.withIndex().toList(), ::albumRow) }
    val clips = rememberClipView(detail.turn, words = null, isSettled = !detail.isLoading && detail.miss == null, songs, place.list)
    CatalogSheet(onDismiss, state.notice, onDismissNotice, pickNotice, place.list) { wide ->
        sheetSection(spacing = 8.dp) {
            below?.let { BackTo(it, onDismiss) }
            CatalogDetailHead(
                title = album.title,
                focus = title,
                artist = album.artist,
                cover = album.cover(LocalCoverLoading.current.keepsCovers),
                facts = releaseFacts(album) + listOfNotNull(
                    album.trackCount?.toInt()?.takeIf { it > 0 }?.let { pluralStringResource(R.plurals.android_plural_tracks, it, it) },
                ),
                edition = editionFacts(album),
                slot = slot,
                isAlbum = true,
                folder = state.folder,
                onArtist = { place.actionsOf(ARTIST, actions).openArtistNamed(artistId, album.artist, album.provider) },
                artistReturned = place.returnedTo == ARTIST,
                onSlot = { actions.pressAlbum(album) },
                onPlay = { actions.playAlbum(album) },
            ) { AlbumEntries(album, slot, state.folder, actions, states.isListed(album), onAlbumPage = true) }
        }
        when {
            detail.miss != null ->
                missed(detail.miss, detail.isLoading, tryAgain, onSettings, onOtherEditions = { actions.chooseEdition(album) })
            detail.isLoading -> loadingSongs(album.trackCount?.toInt(), R.string.android_search_loading_tracklist)
            detail.tracks.isEmpty() -> item { SheetNote(stringResource(R.string.android_search_no_tracks_release)) }
            else -> {
                item(key = "songs") {
                    CatalogSubheading(stringResource(R.string.android_library_cat_tracks)) { CatalogLegend(state.folder, actions) }
                }
                val discs = detail.tracks.withIndex().groupBy { (_, song) -> song.disc ?: 1u }
                for ((disc, songs) in discs) {
                    if (discs.size > 1) {
                        item(key = "disc_$disc") {
                            CatalogSubheading(stringResource(R.string.search_disc_number, disc.toString()))
                        }
                    }
                    itemsIndexed(songs, key = { _, (at, song) -> albumRow(at, song) }) { nth, (_, song) ->
                        val own = states.of(song)
                        CatalogSong(
                            song = song,
                            // Its songs come with the album, so none of them is asked for on its own meanwhile.
                            slot = if (slot is CatalogSlot.Getting && own == CatalogSlot.Get) CatalogSlot.Getting(isOld = slot.isOld) else own,
                            folder = state.folder,
                            actions = actions,
                            wide = wide,
                            number = song.position?.toInt() ?: (nth + 1),
                            listed = states.isListed(song),
                            clips = clips,
                            isPlaying = state.playsSong(states.songId(song)),
                        )
                    }
                }
            }
        }
    }
}

/** An artist of the catalog, with the songs heard most and the albums. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun RemoteArtistDetailSheet(
    detail: RemoteArtistDetailUi,
    state: AppUiState,
    actions: CatalogActions,
    onDismiss: () -> Unit,
    onRetry: () -> Unit,
    onSettings: () -> Unit,
    onDismissNotice: () -> Unit = {},
    below: String? = null,
    pickNotice: @Composable () -> Unit = {},
    onAlbumsSeen: () -> Unit = {},
    onShowLate: () -> Unit = {},
) {
    val place = rememberPagePlace()
    var firstLate by remember { mutableStateOf<String?>(null) }
    var kind by rememberSaveable { mutableStateOf<ReleaseKind?>(null) }
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val loaded = detail.detail
    val artist = loaded?.artist ?: detail.artist
    val states = rememberCatalogStates(state)
    val title = remember { FocusRequester() }
    val tryAgain = rememberTryAgain(detail.miss, detail.isLoading, title, onRetry)
    val songs = remember(loaded, states) { states.clipKeys(loaded?.topTracks.orEmpty().withIndex().toList(), ::topSongRow) }
    val clips = rememberClipView(detail.turn, words = null, isSettled = !detail.isLoading && detail.miss == null, songs, place.list)
    CatalogSheet(onDismiss, state.notice, onDismissNotice, pickNotice, place.list) { wide ->
        sheetSection {
            below?.let { BackTo(it, onDismiss) }
            Row(verticalAlignment = Alignment.CenterVertically) {
                ArtistPicture(artist, size = 64.dp)
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Text(
                        text = artist.name,
                        style = type.titleMd,
                        color = colors.textPrimary,
                        modifier = Modifier.focusRequester(title).focusable().semantics { heading() },
                    )
                    Text(
                        text = listOfNotNull(
                            artist.disambiguation?.trim()?.takeIf { it.isNotEmpty() },
                            fanWords(artist.fanCount)?.whole,
                        ).joinToString(" · "),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
            }
            if (!loaded?.others.isNullOrEmpty()) {
                Text(
                    text = stringResource(R.string.search_other_artists_named, artist.name),
                    style = type.bodySm,
                    color = colors.textMuted,
                    modifier = Modifier.padding(top = 4.dp),
                )
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    loaded?.others.orEmpty().forEach { other ->
                        val row = "other_${other.id}"
                        OtherArtist(other, returned = place.returnedTo == row) { place.actionsOf(row, actions).openArtist(other) }
                    }
                }
            }
        }
        when {
            detail.miss != null -> missed(detail.miss, detail.isLoading, tryAgain, onSettings)
            detail.isLoading -> loadingSongs(null, R.string.android_search_loading_artist)
            loaded == null -> Unit
            loaded.topTracks.isEmpty() && loaded.albums.isEmpty() && loaded.albumsPending ->
                loadingSongs(null, R.string.android_search_loading_artist)
            loaded.topTracks.isEmpty() && loaded.albums.isEmpty() ->
                item { SheetNote(stringResource(R.string.android_search_artist_empty)) }
            else -> {
                if (loaded.topTracks.isNotEmpty()) {
                    item(key = "songs") {
                        CatalogSubheading(stringResource(R.string.android_search_top_tracks)) { CatalogLegend(state.folder, actions) }
                    }
                    itemsIndexed(loaded.topTracks, key = ::topSongRow) { at, song ->
                        val row = "att_$at"
                        CatalogSong(
                            song = song,
                            slot = states.of(song),
                            folder = state.folder,
                            actions = place.actionsOf(row, actions),
                            wide = wide,
                            listed = states.isListed(song),
                            returned = place.returnedTo == row,
                            clips = clips,
                            isPlaying = state.playsSong(states.songId(song)),
                        )
                    }
                }
                if (loaded.albums.isNotEmpty()) {
                    val kinds = ReleaseKind.entries.filter { one -> loaded.albums.any { ReleaseKind.of(it) == one } }
                    val chosen = kind?.takeIf { it in kinds }
                    item(key = "albums") {
                        LaunchedEffect(Unit) { onAlbumsSeen() }
                        CatalogSubheading(stringResource(R.string.search_albums_eps_singles)) {
                            when {
                                detail.late.isNotEmpty() -> ShowLate(detail.late.size) {
                                    firstLate = detail.late.first().id
                                    kind = null
                                    onShowLate()
                                }
                                loaded.topTracks.isEmpty() && state.folder != FolderCheck.READY ->
                                    CatalogLegend(state.folder, actions, songs = false)
                                !loaded.complete -> Text(
                                    text = stringResource(R.string.search_releases_incomplete),
                                    style = type.bodySm,
                                    color = colors.textMuted,
                                    textAlign = TextAlign.End,
                                )
                            }
                        }
                    }
                    if (kinds.size > 1) {
                        item(key = "kinds") {
                            TextTabs(
                                tabs = (listOf(null) + kinds).map { one ->
                                    one to stringResource(one?.tab ?: R.string.android_search_filter_all)
                                },
                                selected = chosen,
                                onSelect = { kind = it },
                                modifier = Modifier.reachesOver(start = 16.dp, end = 16.dp).padding(bottom = 8.dp),
                            )
                        }
                    }
                    val shown = loaded.albums.filter { chosen == null || ReleaseKind.of(it) == chosen }
                    itemsIndexed(shown, key = { at, album -> "aal_${at}_${album.id}" }) { _, album ->
                        val row = "aal_${album.id}"
                        CatalogAlbum(
                            album = album,
                            slot = states.of(album),
                            folder = state.folder,
                            actions = place.actionsOf(row, actions),
                            ofArtist = true,
                            listed = states.isListed(album),
                            returned = place.returnedTo == row || firstLate == album.id,
                            isPlaying = state.playsAlbum(states.inLibrary(album)),
                        )
                    }
                }
            }
        }
    }
}

/** Says that more albums were found. A screen reader hears it, and nothing moves before a press. */
@Composable
private fun ShowLate(count: Int, onClick: () -> Unit) {
    TextButton(
        onClick = onClick,
        shape = SoulbeetShapes.sm,
        contentPadding = PaddingValues(horizontal = 12.dp),
        modifier = Modifier.reachesOver(end = 12.dp).heightIn(min = 48.dp).semantics { liveRegion = LiveRegionMode.Polite },
    ) {
        Text(
            text = pluralStringResource(R.plurals.search_releases_more, count, count),
            style = LocalSoulbeetTypography.current.bodySm.copy(fontWeight = FontWeight.SemiBold),
            color = LocalSoulbeetColors.current.leafText,
            textAlign = TextAlign.End,
        )
    }
}

/** Everything the catalog knows about a song that belongs to no album. */
@Composable
internal fun RemoteSongSheet(
    song: FfiOnlineTrackMatch,
    state: AppUiState,
    actions: CatalogActions,
    onDismiss: () -> Unit,
    onDismissNotice: () -> Unit = {},
    below: String? = null,
    pickNotice: @Composable () -> Unit = {},
) {
    val place = rememberPagePlace()
    val states = rememberCatalogStates(state)
    val slot = states.of(song)
    CatalogSheet(onDismiss, state.notice, onDismissNotice, pickNotice, place.list) {
        sheetSection(spacing = 0.dp) {
            below?.let { BackTo(it, onDismiss) }
            CatalogDetailHead(
                title = song.title,
                artist = song.artist,
                cover = song.cover(LocalCoverLoading.current.keepsCovers),
                facts = listOf(
                    song.variantLabel,
                    song.album,
                    song.year?.toString(),
                    song.durationSecs.toLong().takeIf { it > 0L }?.let(FormattingUtils::formatDurationSecs),
                ),
                slot = slot,
                isAlbum = false,
                folder = state.folder,
                onArtist = { place.actionsOf(ARTIST, actions).openArtistNamed(song.artistId, song.artist, song.provider) },
                artistReturned = place.returnedTo == ARTIST,
                isPlaying = state.playsSong(states.songId(song)),
                onSlot = { actions.pressSong(song) },
            ) { SongEntries(song, slot, state.folder, actions, states.isListed(song), onAlbumPage = false) }
            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
                CatalogLegend(state.folder, actions)
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CatalogSheet(
    onDismiss: () -> Unit,
    notice: UiNotice?,
    onDismissNotice: () -> Unit,
    pickNotice: @Composable () -> Unit,
    place: LazyListState,
    content: LazyListScope.(wide: Boolean) -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = colors.surfaceLow,
        contentColor = colors.textPrimary,
        scrimColor = colors.scrim,
    ) {
        FloatingNotice(notice, onDismissNotice)
        pickNotice()
        BoxWithConstraints {
            val wide = maxWidth >= WidePage
            SheetList(rowSpacing = SongGap, place = place) { content(wide) }
        }
    }
}

@Composable
private fun BackTo(name: String, onBack: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    Row(
        modifier = Modifier
            .reachesOver(start = SongReach, end = SongReach)
            .clip(SoulbeetShapes.sm)
            .clickable(role = Role.Button, onClick = onBack)
            .heightIn(min = 48.dp)
            .padding(horizontal = SongReach),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = null, tint = colors.leafText, modifier = Modifier.size(18.dp))
        Text(
            text = stringResource(R.string.android_search_back_to_name, name),
            style = LocalSoulbeetTypography.current.bodySm,
            color = colors.leafText,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** With less room than this for the name of the album, Play is a disc. */
private val NameBesidePlay = 140.dp

/**
 * Cover, name and artist of what is shown, with the same button and dots as on its row. An album of
 * the library has the Play button of its page there instead.
 */
@Composable
private fun CatalogDetailHead(
    title: String,
    artist: String,
    cover: Any?,
    facts: List<String?>,
    /** What tells this edition from others. */
    edition: String? = null,
    slot: CatalogSlot,
    isAlbum: Boolean,
    folder: FolderCheck,
    onArtist: () -> Unit,
    artistReturned: Boolean,
    onSlot: () -> Unit,
    isPlaying: Boolean = false,
    onPlay: () -> Unit = {},
    /** With it the title can take the focus. */
    focus: FocusRequester? = null,
    entries: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalSoulbeetColors.current
    val type = LocalSoulbeetTypography.current
    val pill = PlayPillSides * 2 + PlayPillIcon + wordWidth(stringResource(R.string.android_common_play), playWord)
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        // The dots reach 16 dp past the margin.
        val main = if (isAlbum) MainPlay(pill.takeIf { maxWidth - 116.dp - it >= NameBesidePlay }, onPlay) else null
        Row(Modifier.fillMaxWidth().padding(bottom = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            VinylCover(cover, size = 64.dp, shape = SoulbeetShapes.sm)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(
                    text = title,
                    style = type.titleMd,
                    color = colors.textPrimary,
                    modifier = Modifier
                        .then(if (focus != null) Modifier.focusRequester(focus).focusable() else Modifier)
                        .semantics { heading() },
                )
                if (artist.isNotBlank()) {
                    val open = stringResource(R.string.android_search_open_artist_cd)
                    val focus = remember { FocusRequester() }
                    LaunchedEffect(Unit) { if (artistReturned) focus.requestFocusIfPresent() }
                    Box(
                        contentAlignment = Alignment.CenterStart,
                        modifier = Modifier
                            .reachesOver(vertical = 14.dp)
                            .clip(SoulbeetShapes.xs)
                            .focusRequester(focus)
                            .clickable(role = Role.Button, onClickLabel = open, onClick = onArtist)
                            .heightIn(min = 48.dp),
                    ) {
                        Text(
                            text = artist,
                            style = type.body.copy(fontSize = 14.sp, lineHeight = 20.sp, fontWeight = FontWeight.Medium),
                            color = colors.textSecondary,
                        )
                    }
                }
                SlotNote(slot, folder == FolderCheck.READY) {
                    Text(
                        text = facts.mapNotNull { fact -> fact?.trim()?.takeIf { it.isNotEmpty() } }.joinToString(" · "),
                        style = type.bodySm,
                        color = colors.textSecondary,
                    )
                }
                slotReason(slot, isAlbum)?.let {
                    Text(text = it, style = type.bodySm, color = colors.textSecondary)
                }
                edition?.let { Text(text = it, style = type.bodySm, color = colors.textMuted) }
            }
            Spacer(Modifier.width(8.dp))
            SlotAndDots(title, artist, slot, isPlaying, isAlbum, folder == FolderCheck.READY, onSlot, main, entries)
        }
        SlotSeam(slot, Modifier.align(Alignment.BottomStart))
    }
}

@Composable
private fun OtherArtist(artist: FfiOnlineArtistMatch, returned: Boolean, onOpen: () -> Unit) {
    val colors = LocalSoulbeetColors.current
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { if (returned) focus.requestFocusIfPresent() }
    val about = artist.disambiguation?.trim()?.takeIf { it.isNotEmpty() }
    OutlinedButton(
        onClick = onOpen,
        shape = SoulbeetShapes.sm,
        border = BorderStroke(1.dp, colors.borderDefault),
        modifier = Modifier.focusRequester(focus).heightIn(min = 48.dp),
    ) {
        Text(
            text = if (about == null) artist.name else "${artist.name} ($about)",
            style = LocalSoulbeetTypography.current.bodySm,
            color = colors.textPrimary,
        )
    }
}

/** Holds the place of the songs, so little moves when they come. */
private fun LazyListScope.loadingSongs(count: Int?, label: Int) = item(key = "loading") {
    val name = stringResource(label)
    Column(
        verticalArrangement = Arrangement.spacedBy(SongGap),
        modifier = Modifier
            .padding(top = 48.dp)
            .reachesOver(start = SongReach, end = SongReach)
            .semantics {
                contentDescription = name
                liveRegion = LiveRegionMode.Polite
            },
    ) {
        repeat((count ?: 5).coerceIn(1, 12)) { LoadingSongRow() }
    }
}

private fun LazyListScope.missed(
    miss: FfiCatalogEnd,
    asking: Boolean,
    onRetry: () -> Unit,
    onSettings: () -> Unit,
    onOtherEditions: (() -> Unit)? = null,
) = item(key = "miss") {
    CatalogPageNotice(miss, asking, onRetry, onSettings, Modifier.padding(top = 12.dp), onOtherEditions)
}

/** Asks again. The focus goes to the [title] once the button is gone. */
@Composable
private fun rememberTryAgain(miss: FfiCatalogEnd?, isAsking: Boolean, title: FocusRequester, onRetry: () -> Unit): () -> Unit {
    var isPressed by remember { mutableStateOf(false) }
    LaunchedEffect(miss, isAsking) {
        if (!isPressed || isAsking) return@LaunchedEffect
        isPressed = false
        if (miss?.why?.canRetry != true) title.requestFocusIfPresent()
    }
    return { isPressed = true; onRetry() }
}

@Composable
private fun SheetNote(text: String) {
    Text(
        text = text,
        style = LocalSoulbeetTypography.current.bodySm,
        color = LocalSoulbeetColors.current.textSecondary,
        modifier = Modifier.padding(vertical = 12.dp).semantics { liveRegion = LiveRegionMode.Polite },
    )
}
