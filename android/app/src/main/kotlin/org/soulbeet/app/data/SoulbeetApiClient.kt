package org.soulbeet.app.data

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runInterruptible
import kotlinx.coroutines.withContext
import okhttp3.Call
import okhttp3.Connection
import okhttp3.EventListener
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject
import org.soulbeet.app.SessionRenewal
import org.soulbeet.core.FfiNavidromeCredentials
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.media.SessionSignInRequired
import org.soulbeet.media.SoulbeetHttp
import org.soulbeet.media.isSoulbeetProxyUrl
import java.io.IOException
import java.io.InterruptedIOException
import java.util.Calendar
import java.util.Locale
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.time.Duration
import kotlin.time.Duration.Companion.seconds

data class LoginResult(
    val authKind: StoredAuthKind,
    val token: String,
    val username: String,
    val role: String = "user",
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
        get() = tasteIsland != null || slug.startsWith("taste_island_", ignoreCase = true) ||
            slug.startsWith("mix.taste_island.", ignoreCase = true)

    val isSpecialtyTasteIsland: Boolean
        get() = isTasteIsland && (
            !tasteIsland?.specialty.isNullOrBlank() ||
                slug.startsWith("taste_island_specialty_", ignoreCase = true) ||
                slug.startsWith("mix.taste_island.specialty", ignoreCase = true)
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
    val seasonal: Boolean = false,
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
    /** It leaves a seasonal mix. The library is not touched. */
    val isSeasonal: Boolean = false,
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

/** An audio release of an album, as [SoulbeetApiClient.fetchAlbumEditions] lists them. */
data class AlbumEditionUi(
    val id: String,
    val title: String,
    val year: String?,
    val country: String?,
    val disambiguation: String?,
    val trackCount: Int,
    val format: String?,
    /** As far as it is known: YYYY, YYYY-MM or YYYY-MM-DD. */
    val date: String? = null,
    val barcode: String? = null,
) {
    /** The catalog finds the songs of the edition by its release id. */
    fun asAlbum(artist: String) = FfiOnlineAlbumMatch(
        id = id, title = title, artist = artist, artistId = null, releaseDate = date ?: year, coverUrl = null,
        mbid = id, releaseTypes = emptyList(), trackCount = trackCount.toUInt(), provider = "musicbrainz",
        country = country, format = format, edition = disambiguation,
    )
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
)

sealed interface AcquireAndPlayOutcome {
    data class AlreadyOwned(val songId: String, val codec: String?) : AcquireAndPlayOutcome
    data class Started(
        val requestId: String,
        val batchId: String?,
        val jobId: String?,
        val stage: String = "acquiring",
    ) : AcquireAndPlayOutcome
    /** [answer] is what the server sent, or null when it was not reached. */
    data class Failed(val message: String, val answer: String?) : AcquireAndPlayOutcome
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
    /** The library did not answer for this song. */
    val lookupFailed: Boolean = false,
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
        val platform: String,
        val sourceUrl: String,
        val title: String,
        val description: String? = null,
        val truncatedNote: String? = null,
        val libraryChecked: Boolean = true,
        val tracks: List<SharePreviewTrackUi> = emptyList(),
    ) : ResolvedShareUrlUi
}

data class CommitPlaylistImportResult(
    val batchId: String? = null,
    val playlistId: String,
    val playlistName: String,
    val alreadyInLibrary: Int,
    val queuedForDownload: Int,
    val alreadyRunning: Int,
    val refused: Int,
    /** Empty when the server only counts. */
    val outcomes: List<ImportOutcomeUi> = emptyList(),
)

/**
 * Lightweight OkHttp client for Soulbeet REST endpoints complementing `lib/client-core`:
 * auth login/logout, structured lyrics, Multi-Listener Delete Guard preview, 1-tap Acquire & Play,
 * manual source search & queueing, contextual mix playlist resolution, seasonal culture steering,
 * and Taste DNA culture profile.
 */
class SoulbeetApiClient(
    httpClient: OkHttpClient = SoulbeetHttp.default.newBuilder()
        .connectTimeout(12, TimeUnit.SECONDS)
        .readTimeout(25, TimeUnit.SECONDS)
        .pingInterval(20, TimeUnit.SECONDS)
        .build(),
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    /** After this a sign-in is taken back, as on the web and on the desktop. */
    private val signInLimit: Duration = 20.seconds,
) {
    internal var sessions: SessionRenewal? = null

    /** Final removals, receipts and pairing revocations must never start a renewal during logout. */
    internal fun forSignOut() = SoulbeetApiClient(sessionClient, ioDispatcher, signInLimit)

    private val jsonMediaType = "application/json; charset=utf-8".toMediaType()

    // OkHttp can forward custom headers across redirects. Session secrets belong to this server only.
    private val sessionClient = httpClient.newBuilder().followRedirects(false).build()

    suspend fun login(
        baseUrl: String,
        username: String,
        password: String,
    ): Result<LoginResult> = withContext(Dispatchers.IO) {
        runCatching {
            val bodyJson = JSONObject()
                .put("username", username.trim())
                .put("password", password)
                .toString()
            val request = signInRequest(baseUrl, "api/auth/login")
                .post(bodyJson.toRequestBody(jsonMediaType))
                .build()

            sendSignIn(request) { response, rawBody ->
                val parsedObj = JSONObject(rawBody)
                if (parsedObj.optBoolean("password_change_required", false)) {
                    throw SignInException(SignInFailure.DefaultPassword)
                }
                val authCookie = extractAuthTokenFromCookies(response.headers("Set-Cookie"))
                    ?: throw SignInException(SignInFailure.Unavailable)

                LoginResult(
                    authKind = StoredAuthKind.COOKIE,
                    token = authCookie,
                    username = parsedObj.optNonNullString("username") ?: username.trim(),
                    role = parsedObj.optNonNullString("role") ?: "user",
                )
            }
        }
    }

    private fun signInRequest(baseUrl: String, path: String): Request.Builder {
        val url = runCatching { "${normalizeBaseUrl(baseUrl)}/$path".toHttpUrlOrNull() }.getOrNull()
            ?: throw SignInException(SignInFailure.Address)
        return Request.Builder().url(url).header("Accept", "application/json")
    }

    /**
     * Sends a sign-in request and fails with a [SignInException] only: nothing the server or the
     * network says about a failure gets past here. [refused] is what a status means for this request
     * where that differs from a password sign-in.
     */
    private fun <T> sendSignIn(
        request: Request,
        refused: Map<Int, SignInFailure> = emptyMap(),
        read: (Response, String) -> T,
    ): T {
        val reached = AtomicBoolean(false)
        val client = sessionClient.newBuilder()
            .callTimeout(signInLimit.inWholeMilliseconds, TimeUnit.MILLISECONDS)
            .eventListener(
                object : EventListener() {
                    override fun connectionAcquired(call: Call, connection: Connection) = reached.set(true)
                },
            )
            .build()
        try {
            client.newCall(request).execute().use { response ->
                reached.set(true)
                val rawBody = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw SignInException(refused[response.code] ?: SignInFailure.ofStatus(response.code, rawBody))
                }
                return read(response, rawBody)
            }
        } catch (e: SignInException) {
            throw e
        } catch (e: InterruptedIOException) {
            throw SignInException(SignInFailure.NoAnswer)
        } catch (e: IOException) {
            throw SignInException(if (reached.get()) SignInFailure.Unavailable else SignInFailure.NoAnswer)
        } catch (e: JSONException) {
            throw SignInException(SignInFailure.Unavailable)
        }
    }

    /** The name of the account that the key or session of [config] belongs to. */
    suspend fun accountName(config: PersistedAppConfig): String = withContext(Dispatchers.IO) {
        val request = signInRequest(config.serverUrl, "api/auth/me").applyAuth(config).build()
        sendSignIn(request) { _, rawBody -> JSONObject(rawBody).getString("username") }
    }

    /** A native sync can also be refused by Navidrome. Check Soulbeet directly without renewing. */
    internal suspend fun sessionRejected(config: PersistedAppConfig): Boolean = runInterruptible(ioDispatcher) {
        if (!config.isConfigured || config.offlineOnly) return@runInterruptible false
        runCatching {
            val request = signInRequest(config.serverUrl, "api/auth/me").applyAuth(config).build()
            val call = sessionClient.newCall(request)
            call.timeout().timeout(8, TimeUnit.SECONDS)
            call.execute().use { it.code == 401 }
        }.getOrDefault(false)
    }

    private fun sessionRequest(config: PersistedAppConfig, action: String, enrollment: String? = null): Request =
        Request.Builder()
            .url("${normalizeBaseUrl(config.serverUrl)}/api/auth/$action")
            .post("{}".toRequestBody(jsonMediaType))
            .header("Accept", "application/json")
            .header("Authorization", "Bearer ${config.authToken}")
            .header("X-Soulbeet-Session", "renewable")
            .apply {
                if (!config.renewalToken.isNullOrEmpty()) {
                    header("X-Soulbeet-Renewal", config.renewalToken)
                } else if (enrollment != null) {
                    header("X-Soulbeet-Enrollment", enrollment)
                }
            }
            .build()

    suspend fun renewSession(
        config: PersistedAppConfig,
        enrollment: String? = null,
    ): Result<PersistedAppConfig> = withContext(ioDispatcher) {
        runCatching {
            require(config.isConfigured && !config.offlineOnly)
            val request = sessionRequest(config, "refresh", enrollment)
            val call = sessionClient.newCall(request)
            call.timeout().timeout(8, TimeUnit.SECONDS)
            call.execute().use { response ->
                if (!response.isSuccessful) throw HttpRefusal(response.code, null)
                val token = extractAuthTokenFromCookies(response.headers("Set-Cookie"))
                    ?: throw IOException("Missing session cookie")
                val previous = sessionClaims(config.authToken)
                val next = sessionClaims(token)
                // A just-issued session may be registered in the same second as sign-in.
                if (previous == null || next == null || next.subject != previous.subject ||
                    next.expiresAt < previous.expiresAt ||
                    (next.expiresAt == previous.expiresAt && config.renewalToken != null)
                ) throw IOException("Invalid session renewal")
                val renewal = response.header("X-Soulbeet-Renewal")?.takeIf { it.isNotBlank() }
                config.copy(authToken = token, renewalToken = renewal ?: config.renewalToken.orEmpty())
            }
        }
    }

    suspend fun logout(config: PersistedAppConfig): Unit = withContext(ioDispatcher) {
        if (!config.isConfigured) return@withContext
        runCatching {
            sessionClient.newCall(sessionRequest(config, "logout")).execute().close()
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
                .build()

            sendAs(config, request) { response ->
                if (!response.isSuccessful) throw HttpRefusal(response.code, null)
                parseLyricsResponse(response.body?.string().orEmpty())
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
                .build()

            sendAs(config, request) { response ->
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
                .build()

            sendAs(config, request) { response ->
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

    /** Sends a removal past the outbox. True once the server has taken it. */
    suspend fun sendRemoval(config: PersistedAppConfig, action: PendingDropAction): Boolean {
        val song = JSONObject().put("song_id", action.trackId)
        if (action.mode == PendingDropMode.UnstarAndHide) {
            val rated = JSONObject().put("song_id", action.trackId).put("rating", 1)
            return postCuration(config, "star", song.put("starred", false)) && postCuration(config, "rate", rated)
        }
        song.put("discovery_track_id", action.discoveryTrackId ?: JSONObject.NULL)
        song.put("confirm_delete", action.mode == PendingDropMode.DeleteFromLibrary)
        return postCuration(config, "drop", song)
    }

    private suspend fun postCuration(config: PersistedAppConfig, action: String, body: JSONObject): Boolean =
        withContext(Dispatchers.IO) {
            runCatching {
                val request = Request.Builder()
                    .url("${normalizeBaseUrl(config.serverUrl)}/api/curation/$action")
                    .post(JSONObject().put("req", body).toString().toRequestBody(jsonMediaType))
                    .build()
                sendAs(config, request, interruptible = true) { it.isSuccessful }
            }.getOrDefault(false)
        }

    /** Whether the server still has a song that was to be deleted. Null if it cannot tell now. */
    suspend fun hasSong(config: PersistedAppConfig, songId: String): Boolean? = withContext(Dispatchers.IO) {
        runCatching {
            val url = "${normalizeBaseUrl(config.serverUrl)}/api/curation/guard-preview".toHttpUrlOrNull()!!
                .newBuilder().addPathSegment(songId).build()
            sendAs(config, Request.Builder().url(url).get().build(), interruptible = true) { response ->
                val answer = JSONObject(response.body?.string().orEmpty())
                if (response.isSuccessful) {
                    val listeners = answer.optJSONArray("other_listeners")?.length() ?: 0
                    true.takeIf { answer.optBoolean("can_delete") || listeners > 0 }
                } else {
                    false.takeIf { refusalCode(answer) == "unknown_handle" }
                }
            }
        }.getOrNull()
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
                .build()

            val dropClient = sessionClient.newBuilder()
                .readTimeout(120, TimeUnit.SECONDS)
                .build()
            sendAs(config, request, dropClient, unauthorized = { throw ServerAnswerException(it.status) }) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw ServerAnswerException(response.code, refusalCode(raw))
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
        catalogKey: String?,
        disc: UInt?,
        position: UInt?,
        playNow: Boolean,
    ): AcquireAndPlayOutcome = withContext(Dispatchers.IO) {
        try {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject()
                .put("artist", artist)
                .put("title", title)
                // A song somebody waits to hear comes from the fastest source, others get the full check.
                .put("prefer_fast", playNow)
                .put("play_now", playNow)
            if (!album.isNullOrBlank()) inner.put("album", album)
            if (!recordingMbid.isNullOrBlank()) inner.put("recording_mbid", recordingMbid)
            if (durationSecs != null && durationSecs > 0L) inner.put("duration_s", durationSecs)
            if (catalogKey != null) inner.put("key", catalogKey)
            if (disc != null) inner.put("disc", disc.toLong())
            if (position != null) inner.put("position", position.toLong())

            val payload = JSONObject().put("req", inner).toString()
            val request = Request.Builder()
                .url("$base/api/acquire-and-play")
                .post(payload.toRequestBody(jsonMediaType))
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    return@sendAs AcquireAndPlayOutcome.Failed(
                        message = extractErrorMessage(raw) ?: "Acquire failed (HTTP ${response.code})",
                        answer = raw,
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
                        return@sendAs AcquireAndPlayOutcome.AlreadyOwned(songId = songId, codec = codec)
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
            AcquireAndPlayOutcome.Failed(e.localizedMessage ?: "Acquisition request failed", answer = null)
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
                .build()

            sendAs(config, request) { response ->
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
                .build()

            sendAs(config, request) { response ->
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
                                seasonal = t.optBoolean("seasonal", false),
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
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Steer HTTP ${response.code}")
                }
                parseContextualMix(JSONObject(raw))
            }
        }
    }

    /** Fills a mix again and answers with how it is now. */
    suspend fun refreshContextualMix(config: PersistedAppConfig, slug: String): Result<ContextualMixUi> =
        postJson(config, "api/discovery/contextual/refresh", JSONObject().put("slug", slug)) { raw ->
            parseContextualMix(JSONObject(raw).getJSONObject("summary"))
        }

    suspend fun fetchAlbumEditions(
        config: PersistedAppConfig,
        artist: String,
        title: String,
    ): Result<List<AlbumEditionUi>> {
        val input = JSONObject().put("artist", artist).put("title", title)
        return postJson(config, "api/metadata/editions", JSONObject().put("input", input)) { raw ->
            val list = JSONArray(raw)
            List(list.length()) { nth ->
                val edition = list.getJSONObject(nth)
                AlbumEditionUi(
                    id = edition.getString("id"),
                    title = edition.getString("title"),
                    year = edition.optNonNullString("year"),
                    country = edition.optNonNullString("country"),
                    disambiguation = edition.optNonNullString("disambiguation"),
                    trackCount = edition.optInt("track_count"),
                    format = edition.optNonNullString("format"),
                    date = edition.optNonNullString("date"),
                    barcode = edition.optNonNullString("barcode"),
                )
            }
        }
    }

    private suspend fun <T> postJson(
        config: PersistedAppConfig,
        path: String,
        body: JSONObject,
        read: (String) -> T,
    ): Result<T> = withContext(Dispatchers.IO) {
        runCatching {
            val request = Request.Builder()
                .url("${normalizeBaseUrl(config.serverUrl)}/$path")
                .post(body.toString().toRequestBody(jsonMediaType))
                .build()
            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "HTTP ${response.code}")
                }
                read(raw)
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
                    .build()

                sendAs(config, request) { response ->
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
                    .build()

                sendAs(config, request) { response ->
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
                .build()

            sendAs(config, request) { response ->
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
                .build()

            sendAs(config, request, unauthorized = { throw RefusedException(it.status, null) }) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw RefusedException.of(response.code, raw)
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
                .build()

            sendAs(config, request) { response ->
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
                .build()

            sendAs(config, request) { response ->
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
                .build()

            sendAs(config, request) { response ->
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
                .build()

            sendAs(config, request) { response ->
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

    /** Sign each attempt with the current credential. A refused write can renew but must never be replayed. */
    private suspend fun <T> sendAs(
        config: PersistedAppConfig,
        request: Request,
        client: OkHttpClient = sessionClient,
        interruptible: Boolean = false,
        unauthorized: (HttpRefusal) -> T = { throw it },
        read: (Response) -> T,
    ): T {
        fun send(active: PersistedAppConfig): T {
            val signed = request.newBuilder().applyAuth(active).build()
            return client.newCall(signed).execute().use { response ->
                if (response.code == 401) throw HttpRefusal(401, null)
                read(response)
            }
        }

        val renewal = sessions
        val retry = request.method == "GET" || request.method == "HEAD"
        return try {
            // Only interrupt the final outbox calls. Dispatching all requests through
            // runInterruptible can lose OkHttp's suppressed failures on a copied exception.
            suspend fun attempt(active: PersistedAppConfig): T =
                if (interruptible) runInterruptible { send(active) } else send(active)

            if (renewal != null && config.isConfigured) renewal.authenticated(config, retry, ::attempt)
            else attempt(config)
        } catch (_: SessionSignInRequired) {
            unauthorized(HttpRefusal(401, null))
        } catch (failure: HttpRefusal) {
            if (failure.status != 401) throw failure
            unauthorized(failure)
        }
    }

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

    /** Asks with the session of [config]: a POST when there is a [body], else a GET. */
    internal suspend fun <T> askAs(
        config: PersistedAppConfig,
        path: String,
        body: JSONObject?,
        read: (status: Int, body: String) -> T,
    ): T = withContext(Dispatchers.IO) {
        val request = Request.Builder().url("${normalizeBaseUrl(config.serverUrl)}/$path")
        if (body != null) request.post(body.toString().toRequestBody(jsonMediaType))
        sendAs(config, request.build(), unauthorized = { read(it.status, "") }) { response ->
            read(response.code, response.body?.string().orEmpty())
        }
    }

    internal suspend fun castUrl(config: PersistedAppConfig, song: String, raw: Boolean): String {
        val base = checkNotNull(normalizeBaseUrl(config.serverUrl).toHttpUrlOrNull())
        check(base.username.isEmpty() && base.password.isEmpty() && base.query == null && base.fragment == null)
        check(config.isConfigured && !config.offlineOnly)
        val body = JSONObject().put("song_id", song).put("raw", raw)
        val ticket = askAs(config, "api/client/cast", body) { status, response ->
            check(status == 200)
            JSONObject(response).getString("ticket").also { check(it.matches(Regex("[A-Za-z0-9_-]{43}"))) }
        }
        return base.newBuilder().addPathSegments("api/cast/stream").addQueryParameter("ticket", ticket).build().toString()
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
            sendSignIn(signInRequest(baseUrl, "api/auth/options").get().build()) { _, rawBody ->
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
            val bodyJson = JSONObject().apply {
                if (!token.isNullOrBlank()) put("token", token.trim()) else put("token", JSONObject.NULL)
                if (!manualCode.isNullOrBlank()) put("manual_code", manualCode.trim()) else put("manual_code", JSONObject.NULL)
                if (!deviceName.isNullOrBlank()) put("device_name", deviceName.trim()) else put("device_name", JSONObject.NULL)
                put("platform", "android")
            }.toString()
            exchangeCode(
                baseUrl = baseUrl,
                path = "api/auth/pairing/redeem",
                bodyJson = bodyJson,
                usedUp = SignInFailure.CodeRefused,
                defaultPassword = SignInFailure.DefaultPasswordToPair,
            )
        }
    }

    suspend fun exchangeNativeHandoff(
        baseUrl: String,
        code: String,
        codeVerifier: String,
        deviceName: String? = null,
    ): Result<NativeAuthExchangeResult> = withContext(Dispatchers.IO) {
        runCatching {
            val bodyJson = JSONObject().apply {
                put("code", code.trim())
                put("code_verifier", codeVerifier.trim())
                if (!deviceName.isNullOrBlank()) put("device_name", deviceName.trim()) else put("device_name", JSONObject.NULL)
                put("platform", "android")
            }.toString()
            exchangeCode(
                baseUrl = baseUrl,
                path = "api/auth/handoff/exchange",
                bodyJson = bodyJson,
                usedUp = SignInFailure.BrowserStopped,
                defaultPassword = SignInFailure.DefaultPassword,
            )
        }
    }

    /** Trades a one-time code for a session. No password was sent, so none is blamed. */
    private fun exchangeCode(
        baseUrl: String,
        path: String,
        bodyJson: String,
        usedUp: SignInFailure,
        defaultPassword: SignInFailure,
    ): NativeAuthExchangeResult {
        val request = signInRequest(baseUrl, path).post(bodyJson.toRequestBody(jsonMediaType)).build()
        val refused = mapOf(401 to SignInFailure.Unavailable, 403 to defaultPassword, 409 to usedUp)
        return sendSignIn(request, refused) { _, rawBody ->
            val obj = JSONObject(rawBody)
            if (obj.optBoolean("password_change_required", false)) throw SignInException(defaultPassword)
            parseNativeAuthExchangeResponse(normalizeBaseUrl(baseUrl), obj)
        }
    }

    suspend fun resolveShareUrl(
        config: PersistedAppConfig,
        rawText: String,
    ): Result<ResolvedShareUrlUi> = askForImport(
        config,
        "/api/share/resolve",
        JSONObject().put("raw_text", rawText),
    ) { parseResolvedShareUrl(JSONObject(it)) }

    suspend fun commitPlaylistImport(
        config: PersistedAppConfig,
        request: PlaylistImportRequest,
    ): Result<CommitPlaylistImportResult> {
        val target = JSONObject()
            .put("kind", "create")
            .put("name", request.name)
            .put("comment", request.comment)
            .put("allow_duplicate_name", false)
        val body = JSONObject()
            .put("target", target)
            .put("tracks", JSONArray(request.tracks.map(::importTrackJson)))
            .put("request_id", request.id)
        return askForImport(config, "/api/playlists/import/commit", JSONObject().put("req", body)) {
            val obj = JSONObject(it)
            CommitPlaylistImportResult(
                batchId = obj.optNonNullString("batch_id"),
                playlistId = obj.optNonNullString("playlist_id").orEmpty(),
                playlistName = obj.optNonNullString("playlist_name").orEmpty().ifBlank { request.name },
                alreadyInLibrary = obj.optInt("already_in_library", 0),
                queuedForDownload = obj.optInt("queued_for_download", 0),
                alreadyRunning = obj.optInt("already_running", 0),
                refused = obj.optInt("refused", 0),
                outcomes = parseImportOutcomes(obj.optJSONArray("outcomes")),
            )
        }
    }

    /** Asks again for refused songs of an import, each at the place it had in the playlist. */
    suspend fun retryRefusedImports(
        config: PersistedAppConfig,
        batchId: String,
        songs: List<RefusedSongUi>,
    ): Result<List<ImportOutcomeUi>> {
        val tracks = songs.map { importTrackJson(it.track).put("position", it.position) }
        val body = JSONObject().put("batch_id", batchId).put("tracks", JSONArray(tracks))
        return askForImport(config, "/api/playlists/import/retry-refused", JSONObject().put("req", body)) {
            parseImportOutcomes(JSONArray(it))
        }
    }

    /** Whether the account has a folder for new songs. */
    suspend fun hasLibraryFolder(config: PersistedAppConfig): Result<Boolean> =
        askForImport(config, "/api/folder", null) { it.trim() != "null" }

    /** Every song of a long playlist is looked up before the server answers, so this waits longer. */
    private suspend fun <T> askForImport(
        config: PersistedAppConfig,
        path: String,
        body: JSONObject?,
        read: (String) -> T,
    ): Result<T> = withContext(Dispatchers.IO) {
        runCatching {
            val request = Request.Builder()
                .url(normalizeBaseUrl(config.serverUrl) + path)
                .apply { if (body != null) post(body.toString().toRequestBody(jsonMediaType)) }
                .build()
            val patient = sessionClient.newBuilder().readTimeout(180, TimeUnit.SECONDS).build()
            sendAs(config, request, patient, unauthorized = {
                throw PlaylistImportException(ImportFailure.of(it.status, null))
            }) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw PlaylistImportException(ImportFailure.of(response.code, refusalCode(raw)))
                }
                read(raw)
            }
        }
    }

    private fun importTrackJson(track: SharePreviewTrackUi): JSONObject = JSONObject()
        .put("artist", track.artist)
        .put("title", track.title)
        .apply {
            if (!track.album.isNullOrBlank()) put("album", track.album)
            if (track.durationSecs != null && track.durationSecs > 0L) put("duration_s", track.durationSecs)
            if (!track.recordingMbid.isNullOrBlank()) put("recording_mbid", track.recordingMbid)
        }

    private fun parseImportOutcomes(array: JSONArray?): List<ImportOutcomeUi> =
        (0 until (array?.length() ?: 0)).mapNotNull { array?.optJSONObject(it) }.map { outcome ->
            ImportOutcomeUi(
                position = outcome.optInt("position", -1),
                status = when (outcome.optNonNullString("status")) {
                    "in_library" -> ImportOutcomeStatus.IN_LIBRARY
                    "queued" -> ImportOutcomeStatus.QUEUED
                    "already_running" -> ImportOutcomeStatus.ALREADY_RUNNING
                    "refused" -> ImportOutcomeStatus.REFUSED
                    else -> ImportOutcomeStatus.UNKNOWN
                },
                reason = when (outcome.optNonNullString("reason")) {
                    null -> null
                    "download_limit" -> ImportRefusal.DOWNLOAD_LIMIT
                    "library_check" -> ImportRefusal.LIBRARY_CHECK
                    else -> ImportRefusal.OTHER
                },
                canRetry = outcome.optBoolean("can_retry", false),
            )
        }

    /** The server's own reason for an error. A page of a proxy has none. */
    private fun refusalCode(body: String): String? = runCatching {
        JSONObject(body).optJSONObject("data")
            ?.optJSONObject("ServerError")
            ?.optJSONObject("details")
            ?.optNonNullString("code")
    }.getOrNull()

    internal fun parseNativeAuthExchangeResponse(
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
            if (
                resolvedNaviUrl.isNotBlank() &&
                naviUser.isNotBlank() &&
                (naviToken.isNotBlank() || isSoulbeetProxyUrl(resolvedNaviUrl, normalizedServerBase))
            ) {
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
                                lookupFailed = item.optBoolean("lookup_failed", false),
                            ),
                        )
                    }
                }
                ResolvedShareUrlUi.Collection(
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

    // --- Play a Mood, Living Mixes Studio, Track Sound Profile & Your Sound ---

    suspend fun fetchVibeCapabilities(
        config: PersistedAppConfig,
    ): Result<VibeCapabilitiesUi> = withContext(ioDispatcher) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val request = Request.Builder()
                .url("$base/api/vibe/capabilities")
                .get()
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw HttpRefusal.from(response.code, raw)
                }
                parseVibeCapabilities(JSONObject(raw))
            }
        }
    }

    suspend fun previewVibeMix(
        config: PersistedAppConfig,
        filter: VibeFilterUi,
        limit: Int? = 6,
        shuffleSeed: Long? = null,
    ): Result<VibePreviewResponseUi> = withContext(ioDispatcher) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = encodeVibePreviewEnvelope(filter, limit, shuffleSeed).toString()
            val request = Request.Builder()
                .url("$base/api/vibe/preview")
                .post(payload.toRequestBody(jsonMediaType))
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw HttpRefusal.from(response.code, raw)
                }
                parseVibePreviewResponse(JSONObject(raw))
            }
        }
    }

    suspend fun saveVibeAsLivingMix(
        config: PersistedAppConfig,
        saveRequest: SaveVibeMixRequestUi,
    ): Result<ContextualMixDefinitionUi> = withContext(ioDispatcher) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = encodeSaveVibeMixEnvelope(saveRequest).toString()
            val request = Request.Builder()
                .url("$base/api/vibe/save-mix")
                .post(payload.toRequestBody(jsonMediaType))
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw HttpRefusal.from(response.code, raw)
                }
                parseContextualMixDefinition(JSONObject(raw))
            }
        }
    }

    suspend fun fetchTrackSoundProfile(
        config: PersistedAppConfig,
        songId: String,
        limit: Int = 8,
    ): Result<TrackSoundProfileUi> = withContext(ioDispatcher) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val url = "$base/api/vibe/track-profile".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addPathSegment(songId)
                ?.addQueryParameter("limit", limit.coerceIn(1, 20).toString())
                ?.build()
                ?: throw IOException("Invalid Soulbeet server URL")

            val request = Request.Builder()
                .url(url)
                .get()
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Track sound profile HTTP ${response.code}")
                }
                parseTrackSoundProfile(JSONObject(raw))
            }
        }
    }

    suspend fun fetchYourSoundPortrait(
        config: PersistedAppConfig,
    ): Result<YourSoundPortraitUi> = withContext(ioDispatcher) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val request = Request.Builder()
                .url("$base/api/vibe/your-sound")
                .get()
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Your Sound HTTP ${response.code}")
                }
                parseYourSoundPortrait(JSONObject(raw))
            }
        }
    }

    suspend fun listContextualMixDefinitions(
        config: PersistedAppConfig,
    ): Result<List<ContextualMixDefinitionUi>> = withContext(ioDispatcher) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val request = Request.Builder()
                .url("$base/api/discovery/mix-definitions")
                .get()
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Living Mixes HTTP ${response.code}")
                }
                val arr = JSONArray(raw)
                buildList {
                    for (i in 0 until arr.length()) {
                        val obj = arr.optJSONObject(i) ?: continue
                        add(parseContextualMixDefinition(obj))
                    }
                }
            }
        }
    }

    suspend fun upsertContextualMixDefinition(
        config: PersistedAppConfig,
        upsertRequest: UpsertContextualMixRequestUi,
    ): Result<ContextualMixDefinitionUi> = withContext(ioDispatcher) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val payload = encodeUpsertContextualMixEnvelope(upsertRequest).toString()
            val request = Request.Builder()
                .url("$base/api/discovery/mix-definitions")
                .post(payload.toRequestBody(jsonMediaType))
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw HttpRefusal.from(response.code, raw)
                }
                parseContextualMixDefinition(JSONObject(raw))
            }
        }
    }

    suspend fun deleteContextualMixDefinition(
        config: PersistedAppConfig,
        slug: String,
    ): Result<Unit> = withContext(ioDispatcher) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            // Dioxus 0.7 `#[post("/api/discovery/mix-definitions/delete")]` accepts a flat `slug: String`.
            val payload = JSONObject().put("slug", slug).toString()
            val request = Request.Builder()
                .url("$base/api/discovery/mix-definitions/delete")
                .post(payload.toRequestBody(jsonMediaType))
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Delete Living Mix HTTP ${response.code}")
                }
            }
        }
    }

    suspend fun setContextualMixEnabled(
        config: PersistedAppConfig,
        slug: String,
        enabled: Boolean,
    ): Result<ContextualMixDefinitionUi> = withContext(ioDispatcher) {
        runCatching {
            val base = normalizeBaseUrl(config.serverUrl)
            val inner = JSONObject()
                .put("slug", slug)
                .put("enabled", enabled)
            val payload = JSONObject().put("req", inner).toString()
            val request = Request.Builder()
                .url("$base/api/discovery/mix-definitions/enabled")
                .post(payload.toRequestBody(jsonMediaType))
                .build()

            sendAs(config, request) { response ->
                val raw = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw IOException(extractErrorMessage(raw) ?: "Toggle Living Mix HTTP ${response.code}")
                }
                parseContextualMixDefinition(JSONObject(raw))
            }
        }
    }

    companion object {
        internal fun encodeVibeFilter(filter: VibeFilterUi): JSONObject = JSONObject().apply {
            filter.energyMin?.let { put("energy_min", it.coerceIn(0, 100)) }
            filter.energyMax?.let { put("energy_max", it.coerceIn(0, 100)) }
            filter.bpmMin?.let { put("bpm_min", it.coerceIn(30, 260)) }
            filter.bpmMax?.let { put("bpm_max", it.coerceIn(30, 260)) }
            if (filter.feels.isNotEmpty()) {
                val arr = JSONArray()
                filter.feels.forEach { arr.put(it.wireValue) }
                put("feels", arr)
            }
            if (filter.styles.isNotEmpty()) {
                val arr = JSONArray()
                filter.styles.map { it.trim() }.filter { it.isNotEmpty() }.forEach { arr.put(it) }
                if (arr.length() > 0) put("styles", arr)
            }
            filter.yearRange?.let { (start, end) ->
                put("year_range", JSONArray().put(start).put(end))
            }
            put("rotation", filter.rotation.wireValue)
        }

        internal fun parseVibeFilter(obj: JSONObject?): VibeFilterUi {
            if (obj == null) return VibeFilterUi()
            val feelsArr = obj.optJSONArray("feels") ?: JSONArray()
            val feels = buildList {
                for (i in 0 until feelsArr.length()) {
                    if (!feelsArr.isNull(i)) {
                        VibeFeelUi.fromWire(feelsArr.optString(i))?.let(::add)
                    }
                }
            }
            val stylesArr = obj.optJSONArray("styles") ?: JSONArray()
            val styles = buildList {
                for (i in 0 until stylesArr.length()) {
                    if (!stylesArr.isNull(i)) {
                        stylesArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let(::add)
                    }
                }
            }
            val yrArr = obj.optJSONArray("year_range")
            val yearRange = if (yrArr != null && yrArr.length() >= 2 && !yrArr.isNull(0) && !yrArr.isNull(1)) {
                val start = yrArr.optInt(0, 0)
                val end = yrArr.optInt(1, 0)
                if (start > 0 && end >= start) start to end else null
            } else {
                null
            }
            return VibeFilterUi(
                energyMin = if (obj.has("energy_min") && !obj.isNull("energy_min")) obj.optInt("energy_min") else null,
                energyMax = if (obj.has("energy_max") && !obj.isNull("energy_max")) obj.optInt("energy_max") else null,
                bpmMin = if (obj.has("bpm_min") && !obj.isNull("bpm_min")) obj.optInt("bpm_min") else null,
                bpmMax = if (obj.has("bpm_max") && !obj.isNull("bpm_max")) obj.optInt("bpm_max") else null,
                feels = feels,
                styles = styles,
                yearRange = yearRange,
                rotation = VibeRotationUi.fromWire(obj.optNonNullString("rotation")),
            )
        }

        internal fun encodeHourWindow(hw: HourWindowUi): JSONObject = JSONObject()
            .put("start_hour", hw.startHour.coerceIn(0, 23))
            .put("end_hour", hw.endHour.coerceIn(0, 23))

        internal fun parseHourWindow(obj: JSONObject?): HourWindowUi? {
            if (obj == null) return null
            if (!obj.has("start_hour") || !obj.has("end_hour")) return null
            return HourWindowUi(
                startHour = obj.optInt("start_hour", 0).coerceIn(0, 23),
                endHour = obj.optInt("end_hour", 23).coerceIn(0, 23),
            )
        }

        internal fun encodeCalendarWindow(cw: CalendarWindowUi): JSONObject = JSONObject()
            .put("start_month", cw.startMonth)
            .put("start_day", cw.startDay)
            .put("end_month", cw.endMonth)
            .put("end_day", cw.endDay)
            .put("cleanup_grace_days", cw.cleanupGraceDays)

        internal fun parseCalendarWindow(obj: JSONObject?): CalendarWindowUi? {
            if (obj == null) return null
            if (!obj.has("start_month") || !obj.has("end_month")) return null
            return CalendarWindowUi(
                startMonth = obj.optInt("start_month", 1),
                startDay = obj.optInt("start_day", 1),
                endMonth = obj.optInt("end_month", 12),
                endDay = obj.optInt("end_day", 31),
                cleanupGraceDays = obj.optInt("cleanup_grace_days", 7),
            )
        }

        internal fun encodeMixSelectionRules(rules: MixSelectionRulesUi): JSONObject = JSONObject().apply {
            rules.yearRange?.let { (s, e) -> put("year_range", JSONArray().put(s).put(e)) }
            rules.minRating?.let { put("min_rating", it) }
            rules.minPlayCount?.let { put("min_play_count", it) }
            rules.maxPlayCount?.let { put("max_play_count", it) }
            rules.notPlayedDays?.let { put("not_played_days", it) }
            rules.addedWithinDays?.let { put("added_within_days", it) }
            put("strict_match", rules.strictMatch)
            put("sort_order", rules.sortOrder)
            rules.accent?.trim()?.takeIf { it.isNotEmpty() }?.let { put("accent", it) }
            rules.vibe?.let { put("vibe", encodeVibeFilter(it)) }
        }

        internal fun parseMixSelectionRules(obj: JSONObject?): MixSelectionRulesUi? {
            if (obj == null) return null
            val yrArr = obj.optJSONArray("year_range")
            val yearRange = if (yrArr != null && yrArr.length() >= 2 && !yrArr.isNull(0) && !yrArr.isNull(1)) {
                val s = yrArr.optInt(0, 0)
                val e = yrArr.optInt(1, 0)
                if (s > 0 && e >= s) s to e else null
            } else {
                null
            }
            return MixSelectionRulesUi(
                yearRange = yearRange,
                minRating = if (obj.has("min_rating") && !obj.isNull("min_rating")) obj.optInt("min_rating") else null,
                minPlayCount = if (obj.has("min_play_count") && !obj.isNull("min_play_count")) obj.optInt("min_play_count") else null,
                maxPlayCount = if (obj.has("max_play_count") && !obj.isNull("max_play_count")) obj.optInt("max_play_count") else null,
                notPlayedDays = if (obj.has("not_played_days") && !obj.isNull("not_played_days")) obj.optInt("not_played_days") else null,
                addedWithinDays = if (obj.has("added_within_days") && !obj.isNull("added_within_days")) obj.optInt("added_within_days") else null,
                strictMatch = obj.optBoolean("strict_match", false),
                sortOrder = obj.optNonNullString("sort_order") ?: "rating_then_plays",
                accent = obj.optNonNullString("accent"),
                vibe = obj.optJSONObject("vibe")?.let { parseVibeFilter(it) },
            )
        }

        internal fun encodeVibePreviewEnvelope(
            filter: VibeFilterUi,
            limit: Int? = 6,
            shuffleSeed: Long? = null,
        ): JSONObject {
            val inner = JSONObject().put("filter", encodeVibeFilter(filter))
            if (limit != null) inner.put("limit", limit.coerceIn(1, 50))
            if (shuffleSeed != null) inner.put("shuffle_seed", shuffleSeed.coerceAtLeast(0L))
            return JSONObject().put("req", inner)
        }

        internal fun encodeSaveVibeMixEnvelope(req: SaveVibeMixRequestUi): JSONObject {
            val inner = JSONObject()
                .put("title", req.title.trim())
                .put("filter", encodeVibeFilter(req.filter))
            req.subtitle?.trim()?.takeIf { it.isNotEmpty() }?.let { inner.put("subtitle", it) }
            req.slug?.trim()?.takeIf { it.isNotEmpty() }?.let { inner.put("slug", it) }
            req.hourWindow?.let { inner.put("hour_window", encodeHourWindow(it)) }
            if (req.daysOfWeek.isNotEmpty()) {
                val arr = JSONArray()
                req.daysOfWeek.filter { it in 1..7 }.distinct().sorted().forEach { arr.put(it) }
                inner.put("days_of_week", arr)
            }
            if (req.weatherConditions.isNotEmpty()) {
                val arr = JSONArray()
                req.weatherConditions.distinct().forEach { arr.put(it.wireValue) }
                inner.put("weather_conditions", arr)
            }
            req.alwaysSurfaced?.let { inner.put("always_surfaced", it) }
            req.targetTracks?.let { inner.put("target_tracks", it.coerceIn(5, 200)) }
            req.accent?.trim()?.takeIf { it.isNotEmpty() }?.let { inner.put("accent", it) }
            return JSONObject().put("req", inner)
        }

        internal fun encodeUpsertContextualMixEnvelope(req: UpsertContextualMixRequestUi): JSONObject {
            val inner = JSONObject()
                .put("slug", req.slug.trim())
                .put("kind", req.kind)
                .put("global", req.global)
                .put("always_surfaced", req.alwaysSurfaced)
                .put("owned_ratio", req.ownedRatio.toDouble())
                .put("exclude_from_core_taste", req.excludeFromCoreTaste)
                .put("offline_priority", req.offlinePriority)
                .put("target_tracks", req.targetTracks.coerceIn(5, 200))
                .put("sync_to_navidrome", req.syncToNavidrome)
            req.customName?.trim()?.takeIf { it.isNotEmpty() }?.let { inner.put("custom_name", it) }
            req.customDescription?.trim()?.takeIf { it.isNotEmpty() }?.let { inner.put("custom_description", it) }
            req.enabled?.let { inner.put("enabled", it) }
            inner.put("theme_tags", JSONArray().apply { req.themeTags.forEach { put(it) } })
            inner.put("international_queries", JSONArray().apply { req.internationalQueries.forEach { put(it) } })
            req.calendarWindow?.let { inner.put("calendar_window", encodeCalendarWindow(it)) }
            req.hourWindow?.let { inner.put("hour_window", encodeHourWindow(it)) }
            inner.put("days_of_week", JSONArray().apply {
                req.daysOfWeek.filter { it in 1..7 }.distinct().sorted().forEach { put(it) }
            })
            inner.put("weather_conditions", JSONArray().apply {
                req.weatherConditions.distinct().forEach { put(it.wireValue) }
            })
            inner.put("countries", JSONArray().apply { req.countries.forEach { put(it) } })
            req.defaultLocalRatio?.let { inner.put("default_local_ratio", it.toDouble()) }
            req.selectionRules?.let { inner.put("selection_rules", encodeMixSelectionRules(it)) }
            return JSONObject().put("req", inner)
        }

        internal fun parseVibePresets(presets: JSONArray): List<VibePresetUi> = buildList {
            for (i in 0 until presets.length()) {
                val item = presets.optJSONObject(i) ?: continue
                val id = item.optNonNullString("id") ?: continue
                val title = item.optNonNullString("title") ?: continue
                add(
                    VibePresetUi(
                        id = id,
                        title = title,
                        subtitle = item.optNonNullString("subtitle").orEmpty(),
                        filter = parseVibeFilter(item.optJSONObject("filter")),
                    ),
                )
            }
        }

        internal fun parseVibeCapabilities(obj: JSONObject): VibeCapabilitiesUi {
            val stylesArr = obj.optJSONArray("available_styles") ?: JSONArray()
            val styles = buildList {
                for (i in 0 until stylesArr.length()) {
                    val item = stylesArr.optJSONObject(i) ?: continue
                    val label = item.optNonNullString("label") ?: continue
                    add(StyleFacetUi(label = label, trackCount = item.optInt("track_count", 0)))
                }
            }
            val decadesArr = obj.optJSONArray("available_decades") ?: JSONArray()
            val decades = buildList {
                for (i in 0 until decadesArr.length()) {
                    val item = decadesArr.optJSONObject(i) ?: continue
                    val label = item.optNonNullString("label") ?: continue
                    add(
                        DecadeFacetUi(
                            decade = item.optInt("decade", 0),
                            label = label,
                            startYear = item.optInt("start_year", 0),
                            endYear = item.optInt("end_year", 0),
                            trackCount = item.optInt("track_count", 0),
                        ),
                    )
                }
            }
            val presets = parseVibePresets(obj.optJSONArray("presets") ?: JSONArray())
                .ifEmpty { defaultVibePresets() }

            return VibeCapabilitiesUi(
                tier = AudioAnalysisTierUi.fromWire(obj.optNonNullString("tier")),
                analyzedTracks = obj.optLong("analyzed_tracks", 0L).coerceAtLeast(0L),
                fullProfileTracks = obj.optLong("full_profile_tracks", 0L).coerceAtLeast(0L),
                totalTracks = obj.optLong("total_tracks", 0L).coerceAtLeast(0L),
                indexingActive = obj.optBoolean("indexing_active", false),
                statusNote = obj.optNonNullString("status_note"),
                availableStyles = styles,
                availableDecades = decades,
                presets = presets,
            )
        }

        internal fun parseVibePreviewResponse(obj: JSONObject): VibePreviewResponseUi {
            val tagsArr = obj.optJSONArray("summary_tags") ?: JSONArray()
            val summaryTags = buildList {
                for (i in 0 until tagsArr.length()) {
                    if (!tagsArr.isNull(i)) {
                        tagsArr.optString(i).trim().takeIf { it.isNotEmpty() }?.let(::add)
                    }
                }
            }
            val tracksArr = obj.optJSONArray("tracks") ?: JSONArray()
            val tracks = buildList {
                for (i in 0 until tracksArr.length()) {
                    val item = tracksArr.optJSONObject(i) ?: continue
                    val songId = item.optNonNullString("song_id") ?: continue
                    add(
                        ContextualMixTrackUi(
                            songId = songId,
                            discoveryTrackId = item.optNonNullString("discovery_track_id"),
                            artist = item.optNonNullString("artist").orEmpty(),
                            title = item.optNonNullString("title").orEmpty(),
                            album = item.optNonNullString("album"),
                            durationSecs = item.optLong("duration_s", -1L).takeIf { it > 0L },
                            owned = item.optBoolean("owned", true),
                            rating = item.optInt("rating", 0),
                            starred = item.optBoolean("starred", false),
                        ),
                    )
                }
            }
            return VibePreviewResponseUi(
                matchingCount = obj.optInt("matching_count", tracks.size).coerceAtLeast(0),
                eligibleTotal = obj.optInt("eligible_total", 0).coerceAtLeast(0),
                tier = AudioAnalysisTierUi.fromWire(obj.optNonNullString("tier")),
                summary = obj.optNonNullString("summary") ?: "${tracks.size} songs match",
                summaryTags = summaryTags,
                generatedTitle = obj.optNonNullString("generated_title") ?: "Custom Mood Mix",
                tracks = tracks,
            )
        }

        internal fun parseContextualMixDefinition(obj: JSONObject): ContextualMixDefinitionUi {
            fun readStringList(key: String): List<String> {
                val arr = obj.optJSONArray(key) ?: return emptyList()
                return buildList {
                    for (i in 0 until arr.length()) {
                        if (!arr.isNull(i)) {
                            arr.optString(i).trim().takeIf { it.isNotEmpty() }?.let(::add)
                        }
                    }
                }
            }
            val daysArr = obj.optJSONArray("days_of_week") ?: JSONArray()
            val days = buildList {
                for (i in 0 until daysArr.length()) {
                    if (!daysArr.isNull(i)) {
                        val d = daysArr.optInt(i, -1)
                        if (d in 1..7) add(d)
                    }
                }
            }
            val weatherArr = obj.optJSONArray("weather_conditions") ?: JSONArray()
            val weather = buildList {
                for (i in 0 until weatherArr.length()) {
                    if (!weatherArr.isNull(i)) {
                        WeatherConditionUi.fromWire(weatherArr.optString(i))?.let(::add)
                    }
                }
            }
            return ContextualMixDefinitionUi(
                slug = obj.optNonNullString("slug").orEmpty(),
                ownerUserId = obj.optNonNullString("owner_user_id"),
                kind = obj.optNonNullString("kind") ?: "moment",
                i18nKey = obj.optNonNullString("i18n_key").orEmpty(),
                customName = obj.optNonNullString("custom_name"),
                customDescription = obj.optNonNullString("custom_description"),
                builtIn = obj.optBoolean("built_in", false),
                enabled = obj.optBoolean("enabled", true),
                themeTags = readStringList("theme_tags"),
                internationalQueries = readStringList("international_queries"),
                calendarWindow = parseCalendarWindow(obj.optJSONObject("calendar_window")),
                hourWindow = parseHourWindow(obj.optJSONObject("hour_window")),
                daysOfWeek = days,
                weatherConditions = weather,
                alwaysSurfaced = obj.optBoolean("always_surfaced", false),
                countries = readStringList("countries"),
                ownedRatio = obj.optDouble("owned_ratio", 1.0).toFloat(),
                defaultLocalRatio = if (obj.has("default_local_ratio") && !obj.isNull("default_local_ratio")) {
                    obj.optDouble("default_local_ratio").toFloat()
                } else {
                    null
                },
                excludeFromCoreTaste = obj.optBoolean("exclude_from_core_taste", false),
                offlinePriority = obj.optBoolean("offline_priority", false),
                targetTracks = obj.optInt("target_tracks", 25).coerceAtLeast(1),
                syncToNavidrome = obj.optBoolean("sync_to_navidrome", false),
                selectionRules = parseMixSelectionRules(obj.optJSONObject("selection_rules")),
            )
        }

        internal fun parseTrackSoundProfile(obj: JSONObject): TrackSoundProfileUi {
            fun readStringList(key: String): List<String> {
                val arr = obj.optJSONArray(key) ?: return emptyList()
                return buildList {
                    for (i in 0 until arr.length()) {
                        if (!arr.isNull(i)) {
                            arr.optString(i).trim().takeIf { it.isNotEmpty() }?.let(::add)
                        }
                    }
                }
            }
            val simArr = obj.optJSONArray("similar_tracks") ?: JSONArray()
            val similar = buildList {
                for (i in 0 until simArr.length()) {
                    val item = simArr.optJSONObject(i) ?: continue
                    val id = item.optNonNullString("song_id") ?: continue
                    add(
                        SimilarLibraryTrackUi(
                            songId = id,
                            title = item.optNonNullString("title").orEmpty(),
                            artist = item.optNonNullString("artist").orEmpty(),
                            album = item.optNonNullString("album"),
                            coverArtId = item.optNonNullString("cover_art_id"),
                            durationSecs = item.optLong("duration_s", -1L).takeIf { it > 0L },
                            rating = item.optInt("rating", 0),
                            starred = item.optBoolean("starred", false),
                            suffix = item.optNonNullString("suffix"),
                            contentType = item.optNonNullString("content_type"),
                            matchReason = sanitizeMatchReason(item.optNonNullString("match_reason")),
                        ),
                    )
                }
            }
            return TrackSoundProfileUi(
                songId = obj.optNonNullString("song_id").orEmpty(),
                tier = AudioAnalysisTierUi.fromWire(obj.optNonNullString("tier")),
                hasAudioProfile = obj.optBoolean("has_audio_profile", false),
                energyLevel = if (obj.has("energy_level") && !obj.isNull("energy_level")) {
                    obj.optInt("energy_level").coerceIn(1, 5)
                } else {
                    null
                },
                energyLabel = obj.optNonNullString("energy_label"),
                paceBpm = if (obj.has("pace_bpm") && !obj.isNull("pace_bpm")) {
                    obj.optInt("pace_bpm").takeIf { it > 0 }
                } else {
                    null
                },
                paceLabel = obj.optNonNullString("pace_label"),
                musicalKey = obj.optNonNullString("musical_key"),
                characterTags = readStringList("character_tags"),
                styles = readStringList("styles"),
                similarTracks = similar,
            )
        }

        internal fun parseYourSoundPortrait(obj: JSONObject): YourSoundPortraitUi {
            val styleObj = obj.optJSONObject("listening_style")
            val listeningStyle = ListeningStylePortraitUi(
                explorationBalance = styleObj?.optInt("exploration_balance", 50)?.coerceIn(0, 100) ?: 50,
                comfortPct = styleObj?.optInt("comfort_pct", 50)?.coerceIn(0, 100) ?: 50,
                label = styleObj?.optNonNullString("label") ?: "Balanced Listener",
                editorialSummary = styleObj?.optNonNullString("editorial_summary")
                    ?: "A snapshot of the music you return to and explore most.",
            )
            val rhythmArr = obj.optJSONArray("rhythm_stats") ?: JSONArray()
            val rhythmStats = buildList {
                for (i in 0 until rhythmArr.length()) {
                    val item = rhythmArr.optJSONObject(i) ?: continue
                    val label = item.optNonNullString("label") ?: continue
                    val value = item.optNonNullString("value") ?: continue
                    add(RhythmStatUi(label = label, value = value, detail = item.optNonNullString("detail")))
                }
            }
            val risingArr = obj.optJSONArray("rising_artists") ?: JSONArray()
            val risingArtists = buildList {
                for (i in 0 until risingArr.length()) {
                    val item = risingArr.optJSONObject(i) ?: continue
                    val name = item.optNonNullString("name") ?: continue
                    add(
                        RisingArtistPortraitUi(
                            name = name,
                            recentPlays = item.optLong("recent_plays", 0L).coerceAtLeast(0L),
                            totalPlays = item.optLong("total_plays", 0L).coerceAtLeast(0L),
                            badge = item.optNonNullString("badge") ?: "Rising",
                            coverArtId = item.optNonNullString("cover_art_id"),
                        ),
                    )
                }
            }
            val erasArr = obj.optJSONArray("favorite_eras") ?: JSONArray()
            val favoriteEras = buildList {
                for (i in 0 until erasArr.length()) {
                    val item = erasArr.optJSONObject(i) ?: continue
                    val label = item.optNonNullString("label") ?: continue
                    add(
                        FavoriteEraPortraitUi(
                            decade = item.optInt("decade", 0),
                            label = label,
                            startYear = item.optInt("start_year", 0),
                            endYear = item.optInt("end_year", 0),
                            trackCount = item.optInt("track_count", 0).coerceAtLeast(0),
                            sharePct = item.optInt("share_pct", 0).coerceIn(0, 100),
                        ),
                    )
                }
            }
            val soundsArr = obj.optJSONArray("signature_sounds") ?: JSONArray()
            val signatureSounds = buildList {
                for (i in 0 until soundsArr.length()) {
                    val item = soundsArr.optJSONObject(i) ?: continue
                    val label = item.optNonNullString("label") ?: continue
                    add(
                        SignatureSoundPortraitUi(
                            label = label,
                            trackCount = item.optInt("track_count", 0).coerceAtLeast(0),
                            sharePct = item.optInt("share_pct", 0).coerceIn(0, 100),
                        ),
                    )
                }
            }
            return YourSoundPortraitUi(
                tier = AudioAnalysisTierUi.fromWire(obj.optNonNullString("tier")),
                totalTracks = obj.optInt("total_tracks", 0).coerceAtLeast(0),
                totalPlays = obj.optLong("total_plays", 0L).coerceAtLeast(0L),
                playedTracks = obj.optInt("played_tracks", 0).coerceAtLeast(0),
                favoritesCount = obj.optInt("favorites_count", 0).coerceAtLeast(0),
                exploredPct = obj.optInt("explored_pct", 0).coerceIn(0, 100),
                listeningStyle = listeningStyle,
                rhythmStats = rhythmStats,
                risingArtists = risingArtists,
                favoriteEras = favoriteEras,
                signatureSounds = signatureSounds,
                soundFeelSummary = obj.optNonNullString("sound_feel_summary"),
            )
        }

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
                    val wordsArr = obj.optJSONArray("words")
                    val words = buildList {
                        for (w in 0 until (wordsArr?.length() ?: 0)) {
                            val word = wordsArr?.optJSONObject(w) ?: continue
                            if (!word.has("start_ms")) continue
                            add(
                                LyricWord(
                                    startMs = word.optLong("start_ms"),
                                    endMs = if (word.isNull("end_ms")) null else word.optLong("end_ms"),
                                    text = word.optString("text", ""),
                                ),
                            )
                        }
                    }
                    add(LyricLine(startMs = startMs, text = text, words = words))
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
            if (trimmed.isEmpty() || trimmed.endsWith(':')) throw IOException("Server URL is required")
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
            utcOffsetMinutes: Int = java.time.OffsetDateTime.now().offset.totalSeconds / 60,
        ): HttpUrl {
            val base = normalizeBaseUrl(serverUrl)
            val builder = "$base/api/discovery/contextual-mixes".toHttpUrlOrNull()
                ?.newBuilder()
                ?.addQueryParameter("local_hour", localHour.coerceIn(0, 23).toString())
                ?.addQueryParameter("local_weekday", localWeekday.coerceIn(1, 7).toString())
                ?.addQueryParameter("utc_offset_minutes", utcOffsetMinutes.toString())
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
