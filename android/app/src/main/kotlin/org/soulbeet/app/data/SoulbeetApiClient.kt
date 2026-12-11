package org.soulbeet.app.data

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONArray
import org.json.JSONObject
import org.soulbeet.core.FfiNavidromeCredentials
import java.io.IOException
import java.util.Calendar
import java.util.Locale
import java.util.concurrent.TimeUnit

data class LoginResult(
    val authKind: StoredAuthKind,
    val token: String,
    val username: String,
    val passwordChangeRequired: Boolean = false,
)

data class ParsedTokenInput(
    val authKind: StoredAuthKind,
    val token: String,
)

enum class CultureSteeringOption(val wireValue: String, val shortLabel: String) {
    MORE_LOCAL("more_local", "More Local"),
    BALANCED("balanced", "Balanced"),
    MORE_INTERNATIONAL("more_international", "More Intl"),
    ;

    companion object {
        fun fromWire(raw: String?): CultureSteeringOption = when (raw?.trim()?.lowercase()) {
            "more_local", "local" -> MORE_LOCAL
            "more_international", "international", "intl" -> MORE_INTERNATIONAL
            else -> BALANCED
        }
    }
}

data class TasteIslandMetaUi(
    val islandIndex: Int,
    val specialty: String? = null,
    val anchorArtists: List<String> = emptyList(),
    val topTags: List<String> = emptyList(),
    val poolSize: Int = 0,
)

data class ContextualMixUi(
    val slug: String,
    val kind: String,
    val i18nKey: String,
    val title: String,
    val subtitle: String,
    val countryCode: String?,
    val localPct: Int?,
    val ownedPct: Int,
    val offlinePriority: Boolean,
    val excludeFromCoreTaste: Boolean,
    val steering: CultureSteeringOption,
    val activeFrom: String?,
    val activeUntil: String?,
    val expiresAt: String?,
    val navidromePlaylistId: String?,
    val trackCount: Int,
    val targetTracks: Int,
    val validUntilUnixMs: Long? = null,
    val preparationState: String? = null,
    val preparationPhase: String? = null,
    val preparationCurrent: Int? = null,
    val preparationTotal: Int? = null,
    val tasteIsland: TasteIslandMetaUi? = null,
) {
    val isTasteIsland: Boolean
        get() = tasteIsland != null || slug.startsWith("taste_island_", ignoreCase = true)

    val isSpecialtyTasteIsland: Boolean
        get() = isTasteIsland && (
            !tasteIsland?.specialty.isNullOrBlank() ||
                slug.startsWith("taste_island_specialty_", ignoreCase = true)
            )

    val isPreparing: Boolean
        get() = preparationState != null

    val isActivelyPreparing: Boolean
        get() = preparationState.equals("preparing", ignoreCase = true) &&
            !preparationPhase.equals("Waiting", ignoreCase = true) &&
            !preparationPhase.equals("Done", ignoreCase = true) &&
            !preparationPhase.equals("Skipped", ignoreCase = true)

    val isQueued: Boolean
        get() = isPreparing && preparationPhase.equals("Waiting", ignoreCase = true)

    fun compactPreparationPillLabel(): String? {
        val state = preparationState ?: return null
        return when (preparationPhase) {
            "Waiting" -> "Queued"
            "PullingCandidates" -> "Scanning"
            "GeneratingRecommendations" -> "Curating"
            "SearchingSoulseek" -> "Searching"
            "Downloading" -> "Downloading"
            "Importing" -> "Importing"
            else -> if (state.equals("preparing", ignoreCase = true)) "Preparing" else "Pending"
        }
    }

    fun preparationStatusLabel(): String? {
        val baseLabel = compactPreparationPillLabel() ?: return null
        val cur = preparationCurrent
        val tot = preparationTotal
        return if (isActivelyPreparing && cur != null && tot != null && tot > 0) {
            "$baseLabel $cur/$tot"
        } else {
            baseLabel
        }
    }

    fun compactPreparationLabel(): String? {
        if (preparationState == null) return null
        val cur = preparationCurrent
        val tot = preparationTotal
        return if (isActivelyPreparing && cur != null && tot != null && tot > 0) {
            "$cur/$tot"
        } else {
            preparationStatusLabel()
        }
    }

    fun sameDisplayContent(other: ContextualMixUi): Boolean =
        slug == other.slug &&
            kind == other.kind &&
            i18nKey == other.i18nKey &&
            title == other.title &&
            subtitle == other.subtitle &&
            countryCode == other.countryCode &&
            localPct == other.localPct &&
            ownedPct == other.ownedPct &&
            offlinePriority == other.offlinePriority &&
            excludeFromCoreTaste == other.excludeFromCoreTaste &&
            steering == other.steering &&
            activeFrom == other.activeFrom &&
            activeUntil == other.activeUntil &&
            expiresAt == other.expiresAt &&
            navidromePlaylistId == other.navidromePlaylistId &&
            trackCount == other.trackCount &&
            targetTracks == other.targetTracks &&
            preparationState == other.preparationState &&
            preparationPhase == other.preparationPhase &&
            preparationCurrent == other.preparationCurrent &&
            preparationTotal == other.preparationTotal &&
            tasteIsland == other.tasteIsland
}

data class ProfileProgressUi(
    val profile: String,
    val phase: String,
    val current: Int,
    val total: Int,
)

data class DiscoveryProgressUi(
    val status: String,
    val profiles: List<ProfileProgressUi>,
    val startedAt: String? = null,
    val completedAt: String? = null,
)

internal fun sameDisplayMixes(a: List<ContextualMixUi>, b: List<ContextualMixUi>): Boolean =
    a.size == b.size && a.indices.all { i -> a[i].sameDisplayContent(b[i]) }

data class ContextualMixTrackUi(
    val songId: String,
    val discoveryTrackId: String?,
    val artist: String,
    val title: String,
    val album: String?,
    val durationSecs: Long?,
    val owned: Boolean,
    val rating: Int = 0,
    val starred: Boolean = false,
)

data class UserCultureProfileUi(
    val homeCountry: String?,
    val preferredLanguages: List<String>,
    val localCultureRatio: Float,
    val inferredAreaWeights: List<Pair<String, Float>>,
    val inferredLocalTags: List<String>,
    val weatherCity: String? = null,
)

data class PlaylistMutationResultUi(
    val id: String,
    val name: String,
    val comment: String,
    val public: Boolean,
    val songCount: Int,
    val duration: Int,
)

data class ListenerProtectionUi(
    val kind: String,
    val summary: String,
) {
    val isHouseholdListenerProtection: Boolean
        get() = kind == "other_listener_mark" || kind == "other_listener_playlist"
}

data class DeleteGuardPreviewUi(
    val songId: String,
    val trackTitle: String,
    val trackArtist: String,
    val isPendingDiscovery: Boolean,
    val discoveryTrackId: String?,
    val canDelete: Boolean,
    val soleOwner: Boolean,
    val otherListeners: List<ListenerProtectionUi>,
    val ownPlaylists: List<String>,
    val blockReason: String?,
    val offlineFallback: Boolean = false,
) {
    val hasHouseholdListenerProtection: Boolean
        get() = otherListeners.any { it.isHouseholdListenerProtection }

    fun toPendingDropMode(): PendingDropMode = when {
        isPendingDiscovery -> PendingDropMode.DropDiscovery
        canDelete && soleOwner && !offlineFallback -> PendingDropMode.DeleteFromLibrary
        else -> PendingDropMode.UnstarAndHide
    }
}

data class AlbumDeleteGuardPreviewUi(
    val albumId: String,
    val albumName: String,
    val artist: String,
    val totalTracks: Int,
    val deletableTracks: Int,
    val pendingDiscoveryTracks: Int,
    val protectedTracks: Int,
    val hardBlockedTracks: Int,
    val deletableBytes: Long,
    val otherListeners: List<ListenerProtectionUi>,
    val ownPlaylists: List<String>,
    val blockReasons: List<String>,
) {
    val removableTracks: Int get() = deletableTracks + pendingDiscoveryTracks
    val isDeleteAll: Boolean get() = removableTracks > 0 && protectedTracks == 0 && hardBlockedTracks == 0
    val isPartialDelete: Boolean get() = removableTracks > 0 && (protectedTracks > 0 || hardBlockedTracks > 0)
    val isProtectAll: Boolean get() = removableTracks == 0 && protectedTracks > 0
    val isHardBlocked: Boolean get() = removableTracks == 0 && protectedTracks == 0
}

data class AlbumCurationResultUi(
    val albumId: String,
    val albumName: String,
    val deletedTracks: Int,
    val droppedDiscoveryTracks: Int,
    val protectedTracks: Int,
    val blockedTracks: Int,
    val deletedSongIds: List<String>,
    val protectedSongIds: List<String>,
    val blockedSongIds: List<String>,
    val message: String,
)

sealed interface AcquireAndPlayOutcome {
    data class AlreadyOwned(val songId: String, val codec: String?) : AcquireAndPlayOutcome
    data class Started(
        val requestId: String,
        val batchId: String?,
        val jobId: String?,
        val stage: String = "acquiring",
    ) : AcquireAndPlayOutcome
    data class Failed(val message: String) : AcquireAndPlayOutcome
}

data class ManualSourceGroupUi(
    val searchId: String,
    val source: String,
    val groupId: String,
    val title: String,
    val artist: String?,
    val backend: String?,
    val itemCount: Int,
    val expectedCount: Int?,
    val totalSize: Long,
    val quality: String,
    val score: Double,
    val rawItemsJson: List<String>,
)

data class DownloadSearchPollUi(
    val searchId: String,
    val isComplete: Boolean,
    val groups: List<ManualSourceGroupUi>,
)

data class ManualQueueOutcome(
    val enqueuedCount: Int,
    val alreadyRunningCount: Int,
    val failedCount: Int,
    val failedReason: String?,
    val transferKeys: Set<String>,
) {
    val acceptedCount: Int get() = enqueuedCount + alreadyRunningCount
}

data class LoginOptionsResult(
    val ssoProvider: String?,
    val proxyAuthEnabled: Boolean,
)

data class NativeAuthExchangeResult(
    val authToken: String,
    val authKind: StoredAuthKind,
    val userId: String,
    val username: String,
    val role: String,
    val passwordChangeRequired: Boolean,
    val navidrome: FfiNavidromeCredentials?,
)

data class SharePreviewTrackUi(
    val index: Int,
    val artist: String,
    val title: String,
    val album: String? = null,
    val durationSecs: Long? = null,
    val recordingMbid: String? = null,
    val matchStatus: String = "missing",
    val matchedSongId: String? = null,
    val matchedLabel: String? = null,
)

sealed interface ResolvedShareUrlUi {
    data class Track(
        val platform: String,
        val sourceUrl: String,
        val artist: String,
        val title: String,
        val album: String? = null,
        val durationSecs: Long? = null,
        val coverUrl: String? = null,
        val recordingMbid: String? = null,
        val alreadyOwnedSongId: String? = null,
    ) : ResolvedShareUrlUi

    data class Collection(
        val collectionKind: String,
        val platform: String,
        val sourceUrl: String,
        val title: String,
        val description: String? = null,
        val truncatedNote: String? = null,
        val libraryChecked: Boolean = true,
        val tracks: List<SharePreviewTrackUi> = emptyList(),
    ) : ResolvedShareUrlUi {
        val inLibraryCount: Int
            get() = tracks.count { it.matchStatus == "in_library" || it.matchStatus == "fuzzy" }
        val toDownloadCount: Int
            get() = tracks.count { it.matchStatus == "missing" }
    }
}

data class CommitPlaylistImportResult(
    val batchId: String? = null,
    val playlistId: String,
    val playlistName: String,
    val alreadyInLibrary: Int,
    val queuedForDownload: Int,
    val alreadyRunning: Int,
    val refused: Int,
)

/**
 * Lightweight OkHttp client for Soulbeet REST endpoints complementing `lib/client-core`:
 * auth login/logout, structured lyrics, Multi-Listener Delete Guard preview, 1-tap Acquire & Play,
 * manual source search & queueing, contextual mix playlist resolution, seasonal culture steering,
 * and Taste DNA culture profile.
 */
class SoulbeetApiClient(
    private val httpClient: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(12, TimeUnit.SECONDS)
        .readTimeout(25, TimeUnit.SECONDS)
        .pingInterval(20, TimeUnit.SECONDS)
        .build(),
) {
    private val jsonMediaType = "application/json; charset=utf-8".toMediaType()

    suspend fun login(
        baseUrl: String,
        username: String,
        password: String,
    ): Result<LoginResult> = withContext(Dispatchers.IO) {
        runCatching {
            val normalizedBase = normalizeBaseUrl(baseUrl)
            val bodyJson = JSONObject()
                .put("username", username.trim())
                .put("password", password)
                .toString()

            val request = Request.Builder()
                .url("$normalizedBase/api/auth/login")
                .post(bodyJson.toRequestBody(jsonMediaType))
                .header("Accept", "application/json")
                .build()

            httpClient.newCall(request).execute().use { response ->
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    val detail = extractErrorMessage(rawBody) ?: "HTTP ${response.code}"
                    throw IOException("Sign-in failed: $detail")
                }

                val parsedObj = runCatching { JSONObject(rawBody) }.getOrNull()
                val passwordChangeRequired = parsedObj?.optBoolean("password_change_required", false) ?: false
                if (passwordChangeRequired) {
                    throw IOException(
                        "Password change required: sign in on the Soulbeet web app or update your password from Settings.",
                    )
                }

                val setCookies = response.headers("Set-Cookie")
                val authCookie = extractAuthTokenFromCookies(setCookies)
                    ?: throw IOException("Server succeeded but did not issue an auth_token session cookie.")

                val parsedUser = parsedObj?.optNonNullString("username") ?: username.trim()

                LoginResult(
                    authKind = StoredAuthKind.COOKIE,
                    token = authCookie,
                    username = parsedUser,
                    passwordChangeRequired = false,
                )
            }
        }
    }

    suspend fun logout(config: PersistedAppConfig): Unit = withContext(Dispatchers.IO) {
        if (!config.isConfigured) return@withContext
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val request = Request.Builder()
                .url("$base/api/auth/logout")
                .post("{}".toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()
            httpClient.newCall(request).execute().close()
        }
    }

    suspend fun fetchLyrics(
        config: PersistedAppConfig,
        songId: String,
        artist: String?,
        title: String?,
    ): Result<TrackLyricsData?> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val urlBuilder = "$base/api/client/lyrics".toHttpUrlOrNull()?.newBuilder()
                ?: throw IOException("Invalid Soulbeet server URL")
            urlBuilder.addQueryParameter("song_id", songId)
            if (!artist.isNullOrBlank()) urlBuilder.addQueryParameter("artist", artist)
            if (!title.isNullOrBlank()) urlBuilder.addQueryParameter("title", title)

            val request = Request.Builder()
                .url(urlBuilder.build())
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Lyrics HTTP ${response.code}")
                }
                parseLyricsResponse(raw)
            }
        }
    }

    suspend fun fetchGuardPreview(
        config: PersistedAppConfig,
        songId: String,
        trackTitle: String,
        trackArtist: String,
    ): Result<DeleteGuardPreviewUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/curation/guard-preview".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addPathSegment(songId)
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Guard preview HTTP ${response.code}")
                }
                val obj = JSONObject(raw)
                val listeners = mutableListOf<ListenerProtectionUi>()
                val listenersArr = obj.optJSONArray("other_listeners") ?: JSONArray()
                for (i in 0 until listenersArr.length()) {
                    val item = listenersArr.optJSONObject(i) ?: continue
                    listeners.add(
                        ListenerProtectionUi(
                            kind = item.optNonNullString("kind") ?: "other",
                            summary = item.optNonNullString("summary") ?: "Shared listener",
                        ),
                    )
                }
                val ownPlaylists = mutableListOf<String>()
                val plArr = obj.optJSONArray("own_playlists") ?: JSONArray()
                for (i in 0 until plArr.length()) {
                    if (!plArr.isNull(i)) {
                        plArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { ownPlaylists.add(it) }
                    }
                }
                DeleteGuardPreviewUi(
                    songId = obj.optNonNullString("song_id") ?: songId,
                    trackTitle = trackTitle,
                    trackArtist = trackArtist,
                    isPendingDiscovery = obj.optBoolean("is_pending_discovery", false),
                    discoveryTrackId = obj.optNonNullString("discovery_track_id"),
                    canDelete = obj.optBoolean("can_delete", false),
                    soleOwner = obj.optBoolean("sole_owner", false),
                    otherListeners = listeners,
                    ownPlaylists = ownPlaylists,
                    blockReason = obj.optNonNullString("block_reason"),
                )
            }
        }
    }

    suspend fun fetchAlbumGuardPreview(
        config: PersistedAppConfig,
        albumId: String,
        fallbackName: String,
        fallbackArtist: String,
    ): Result<AlbumDeleteGuardPreviewUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/curation/album-guard-preview".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addPathSegment(albumId)
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Album guard preview HTTP ${response.code}")
                }
                val obj = JSONObject(raw)
                val listeners = mutableListOf<ListenerProtectionUi>()
                val listenersArr = obj.optJSONArray("other_listeners") ?: JSONArray()
                for (i in 0 until listenersArr.length()) {
                    val item = listenersArr.optJSONObject(i) ?: continue
                    listeners.add(
                        ListenerProtectionUi(
                            kind = item.optNonNullString("kind") ?: "other",
                            summary = item.optNonNullString("summary") ?: "Shared listener",
                        ),
                    )
                }
                val ownPlaylists = mutableListOf<String>()
                val plArr = obj.optJSONArray("own_playlists") ?: JSONArray()
                for (i in 0 until plArr.length()) {
                    if (!plArr.isNull(i)) {
                        plArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { ownPlaylists.add(it) }
                    }
                }
                val blockReasons = mutableListOf<String>()
                val blkArr = obj.optJSONArray("block_reasons") ?: JSONArray()
                for (i in 0 until blkArr.length()) {
                    if (!blkArr.isNull(i)) {
                        blkArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { blockReasons.add(it) }
                    }
                }
                AlbumDeleteGuardPreviewUi(
                    albumId = obj.optNonNullString("album_id") ?: albumId,
                    albumName = obj.optNonNullString("album_name") ?: fallbackName,
                    artist = obj.optNonNullString("artist") ?: fallbackArtist,
                    totalTracks = obj.optInt("total_tracks", 0),
                    deletableTracks = obj.optInt("deletable_tracks", 0),
                    pendingDiscoveryTracks = obj.optInt("pending_discovery_tracks", 0),
                    protectedTracks = obj.optInt("protected_tracks", 0),
                    hardBlockedTracks = obj.optInt("hard_blocked_tracks", 0),
                    deletableBytes = obj.optLong("deletable_bytes", 0L),
                    otherListeners = listeners,
                    ownPlaylists = ownPlaylists,
                    blockReasons = blockReasons,
                )
            }
        }
    }

    suspend fun dropAlbum(
        config: PersistedAppConfig,
        albumId: String,
        idempotencyKey: String,
        protectOnly: Boolean = false,
    ): Result<AlbumCurationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            // Dioxus 0.7 `#[post("/api/curation/drop-album")]` server function wraps its single
            // `req: DropAlbumRequest` parameter under the `"req"` JSON key.
            val reqBody = JSONObject().apply {
                put("album_id", albumId)
                put("confirm_delete", true)
                put("protect_only", protectOnly)
            }
            val payload = JSONObject().apply {
                put("req", reqBody)
            }
            val request = Request.Builder()
                .url("$base/api/curation/drop-album")
                .post(payload.toString().toRequestBody(jsonMediaType))
                .header("X-Idempotency-Key", idempotencyKey)
                .applyAuth(config)
                .build()

            val dropClient = httpClient.newBuilder()
                .readTimeout(120, TimeUnit.SECONDS)
                .build()
            dropClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Album delete HTTP ${response.code}")
                }
                val obj = JSONObject(raw)
                fun parseIdArray(key: String): List<String> {
                    val arr = obj.optJSONArray(key) ?: return emptyList()
                    val out = mutableListOf<String>()
                    for (i in 0 until arr.length()) {
                        if (!arr.isNull(i)) {
                            arr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { out.add(it) }
                        }
                    }
                    return out
                }
                AlbumCurationResultUi(
                    albumId = obj.optNonNullString("album_id") ?: albumId,
                    albumName = obj.optNonNullString("album_name") ?: "",
                    deletedTracks = obj.optInt("deleted_tracks", 0),
                    droppedDiscoveryTracks = obj.optInt("dropped_discovery_tracks", 0),
                    protectedTracks = obj.optInt("protected_tracks", 0),
                    blockedTracks = obj.optInt("blocked_tracks", 0),
                    deletedSongIds = parseIdArray("deleted_song_ids"),
                    protectedSongIds = parseIdArray("protected_song_ids"),
                    blockedSongIds = parseIdArray("blocked_song_ids"),
                    message = obj.optNonNullString("message") ?: "Album updated",
                )
            }
        }
    }

    suspend fun acquireAndPlay(
        config: PersistedAppConfig,
        artist: String,
        title: String,
        album: String?,
        recordingMbid: String?,
        durationSecs: Long?,
        preferFast: Boolean = true,
    ): AcquireAndPlayOutcome = withContext(Dispatchers.IO) {
        try {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject()
                .put("artist", artist)
                .put("title", title)
                .put("prefer_fast", preferFast)
            if (!album.isNullOrBlank()) inner.put("album", album)
            if (!recordingMbid.isNullOrBlank()) inner.put("recording_mbid", recordingMbid)
            if (durationSecs != null && durationSecs > 0L) inner.put("duration_s", durationSecs)

            val payload = JSONObject().put("req", inner).toString()
            val request = Request.Builder()
                .url("$base/api/acquire-and-play")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    return@use AcquireAndPlayOutcome.Failed(
                        extractErrorMessage(raw) ?: "Acquire failed (HTTP ${response.code})",
                    )
                }
                val obj = JSONObject(raw)
                val requestId = obj.optNonNullString("request_id").orEmpty()
                val statusObj = obj.optJSONObject("status")
                val kind = statusObj?.optNonNullString("kind").orEmpty()
                if (kind == "already_owned") {
                    val songId = statusObj?.optNonNullString("navidrome_song_id").orEmpty()
                    val codec = statusObj?.optNonNullString("codec")
                    if (songId.isNotBlank()) {
                        return@use AcquireAndPlayOutcome.AlreadyOwned(songId = songId, codec = codec)
                    }
                }
                AcquireAndPlayOutcome.Started(
                    requestId = requestId,
                    batchId = statusObj?.optNonNullString("batch_id"),
                    jobId = statusObj?.optNonNullString("job_id"),
                    stage = kind.ifBlank { "acquiring" },
                )
            }
        } catch (e: Exception) {
            AcquireAndPlayOutcome.Failed(e.localizedMessage ?: "Acquisition request failed")
        }
    }

    suspend fun fetchEnabledDownloadBackends(
        config: PersistedAppConfig,
    ): Result<List<String>> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val request = Request.Builder()
                .url("$base/api/backends/enabled")
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Backends HTTP ${response.code}")
                }
                val arr = JSONArray(raw)
                buildList {
                    for (i in 0 until arr.length()) {
                        val obj = arr.optJSONObject(i) ?: continue
                        val id = obj.optNonNullString("id") ?: continue
                        add(id)
                    }
                }
            }
        }
    }

    suspend fun startDownloadSearch(
        config: PersistedAppConfig,
        artist: String,
        title: String,
        album: String?,
        isAlbum: Boolean,
        albumId: String? = null,
        recordingMbid: String? = null,
        durationSecs: Long? = null,
        backendId: String? = null,
    ): Result<String> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = buildDownloadSearchPayload(
                artist = artist,
                title = title,
                album = album,
                isAlbum = isAlbum,
                albumId = albumId,
                recordingMbid = recordingMbid,
                durationSecs = durationSecs,
                backendId = backendId,
            )
            val request = Request.Builder()
                .url("$base/api/download/search/start")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Search start HTTP ${response.code}")
                }
                parseJsonStringResponse(raw)
                    ?: throw IOException("Server did not return a search ID")
            }
        }
    }

    suspend fun pollDownloadSearch(
        config: PersistedAppConfig,
        searchId: String,
    ): Result<DownloadSearchPollUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject().put("search_id", searchId)
            val payload = JSONObject().put("input", inner).toString()
            val request = Request.Builder()
                .url("$base/api/download/search/poll")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Search poll HTTP ${response.code}")
                }
                parseDownloadSearchPollResponse(raw, fallbackSearchId = searchId)
            }
        }
    }

    suspend fun queueManualDownload(
        config: PersistedAppConfig,
        searchId: String,
        rawItemsJson: List<String>,
    ): Result<ManualQueueOutcome> = withContext(Dispatchers.IO) {
        runCatching {
            if (rawItemsJson.isEmpty()) {
                throw IOException("No downloadable files found for this source")
            }
            val base = normalizeBaseUrl(config.serverUrl)
            val itemsArr = JSONArray()
            for (itemRaw in rawItemsJson) {
                itemsArr.put(JSONObject(itemRaw))
            }
            val inner = JSONObject()
                .put("search_id", searchId)
                .put("items", itemsArr)
            val payload = JSONObject().put("req", inner).toString()
            val request = Request.Builder()
                .url("$base/api/downloads/queue")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Queue download HTTP ${response.code}")
                }
                val outcome = parseManualQueueResponse(raw)
                if (outcome.acceptedCount == 0) {
                    throw IOException(outcome.failedReason ?: "None of the selected files could be queued")
                }
                outcome
            }
        }
    }

    suspend fun fetchContextualMixes(
        config: PersistedAppConfig,
        localHour: Int,
        localWeekday: Int = currentIsoWeekday(),
        lat: Double? = null,
        lon: Double? = null,
    ): Result<List<ContextualMixUi>> = withContext(Dispatchers.IO) {
        runCatching {
            val url = buildContextualMixesUrl(
                serverUrl = config.serverUrl,
                localHour = localHour,
                localWeekday = localWeekday,
                lat = lat,
                lon = lon,
            )

            val request = Request.Builder()
                .url(url)
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Mixes HTTP ${response.code}")
                }
                val arr = JSONArray(raw)
                buildList {
                    for (i in 0 until arr.length()) {
                        arr.optJSONObject(i)?.let { add(parseContextualMix(it)) }
                    }
                }
            }
        }
    }

    suspend fun fetchContextualMixPlaylist(
        config: PersistedAppConfig,
        slug: String,
    ): Result<List<ContextualMixTrackUi>> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/discovery/contextual-mixes/playlist".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addQueryParameter("slug", slug)
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .get()
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Mix playlist HTTP ${response.code}")
                }
                val obj = JSONObject(raw)
                val tracksArr = obj.optJSONArray("tracks") ?: JSONArray()
                buildList {
                    for (i in 0 until tracksArr.length()) {
                        val t = tracksArr.optJSONObject(i) ?: continue
                        val songId = t.optNonNullString("song_id") ?: continue
                        val dur = if (t.has("duration_s") && !t.isNull("duration_s")) {
                            t.optLong("duration_s")
                        } else {
                            null
                        }
                        val rating = if (t.has("rating") && !t.isNull("rating")) {
                            t.optInt("rating", 0).coerceIn(0, 5)
                        } else {
                            0
                        }
                        val starred = t.optBoolean("starred", false)
                        add(
                            ContextualMixTrackUi(
                                songId = songId,
                                discoveryTrackId = t.optNonNullString("discovery_track_id"),
                                artist = t.optNonNullString("artist").orEmpty(),
                                title = t.optNonNullString("title").orEmpty(),
                                album = t.optNonNullString("album"),
                                durationSecs = dur,
                                owned = t.optBoolean("owned", true),
                                rating = rating,
                                starred = starred,
                            ),
                        )
                    }
                }
            }
        }
    }

    suspend fun steerSeasonalPack(
        config: PersistedAppConfig,
        slug: String,
        steering: CultureSteeringOption,
    ): Result<ContextualMixUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject()
                .put("slug", slug)
                .put("steering", steering.wireValue)
            val payload = JSONObject().put("req", inner).toString()

            val request = Request.Builder()
                .url("$base/api/discovery/seasonal/steer")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Steer HTTP ${response.code}")
                }
                parseContextualMix(JSONObject(raw))
            }
        }
    }

    suspend fun fetchDiscoveryProgress(config: PersistedAppConfig): Result<DiscoveryProgressUi> =
        withContext(Dispatchers.IO) {
            runCatching {
                val base = normalizeBaseUrl(config.serverUrl)
                val request = Request.Builder()
                    .url("$base/api/discovery/progress")
                    .get()
                    .applyAuth(config)
                    .build()

                httpClient.newCall(request).execute().use { response ->
                    val raw = response.body?.string().orEmpty()
                    if (!response.isSuccessful) {
                        throw IOException(extractErrorMessage(raw) ?: "Discovery progress HTTP ${response.code}")
                    }
                    parseDiscoveryProgress(raw)
                }
            }
        }

    internal fun parseDiscoveryProgress(raw: String): DiscoveryProgressUi {
        val trimmed = raw.trim()
        if (trimmed.isEmpty() || trimmed == "null") {
            return DiscoveryProgressUi(status = "Idle", profiles = emptyList())
        }
        val obj = JSONObject(trimmed)
        val status = obj.optNonNullString("status") ?: "Idle"
        val startedAt = obj.optNonNullString("started_at")
        val completedAt = obj.optNonNullString("completed_at")
        val profilesArr = obj.optJSONArray("profiles") ?: JSONArray()
        val profiles = buildList {
            for (i in 0 until profilesArr.length()) {
                val p = profilesArr.optJSONObject(i) ?: continue
                val profile = p.optNonNullString("profile") ?: continue
                add(
                    ProfileProgressUi(
                        profile = profile,
                        phase = p.optNonNullString("phase") ?: "Waiting",
                        current = p.optInt("current", 0).coerceAtLeast(0),
                        total = p.optInt("total", 0).coerceAtLeast(0),
                    ),
                )
            }
        }
        return DiscoveryProgressUi(
            status = status,
            profiles = profiles,
            startedAt = startedAt,
            completedAt = completedAt,
        )
    }

    suspend fun fetchCultureProfile(config: PersistedAppConfig): Result<UserCultureProfileUi> =
        withContext(Dispatchers.IO) {
            runCatching {
                val base = normalizeBaseUrl(config.serverUrl)
                val request = Request.Builder()
                    .url("$base/api/discovery/culture-profile")
                    .get()
                    .applyAuth(config)
                    .build()

                httpClient.newCall(request).execute().use { response ->
                    val raw = response.body?.string().orEmpty()
                    if (!response.isSuccessful) {
                        throw IOException(extractErrorMessage(raw) ?: "Profile HTTP ${response.code}")
                    }
                    parseCultureProfile(JSONObject(raw))
                }
            }
        }

    suspend fun updateCultureProfile(
        config: PersistedAppConfig,
        homeCountry: String?,
        localCultureRatio: Float,
        weatherCity: String? = null,
    ): Result<UserCultureProfileUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject()
                .put("home_country", homeCountry.orEmpty().trim().uppercase())
                .put("local_culture_ratio", localCultureRatio.coerceIn(0f, 1f).toDouble())
            if (weatherCity != null) {
                inner.put("weather_city", weatherCity.trim())
            }
            val payload = JSONObject().put("req", inner).toString()

            val request = Request.Builder()
                .url("$base/api/discovery/culture-profile")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Update profile HTTP ${response.code}")
                }
                parseCultureProfile(JSONObject(raw))
            }
        }
    }

    suspend fun createPlaylist(
        config: PersistedAppConfig,
        name: String,
        comment: String? = null,
        public: Boolean? = null,
        songIds: List<String>? = null,
    ): Result<PlaylistMutationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("name", name.trim())
                .put("comment", comment?.trim()?.takeIf { it.isNotEmpty() } ?: JSONObject.NULL)
                .put("public", public ?: JSONObject.NULL)
                .put("song_ids", if (songIds != null) JSONArray(songIds) else JSONObject.NULL)
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/create")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Create playlist HTTP ${response.code}")
                }
                parsePlaylistMutationResult(JSONObject(raw))
            }
        }
    }

    suspend fun updatePlaylist(
        config: PersistedAppConfig,
        playlistId: String,
        name: String? = null,
        comment: String? = null,
        public: Boolean? = null,
    ): Result<PlaylistMutationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("playlist_id", playlistId)
                .put("name", name?.trim() ?: JSONObject.NULL)
                .put("comment", comment?.trim() ?: JSONObject.NULL)
                .put("public", public ?: JSONObject.NULL)
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/update")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Update playlist HTTP ${response.code}")
                }
                parsePlaylistMutationResult(JSONObject(raw))
            }
        }
    }

    suspend fun deletePlaylist(
        config: PersistedAppConfig,
        playlistId: String,
    ): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("playlist_id", playlistId)
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/delete")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Delete playlist HTTP ${response.code}")
                }
            }
        }
    }

    suspend fun addPlaylistTracks(
        config: PersistedAppConfig,
        playlistId: String,
        songIds: List<String>,
    ): Result<PlaylistMutationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("playlist_id", playlistId)
                .put("song_ids", JSONArray(songIds))
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/add-tracks")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Add tracks HTTP ${response.code}")
                }
                parsePlaylistMutationResult(JSONObject(raw))
            }
        }
    }

    suspend fun removePlaylistTracks(
        config: PersistedAppConfig,
        playlistId: String,
        songIds: List<String>,
    ): Result<PlaylistMutationResultUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject()
                .put("playlist_id", playlistId)
                .put("song_ids", JSONArray(songIds))
                .toString()

            val request = Request.Builder()
                .url("$base/api/playlists/remove-tracks")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .build()

            httpClient.newCall(request).execute().use { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Remove tracks HTTP ${response.code}")
                }
                parsePlaylistMutationResult(JSONObject(raw))
            }
        }
    }

    internal fun parsePlaylistMutationResult(obj: JSONObject): PlaylistMutationResultUi =
        PlaylistMutationResultUi(
            id = obj.optNonNullString("id").orEmpty(),
            name = obj.optNonNullString("name").orEmpty(),
            comment = obj.optNonNullString("comment").orEmpty(),
            public = obj.optBoolean("public", false),
            songCount = obj.optInt("song_count", 0).coerceAtLeast(0),
            duration = obj.optInt("duration", 0).coerceAtLeast(0),
        )

    private fun Request.Builder.applyAuth(config: PersistedAppConfig): Request.Builder {
        header("Accept", "application/json")
        when (config.authKind) {
            StoredAuthKind.BEARER -> if (config.authToken.isNotBlank()) {
                header("Authorization", "Bearer ${config.authToken}")
            }
            StoredAuthKind.COOKIE -> if (config.authToken.isNotBlank()) {
                header("Cookie", "auth_token=${config.authToken}")
            }
            StoredAuthKind.NONE -> Unit
        }
        return this
    }

    internal fun parseContextualMix(obj: JSONObject): ContextualMixUi {
        val slug = obj.optNonNullString("slug").orEmpty()
        val i18nKey = obj.optNonNullString("i18n_key").orEmpty()
        val customName = obj.optNonNullString("custom_name")
        val customDesc = obj.optNonNullString("custom_description")
        val country = obj.optNonNullString("country_code")
        val localPct = if (obj.has("local_pct") && !obj.isNull("local_pct")) obj.optInt("local_pct") else null
        val tasteIsland = parseTasteIslandMeta(obj.optJSONObject("taste_island"))
        val (fallbackTitle, fallbackSub) = defaultMixCopy(slug, i18nKey, tasteIsland)
        return ContextualMixUi(
            slug = slug,
            kind = obj.optNonNullString("kind") ?: "rolling",
            i18nKey = i18nKey,
            title = customName ?: fallbackTitle,
            subtitle = customDesc ?: fallbackSub,
            countryCode = country,
            localPct = localPct,
            ownedPct = obj.optInt("owned_pct", 75),
            offlinePriority = obj.optBoolean("offline_priority", false),
            excludeFromCoreTaste = obj.optBoolean("exclude_from_core_taste", false),
            steering = CultureSteeringOption.fromWire(obj.optNonNullString("steering")),
            activeFrom = obj.optNonNullString("active_from"),
            activeUntil = obj.optNonNullString("active_until"),
            expiresAt = obj.optNonNullString("expires_at"),
            navidromePlaylistId = obj.optNonNullString("navidrome_playlist_id"),
            trackCount = obj.optInt("track_count", 0),
            targetTracks = obj.optInt("target_tracks", 25),
            validUntilUnixMs = if (obj.has("valid_until_unix_ms") && !obj.isNull("valid_until_unix_ms")) {
                obj.optLong("valid_until_unix_ms")
            } else {
                null
            },
            preparationState = obj.optNonNullString("preparation_state"),
            preparationPhase = obj.optNonNullString("preparation_phase"),
            preparationCurrent = if (obj.has("preparation_current") && !obj.isNull("preparation_current")) {
                obj.optInt("preparation_current")
            } else {
                null
            },
            preparationTotal = if (obj.has("preparation_total") && !obj.isNull("preparation_total")) {
                obj.optInt("preparation_total")
            } else {
                null
            },
            tasteIsland = tasteIsland,
        )
    }

    internal fun parseTasteIslandMeta(obj: JSONObject?): TasteIslandMetaUi? {
        if (obj == null) return null
        val anchorArtists = buildList {
            val arr = obj.optJSONArray("anchor_artists")
            if (arr != null) {
                for (i in 0 until arr.length()) {
                    if (!arr.isNull(i)) {
                        arr.optString(i).trim().takeIf { it.isNotEmpty() }?.let(::add)
                    }
                }
            }
        }
        val topTags = buildList {
            val arr = obj.optJSONArray("top_tags")
            if (arr != null) {
                for (i in 0 until arr.length()) {
                    if (!arr.isNull(i)) {
                        arr.optString(i).trim().takeIf { it.isNotEmpty() }?.let(::add)
                    }
                }
            }
        }
        return TasteIslandMetaUi(
            islandIndex = obj.optInt("island_index", 0).coerceAtLeast(0),
            specialty = obj.optNonNullString("specialty"),
            anchorArtists = anchorArtists,
            topTags = topTags,
            poolSize = obj.optInt("pool_size", 0).coerceAtLeast(0),
        )
    }

    private fun parseCultureProfile(obj: JSONObject): UserCultureProfileUi {
        val langs = mutableListOf<String>()
        val langsArr = obj.optJSONArray("preferred_languages") ?: JSONArray()
        for (i in 0 until langsArr.length()) {
            if (!langsArr.isNull(i)) {
                langsArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { langs.add(it) }
            }
        }
        val weights = mutableListOf<Pair<String, Float>>()
        val wArr = obj.optJSONArray("inferred_area_weights") ?: JSONArray()
        for (i in 0 until wArr.length()) {
            val pair = wArr.optJSONArray(i) ?: continue
            if (pair.length() >= 2 && !pair.isNull(0)) {
                val code = pair.optString(0).trim()
                val weight = pair.optDouble(1, 0.0).toFloat()
                if (code.isNotBlank() && weight > 0f) weights.add(code to weight)
            }
        }
        val tags = mutableListOf<String>()
        val tagsArr = obj.optJSONArray("inferred_local_tags") ?: JSONArray()
        for (i in 0 until tagsArr.length()) {
            if (!tagsArr.isNull(i)) {
                tagsArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let { tags.add(it) }
            }
        }
        return UserCultureProfileUi(
            homeCountry = obj.optNonNullString("home_country"),
            preferredLanguages = langs,
            localCultureRatio = obj.optDouble("local_culture_ratio", 0.45).toFloat().coerceIn(0f, 1f),
            inferredAreaWeights = weights,
            inferredLocalTags = tags,
            weatherCity = obj.optNonNullString("weather_city"),
        )
    }

    suspend fun getLoginOptions(baseUrl: String): Result<LoginOptionsResult> = withContext(Dispatchers.IO) {
        runCatching {
            val normalizedBase = normalizeBaseUrl(baseUrl)
            val request = Request.Builder()
                .url("$normalizedBase/api/auth/options")
                .get()
                .header("Accept", "application/json")
                .build()

            httpClient.newCall(request).execute().use { response ->
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    val detail = extractErrorMessage(rawBody) ?: "HTTP ${response.code}"
                    throw IOException("Could not check sign-in options: $detail")
                }
                val obj = JSONObject(rawBody)
                LoginOptionsResult(
                    ssoProvider = obj.optNonNullString("sso_provider"),
                    proxyAuthEnabled = obj.optBoolean("proxy_auth_enabled", false),
                )
            }
        }
    }

    suspend fun redeemPairingCode(
        baseUrl: String,
        token: String? = null,
        manualCode: String? = null,
        deviceName: String? = null,
    ): Result<NativeAuthExchangeResult> = withContext(Dispatchers.IO) {
        runCatching {
            val normalizedBase = normalizeBaseUrl(baseUrl)
            val bodyJson = JSONObject().apply {
                if (!token.isNullOrBlank()) put("token", token.trim()) else put("token", JSONObject.NULL)
                if (!manualCode.isNullOrBlank()) put("manual_code", manualCode.trim()) else put("manual_code", JSONObject.NULL)
                if (!deviceName.isNullOrBlank()) put("device_name", deviceName.trim()) else put("device_name", JSONObject.NULL)
                put("platform", "android")
            }.toString()

            val request = Request.Builder()
                .url("$normalizedBase/api/auth/pairing/redeem")
                .post(bodyJson.toRequestBody(jsonMediaType))
                .header("Accept", "application/json")
                .build()

            httpClient.newCall(request).execute().use { response ->
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    val detail = extractErrorMessage(rawBody) ?: "HTTP ${response.code}"
                    throw IOException(detail)
                }
                parseNativeAuthExchangeResponse(normalizedBase, JSONObject(rawBody))
            }
        }
    }

    suspend fun exchangeNativeHandoff(
        baseUrl: String,
        code: String,
        codeVerifier: String,
        deviceName: String? = null,
    ): Result<NativeAuthExchangeResult> = withContext(Dispatchers.IO) {
        runCatching {
            val normalizedBase = normalizeBaseUrl(baseUrl)
            val bodyJson = JSONObject().apply {
                put("code", code.trim())
                put("code_verifier", codeVerifier.trim())
                if (!deviceName.isNullOrBlank()) put("device_name", deviceName.trim()) else put("device_name", JSONObject.NULL)
                put("platform", "android")
            }.toString()

            val request = Request.Builder()
                .url("$normalizedBase/api/auth/handoff/exchange")
                .post(bodyJson.toRequestBody(jsonMediaType))
                .header("Accept", "application/json")
                .build()

            httpClient.newCall(request).execute().use { response ->
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    val detail = extractErrorMessage(rawBody) ?: "HTTP ${response.code}"
                    throw IOException(detail)
                }
                parseNativeAuthExchangeResponse(normalizedBase, JSONObject(rawBody))
            }
        }
    }

    suspend fun resolveShareUrl(
        config: PersistedAppConfig,
        rawText: String,
    ): Result<ResolvedShareUrlUi> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = JSONObject().put("raw_text", rawText).toString()
            val request = Request.Builder()
                .url("$base/api/share/resolve")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .header("Accept", "application/json")
                .build()

            httpClient.newCall(request).execute().use { response ->
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    val detail = extractErrorMessage(rawBody) ?: "HTTP ${response.code}"
                    throw IOException(detail)
                }
                parseResolvedShareUrl(JSONObject(rawBody))
            }
        }
    }

    suspend fun commitPlaylistImport(
        config: PersistedAppConfig,
        playlistName: String,
        tracks: List<SharePreviewTrackUi>,
    ): Result<CommitPlaylistImportResult> = withContext(Dispatchers.IO) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val targetObj = JSONObject()
                .put("kind", "create")
                .put("name", playlistName.trim())
                .put("allow_duplicate_name", false)
            val tracksArray = JSONArray()
            for (t in tracks) {
                val trackObj = JSONObject()
                    .put("artist", t.artist)
                    .put("title", t.title)
                if (!t.album.isNullOrBlank()) trackObj.put("album", t.album)
                if (t.durationSecs != null && t.durationSecs > 0L) trackObj.put("duration_s", t.durationSecs)
                if (!t.recordingMbid.isNullOrBlank()) trackObj.put("recording_mbid", t.recordingMbid)
                tracksArray.put(trackObj)
            }
            val innerReq = JSONObject()
                .put("target", targetObj)
                .put("tracks", tracksArray)
            val payload = JSONObject().put("req", innerReq).toString()

            val request = Request.Builder()
                .url("$base/api/playlists/import/commit")
                .post(payload.toRequestBody(jsonMediaType))
                .applyAuth(config)
                .header("Accept", "application/json")
                .build()

            httpClient.newCall(request).execute().use { response ->
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    val detail = extractErrorMessage(rawBody) ?: "HTTP ${response.code}"
                    throw IOException(detail)
                }
                val obj = JSONObject(rawBody)
                CommitPlaylistImportResult(
                    batchId = obj.optNonNullString("batch_id"),
                    playlistId = obj.optNonNullString("playlist_id").orEmpty(),
                    playlistName = obj.optNonNullString("playlist_name").orEmpty().ifBlank { playlistName },
                    alreadyInLibrary = obj.optInt("already_in_library", 0),
                    queuedForDownload = obj.optInt("queued_for_download", 0),
                    alreadyRunning = obj.optInt("already_running", 0),
                    refused = obj.optInt("refused", 0),
                )
            }
        }
    }

    private fun parseNativeAuthExchangeResponse(
        normalizedServerBase: String,
        obj: JSONObject,
    ): NativeAuthExchangeResult {
        val authToken = obj.optNonNullString("auth_token")
            ?: throw IOException("Server returned an empty sign-in token.")
        val authKind = when (obj.optNonNullString("auth_kind")?.lowercase(Locale.ROOT)) {
            "cookie" -> StoredAuthKind.COOKIE
            else -> StoredAuthKind.BEARER
        }
        val bootstrapObj = obj.optJSONObject("bootstrap")
        val naviObj = bootstrapObj?.optJSONObject("navidrome")
        val navidrome = if (naviObj != null) {
            val rawNaviUrl = naviObj.optNonNullString("base_url").orEmpty()
            val resolvedNaviUrl = if (rawNaviUrl.startsWith("/")) {
                "${normalizedServerBase.trimEnd('/')}$rawNaviUrl"
            } else {
                rawNaviUrl
            }
            val naviUser = naviObj.optNonNullString("username").orEmpty()
            val naviSalt = naviObj.optNonNullString("subsonic_salt").orEmpty()
            val naviToken = naviObj.optNonNullString("subsonic_token").orEmpty()
            if (resolvedNaviUrl.isNotBlank() && naviUser.isNotBlank() && naviToken.isNotBlank()) {
                FfiNavidromeCredentials(
                    baseUrl = resolvedNaviUrl,
                    username = naviUser,
                    subsonicSalt = naviSalt,
                    subsonicToken = naviToken,
                    apiVersion = naviObj.optNonNullString("api_version") ?: "1.16.1",
                    clientName = naviObj.optNonNullString("client_name") ?: "Soulbeet",
                )
            } else {
                null
            }
        } else {
            null
        }
        return NativeAuthExchangeResult(
            authToken = authToken,
            authKind = authKind,
            userId = obj.optNonNullString("user_id").orEmpty(),
            username = obj.optNonNullString("username")
                ?: bootstrapObj?.optNonNullString("username").orEmpty(),
            role = obj.optNonNullString("role") ?: "user",
            passwordChangeRequired = obj.optBoolean("password_change_required", false),
            navidrome = navidrome,
        )
    }

    private fun parseResolvedShareUrl(obj: JSONObject): ResolvedShareUrlUi {
        return when (obj.optNonNullString("kind")?.lowercase(Locale.ROOT)) {
            "track" -> ResolvedShareUrlUi.Track(
                platform = obj.optNonNullString("platform") ?: "unknown",
                sourceUrl = obj.optNonNullString("source_url").orEmpty(),
                artist = obj.optNonNullString("artist").orEmpty(),
                title = obj.optNonNullString("title").orEmpty(),
                album = obj.optNonNullString("album"),
                durationSecs = obj.optLong("duration_s", -1L).takeIf { it > 0L },
                coverUrl = obj.optNonNullString("cover_url"),
                recordingMbid = obj.optNonNullString("recording_mbid"),
                alreadyOwnedSongId = obj.optNonNullString("already_owned_song_id"),
            )

            "collection" -> {
                val preview = obj.optJSONObject("preview")
                    ?: throw IOException("Missing collection details from server.")
                val tracksArray = preview.optJSONArray("tracks") ?: JSONArray()
                val tracks = buildList {
                    for (i in 0 until tracksArray.length()) {
                        val item = tracksArray.optJSONObject(i) ?: continue
                        add(
                            SharePreviewTrackUi(
                                index = item.optInt("index", i),
                                artist = item.optNonNullString("artist").orEmpty(),
                                title = item.optNonNullString("title").orEmpty(),
                                album = item.optNonNullString("album"),
                                durationSecs = item.optLong("duration_s", -1L).takeIf { it > 0L },
                                recordingMbid = item.optNonNullString("recording_mbid"),
                                matchStatus = item.optNonNullString("match_status") ?: "missing",
                                matchedSongId = item.optNonNullString("matched_song_id"),
                                matchedLabel = item.optNonNullString("matched_label"),
                            ),
                        )
                    }
                }
                ResolvedShareUrlUi.Collection(
                    collectionKind = obj.optNonNullString("collection_kind") ?: "playlist",
                    platform = preview.optNonNullString("platform") ?: "unknown",
                    sourceUrl = preview.optNonNullString("source_url").orEmpty(),
                    title = preview.optNonNullString("title").orEmpty().ifBlank { "Shared Playlist" },
                    description = preview.optNonNullString("description"),
                    truncatedNote = preview.optNonNullString("truncated_note"),
                    libraryChecked = preview.optBoolean("library_checked", true),
                    tracks = tracks,
                )
            }

            else -> throw IOException("Unsupported response from server.")
        }
    }

    companion object {
        private val LRC_TIMESTAMP_REGEX = Regex("""\[\d{1,2}:\d{2}(?:[.:]\d{1,3})?]""")

        fun parseLyricsResponse(raw: String): TrackLyricsData? {
            val arr = JSONArray(raw)
            if (arr.length() == 0) return null

            var chosen: JSONObject? = null
            for (i in 0 until arr.length()) {
                val candidate = arr.optJSONObject(i) ?: continue
                val lineCount = candidate.optJSONArray("lines")?.length() ?: 0
                if (candidate.optBoolean("synced", false) && lineCount > 0) {
                    chosen = candidate
                    break
                }
            }
            if (chosen == null) {
                for (i in 0 until arr.length()) {
                    val candidate = arr.optJSONObject(i) ?: continue
                    val lineCount = candidate.optJSONArray("lines")?.length() ?: 0
                    if (lineCount > 0) {
                        chosen = candidate
                        break
                    }
                }
            }
            val selected = chosen ?: arr.optJSONObject(0) ?: return null
            val linesArr = selected.optJSONArray("lines") ?: JSONArray()
            val lines = buildList {
                for (i in 0 until linesArr.length()) {
                    val obj = linesArr.optJSONObject(i) ?: continue
                    val startMs = if (obj.has("start_ms") && !obj.isNull("start_ms")) {
                        obj.optLong("start_ms")
                    } else {
                        null
                    }
                    val rawText = if (obj.has("text") && !obj.isNull("text")) {
                        obj.optString("text", "")
                    } else {
                        ""
                    }
                    val text = rawText.trim()
                    if (text.isEmpty() && startMs == null) continue
                    add(LyricLine(startMs = startMs, text = text))
                }
            }
            val isWireSynced = selected.optBoolean("synced", false)
            val finalLines = if (
                !isWireSynced &&
                lines.isNotEmpty() &&
                lines.all { it.startMs == null } &&
                lines.any { LRC_TIMESTAMP_REGEX.containsMatchIn(it.text) }
            ) {
                LyricsSync.parseLrc(lines.joinToString("\n") { it.text })
            } else {
                lines
            }
            return TrackLyricsData(
                displayArtist = selected.optNonNullString("display_artist"),
                displayTitle = selected.optNonNullString("display_title"),
                lang = selected.optNonNullString("lang").orEmpty(),
                synced = isWireSynced || finalLines.any { it.startMs != null },
                offsetMs = selected.optLong("offset_ms", 0L),
                lines = finalLines,
            )
        }

        fun normalizeBaseUrl(raw: String): String {
            val trimmed = raw.trim().trimEnd('/')
            if (trimmed.isEmpty()) throw IOException("Server URL is required")
            val withScheme = if (trimmed.startsWith("http://", ignoreCase = true) ||
                trimmed.startsWith("https://", ignoreCase = true)
            ) {
                trimmed
            } else {
                "https://$trimmed"
            }
            return withScheme.trimEnd('/')
        }

        /**
         * Cleans user-pasted token strings, recognizing `Bearer <tok>` and `auth_token=<tok>` prefixes.
         */
        fun parseTokenInput(rawInput: String, defaultIsBearer: Boolean): ParsedTokenInput {
            val trimmed = rawInput.trim()
            return when {
                trimmed.startsWith("Bearer ", ignoreCase = true) -> ParsedTokenInput(
                    authKind = StoredAuthKind.BEARER,
                    token = trimmed.substring(7).trim(),
                )
                trimmed.startsWith("auth_token=", ignoreCase = true) -> ParsedTokenInput(
                    authKind = StoredAuthKind.COOKIE,
                    token = trimmed.substring(11).substringBefore(';').trim(),
                )
                else -> ParsedTokenInput(
                    authKind = if (defaultIsBearer) StoredAuthKind.BEARER else StoredAuthKind.COOKIE,
                    token = trimmed,
                )
            }
        }

        internal val DIRECT_SEARCH_BACKENDS: Set<String> = setOf("slskd", "airdcpp", "archive")

        private val UUID_REGEX = Regex(
            "^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$",
        )

        internal fun isHydratableAlbumId(albumId: String?): Boolean {
            val trimmed = albumId?.trim().orEmpty()
            if (trimmed.isEmpty()) return false
            if (trimmed.startsWith("deezer:album:")) {
                return trimmed.removePrefix("deezer:album:").toLongOrNull() != null
            }
            return UUID_REGEX.matches(trimmed)
        }

        internal fun buildDownloadSearchPayload(
            artist: String,
            title: String,
            album: String?,
            isAlbum: Boolean,
            albumId: String? = null,
            recordingMbid: String? = null,
            durationSecs: Long? = null,
            backendId: String? = null,
        ): String {
            val queryObj = JSONObject()
            if (isAlbum) {
                if (isHydratableAlbumId(albumId)) {
                    val albumObj = JSONObject()
                        .put("id", albumId!!.trim())
                        .put("title", title.trim())
                        .put("artist", artist.trim())
                        .put("release_date", JSONObject.NULL)
                    queryObj.put("album", albumObj)
                    queryObj.put("tracks", JSONArray())
                } else {
                    val directQuery = listOf(artist.trim(), title.trim())
                        .filter { it.isNotEmpty() }
                        .joinToString(" ")
                    val directObj = JSONObject()
                        .put("query", directQuery)
                        .put("scope", "folders")
                    queryObj.put("album", JSONObject.NULL)
                    queryObj.put("tracks", JSONArray())
                    queryObj.put("direct", directObj)
                }
            } else {
                val formattedDuration = durationSecs?.takeIf { it > 0L }?.let { secs ->
                    val mins = secs / 60L
                    val rem = secs % 60L
                    String.format(Locale.ROOT, "%d:%02d", mins, rem)
                }
                val trackObj = JSONObject()
                    .put("id", recordingMbid?.takeIf { it.isNotBlank() } ?: "manual:${artist.trim()}:${title.trim()}")
                    .put("title", title.trim())
                    .put("artist", artist.trim())
                    .put("album_id", JSONObject.NULL)
                    .put("album_title", album?.trim()?.takeIf { it.isNotEmpty() } ?: JSONObject.NULL)
                    .put("release_date", JSONObject.NULL)
                    .put("duration", formattedDuration ?: JSONObject.NULL)
                if (!recordingMbid.isNullOrBlank()) {
                    trackObj.put("mbid", recordingMbid.trim())
                }
                queryObj.put("album", JSONObject.NULL)
                queryObj.put("tracks", JSONArray().put(trackObj))
            }
            if (!backendId.isNullOrBlank()) {
                queryObj.put("backend", backendId.trim())
            }
            return JSONObject().put("data", queryObj).toString()
        }

        internal fun parseManualQueueResponse(raw: String): ManualQueueOutcome {
            val arr = runCatching { JSONArray(raw.trim()) }.getOrNull()
                ?: throw IOException("Unexpected download queue response")
            var enqueuedCount = 0
            var alreadyRunningCount = 0
            var failedCount = 0
            var failedReason: String? = null
            val transferKeys = LinkedHashSet<String>()

            for (i in 0 until arr.length()) {
                val obj = arr.optJSONObject(i) ?: continue
                val id = obj.optNonNullString("id")
                val item = obj.optNonNullString("item")
                val statusVal = obj.opt("status")
                when (statusVal) {
                    is String -> {
                        when {
                            statusVal.equals("Enqueued", ignoreCase = true) -> {
                                enqueuedCount++
                                if (id != null) transferKeys.add(id)
                                if (item != null) transferKeys.add(item)
                            }
                            statusVal.equals("AlreadyRunning", ignoreCase = true) ||
                                statusVal.equals("AlreadyInFlight", ignoreCase = true) -> {
                                alreadyRunningCount++
                                if (id != null) transferKeys.add(id)
                                if (item != null) transferKeys.add(item)
                            }
                            else -> {
                                failedCount++
                                if (failedReason == null && statusVal.isNotBlank()) {
                                    failedReason = statusVal
                                }
                            }
                        }
                    }
                    is JSONObject -> {
                        when {
                            statusVal.has("Enqueued") -> {
                                enqueuedCount++
                                if (id != null) transferKeys.add(id)
                                if (item != null) transferKeys.add(item)
                            }
                            statusVal.has("AlreadyRunning") || statusVal.has("AlreadyInFlight") -> {
                                alreadyRunningCount++
                                if (id != null) transferKeys.add(id)
                                if (item != null) transferKeys.add(item)
                            }
                            statusVal.has("Failed") -> {
                                failedCount++
                                if (failedReason == null) {
                                    val failedObj = statusVal.optJSONObject("Failed")
                                    failedReason = failedObj?.optNonNullString("message")
                                        ?: statusVal.optNonNullString("Failed")
                                }
                            }
                            else -> {
                                failedCount++
                            }
                        }
                    }
                    else -> {
                        failedCount++
                    }
                }
            }

            return ManualQueueOutcome(
                enqueuedCount = enqueuedCount,
                alreadyRunningCount = alreadyRunningCount,
                failedCount = failedCount,
                failedReason = failedReason,
                transferKeys = transferKeys,
            )
        }

        internal fun extractItemTransferKeys(rawItemsJson: List<String>): Set<String> {
            val keys = LinkedHashSet<String>()
            for (raw in rawItemsJson) {
                val obj = runCatching { JSONObject(raw) }.getOrNull() ?: continue
                obj.optNonNullString("id")?.let { keys.add(it) }
            }
            return keys
        }

        internal fun parseJsonStringResponse(raw: String): String? {
            val trimmed = raw.trim()
            if (trimmed.isEmpty()) return null
            if (trimmed.startsWith("\"") && trimmed.endsWith("\"") && trimmed.length >= 2) {
                return runCatching {
                    JSONArray("[$trimmed]").optString(0).trim().takeIf { it.isNotEmpty() }
                }.getOrNull()
            }
            return trimmed.takeIf { it != "null" }
        }

        internal fun parseDownloadSearchPollResponse(
            raw: String,
            fallbackSearchId: String,
        ): DownloadSearchPollUi {
            val obj = JSONObject(raw)
            val searchId = obj.optNonNullString("search_id") ?: fallbackSearchId
            val stateStr = obj.optNonNullString("state").orEmpty()
            val isComplete = !stateStr.equals("InProgress", ignoreCase = true)
            val groupsArr = obj.optJSONArray("groups") ?: JSONArray()
            val groups = buildList {
                for (i in 0 until groupsArr.length()) {
                    val g = groupsArr.optJSONObject(i) ?: continue
                    val itemsArr = g.optJSONArray("items") ?: JSONArray()
                    val rawItems = buildList {
                        for (j in 0 until itemsArr.length()) {
                            val itemObj = itemsArr.optJSONObject(j) ?: continue
                            add(itemObj.toString())
                        }
                    }
                    if (rawItems.isEmpty()) continue
                    val firstBackend = itemsArr.optJSONObject(0)?.optNonNullString("backend")
                    val expected = if (g.has("expected_count") && !g.isNull("expected_count")) {
                        g.optInt("expected_count", 0).takeIf { it > 0 }
                    } else {
                        null
                    }
                    add(
                        ManualSourceGroupUi(
                            searchId = searchId,
                            source = g.optNonNullString("source").orEmpty(),
                            groupId = g.optNonNullString("group_id").orEmpty(),
                            title = g.optNonNullString("title").orEmpty(),
                            artist = g.optNonNullString("artist"),
                            backend = firstBackend,
                            itemCount = g.optInt("item_count", rawItems.size).coerceAtLeast(rawItems.size),
                            expectedCount = expected,
                            totalSize = g.optLong("total_size", 0L).coerceAtLeast(0L),
                            quality = g.optNonNullString("quality").orEmpty(),
                            score = g.optDouble("score", 0.0),
                            rawItemsJson = rawItems,
                        ),
                    )
                }
            }
            return DownloadSearchPollUi(
                searchId = searchId,
                isComplete = isComplete,
                groups = groups,
            )
        }

        internal fun extractAuthTokenFromCookies(setCookieHeaders: List<String>): String? {
            for (header in setCookieHeaders) {
                val firstPart = header.substringBefore(';').trim()
                val eq = firstPart.indexOf('=')
                if (eq > 0) {
                    val name = firstPart.substring(0, eq).trim()
                    val value = firstPart.substring(eq + 1).trim()
                    if (name == "auth_token" && value.isNotEmpty()) {
                        return value
                    }
                }
            }
            return null
        }

        private fun extractErrorMessage(body: String): String? {
            val trimmed = body.trim()
            if (trimmed.isEmpty()) return null
            return runCatching {
                val obj = JSONObject(trimmed)
                obj.optNonNullString("message")
                    ?: obj.optNonNullString("error")
                    ?: obj.optNonNullString("detail")
            }.getOrNull() ?: trimmed.take(160)
        }

        internal fun buildContextualMixesUrl(
            serverUrl: String,
            localHour: Int,
            localWeekday: Int = currentIsoWeekday(),
            lat: Double? = null,
            lon: Double? = null,
        ): HttpUrl {
            val base = normalizeBaseUrl(serverUrl)
            val builder = "$base/api/discovery/contextual-mixes".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addQueryParameter("local_hour", localHour.coerceIn(0, 23).toString())
                ?.addQueryParameter("local_weekday", localWeekday.coerceIn(1, 7).toString())
                ?: throw IOException("Invalid Soulbeet server URL")
            if (lat != null && lon != null) {
                val sanitized = CoarseLocationProvider.sanitizeCoarseCoordinates(lat, lon)
                if (sanitized != null) {
                    builder.addQueryParameter("lat", String.format(Locale.ROOT, "%.1f", sanitized.first))
                    builder.addQueryParameter("lon", String.format(Locale.ROOT, "%.1f", sanitized.second))
                }
            }
            return builder.build()
        }

        internal fun calendarDayOfWeekToIso(dayOfWeek: Int): Int = when (dayOfWeek) {
            Calendar.MONDAY -> 1
            Calendar.TUESDAY -> 2
            Calendar.WEDNESDAY -> 3
            Calendar.THURSDAY -> 4
            Calendar.FRIDAY -> 5
            Calendar.SATURDAY -> 6
            Calendar.SUNDAY -> 7
            else -> 1
        }

        internal fun currentIsoWeekday(): Int =
            calendarDayOfWeekToIso(Calendar.getInstance().get(Calendar.DAY_OF_WEEK))

        internal fun defaultMixCopy(
            slug: String,
            i18nKey: String,
            tasteIsland: TasteIslandMetaUi? = null,
        ): Pair<String, String> {
            val anchorLine = tasteIsland?.anchorArtists
                ?.takeIf { it.isNotEmpty() }
                ?.joinToString(", ")

            fun lookup(raw: String): Pair<String, String>? =
                when (raw.trim().lowercase(Locale.ROOT)) {
                    "mix.taste_island.specialty.musical", "taste_island_specialty_musical" ->
                        "Musicals & Showtunes" to (anchorLine ?: "Showtunes and stage favorites from your library.")
                    "mix.taste_island.specialty.holiday", "taste_island_specialty_holiday" ->
                        "Holiday & Christmas" to (anchorLine ?: "Festive favorites from your library.")
                    "mix.taste_island.specialty.kids", "taste_island_specialty_kids" ->
                        "Kids & Family" to (anchorLine ?: "Family favorites from your library.")
                    "mix.seasonal.winter_holiday", "winter_holiday", "noel", "christmas" ->
                        "Christmas Mix" to "Christmas favorites and festive classics, blended to your taste."
                    "mix.seasonal.new_years_eve", "new_years_eve", "nye" ->
                        "New Year's Eve" to "High-energy dance floor staples and regional party picks to close the year."
                    "mix.seasonal.cozy_winter", "cozy_winter" ->
                        "Cozy Winter" to "Fireside folk, gentle ambient, and acoustic warmth for cold winter days."
                    "mix.seasonal.lunar_new_year", "lunar_new_year" ->
                        "Lunar New Year" to "Celebratory regional pop and fresh festive picks for the new lunar cycle."
                    "mix.seasonal.valentines", "valentines" ->
                        "Date Night" to "Smooth soul, jazz, R&B, and romantic classics set for an intimate evening."
                    "mix.seasonal.carnival", "carnival" ->
                        "Carnival Beats" to "Percussive rhythms, samba, funk, and vibrant carnival energy."
                    "mix.seasonal.celtic_spring", "celtic_spring" ->
                        "Celtic Folk" to "Spirited Irish trad, Celtic folk, and lively acoustic pub anthems."
                    "mix.seasonal.spring", "spring" ->
                        "Spring Awakening" to "Fresh indie, acoustic warmth, and bright new-season discoveries."
                    "mix.seasonal.summer", "summer" ->
                        "Summer Anthems" to "Sun-soaked grooves, upbeat pop, and warm-weather classics."
                    "mix.seasonal.summer_solstice", "summer_solstice" ->
                        "Midsummer Solstice" to "Golden-hour indie, festival electro, and long-evening summer sounds."
                    "mix.seasonal.late_summer_reset", "late_summer_reset" ->
                        "Late Summer Reset" to "Hazy dream pop, indie grooves, and bittersweet September transitions."
                    "mix.seasonal.autumn", "autumn" ->
                        "Autumn Sessions" to "Cozy acoustic textures, folk, jazz, and mellow indie cuts."
                    "mix.seasonal.halloween", "halloween" ->
                        "Darkwave Halloween" to "Atmospheric darkwave, post-punk, and nocturnal synth textures."
                    "mix.moment.drive", "drive" ->
                        "Drive Mix" to "Offline-prioritized favorites and upbeat momentum built for the road."
                    "mix.moment.morning", "morning" ->
                        "Morning Lift" to "Bright grooves and familiar lifts to ease into the day."
                    "mix.moment.focus", "focus" ->
                        "Deep Focus" to "Steady ambient, instrumental, and downtempo cuts for uninterrupted flow."
                    "mix.moment.evening_unwind", "evening_unwind" ->
                        "Evening Unwind" to "Warm soul, acoustic folk, and mellow cuts to ease out of the day."
                    "mix.moment.dinner_groove", "dinner_groove" ->
                        "Dinner Groove" to "Feel-good funk, bossa nova, and nu-disco grooves for cooking and company."
                    "mix.moment.late_night", "late_night" ->
                        "Late Night" to "Low-lit dream pop, trip hop, and midnight library favorites."
                    "mix.moment.rainy_day", "rainy_day" ->
                        "Rainy Day" to "Soft acoustic folk, piano, and warm reflective melodies for rainy weather."
                    "mix.moment.snow_day", "snow_day" ->
                        "Snow Day" to "Hushed Nordic folk, gentle piano, and ambient warmth for snowy skies."
                    "mix.moment.storm_night", "storm_night" ->
                        "Storm & Thunder" to "Brooding post-rock, shoegaze, and moody trip hop built for stormy weather."
                    "mix.moment.sunny_day", "sunny_day" ->
                        "Sunny Vibes" to "Bright funk, soul, indie pop, and sun-drenched grooves for clear skies."
                    "mix.moment.friday_night", "friday_night" ->
                        "Weekend Warmup" to "Upbeat electro, disco, and indie energy for Friday and Saturday nights."
                    "mix.moment.sunday_morning", "sunday_morning" ->
                        "Sunday Morning Coffee" to "Unrushed jazz, warm soul, and acoustic favorites for a slow start."
                    "mix.moment.forgotten_gems", "forgotten_gems" ->
                        "Forgotten Gems" to "Top-rated favorites from your library that you have not spun in months."
                    "mix.moment.fresh_arrivals", "fresh_arrivals" ->
                        "Fresh Arrivals" to "Recently added tracks in your library waiting for their first proper listen."
                    "mix.moment.decade_80s", "decade_80s" ->
                        "80s Wave" to "Your library's finest 1980s synth, new wave, and classic cuts."
                    "mix.moment.decade_90s", "decade_90s" ->
                        "90s Mix" to "Standout 1990s records and golden-era favorites from your collection."
                    "mix.moment.decade_2000s", "decade_2000s" ->
                        "2000s Mix" to "Essential 2000s indie, electronic, and throwback tracks from your library."
                    "mix.rolling.conservative", "mix.rolling.comfort", "conservative", "comfort" ->
                        "Comfort Zone" to "High-rotation favorites and trusted genres from your library."
                    "mix.rolling.balanced", "mix.rolling.weekly_radar", "balanced", "weekly_radar" ->
                        "Fresh Picks" to "Fresh recommendations tuned to your recent listening momentum."
                    "mix.rolling.adventurous", "mix.rolling.deep_cuts", "adventurous", "deep_cuts" ->
                        "Deep Cuts" to "Hidden gems and adventurous tracks beyond your usual rotation."
                    else -> null
                }

            val trimmedKey = i18nKey.trim()
            val normalizedSlug = slug.trim().lowercase(Locale.ROOT)
            if (trimmedKey.equals("mix.taste_island.core", ignoreCase = true) ||
                normalizedSlug.startsWith("taste_island_core_")
            ) {
                val ordinal = tasteIsland?.islandIndex?.takeIf { it > 0 }
                    ?: normalizedSlug.removePrefix("taste_island_core_").toIntOrNull()?.takeIf { it > 0 }
                    ?: 1
                return "Daily Mix $ordinal" to (anchorLine ?: "Picked from your library.")
            }
            if (trimmedKey.isNotEmpty()) {
                lookup(trimmedKey)?.let { return it }
            }
            lookup(slug)?.let { return it }

            val fallbackSource = trimmedKey
                .substringAfterLast('.')
                .trim()
                .ifBlank { slug }
            val title = fallbackSource
                .split('_', '-', '.')
                .map { it.trim() }
                .filter { it.isNotEmpty() }
                .joinToString(" ") { part -> part.replaceFirstChar { it.titlecase(Locale.ROOT) } }
                .ifBlank { "Curated Mix" }
            return title to "Contextual Soulbeet mix"
        }
    }
}

internal fun JSONObject.optNonNullString(key: String): String? {
    if (!has(key) || isNull(key)) return null
    return optString(key).trim().takeIf { it.isNotEmpty() }
}
