package org.soulbeet.app.data

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

data class CachedDiscoverySnapshot(
    val mixes: List<ContextualMixUi>?,
    val cultureProfile: UserCultureProfileUi?,
    val validUntilUnixMs: Long? = null,
    val localHour: Int? = null,
    val localWeekday: Int? = null,
    val dateKey: String? = null,
)

/**
 * Lightweight account-scoped disk cache for Discovery contextual mixes and Taste DNA culture
 * profile so the Discover tab can render immediately on cold start before network refreshes
 * complete.
 */
class DiscoveryCacheStore(private val cacheFile: File) {

    constructor(context: Context) : this(
        File(File(context.filesDir, "soulbeet_core"), "discovery_cache.json"),
    )

    private val lock = Any()

    fun load(serverUrl: String, username: String): CachedDiscoverySnapshot =
        synchronized(lock) { loadLocked(serverUrl, username) }

    fun saveMixes(
        serverUrl: String,
        username: String,
        mixes: List<ContextualMixUi>,
        validUntilUnixMs: Long? = mixes.mapNotNull { it.validUntilUnixMs }.minOrNull(),
        localHour: Int? = null,
        localWeekday: Int? = null,
        dateKey: String? = null,
    ) {
        synchronized(lock) {
            val existing = loadLocked(serverUrl, username)
            writeLocked(
                serverUrl = serverUrl,
                username = username,
                snapshot = existing.copy(
                    mixes = mixes,
                    validUntilUnixMs = validUntilUnixMs,
                    localHour = localHour,
                    localWeekday = localWeekday,
                    dateKey = dateKey,
                ),
            )
        }
    }

    fun saveCultureProfile(serverUrl: String, username: String, profile: UserCultureProfileUi) {
        synchronized(lock) {
            val existing = loadLocked(serverUrl, username)
            writeLocked(
                serverUrl = serverUrl,
                username = username,
                snapshot = existing.copy(cultureProfile = profile),
            )
        }
    }

    fun clear() {
        synchronized(lock) {
            runCatching { cacheFile.delete() }
            runCatching { tmpFile().delete() }
        }
    }

    private fun tmpFile(): File = File("${cacheFile.path}.tmp")

    private fun normalizeServerUrl(serverUrl: String): String =
        serverUrl.trim().trimEnd('/')

    private fun normalizeUsername(username: String): String =
        username.trim()

    private fun loadLocked(serverUrl: String, username: String): CachedDiscoverySnapshot {
        if (!cacheFile.isFile) return EMPTY_SNAPSHOT
        return runCatching {
            val raw = cacheFile.readText(Charsets.UTF_8)
            if (raw.isBlank()) return EMPTY_SNAPSHOT
            val root = JSONObject(raw)
            if (root.optInt("version", -1) != CACHE_VERSION) return EMPTY_SNAPSHOT

            val storedServer = root.optStringOrNull("server_url") ?: return EMPTY_SNAPSHOT
            val storedUser = root.optStringOrNull("username") ?: return EMPTY_SNAPSHOT
            if (storedServer != normalizeServerUrl(serverUrl) ||
                storedUser != normalizeUsername(username)
            ) {
                return EMPTY_SNAPSHOT
            }

            val mixes: List<ContextualMixUi>? = if (root.has("mixes") && !root.isNull("mixes")) {
                val arr = root.optJSONArray("mixes") ?: return EMPTY_SNAPSHOT
                buildList(arr.length()) {
                    for (i in 0 until arr.length()) {
                        val obj = arr.optJSONObject(i) ?: continue
                        deserializeMix(obj)?.let(::add)
                    }
                }
            } else {
                null
            }

            val cultureProfile = if (root.has("culture_profile") && !root.isNull("culture_profile")) {
                val obj = root.optJSONObject("culture_profile") ?: return EMPTY_SNAPSHOT
                deserializeCultureProfile(obj)
            } else {
                null
            }

            CachedDiscoverySnapshot(
                mixes = mixes,
                cultureProfile = cultureProfile,
                validUntilUnixMs = root.optLongOrNull("valid_until_unix_ms"),
                localHour = root.optIntOrNull("local_hour"),
                localWeekday = root.optIntOrNull("local_weekday"),
                dateKey = root.optStringOrNull("date_key"),
            )
        }.getOrDefault(EMPTY_SNAPSHOT)
    }

    private fun writeLocked(
        serverUrl: String,
        username: String,
        snapshot: CachedDiscoverySnapshot,
    ) {
        runCatching {
            val root = JSONObject().apply {
                put("version", CACHE_VERSION)
                put("server_url", normalizeServerUrl(serverUrl))
                put("username", normalizeUsername(username))
                if (snapshot.mixes != null) {
                    val arr = JSONArray()
                    for (mix in snapshot.mixes) {
                        arr.put(serializeMix(mix))
                    }
                    put("mixes", arr)
                } else {
                    put("mixes", JSONObject.NULL)
                }
                if (snapshot.cultureProfile != null) {
                    put("culture_profile", serializeCultureProfile(snapshot.cultureProfile))
                } else {
                    put("culture_profile", JSONObject.NULL)
                }
                put("valid_until_unix_ms", snapshot.validUntilUnixMs ?: JSONObject.NULL)
                put("local_hour", snapshot.localHour ?: JSONObject.NULL)
                put("local_weekday", snapshot.localWeekday ?: JSONObject.NULL)
                put("date_key", snapshot.dateKey ?: JSONObject.NULL)
            }
            val payload = root.toString()
            cacheFile.parentFile?.mkdirs()
            val tmp = tmpFile()
            tmp.writeText(payload, Charsets.UTF_8)
            if (!tmp.renameTo(cacheFile)) {
                cacheFile.writeText(payload, Charsets.UTF_8)
                tmp.delete()
            }
        }
    }

    private fun serializeMix(mix: ContextualMixUi): JSONObject = JSONObject().apply {
        put("slug", mix.slug)
        put("kind", mix.kind)
        put("i18n_key", mix.i18nKey)
        put("title", mix.title)
        put("subtitle", mix.subtitle)
        put("country_code", mix.countryCode ?: JSONObject.NULL)
        put("local_pct", mix.localPct ?: JSONObject.NULL)
        put("owned_pct", mix.ownedPct)
        put("offline_priority", mix.offlinePriority)
        put("exclude_from_core_taste", mix.excludeFromCoreTaste)
        put("steering", mix.steering.wireValue)
        put("active_from", mix.activeFrom ?: JSONObject.NULL)
        put("active_until", mix.activeUntil ?: JSONObject.NULL)
        put("expires_at", mix.expiresAt ?: JSONObject.NULL)
        put("navidrome_playlist_id", mix.navidromePlaylistId ?: JSONObject.NULL)
        put("track_count", mix.trackCount)
        put("target_tracks", mix.targetTracks)
        put("valid_until_unix_ms", mix.validUntilUnixMs ?: JSONObject.NULL)
        val persistedPrepState = if (mix.preparationState != null &&
            mix.trackCount == 0 &&
            mix.kind.equals("rolling", ignoreCase = true)
        ) {
            "pending"
        } else {
            null
        }
        put("preparation_state", persistedPrepState ?: JSONObject.NULL)
        val ti = mix.tasteIsland
        if (ti != null) {
            put(
                "taste_island",
                JSONObject().apply {
                    put("island_index", ti.islandIndex)
                    put("specialty", ti.specialty ?: JSONObject.NULL)
                    put("anchor_artists", JSONArray(ti.anchorArtists))
                    put("top_tags", JSONArray(ti.topTags))
                    put("pool_size", ti.poolSize)
                },
            )
        } else {
            put("taste_island", JSONObject.NULL)
        }
    }

    private fun deserializeMix(obj: JSONObject): ContextualMixUi? {
        val slug = obj.optStringOrNull("slug").orEmpty()
        if (slug.isBlank()) return null
        val kind = obj.optStringOrNull("kind") ?: "rolling"
        val trackCount = obj.optInt("track_count", 0)
        val rawPrepState = obj.optStringOrNull("preparation_state")
        val sanitizedPrepState = if (rawPrepState != null &&
            trackCount == 0 &&
            kind.equals("rolling", ignoreCase = true)
        ) {
            "pending"
        } else {
            null
        }
        return ContextualMixUi(
            slug = slug,
            kind = kind,
            i18nKey = obj.optStringOrNull("i18n_key").orEmpty(),
            title = obj.optStringOrNull("title").orEmpty(),
            subtitle = obj.optStringOrNull("subtitle").orEmpty(),
            countryCode = obj.optStringOrNull("country_code"),
            localPct = obj.optIntOrNull("local_pct"),
            ownedPct = obj.optInt("owned_pct", 75),
            offlinePriority = obj.optBoolean("offline_priority", false),
            excludeFromCoreTaste = obj.optBoolean("exclude_from_core_taste", false),
            steering = CultureSteeringOption.fromWire(obj.optStringOrNull("steering")),
            activeFrom = obj.optStringOrNull("active_from"),
            activeUntil = obj.optStringOrNull("active_until"),
            expiresAt = obj.optStringOrNull("expires_at"),
            navidromePlaylistId = obj.optStringOrNull("navidrome_playlist_id"),
            trackCount = trackCount,
            targetTracks = obj.optInt("target_tracks", 25),
            validUntilUnixMs = obj.optLongOrNull("valid_until_unix_ms"),
            preparationState = sanitizedPrepState,
            preparationPhase = null,
            preparationCurrent = null,
            preparationTotal = null,
            tasteIsland = deserializeTasteIsland(obj.optJSONObject("taste_island")),
        )
    }

    private fun deserializeTasteIsland(obj: JSONObject?): TasteIslandMetaUi? {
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
            specialty = obj.optStringOrNull("specialty")?.trim()?.takeIf { it.isNotEmpty() },
            anchorArtists = anchorArtists,
            topTags = topTags,
            poolSize = obj.optInt("pool_size", 0).coerceAtLeast(0),
        )
    }

    private fun serializeCultureProfile(profile: UserCultureProfileUi): JSONObject =
        JSONObject().apply {
            put("home_country", profile.homeCountry ?: JSONObject.NULL)
            put("preferred_languages", JSONArray(profile.preferredLanguages))
            val safeRatio = if (profile.localCultureRatio.isFinite()) {
                profile.localCultureRatio.toDouble()
            } else {
                DEFAULT_LOCAL_CULTURE_RATIO.toDouble()
            }
            put("local_culture_ratio", safeRatio)
            val weightsArr = JSONArray()
            for ((code, weight) in profile.inferredAreaWeights) {
                if (!weight.isFinite()) continue
                weightsArr.put(
                    JSONArray().apply {
                        put(code)
                        put(weight.toDouble())
                    },
                )
            }
            put("inferred_area_weights", weightsArr)
            put("inferred_local_tags", JSONArray(profile.inferredLocalTags))
            put("weather_city", profile.weatherCity ?: JSONObject.NULL)
        }

    private fun deserializeCultureProfile(obj: JSONObject): UserCultureProfileUi {
        val preferredLanguages = buildList {
            val arr = obj.optJSONArray("preferred_languages")
            if (arr != null) {
                for (i in 0 until arr.length()) {
                    if (!arr.isNull(i)) add(arr.optString(i))
                }
            }
        }
        val inferredAreaWeights = buildList {
            val arr = obj.optJSONArray("inferred_area_weights")
            if (arr != null) {
                for (i in 0 until arr.length()) {
                    val pair = arr.optJSONArray(i) ?: continue
                    if (pair.length() >= 2 && !pair.isNull(0) && !pair.isNull(1)) {
                        val code = pair.optString(0)
                        val weight = pair.optDouble(1, Double.NaN).toFloat()
                        if (code.isNotBlank() && weight.isFinite() && weight > 0f) {
                            add(code to weight)
                        }
                    }
                }
            }
        }
        val inferredLocalTags = buildList {
            val arr = obj.optJSONArray("inferred_local_tags")
            if (arr != null) {
                for (i in 0 until arr.length()) {
                    if (!arr.isNull(i)) add(arr.optString(i))
                }
            }
        }
        val rawRatio = obj.optDouble("local_culture_ratio", DEFAULT_LOCAL_CULTURE_RATIO.toDouble()).toFloat()
        val safeRatio = if (rawRatio.isFinite()) {
            rawRatio.coerceIn(0f, 1f)
        } else {
            DEFAULT_LOCAL_CULTURE_RATIO
        }
        return UserCultureProfileUi(
            homeCountry = obj.optStringOrNull("home_country"),
            preferredLanguages = preferredLanguages,
            localCultureRatio = safeRatio,
            inferredAreaWeights = inferredAreaWeights,
            inferredLocalTags = inferredLocalTags,
            weatherCity = obj.optStringOrNull("weather_city"),
        )
    }

    private fun JSONObject.optStringOrNull(key: String): String? =
        if (has(key) && !isNull(key)) optString(key) else null

    private fun JSONObject.optIntOrNull(key: String): Int? =
        if (has(key) && !isNull(key)) optInt(key) else null

    private fun JSONObject.optLongOrNull(key: String): Long? =
        if (has(key) && !isNull(key)) optLong(key) else null

    companion object {
        private const val CACHE_VERSION = 1
        private const val DEFAULT_LOCAL_CULTURE_RATIO = 0.45f
        private val EMPTY_SNAPSHOT = CachedDiscoverySnapshot(
            mixes = null,
            cultureProfile = null,
        )
    }
}
