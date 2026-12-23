package org.soulbeet.media

import android.content.ContentResolver
import android.content.Context
import android.net.Uri
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.Player
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaConstants
import org.soulbeet.core.FfiAutoBrowseGroupKind
import org.soulbeet.core.FfiAutoBrowseNode
import org.soulbeet.core.FfiAutoNodeKind
import org.soulbeet.core.FfiEndlessTrack
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import java.io.File

/**
 * Parsed contextual track reference (`ctx:<parentId>|track:<trackId>`) allowing Android Auto
 * track taps inside playlists, albums, offline downloads, or discovery triage to hydrate the
 * full sibling queue starting at [trackId].
 */
data class ContextualTrackRef(
    val parentId: String,
    val trackId: String,
    val position: Int? = null,
)

internal enum class StarredAction(val id: String, private val title: Int) {
    PLAY("starred:play", R.string.auto_action_play_all),
    SHUFFLE("starred:shuffle", R.string.auto_action_shuffle);

    fun item(context: Context): MediaItem = MediaItem.Builder()
        .setMediaId(id)
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle(context.getString(title))
                .setIsBrowsable(false)
                .setIsPlayable(true)
                .setMediaType(MediaMetadata.MEDIA_TYPE_PLAYLIST)
                .build(),
        )
        .build()
}

/**
 * Pure mapper turning `lib/client-core`'s bounded Android Auto browse tree into
 * `CAR.VALIDATOR`-compliant Media3 [MediaItem] hierarchies.
 *
 * Enforces:
 * - Exactly 4 root tabs (`For You`, `Playlists`, `Library`, `Radio`) with crisp vector icons.
 * - Group section headers (`EXTRAS_KEY_CONTENT_STYLE_GROUP_TITLE_HINT`) and split Grid-over-List
 *   styling (`Continue Listening` rendered as wide list rows under `Right Now` / `Discover` grids).
 * - Native offline badges (`EXTRAS_KEY_DOWNLOAD_STATUS`) on cached items.
 * - Procedural Midnight Studio Mix Sleeves (`content://<authority>/sleeve/<slug>`) and branded
 *   fallback artwork (never exposing Navidrome placeholders or broken `FileNotFoundException` tiles).
 * - Overflow-safe pagination even when Android Auto passes `pageSize = Int.MAX_VALUE`.
 */
@OptIn(UnstableApi::class)
object AutoBrowseTree {

    const val ROOT_ID: String = "root"
    const val RECENT_ROOT_ID: String = "root:recent"
    const val TAB_FOR_YOU: String = "tab:for_you"
    const val TAB_PLAYLISTS: String = "tab:playlists"
    const val TAB_LIBRARY: String = "tab:library"
    const val TAB_RADIO: String = "tab:radio"

    const val FOR_YOU_DRIVE_MIX: String = "for_you:drive_mix"
    const val FOR_YOU_TRIAGE: String = "for_you:triage"
    const val PLAYLIST_STARRED: String = "playlist:starred"

    const val LIB_OFFLINE: String = "lib:offline"
    const val LIB_RECENT: String = "lib:recent"
    const val LIB_RECENT_ARTISTS: String = "lib:recent_artists"

    const val RADIO_SHUFFLE: String = "radio:shuffle"
    const val PREFIX_RADIO_MOOD: String = "radio:mood:"
    const val PREFIX_RADIO_GENRE: String = "radio:genre:"

    const val PREFIX_TRACK: String = "track:"
    const val PREFIX_PLAYLIST: String = "playlist:"
    const val PREFIX_ALBUM: String = "album:"
    const val PREFIX_ARTIST: String = "artist:"
    const val PREFIX_RADIO_ARTIST: String = "radio:artist:"
    const val PREFIX_AZ: String = "az:"
    const val PREFIX_AZ_ALBUM: String = "az_album:"

    const val GROUP_CONTINUE_LISTENING: String = "Continue Listening"

    const val PREFIX_RESUME: String = "for_you:resume:"
    private const val PREFIX_OFFLINE: String = "offline:"
    const val CONTEXT_PREFIX: String = "ctx:"
    const val CONTEXT_SEPARATOR: String = "|track:"

    const val EXTRA_IS_DISCOVERY: String = "org.soulbeet.media.extra.IS_DISCOVERY"
    const val EXTRA_IS_STARRED: String = "org.soulbeet.media.extra.IS_STARRED"
    const val EXTRA_IS_OFFLINE_CACHED: String = "org.soulbeet.media.extra.IS_OFFLINE_CACHED"
    const val EXTRA_OFFLINE_ONLY: String = "org.soulbeet.media.extra.OFFLINE_ONLY"
    const val EXTRA_RATING: String = "org.soulbeet.media.extra.RATING"
    const val EXTRA_TRACK_ID: String = "org.soulbeet.media.extra.TRACK_ID"
    const val EXTRA_COVER_ART_ID: String = "org.soulbeet.media.extra.COVER_ART_ID"
    const val EXTRA_NODE_KIND: String = "org.soulbeet.media.extra.NODE_KIND"
    const val EXTRA_SOURCE_LABEL: String = "org.soulbeet.media.extra.SOURCE_LABEL"

    /** The source of a queue of New picks. */
    const val NEW_PICKS_LABEL: String = "Discovery Triage"
    const val EXTRA_PARENT_BROWSE_ID: String = "org.soulbeet.media.extra.PARENT_BROWSE_ID"
    const val EXTRA_SLEEVE_SLUG: String = "org.soulbeet.media.extra.SLEEVE_SLUG"
    const val EXTRA_RAW_ALBUM_NAME: String = "org.soulbeet.media.extra.RAW_ALBUM_NAME"
    const val EXTRA_RG_TRACK_GAIN: String = "org.soulbeet.media.extra.RG_TRACK_GAIN"
    const val EXTRA_RG_ALBUM_GAIN: String = "org.soulbeet.media.extra.RG_ALBUM_GAIN"
    const val EXTRA_RG_TRACK_PEAK: String = "org.soulbeet.media.extra.RG_TRACK_PEAK"
    const val EXTRA_RG_ALBUM_PEAK: String = "org.soulbeet.media.extra.RG_ALBUM_PEAK"
    const val EXTRA_IS_ALBUM_CONTEXT: String = "org.soulbeet.media.extra.IS_ALBUM_CONTEXT"
    const val EXTRA_IS_ENDLESS: String = "org.soulbeet.extra.IS_ENDLESS"
    const val EXTRA_REASON_LABEL: String = "org.soulbeet.extra.REASON_LABEL"

    const val EXTRAS_KEY_CONTENT_STYLE_SUPPORTED: String =
        "android.media.browse.CONTENT_STYLE_SUPPORTED"
    const val EXTRAS_KEY_SEARCH_SUPPORTED: String =
        "android.media.browse.SEARCH_SUPPORTED"
    const val EXTRAS_KEY_CONTENT_STYLE_SINGLE_ITEM: String =
        MediaConstants.EXTRAS_KEY_CONTENT_STYLE_SINGLE_ITEM
    const val EXTRAS_KEY_CONTENT_STYLE_GROUP_TITLE_HINT: String =
        MediaConstants.EXTRAS_KEY_CONTENT_STYLE_GROUP_TITLE
    const val EXTRAS_KEY_DOWNLOAD_STATUS: String =
        MediaConstants.EXTRAS_KEY_DOWNLOAD_STATUS
    const val EXTRAS_VALUE_DOWNLOAD_STATUS_DOWNLOADED: Long =
        MediaConstants.EXTRAS_VALUE_STATUS_DOWNLOADED

    internal const val MAX_ROOT_TABS: Int = 4

    /**
     * Builds the root [MediaItem] returned by `onGetLibraryRoot`.
     */
    fun rootMediaItem(): MediaItem {
        val extras = Bundle().apply {
            putBoolean(EXTRAS_KEY_CONTENT_STYLE_SUPPORTED, true)
            putInt(
                MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE,
                MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM,
            )
            putInt(
                MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE,
                MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM,
            )
        }
        val metadata = MediaMetadata.Builder()
            .setTitle("Soulbeet")
            .setIsBrowsable(true)
            .setIsPlayable(false)
            .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED)
            .setExtras(extras)
            .build()
        return MediaItem.Builder()
            .setMediaId(ROOT_ID)
            .setMediaMetadata(metadata)
            .build()
    }

    /**
     * Builds the dedicated recent-media root [MediaItem] returned when `params.isRecent == true`
     * (used by Android SystemUI / Android Auto media resumption cards).
     */
    fun recentRootMediaItem(context: Context? = null): MediaItem {
        val title = context?.getString(R.string.auto_continue_listening) ?: "Continue Listening"
        val metadata = MediaMetadata.Builder()
            .setTitle(title)
            .setIsBrowsable(true)
            .setIsPlayable(false)
            .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED)
            .build()
        return MediaItem.Builder()
            .setMediaId(RECENT_ROOT_ID)
            .setMediaMetadata(metadata)
            .build()
    }

    /**
     * Maps the 4 fixed root tabs (`For You`, `Playlists`, `Library`, `Radio`) returned by
     * `core.autoRootTabs()` into `CAR.VALIDATOR`-compliant root tab [MediaItem]s with crisp
     * vector tab icons.
     */
    fun mapRootTabs(
        nodes: List<FfiAutoBrowseNode>,
        artAuthority: String,
        packageName: String? = null,
    ): List<MediaItem> =
        nodes
            .take(MAX_ROOT_TABS)
            .map { node ->
                val tabMediaType = when (node.id) {
                    TAB_PLAYLISTS -> MediaMetadata.MEDIA_TYPE_FOLDER_PLAYLISTS
                    TAB_RADIO -> MediaMetadata.MEDIA_TYPE_FOLDER_RADIO_STATIONS
                    else -> MediaMetadata.MEDIA_TYPE_FOLDER_MIXED
                }
                val (browsableStyle, playableStyle) = when (node.id) {
                    TAB_FOR_YOU, TAB_PLAYLISTS, TAB_RADIO ->
                        MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM to
                            MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM

                    TAB_LIBRARY ->
                        MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM to
                            MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM

                    else ->
                        MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM to
                            MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM
                }
                val extras = Bundle().apply {
                    putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE, browsableStyle)
                    putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE, playableStyle)
                    putString(EXTRA_NODE_KIND, FfiAutoNodeKind.TAB.name)
                }
                val tabIconUri = tabIconUriOrNull(packageName, node.id)
                    ?: artworkUriOrNull(artAuthority, node.coverArtId)
                val metadata = MediaMetadata.Builder()
                    .setTitle(node.title)
                    .setDisplayTitle(node.title)
                    .setSubtitle(node.subtitle)
                    .setIsBrowsable(true)
                    .setIsPlayable(false)
                    .setMediaType(tabMediaType)
                    .setArtworkUri(tabIconUri)
                    .setExtras(extras)
                    .build()
                MediaItem.Builder()
                    .setMediaId(node.id)
                    .setMediaMetadata(metadata)
                    .build()
            }

    /**
     * Maps a single [FfiAutoBrowseNode] into a Media3 [MediaItem], optionally enriched with full
     * [FfiTrack] metadata and parent browse context when available.
     */
    fun mapNode(
        node: FfiAutoBrowseNode,
        artAuthority: String,
        trackDetails: FfiTrack? = null,
        parentBrowseId: String? = null,
        packageName: String? = null,
        isArtCached: Boolean = false,
        trackPosition: Int? = null,
    ): MediaItem {
        if (node.kind == FfiAutoNodeKind.TAB) {
            return mapRootTabs(listOf(node), artAuthority, packageName).first()
        }

        val rawTrackId = if (node.kind == FfiAutoNodeKind.TRACK) {
            extractTrackId(node.id)
        } else {
            null
        }
        val effectiveMediaId = if (rawTrackId != null && !parentBrowseId.isNullOrBlank() &&
            !node.id.startsWith(PREFIX_RESUME)
        ) {
            contextualTrackId(parentBrowseId, rawTrackId, trackPosition)
        } else {
            node.id
        }
        val effectiveCoverArtId = trackDetails?.coverArtId ?: node.coverArtId
        val isDiscovery = trackDetails?.isDiscovery ?: node.isPendingDiscovery
        val isStarred = trackDetails?.starred ?: false
        val rating = trackDetails?.userRating?.toInt() ?: 0

        val mediaType = when (node.kind) {
            FfiAutoNodeKind.TAB -> MediaMetadata.MEDIA_TYPE_FOLDER_MIXED
            FfiAutoNodeKind.FOLDER -> when {
                node.id == LIB_RECENT || node.id.startsWith(PREFIX_AZ_ALBUM) ->
                    MediaMetadata.MEDIA_TYPE_FOLDER_ALBUMS
                node.id == LIB_RECENT_ARTISTS || node.id.startsWith(PREFIX_AZ) ->
                    MediaMetadata.MEDIA_TYPE_FOLDER_ARTISTS
                else -> MediaMetadata.MEDIA_TYPE_FOLDER_MIXED
            }
            FfiAutoNodeKind.PLAYLIST -> MediaMetadata.MEDIA_TYPE_PLAYLIST
            FfiAutoNodeKind.ALBUM -> MediaMetadata.MEDIA_TYPE_ALBUM
            FfiAutoNodeKind.ARTIST -> MediaMetadata.MEDIA_TYPE_ARTIST
            FfiAutoNodeKind.TRACK -> MediaMetadata.MEDIA_TYPE_MUSIC
            FfiAutoNodeKind.RADIO_SEED -> MediaMetadata.MEDIA_TYPE_RADIO_STATION
        }

        val extras = Bundle().apply {
            putBoolean(EXTRA_IS_DISCOVERY, isDiscovery)
            putBoolean(EXTRA_IS_STARRED, isStarred)
            putBoolean(EXTRA_IS_OFFLINE_CACHED, node.isOfflineReady)
            putInt(EXTRA_RATING, rating)
            putString(EXTRA_NODE_KIND, node.kind.name)
            if (rawTrackId != null) {
                putString(EXTRA_TRACK_ID, rawTrackId)
            }
            if (!parentBrowseId.isNullOrBlank()) {
                putString(EXTRA_PARENT_BROWSE_ID, parentBrowseId)
            }
            if (!effectiveCoverArtId.isNullOrBlank()) {
                putString(EXTRA_COVER_ART_ID, effectiveCoverArtId)
            }
            if (!node.sleeveSlug.isNullOrBlank()) {
                putString(EXTRA_SLEEVE_SLUG, node.sleeveSlug)
            }
            if (!node.groupTitle.isNullOrBlank()) {
                putString(EXTRAS_KEY_CONTENT_STYLE_GROUP_TITLE_HINT, node.groupTitle)
            }
            val isContinueListening = node.groupKind == FfiAutoBrowseGroupKind.CONTINUE_LISTENING ||
                (node.groupKind == null && node.groupTitle == GROUP_CONTINUE_LISTENING)
            if (isContinueListening) {
                putInt(
                    EXTRAS_KEY_CONTENT_STYLE_SINGLE_ITEM,
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM,
                )
            }
            if (node.isOfflineReady) {
                putLong(EXTRAS_KEY_DOWNLOAD_STATUS, EXTRAS_VALUE_DOWNLOAD_STATUS_DOWNLOADED)
            }
            if (trackDetails != null) {
                putReplayGainExtras(
                    bundle = this,
                    track = trackDetails,
                    isAlbumContext = parentBrowseId?.startsWith(PREFIX_ALBUM) == true,
                )
            }
            applyChildContentStyleHints(this, node)
        }

        val artworkUri = resolveNodeArtworkUri(
            node = node,
            effectiveCoverArtId = effectiveCoverArtId,
            artAuthority = artAuthority,
            packageName = packageName,
            isArtCached = isArtCached,
        )

        val metadataBuilder = MediaMetadata.Builder()
            .setTitle(trackDetails?.title ?: node.title)
            .setDisplayTitle(trackDetails?.title ?: node.title)
            .setSubtitle(node.subtitle)
            .setIsBrowsable(node.browsable)
            .setIsPlayable(node.playable)
            .setMediaType(mediaType)
            .setArtworkUri(artworkUri)
            .setExtras(extras)

        if (node.kind == FfiAutoNodeKind.TRACK) {
            metadataBuilder.setArtist(trackDetails?.artistName ?: node.subtitle)
            if (!trackDetails?.albumName.isNullOrBlank()) {
                metadataBuilder.setAlbumTitle(trackDetails?.albumName)
            }
            if (trackDetails != null && trackDetails.durationSecs > 0L) {
                metadataBuilder.setDurationMs(trackDetails.durationSecs * 1_000L)
            }
        } else if (node.kind == FfiAutoNodeKind.ALBUM && !node.subtitle.isNullOrBlank()) {
            metadataBuilder.setArtist(node.subtitle)
        }

        return MediaItem.Builder()
            .setMediaId(effectiveMediaId)
            .setMediaMetadata(metadataBuilder.build())
            .build()
    }

    /**
     * Writes ReplayGain metadata and album-context flag onto a MediaMetadata extras [Bundle].
     */
    fun putReplayGainExtras(
        bundle: Bundle,
        track: FfiTrack,
        isAlbumContext: Boolean = false,
    ) {
        track.rgTrackGain?.takeIf { it.isFinite() }?.let { bundle.putFloat(EXTRA_RG_TRACK_GAIN, it) }
        track.rgAlbumGain?.takeIf { it.isFinite() }?.let { bundle.putFloat(EXTRA_RG_ALBUM_GAIN, it) }
        track.rgTrackPeak?.takeIf { it.isFinite() && it > 0.0f }?.let { bundle.putFloat(EXTRA_RG_TRACK_PEAK, it) }
        track.rgAlbumPeak?.takeIf { it.isFinite() && it > 0.0f }?.let { bundle.putFloat(EXTRA_RG_ALBUM_PEAK, it) }
        bundle.putBoolean(EXTRA_IS_ALBUM_CONTEXT, isAlbumContext)
    }

    /**
     * Reads [ReplayGainMetadata] from a MediaItem's `mediaMetadata.extras` [Bundle], returning
     * `null` when no ReplayGain keys are present.
     */
    fun replayGainFromExtras(extras: Bundle?): ReplayGainMetadata? {
        if (extras == null) return null
        val trackGain = if (extras.containsKey(EXTRA_RG_TRACK_GAIN)) extras.getFloat(EXTRA_RG_TRACK_GAIN) else null
        val albumGain = if (extras.containsKey(EXTRA_RG_ALBUM_GAIN)) extras.getFloat(EXTRA_RG_ALBUM_GAIN) else null
        val trackPeak = if (extras.containsKey(EXTRA_RG_TRACK_PEAK)) extras.getFloat(EXTRA_RG_TRACK_PEAK) else null
        val albumPeak = if (extras.containsKey(EXTRA_RG_ALBUM_PEAK)) extras.getFloat(EXTRA_RG_ALBUM_PEAK) else null
        val meta = ReplayGainMetadata(
            trackGain = trackGain?.takeIf { it.isFinite() },
            albumGain = albumGain?.takeIf { it.isFinite() },
            trackPeak = trackPeak?.takeIf { it.isFinite() && it > 0.0f },
            albumPeak = albumPeak?.takeIf { it.isFinite() && it > 0.0f },
        )
        return if (meta.isEmpty()) null else meta
    }

    fun isAlbumContextFromExtras(extras: Bundle?): Boolean =
        extras?.getBoolean(EXTRA_IS_ALBUM_CONTEXT, false) ?: false

    fun isEndlessFromExtras(extras: Bundle?): Boolean =
        extras?.getBoolean(EXTRA_IS_ENDLESS, false) ?: false

    fun reasonLabelFromExtras(extras: Bundle?): String? =
        extras?.getString(EXTRA_REASON_LABEL)?.trim()?.takeIf { it.isNotEmpty() }

    /**
     * Returns a copy of [item] with its Endless marker and optional [reasonLabel] updated in
     * `mediaMetadata.extras`. Clearing Endless (`isEndless = false`) removes `EXTRA_REASON_LABEL`.
     */
    fun withEndlessFlag(
        item: MediaItem,
        isEndless: Boolean,
        reasonLabel: String? = null,
    ): MediaItem {
        val nextExtras = Bundle().apply {
            item.mediaMetadata.extras?.let { putAll(it) }
            putBoolean(EXTRA_IS_ENDLESS, isEndless)
            if (isEndless && !reasonLabel.isNullOrBlank()) {
                putString(EXTRA_REASON_LABEL, reasonLabel.trim())
            } else if (!isEndless) {
                remove(EXTRA_REASON_LABEL)
            }
        }
        val nextMeta = item.mediaMetadata.buildUpon()
            .setExtras(nextExtras)
            .build()
        return item.buildUpon()
            .setMediaMetadata(nextMeta)
            .build()
    }

    /**
     * Converts an [FfiEndlessTrack] into a fallback [FfiTrack] when the track is not yet present
     * in the local SQLite mirror.
     */
    fun endlessTrackToFfiTrack(track: FfiEndlessTrack): FfiTrack = FfiTrack(
        id = track.songId,
        title = track.title.ifBlank { "Track" },
        artistId = null,
        artistName = track.artist,
        albumId = track.albumId,
        albumName = track.album.orEmpty(),
        trackNumber = null,
        discNumber = null,
        durationSecs = track.duration.coerceAtLeast(0L),
        year = null,
        genre = null,
        bitRate = null,
        suffix = null,
        contentType = null,
        sizeBytes = null,
        coverArtId = track.coverArtId?.takeIf { it.isNotBlank() } ?: track.songId,
        path = null,
        starred = track.starred,
        userRating = track.rating.toLong(),
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = track.isDiscovery,
        rgTrackGain = track.rgTrackGain,
        rgAlbumGain = track.rgAlbumGain,
        rgTrackPeak = track.rgTrackPeak,
        rgAlbumPeak = track.rgAlbumPeak,
        updatedAt = 0L,
    )

    /**
     * Infers whether a multi-track queue belongs to a single album (used during session restore
     * and Connect playback handoff so `ReplayGainMode.AUTO` preserves album dynamics).
     */
    fun inferAlbumContext(tracks: List<FfiTrack>): Boolean {
        if (tracks.size < 2) return false
        val firstAlbumId = tracks.first().albumId?.trim().orEmpty()
        if (firstAlbumId.isEmpty()) return false
        return tracks.all { it.albumId?.trim() == firstAlbumId }
    }

    /**
     * Maps a full [FfiTrack] into a playable [MediaItem] with optional resolved playback [mediaUri].
     */
    fun mapTrack(
        track: FfiTrack,
        artAuthority: String,
        isOfflineCached: Boolean = false,
        mediaUri: Uri? = null,
        sourceLabel: String? = null,
        isArtCached: Boolean = false,
        isAlbumContext: Boolean = false,
        isEndless: Boolean = false,
        reasonLabel: String? = null,
        offlineOnly: Boolean = false,
    ): MediaItem {
        val extras = Bundle().apply {
            putBoolean(EXTRA_IS_DISCOVERY, track.isDiscovery)
            putBoolean(EXTRA_IS_STARRED, track.starred)
            putBoolean(EXTRA_IS_OFFLINE_CACHED, isOfflineCached)
            if (offlineOnly) putBoolean(EXTRA_OFFLINE_ONLY, true)
            putInt(EXTRA_RATING, track.userRating.toInt())
            putString(EXTRA_TRACK_ID, track.id)
            putString(EXTRA_NODE_KIND, FfiAutoNodeKind.TRACK.name)
            if (!track.coverArtId.isNullOrBlank()) {
                putString(EXTRA_COVER_ART_ID, track.coverArtId)
            }
            if (!sourceLabel.isNullOrBlank()) {
                putString(EXTRA_SOURCE_LABEL, sourceLabel)
            }
            if (track.albumName.isNotBlank()) {
                putString(EXTRA_RAW_ALBUM_NAME, track.albumName)
            }
            if (isOfflineCached) {
                putLong(EXTRAS_KEY_DOWNLOAD_STATUS, EXTRAS_VALUE_DOWNLOAD_STATUS_DOWNLOADED)
            }
            if (isEndless) {
                putBoolean(EXTRA_IS_ENDLESS, true)
            }
            if (!reasonLabel.isNullOrBlank()) {
                putString(EXTRA_REASON_LABEL, reasonLabel.trim())
            }
            putReplayGainExtras(this, track, isAlbumContext = isAlbumContext)
        }

        val displayAlbum = buildNowPlayingContextLine(
            albumName = track.albumName,
            sourceLabel = sourceLabel,
            isDiscovery = track.isDiscovery,
        )

        val seed = track.albumName.ifBlank { track.title }
        val trackArtUri = track.coverArtId?.trim()?.takeIf { it.isNotEmpty() }?.let { cid ->
            CoverArtContentProvider.uriFor(
                authority = artAuthority,
                coverArtId = cid,
                fallbackKind = "track",
                fallbackSeed = seed,
                isCached = isArtCached,
            )
        } ?: CoverArtContentProvider.tileUriFor(artAuthority, "track", seed)

        val metadata = MediaMetadata.Builder()
            .setTitle(track.title)
            .setArtist(track.artistName)
            .setSubtitle(track.artistName)
            .setAlbumTitle(displayAlbum)
            .setIsBrowsable(false)
            .setIsPlayable(true)
            .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC)
            .setArtworkUri(trackArtUri)
            .apply {
                if (track.durationSecs > 0L) {
                    setDurationMs(track.durationSecs * 1_000L)
                }
            }
            .setExtras(extras)
            .build()

        val builder = MediaItem.Builder()
            .setMediaId(track.id)
            .setMediaMetadata(metadata)

        if (mediaUri != null) {
            val uri = if (offlineOnly && mediaUri.scheme == SoulbeetDataSourceFactory.SCHEME_SOULBEET) {
                mediaUri.buildUpon().appendQueryParameter(SoulbeetDataSourceFactory.PARAM_OFFLINE, "1").build()
            } else {
                mediaUri
            }
            builder.setUri(uri)
        }

        return builder.build()
    }

    data class PagedChildrenResult(
        val items: List<MediaItem>,
        val totalCount: Int,
    )

    /**
     * Fetches and maps paginated children for [parentId] from [core], returning both the paged
     * items and the true pre-pagination total count.
     */
    suspend fun loadChildrenWithTotal(
        core: CoreClient,
        parentId: String,
        page: Int,
        pageSize: Int,
        artAuthority: String,
        offlineOnly: Boolean = core.isOfflineOnly(),
        packageName: String? = null,
        context: Context? = null,
    ): PagedChildrenResult {
        val id = unscopedId(parentId)
        val range = AutoTrackRange.parse(id)
        val parent = range?.parent ?: id
        val offline = offlineOnly || isOfflineId(parentId) || core.isOfflineOnly()
        if (parent == ROOT_ID) {
            val rootTabs = mapRootTabs(core.autoRootTabs(), artAuthority, packageName)
            val pageItems = paginate(rootTabs, page, pageSize).map { scopedItem(it, offline) }
            return PagedChildrenResult(pageItems, rootTabs.size)
        }

        if (parent == RECENT_ROOT_ID) {
            val restored = PlaybackSessionStore.restoreSession(core, artAuthority, offlineOnly = offline)
                ?: return PagedChildrenResult(emptyList(), 0)
            val lastPlayed = restored.items.getOrNull(restored.startIndex)
                ?: return PagedChildrenResult(emptyList(), 0)
            val resume = lastPlayed.buildUpon().setMediaId("$PREFIX_RESUME${lastPlayed.mediaId}").build()
            return PagedChildrenResult(paginate(listOf(scopedItem(resume, offline)), page, pageSize), 1)
        }

        // Rust filters by availability before paging. A partially downloaded collection
        // remains playable offline even though it does not earn the full download badge.
        if (parent == TAB_FOR_YOU) PlaybackSessionStore.awaitPendingSave()
        val allNodes = core.autoChildrenWithOffline(parent, offline)
        val start = range?.start?.coerceAtMost(allNodes.size) ?: 0
        val nodes = if (range == null) allNodes else {
            allNodes.subList(start, minOf(range.endExclusive, allNodes.size))
        }
        if (nodes.isEmpty()) {
            val hint = AutoLibraryState.emptyHint(core, parent, offline)
                ?: return PagedChildrenResult(emptyList(), 0)
            return PagedChildrenResult(paginate(listOf(hint), page, pageSize), 1)
        }
        val actions = if (id == PLAYLIST_STARRED && context != null) {
            StarredAction.entries.map { it.item(context) }
        } else {
            emptyList()
        }
        val slots = AutoTrackRange.PAGE_SIZE - actions.size
        if (pageSize == Int.MAX_VALUE && AutoTrackRange.supports(parent) && nodes.size > slots) {
            val folders = AutoTrackRange.folders(parent, start, nodes.size, slots)
            val items = paginate(actions + folders, page, pageSize).map { scopedItem(it, offline) }
            return PagedChildrenResult(items, actions.size + folders.size)
        }

        // Action rows count towards the browser page, never towards a queue position.
        val total = actions.size + nodes.size
        val from = page.toLong() * pageSize
        if (page < 0 || pageSize <= 0 || from >= total) return PagedChildrenResult(emptyList(), total)
        val firstSong = (from.toInt() - actions.size).coerceAtLeast(0)
        val endSong = (from + pageSize - actions.size).coerceIn(0L, nodes.size.toLong()).toInt()
        val pagedNodes = nodes.subList(firstSong, endSong)

        val trackIds = pagedNodes
            .filter { it.kind == FfiAutoNodeKind.TRACK }
            .map { extractTrackId(it.id) }
        val trackDetailsById = if (trackIds.isNotEmpty()) {
            core.getTracksByIds(trackIds).associateBy { it.id }
        } else {
            emptyMap()
        }

        val mapped = pagedNodes.mapIndexed { pageIndex, node ->
            val details = if (node.kind == FfiAutoNodeKind.TRACK) {
                trackDetailsById[extractTrackId(node.id)]
            } else {
                null
            }
            val effectiveCoverArtId = details?.coverArtId ?: node.coverArtId
            val artCached = if (effectiveCoverArtId == node.coverArtId) {
                node.coverArtLocalPath?.trim()?.takeIf { it.isNotEmpty() }?.let { path ->
                    !NavidromePlaceholderDetector.isPlaceholder(File(path))
                } ?: false
            } else {
                isArtLocallyCached(core, effectiveCoverArtId)
            }
            mapNode(
                node = node,
                artAuthority = artAuthority,
                trackDetails = details,
                parentBrowseId = parent,
                packageName = packageName,
                isArtCached = artCached,
                // Radio is generated anew on each request. Only ordered playlists
                // can contain more than one occurrence of the same recording.
                trackPosition = if (parent.startsWith(PREFIX_PLAYLIST)) start + firstSong + pageIndex else null,
            ).let { scopedItem(it, offline) }
        }
        val prefix = paginate(actions, page, pageSize).map { scopedItem(it, offline) }
        return PagedChildrenResult(prefix + mapped, total)
    }

    /**
     * Fetches and maps paginated children for [parentId] from [core].
     *
     * Always reads purely from local SQLite via `core.autoRootTabs()` / `core.autoChildrenWithOffline()`.
     */
    suspend fun loadChildren(
        core: CoreClient,
        parentId: String,
        page: Int,
        pageSize: Int,
        artAuthority: String,
        offlineOnly: Boolean = core.isOfflineOnly(),
        packageName: String? = null,
    ): List<MediaItem> = loadChildrenWithTotal(
        core = core,
        parentId = parentId,
        page = page,
        pageSize = pageSize,
        artAuthority = artAuthority,
        offlineOnly = offlineOnly,
        packageName = packageName,
    ).items

    /**
     * Overflow-safe bounded sublist pagination for Media3 `onGetChildren(parentId, page, pageSize)`.
     *
     * Handles `pageSize == Int.MAX_VALUE` (frequently passed by Android Auto) cleanly without
     * 32-bit multiplication overflow.
     */
    fun <T> paginate(items: List<T>, page: Int, pageSize: Int): List<T> {
        if (page < 0 || pageSize <= 0 || items.isEmpty()) return emptyList()
        val startLong = page.toLong() * pageSize.toLong()
        if (startLong >= items.size.toLong()) return emptyList()
        val start = startLong.toInt()
        val endLong = minOf(startLong + pageSize.toLong(), items.size.toLong())
        return items.subList(start, endLong.toInt())
    }

    // A legacy controller can send only the media ID back to us, without LibraryParams
    // or extras. Keep the requested scope on both folders and playable items.
    fun isOfflineId(mediaId: String): Boolean = mediaId.startsWith(PREFIX_OFFLINE)

    fun unscopedId(mediaId: String): String = mediaId.removePrefix(PREFIX_OFFLINE)

    fun offlineId(mediaId: String): String = "$PREFIX_OFFLINE$mediaId"

    fun scopedItem(item: MediaItem, offlineOnly: Boolean): MediaItem =
        if (offlineOnly && !isOfflineId(item.mediaId)) {
            item.buildUpon().setMediaId(offlineId(item.mediaId)).build()
        } else {
            item
        }

    fun contextualTrackId(parentId: String, rawTrackId: String, position: Int? = null): String {
        val slot = position?.let { "$it:" }.orEmpty()
        return "$CONTEXT_PREFIX$slot$parentId$CONTEXT_SEPARATOR$rawTrackId"
    }

    fun parseContextualTrackId(mediaId: String): ContextualTrackRef? {
        val id = unscopedId(mediaId)
        if (!id.startsWith(CONTEXT_PREFIX)) return null
        val sepIndex = id.indexOf(CONTEXT_SEPARATOR)
        if (sepIndex <= CONTEXT_PREFIX.length) return null
        val parent = id.substring(CONTEXT_PREFIX.length, sepIndex)
        // Older head units may have saved an ID with no occurrence.
        val position = parent.substringBefore(':').toIntOrNull()
        val parentId = if (position == null) parent else parent.substringAfter(':')
        val trackId = id.substring(sepIndex + CONTEXT_SEPARATOR.length)
        if (parentId.isBlank() || trackId.isBlank()) return null
        return ContextualTrackRef(parentId = parentId, trackId = trackId, position = position)
    }

    fun extractTrackId(mediaId: String): String =
        parseContextualTrackId(mediaId)?.trackId
            ?: unscopedId(mediaId).removePrefix(PREFIX_RESUME).removePrefix(PREFIX_TRACK)

    /** Resolves the canonical Navidrome track ID from a Media3 [MediaItem]. */
    fun resolveTrackId(item: MediaItem): String =
        item.mediaMetadata.extras?.getString(EXTRA_TRACK_ID)?.takeIf { it.isNotBlank() }
            ?: extractTrackId(item.mediaId)

    /**
     * Removes every occurrence of [trackId] from [player]'s queue.
     */
    fun removeTrackFromQueue(player: Player, trackId: String): Boolean {
        if (trackId.isBlank()) return false

        val initialCurrent = player.currentMediaItemIndex
        for (i in player.mediaItemCount - 1 downTo 0) {
            if (i != initialCurrent && resolveTrackId(player.getMediaItemAt(i)) == trackId) {
                player.removeMediaItem(i)
            }
        }

        val curIdx = player.currentMediaItemIndex
        if (curIdx !in 0 until player.mediaItemCount ||
            resolveTrackId(player.getMediaItemAt(curIdx)) != trackId
        ) {
            return false
        }

        val nextIdx = player.nextMediaItemIndex
        return if (player.mediaItemCount > 1 && nextIdx != C.INDEX_UNSET && nextIdx != curIdx) {
            val wasPlaying = player.playWhenReady || player.isPlaying
            player.seekTo(nextIdx, C.TIME_UNSET)
            player.removeMediaItem(curIdx)
            if (wasPlaying) {
                if (player.playbackState == Player.STATE_IDLE) {
                    player.prepare()
                }
                player.play()
            }
            true
        } else {
            player.pause()
            player.removeMediaItem(curIdx)
            false
        }
    }

    /**
     * Removes every occurrence of [trackId] from [player]'s queue without interrupting the one that
     * plays (used for cross-device drops). In a paused player the next song takes its place.
     * Returns the number of removed queue entries.
     */
    fun removeUpcomingTrackFromQueue(player: Player, trackId: String): Int {
        if (trackId.isBlank()) return 0
        val currentIdx = player.currentMediaItemIndex
        var removed = 0
        for (i in player.mediaItemCount - 1 downTo 0) {
            if (i != currentIdx && resolveTrackId(player.getMediaItemAt(i)) == trackId) {
                player.removeMediaItem(i)
                removed++
            }
        }
        if (waitsWith(player, trackId)) {
            removeTrackFromQueue(player, trackId)
            removed++
        }
        return removed
    }

    /** [trackId] is the current song of [player], and nothing is heard. */
    fun waitsWith(player: Player, trackId: String): Boolean {
        val current = player.currentMediaItemIndex
        return !player.playWhenReady && !player.isPlaying && current in 0 until player.mediaItemCount &&
            resolveTrackId(player.getMediaItemAt(current)) == trackId
    }

    internal fun isArtLocallyCached(core: CoreClient?, coverArtId: String?): Boolean {
        val cid = coverArtId?.trim()?.takeIf { it.isNotEmpty() } ?: return false
        val rawPath = runCatching { core?.coverArtLocalPathSync(cid) }.getOrNull()
            ?.takeIf { it.isNotBlank() }
            ?: return false
        return !NavidromePlaceholderDetector.isPlaceholder(File(rawPath))
    }

    private fun resolveNodeArtworkUri(
        node: FfiAutoBrowseNode,
        effectiveCoverArtId: String?,
        artAuthority: String,
        packageName: String?,
        isArtCached: Boolean = false,
    ): Uri? {
        // 1. Procedural Midnight Studio Mix Sleeve takes priority for mixes & curated tiles.
        node.sleeveSlug?.trim()?.takeIf { it.isNotEmpty() }?.let { slug ->
            return CoverArtContentProvider.sleeveUriFor(artAuthority, slug)
        }

        val fallbackKind = fallbackKindFor(node.kind)

        // 2. Real cover art URI with automatic Midnight Studio fallback (never Navidrome logo or warning sign).
        effectiveCoverArtId?.trim()?.takeIf { it.isNotEmpty() }?.let { cid ->
            val cachedFlag = isArtCached || (
                cid == node.coverArtId?.trim() &&
                    (node.coverArtLocalPath?.trim()?.takeIf { it.isNotEmpty() }?.let { path ->
                        !NavidromePlaceholderDetector.isPlaceholder(File(path))
                    } ?: false)
                )
            return CoverArtContentProvider.uriFor(
                authority = artAuthority,
                coverArtId = cid,
                fallbackKind = fallbackKind,
                fallbackSeed = node.title,
                isCached = cachedFlag,
            )
        }

        // 3. Vector icons for Library navigation folders.
        if (node.kind == FfiAutoNodeKind.FOLDER) {
            folderIconUriOrNull(packageName, node.id)?.let { return it }
        }

        // 4. For tracks inside lists without art, keep clean fallback tile; for grid containers, always provide a tile.
        if (node.kind == FfiAutoNodeKind.TRACK) {
            return null
        }

        return CoverArtContentProvider.tileUriFor(artAuthority, fallbackKind, node.title)
    }

    private fun fallbackKindFor(kind: FfiAutoNodeKind): String = when (kind) {
        FfiAutoNodeKind.PLAYLIST -> "playlist"
        FfiAutoNodeKind.ALBUM -> "album"
        FfiAutoNodeKind.ARTIST, FfiAutoNodeKind.RADIO_SEED -> "artist"
        FfiAutoNodeKind.TRACK -> "track"
        FfiAutoNodeKind.FOLDER, FfiAutoNodeKind.TAB -> "playlist"
    }

    internal fun buildNowPlayingContextLine(
        albumName: String,
        sourceLabel: String?,
        isDiscovery: Boolean,
    ): String {
        val cleanAlbum = albumName.trim()
        val cleanSource = sourceLabel?.trim()?.takeIf { it.isNotEmpty() }
        return when {
            isDiscovery && cleanSource != null -> "Discovery · $cleanSource"
            isDiscovery && cleanAlbum.isNotEmpty() -> "Discovery · $cleanAlbum"
            isDiscovery -> "Pending Discovery"
            cleanAlbum.isNotEmpty() -> cleanAlbum
            cleanSource != null -> cleanSource
            else -> ""
        }
    }

    private fun tabIconUriOrNull(packageName: String?, tabId: String): Uri? {
        val pkg = packageName?.takeIf { it.isNotBlank() } ?: return null
        val entryName = when (tabId) {
            TAB_FOR_YOU -> "ic_auto_tab_for_you"
            TAB_PLAYLISTS -> "ic_auto_tab_playlists"
            TAB_LIBRARY -> "ic_auto_tab_library"
            TAB_RADIO -> "ic_auto_tab_radio"
            else -> return null
        }
        return drawableResourceUri(pkg, entryName)
    }

    private fun folderIconUriOrNull(packageName: String?, folderId: String): Uri? {
        val pkg = packageName?.takeIf { it.isNotBlank() } ?: return null
        val entryName = when {
            folderId == LIB_OFFLINE -> "ic_auto_folder_offline"
            folderId == LIB_RECENT -> "ic_auto_folder_recent"
            folderId == LIB_RECENT_ARTISTS || folderId.startsWith(PREFIX_AZ) -> "ic_auto_folder_artists"
            folderId.startsWith(PREFIX_AZ_ALBUM) -> "ic_auto_folder_albums"
            else -> return null
        }
        return drawableResourceUri(pkg, entryName)
    }

    private fun drawableResourceUri(packageName: String, entryName: String): Uri =
        Uri.Builder()
            .scheme(ContentResolver.SCHEME_ANDROID_RESOURCE)
            .authority(packageName)
            .appendPath("drawable")
            .appendPath(entryName)
            .build()

    private fun artworkUriOrNull(artAuthority: String, coverArtId: String?): Uri? {
        val cleanId = coverArtId?.trim()?.takeIf { it.isNotEmpty() } ?: return null
        return CoverArtContentProvider.uriFor(artAuthority, cleanId)
    }

    private fun applyChildContentStyleHints(extras: Bundle, node: FfiAutoBrowseNode) {
        when (node.kind) {
            FfiAutoNodeKind.ARTIST -> {
                extras.putInt(
                    MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE,
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM,
                )
                extras.putInt(
                    MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE,
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM,
                )
            }
            FfiAutoNodeKind.FOLDER -> {
                val browsableStyle = if (
                    node.id == LIB_RECENT ||
                    node.id == LIB_RECENT_ARTISTS ||
                    node.id.startsWith(PREFIX_AZ_ALBUM)
                ) {
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_GRID_ITEM
                } else {
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM
                }
                extras.putInt(MediaConstants.EXTRAS_KEY_CONTENT_STYLE_BROWSABLE, browsableStyle)
                extras.putInt(
                    MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE,
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM,
                )
            }
            FfiAutoNodeKind.PLAYLIST, FfiAutoNodeKind.ALBUM -> {
                extras.putInt(
                    MediaConstants.EXTRAS_KEY_CONTENT_STYLE_PLAYABLE,
                    MediaConstants.EXTRAS_VALUE_CONTENT_STYLE_LIST_ITEM,
                )
            }
            else -> Unit
        }
    }
}
