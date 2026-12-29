package org.soulbeet.app.data

import android.content.Context
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.datastore.core.DataMigration
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.MutablePreferences
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.floatPreferencesKey
import androidx.datastore.preferences.core.intPreferencesKey
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import org.json.JSONObject
import org.soulbeet.app.R
import org.soulbeet.app.isTelevision
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiClientConfig
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiNavidromeCredentials
import org.soulbeet.core.FfiSoulbeetAuth
import org.soulbeet.core.defaultCachePolicy
import org.soulbeet.media.DEFAULT_ENDLESS_BATCH_SIZE
import org.soulbeet.media.DEFAULT_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.ENDLESS_FEEL_BALANCED
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.LocalizedContext
import org.soulbeet.media.MAX_ENDLESS_BATCH_SIZE
import org.soulbeet.media.MAX_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.MIN_ENDLESS_BATCH_SIZE
import org.soulbeet.media.MIN_ENDLESS_TRIGGER_REMAINING
import org.soulbeet.media.OfflineSyncWorker
import org.soulbeet.media.ReplayGainCalculator
import org.soulbeet.media.ReplayGainMode
import org.soulbeet.media.isSoulbeetProxyUrl
import org.soulbeet.media.normalizeEndlessFeelKey
import org.soulbeet.media.resolveEffectiveAudioQuality
import java.io.File
import java.security.SecureRandom
import java.util.Base64
import java.util.UUID

private val Context.soulbeetDataStore: DataStore<Preferences> by preferencesDataStore(
    name = "soulbeet_app_preferences",
    produceMigrations = { listOf(AppPreferencesStore.autoDownloadMigration) },
)

enum class StoredAuthKind {
    NONE,
    COOKIE,
    BEARER,
}

private const val CORE_STORE = "client_core.db"

/** Deletes the songs and the waiting changes of an account. False if any of it is still there. */
internal fun deleteCoreStore(context: Context): Boolean =
    listOf("", "-wal", "-shm")
        .map { File(File(context.filesDir, "soulbeet_core"), CORE_STORE + it) }
        .onEach { runCatching { it.delete() } }
        .none { it.exists() }

internal data class SessionClaims(val subject: String, val expiresAt: Long)

/** Local hints for scheduling and matching a replacement. Only the server authenticates the JWT. */
internal fun sessionClaims(token: String): SessionClaims? {
    val parts = token.split('.', limit = 4)
    if (parts.size != 3 || parts.any { it.isBlank() }) return null
    return runCatching {
        val payload = JSONObject(String(Base64.getUrlDecoder().decode(parts[1]), Charsets.UTF_8))
        val subject = (payload.opt("sub") as? String)?.takeIf { it.isNotBlank() } ?: return null
        SessionClaims(subject, payload.getLong("exp"))
    }.getOrNull()
}

data class PersistedAppConfig(
    val serverUrl: String = "",
    val authKind: StoredAuthKind = StoredAuthKind.NONE,
    val authToken: String = "",
    val username: String = "",
    val role: String = "",
    val navidrome: FfiNavidromeCredentials? = null,
    val deviceId: String = "",
    val deviceName: String = "",
    val oledMode: Boolean = false,
    val followPlayingDevice: Boolean = false,
    val localePreference: String? = null,
    val offlineOnly: Boolean = false,
    val liveWeatherLocationEnabled: Boolean = false,
    val librarySecondaryAction: LibrarySecondaryAction = LibrarySecondaryAction.START_RADIO,
    val qualityProfileKey: String = OfflineSyncWorker.PROFILE_AUTO,
    val replayGainMode: String = ReplayGainMode.TRACK.storageKey,
    val lastEnabledReplayGainMode: String = ReplayGainMode.TRACK.storageKey,
    val replayGainPreampDb: Float = 0.0f,
    val endlessEnabled: Boolean = true,
    val endlessFeel: String = ENDLESS_FEEL_BALANCED,
    val endlessBatchSize: Int = DEFAULT_ENDLESS_BATCH_SIZE,
    val endlessTriggerRemaining: Int = DEFAULT_ENDLESS_TRIGGER_REMAINING,
    val endlessIncludeDiscovery: Boolean = false,
    val cacheMaxAudioBytes: Long? = null,
    val downloadTreeUri: String? = null,
    val autoPinDriveMix: Boolean = true,
    val autoPinStarred: Boolean = true,
    val autoPinWeeklyRadar: Boolean = false,
    val autoPinActiveSeasonal: Boolean = false,
    val wifiOnlyAutoCache: Boolean = true,
    val recentSearches: List<String> = emptyList(),
    /** Null before registration, empty if the server only supplied a fresh access token. */
    val renewalToken: String? = null,
) {
    val isConfigured: Boolean
        get() = serverUrl.isNotBlank() && authKind != StoredAuthKind.NONE && authToken.isNotBlank()

    /** Whose app this is. */
    val account: String
        get() = "$username@${normalizedServerUrl()}"

    val isAdmin: Boolean
        get() = role.equals("admin", ignoreCase = true)

    fun sessionExpiresAtSeconds(): Long? = sessionClaims(authToken)?.expiresAt

    fun sameSession(other: PersistedAppConfig): Boolean =
        normalizedServerUrl() == other.normalizedServerUrl() && username == other.username &&
            authKind == other.authKind && authToken == other.authToken && renewalToken == other.renewalToken

    /** What is left of it when nobody is signed in. */
    fun signedOut(): PersistedAppConfig = copy(
        authKind = StoredAuthKind.NONE,
        authToken = "",
        renewalToken = null,
        username = "",
        role = "",
        navidrome = null,
        localePreference = null,
        downloadTreeUri = null,
        endlessEnabled = true,
        endlessFeel = ENDLESS_FEEL_BALANCED,
        endlessBatchSize = DEFAULT_ENDLESS_BATCH_SIZE,
        endlessTriggerRemaining = DEFAULT_ENDLESS_TRIGGER_REMAINING,
        endlessIncludeDiscovery = false,
    )

    fun normalizedServerUrl(): String = serverUrl.trim().trimEnd('/')

    fun toSoulbeetAuth(): FfiSoulbeetAuth = when (authKind) {
        StoredAuthKind.BEARER -> if (authToken.isNotBlank()) FfiSoulbeetAuth.Bearer(authToken) else FfiSoulbeetAuth.None
        StoredAuthKind.COOKIE -> if (authToken.isNotBlank()) FfiSoulbeetAuth.SessionCookie(authToken) else FfiSoulbeetAuth.None
        StoredAuthKind.NONE -> FfiSoulbeetAuth.None
    }

    fun toQualityProfile(isUnmetered: Boolean = true): FfiAudioQualityProfile =
        parseAudioQualityProfile(qualityProfileKey, isUnmetered)

    fun toFfiClientConfig(context: Context): FfiClientConfig {
        val dbDir = File(context.filesDir, "soulbeet_core").apply { mkdirs() }
        val audioCacheDir = File(context.filesDir, "audio_cache").apply { mkdirs() }
        val coverArtDir = File(context.cacheDir, "cover_art").apply { mkdirs() }
        val basePolicy = defaultCachePolicy()
        val effectivePolicy = basePolicy.copy(
            maxBytes = cacheMaxAudioBytes?.takeIf { it > 0L }?.toULong() ?: basePolicy.maxBytes,
            wifiOnlyAutoCache = wifiOnlyAutoCache,
            autoPinStarred = autoPinStarred,
            autoPinWeeklyRadar = autoPinWeeklyRadar,
            autoPinActiveSeasonal = autoPinActiveSeasonal,
            autoPinDriveMix = autoPinDriveMix,
        )
        return FfiClientConfig(
            dbPath = File(dbDir, CORE_STORE).absolutePath,
            cacheDir = audioCacheDir.absolutePath,
            coverArtDir = coverArtDir.absolutePath,
            soulbeetBaseUrl = normalizedServerUrl().takeIf { it.isNotBlank() },
            soulbeetAuth = toSoulbeetAuth(),
            navidrome = navidrome,
            deviceId = deviceId.ifBlank { UUID.randomUUID().toString() },
            deviceName = deviceName.ifBlank { Build.MODEL.orEmpty().ifBlank { "Android" } },
            platform = FfiDevicePlatform.ANDROID,
            offlineOnly = offlineOnly,
            cachePolicy = effectivePolicy,
        )
    }
}

/**
 * Persistent DataStore-backed preferences for Soulbeet server session, Navidrome bootstrap
 * coordinates, True-Black OLED mode, global Offline Only mode, Android Auto secondary button,
 * audio quality profile, and recent searches.
 */
class AppPreferencesStore internal constructor(
    private val context: Context,
    private val encryptSecret: (String) -> String,
    private val decryptSecret: (String) -> String,
    private val dataStore: DataStore<Preferences> = context.soulbeetDataStore,
) {
    constructor(context: Context) : this(context, SecretCipher::encrypt, SecretCipher::decrypt)

    private val television by lazy { context.isTelevision }

    private fun defaultDeviceName(): String = if (television) tvDeviceName() else phoneDeviceName()

    private fun tvDeviceName(): String =
        Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)
            .orEmpty().trim().take(MAX_DEVICE_NAME_CHARS)
            .ifBlank { context.getString(R.string.android_tv_name) }

    // Older versions saved a localized default. The language can change before the upgrade.
    private val previousTvNames by lazy {
        LocalizedContext.SUPPORTED_LOCALES.map { LocalizedContext.wrap(context, it).getString(R.string.android_tv_name) }
    }

    private fun savedDeviceName(prefs: Preferences): String = prefs[KEY_DEVICE_NAME].orEmpty()
        .takeUnless { television && it.isNotBlank() && it in previousTvNames }.orEmpty()

    // Called on the core's blocking I/O pool at the start of each transfer.
    internal val audioStorage = DeviceAudioStorage(context) {
        runBlocking { dataStore.data.first()[KEY_DOWNLOAD_TREE] }
    }

    val localePreference: Flow<String?> = dataStore.data.map { prefs ->
        prefs[KEY_UI_LOCALE]?.trim()?.takeIf { it.isNotEmpty() }
    }

    val configFlow: Flow<PersistedAppConfig> = dataStore.data.map { prefs ->
        stored(prefs).let { if (prefs[KEY_SIGNING_OUT] == true) it.signedOut() else it }
    }

    // DataStore snapshots are immutable. Reuse the decoded session while the same snapshot
    // is current, without touching the locale mirror or the keystore on every network call.
    @Volatile
    private var decoded: Pair<Preferences, PersistedAppConfig>? = null

    internal suspend fun sessionSnapshot(): PersistedAppConfig {
        val prefs = dataStore.data.first()
        if (prefs[KEY_SIGNING_OUT] == true) return PersistedAppConfig()
        decoded?.let { (previous, config) -> if (previous === prefs) return config }
        return stored(prefs).also { decoded = prefs to it }
    }

    private fun stored(prefs: Preferences): PersistedAppConfig {
        val serverUrl = prefs[KEY_SERVER_URL].orEmpty()
        val authKind = when (prefs[KEY_AUTH_KIND]) {
            "bearer" -> StoredAuthKind.BEARER
            "cookie" -> StoredAuthKind.COOKIE
            else -> StoredAuthKind.NONE
        }
        val authToken = decryptSecret(prefs[KEY_AUTH_TOKEN].orEmpty())
        val naviUrl = prefs[KEY_NAVI_URL].orEmpty()
        val naviUser = prefs[KEY_NAVI_USER].orEmpty()
        val naviSalt = decryptSecret(prefs[KEY_NAVI_SALT].orEmpty())
        val naviToken = decryptSecret(prefs[KEY_NAVI_TOKEN].orEmpty())
        val allowSessionProxyAuth = authKind != StoredAuthKind.NONE &&
            authToken.isNotBlank() &&
            isSoulbeetProxyUrl(naviUrl, serverUrl)
        val naviCreds = if (
            naviUrl.isNotBlank() &&
            naviUser.isNotBlank() &&
            (naviToken.isNotBlank() || allowSessionProxyAuth)
        ) {
            FfiNavidromeCredentials(
                baseUrl = naviUrl,
                username = naviUser,
                subsonicSalt = naviSalt,
                subsonicToken = naviToken,
                apiVersion = prefs[KEY_NAVI_API_VERSION].orEmpty().ifBlank { "1.16.1" },
                clientName = prefs[KEY_NAVI_CLIENT_NAME].orEmpty().ifBlank { "Soulbeet" },
            )
        } else {
            null
        }
        val secondaryAction = when (prefs[KEY_AUTO_SECONDARY_ACTION]) {
            LibrarySecondaryAction.DISLIKE_SKIP.name -> LibrarySecondaryAction.DISLIKE_SKIP
            else -> LibrarySecondaryAction.START_RADIO
        }
        val recentRaw = prefs[KEY_RECENT_SEARCHES].orEmpty()
        val recentList = if (recentRaw.isBlank()) {
            emptyList()
        } else {
            recentRaw.split("\n").map { it.trim() }.filter { it.isNotEmpty() }.take(MAX_RECENT_SEARCHES)
        }

        val mode = ReplayGainMode.fromStorageKey(prefs[KEY_REPLAY_GAIN_MODE])
        val lastEnabled = if (mode == ReplayGainMode.OFF) {
            ReplayGainMode.fromStorageKey(prefs[KEY_LAST_ENABLED_REPLAY_GAIN_MODE])
                .takeUnless { it == ReplayGainMode.OFF } ?: ReplayGainMode.TRACK
        } else mode
        return PersistedAppConfig(
            serverUrl = serverUrl,
            authKind = authKind,
            authToken = authToken,
            renewalToken = prefs[KEY_RENEWAL_TOKEN]?.let(decryptSecret),
            username = prefs[KEY_USERNAME].orEmpty(),
            role = prefs[KEY_USER_ROLE].orEmpty(),
            navidrome = naviCreds,
            deviceId = prefs[KEY_DEVICE_ID].orEmpty(),
            deviceName = savedDeviceName(prefs).ifBlank { defaultDeviceName() },
            oledMode = prefs[KEY_OLED_MODE] ?: false,
            followPlayingDevice = prefs[KEY_FOLLOW_PLAYING_DEVICE] ?: false,
            localePreference = prefs[KEY_UI_LOCALE]?.trim()?.takeIf { it.isNotEmpty() },
            offlineOnly = prefs[KEY_OFFLINE_ONLY] ?: false,
            liveWeatherLocationEnabled = prefs[KEY_LIVE_WEATHER_LOCATION_ENABLED] ?: false,
            librarySecondaryAction = secondaryAction,
            qualityProfileKey = prefs[KEY_QUALITY_PROFILE]
                ?: OfflineSyncWorker.PROFILE_AUTO,
            replayGainMode = mode.storageKey,
            lastEnabledReplayGainMode = lastEnabled.storageKey,
            replayGainPreampDb = ReplayGainCalculator.sanitizePreampDb(
                prefs[KEY_REPLAY_GAIN_PREAMP_DB] ?: 0.0f,
            ),
            endlessEnabled = prefs[KEY_ENDLESS_ENABLED] ?: true,
            endlessFeel = normalizeEndlessFeelKey(prefs[KEY_ENDLESS_FEEL]),
            endlessBatchSize = (prefs[KEY_ENDLESS_BATCH_SIZE] ?: DEFAULT_ENDLESS_BATCH_SIZE)
                .coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE),
            endlessTriggerRemaining = (prefs[KEY_ENDLESS_TRIGGER_REMAINING] ?: DEFAULT_ENDLESS_TRIGGER_REMAINING)
                .coerceIn(MIN_ENDLESS_TRIGGER_REMAINING, MAX_ENDLESS_TRIGGER_REMAINING),
            endlessIncludeDiscovery = prefs[KEY_ENDLESS_INCLUDE_DISCOVERY] ?: false,
            downloadTreeUri = prefs[KEY_DOWNLOAD_TREE],
            cacheMaxAudioBytes = prefs[KEY_CACHE_MAX_AUDIO_BYTES]?.takeIf { it > 0L },
            autoPinDriveMix = prefs[KEY_AUTO_PIN_DRIVE_MIX] ?: !television,
            autoPinStarred = prefs[KEY_AUTO_PIN_STARRED] ?: !television,
            autoPinWeeklyRadar = prefs[KEY_AUTO_PIN_WEEKLY_RADAR] ?: false,
            autoPinActiveSeasonal = prefs[KEY_AUTO_PIN_ACTIVE_SEASONAL] ?: false,
            wifiOnlyAutoCache = prefs[KEY_WIFI_ONLY_AUTO_CACHE] ?: true,
            recentSearches = recentList,
        )
    }

    suspend fun getSnapshot(): PersistedAppConfig {
        val current = configFlow.first()
        writeOledModeSync(current.oledMode)
        syncLocaleMirror()
        if (current.deviceId.isNotBlank()) return current
        val newId = "android-${UUID.randomUUID()}"
        dataStore.edit { prefs ->
            prefs[KEY_DEVICE_ID] = newId
            if (!television && prefs[KEY_DEVICE_NAME].isNullOrBlank()) {
                prefs[KEY_DEVICE_NAME] = current.deviceName
            }
        }
        return current.copy(deviceId = newId)
    }

    suspend fun saveSession(
        serverUrl: String,
        authKind: StoredAuthKind,
        authToken: String,
        username: String,
        navidrome: FfiNavidromeCredentials? = null,
        role: String = "",
    ) {
        val existing = getSnapshot()
        dataStore.edit { prefs ->
            if (prefs[KEY_SIGNING_OUT] == true) forgetSession(prefs)
            if (!existing.isConfigured) prefs.remove(KEY_OFFLINE_ONLY)
            prefs[KEY_SERVER_URL] = serverUrl.trim().trimEnd('/')
            prefs[KEY_USERNAME] = username.trim()
            writeLogin(prefs, authKind, authToken, navidrome, role)
            if (prefs[KEY_DEVICE_ID].isNullOrBlank()) {
                prefs[KEY_DEVICE_ID] = existing.deviceId
            }
            if (!television && prefs[KEY_DEVICE_NAME].isNullOrBlank()) {
                prefs[KEY_DEVICE_NAME] = existing.deviceName
            }
        }
    }

    private fun writeLogin(
        prefs: MutablePreferences,
        authKind: StoredAuthKind,
        authToken: String,
        navidrome: FfiNavidromeCredentials?,
        role: String,
    ) {
        prefs[KEY_AUTH_KIND] = when (authKind) {
            StoredAuthKind.BEARER -> "bearer"
            StoredAuthKind.COOKIE -> "cookie"
            StoredAuthKind.NONE -> "none"
        }
        prefs[KEY_AUTH_TOKEN] = encryptSecret(authToken.trim())
        prefs.remove(KEY_RENEWAL_TOKEN)
        prefs.remove(KEY_PENDING_ENROLLMENT)
        forgetBrowserSignIn(prefs)
        if (role.isNotBlank()) prefs[KEY_USER_ROLE] = role.trim().lowercase(java.util.Locale.ROOT)
        if (navidrome != null) writeNavidrome(prefs, navidrome)
    }

    /** A late answer must never undo a sign-out, a different login, or a switch to offline mode. */
    private suspend fun updateSession(
        expected: PersistedAppConfig,
        next: PersistedAppConfig,
        write: (MutablePreferences) -> Unit,
    ): Boolean {
        if (!expected.isConfigured || !next.isConfigured || expected.offlineOnly || next.offlineOnly ||
            expected.normalizedServerUrl() != next.normalizedServerUrl() || expected.username != next.username
        ) return false
        var saved = false
        dataStore.edit { prefs ->
            if (prefs[KEY_SIGNING_OUT] == true || prefs[KEY_OFFLINE_ONLY] == true ||
                !stored(prefs).sameSession(expected)
            ) return@edit
            write(prefs)
            saved = true
        }
        return saved
    }

    /** Explicit sign-in for the same account can change how it authenticates. */
    suspend fun replaceSession(expected: PersistedAppConfig, next: PersistedAppConfig): Boolean =
        updateSession(expected, next) { prefs ->
            writeLogin(prefs, next.authKind, next.authToken, next.navidrome, next.role)
        }

    /** Persist the proposed secret before sending it so a lost response can be retried after restart. */
    suspend fun pendingEnrollment(expected: PersistedAppConfig): String? {
        if (!expected.renewalToken.isNullOrEmpty()) return null
        var pending: String? = null
        updateSession(expected, expected) { prefs ->
            pending = prefs[KEY_PENDING_ENROLLMENT]?.let(decryptSecret)?.takeIf { it.isNotEmpty() }
                ?: ByteArray(32).also { SecureRandom().nextBytes(it) }
                    .joinToString("") { (it.toInt() and 0xff).toString(16).padStart(2, '0') }
                    .also { prefs[KEY_PENDING_ENROLLMENT] = encryptSecret(it) }
        }
        return pending
    }

    suspend fun renewSession(expected: PersistedAppConfig, renewed: PersistedAppConfig): Boolean {
        val renewal = renewed.renewalToken ?: return false
        if (expected.authKind != renewed.authKind) return false
        return updateSession(expected, renewed) { prefs ->
            prefs[KEY_AUTH_TOKEN] = encryptSecret(renewed.authToken)
            prefs[KEY_RENEWAL_TOKEN] = encryptSecret(renewal)
            prefs.remove(KEY_PENDING_ENROLLMENT)
        }
    }

    suspend fun saveNavidromeCredentials(navidrome: FfiNavidromeCredentials) {
        dataStore.edit { writeNavidrome(it, navidrome) }
    }

    private fun writeNavidrome(prefs: MutablePreferences, navidrome: FfiNavidromeCredentials) {
        prefs[KEY_NAVI_URL] = navidrome.baseUrl
        prefs[KEY_NAVI_USER] = navidrome.username
        prefs[KEY_NAVI_SALT] = encryptSecret(navidrome.subsonicSalt)
        prefs[KEY_NAVI_TOKEN] = encryptSecret(navidrome.subsonicToken)
        prefs[KEY_NAVI_API_VERSION] = navidrome.apiVersion
        prefs[KEY_NAVI_CLIENT_NAME] = navidrome.clientName
    }

    suspend fun setUserRole(role: String) {
        val clean = role.trim().lowercase(java.util.Locale.ROOT)
        if (clean.isEmpty()) return
        dataStore.edit { prefs ->
            prefs[KEY_USER_ROLE] = clean
        }
    }

    /** From here on nobody is signed in. The account stays stored until [clearSession], to end it properly. */
    suspend fun beginSignOut() {
        dataStore.edit { it[KEY_SIGNING_OUT] = true }
    }

    /** Only logout can use the pending proof if the server enrolled before its reply was lost. */
    suspend fun leavingAccount(): PersistedAppConfig? {
        val prefs = dataStore.data.first()
        if (prefs[KEY_SIGNING_OUT] != true) return null
        val account = stored(prefs)
        if (!account.renewalToken.isNullOrEmpty()) return account
        val pending = prefs[KEY_PENDING_ENROLLMENT]?.let(decryptSecret)?.takeIf { it.isNotEmpty() } ?: return account
        return account.copy(renewalToken = pending)
    }

    suspend fun clearSession() {
        dataStore.edit(::forgetSession)
        syncLocaleMirror()
        audioStorage.forgetFolders()
    }

    private fun forgetSession(prefs: MutablePreferences) {
        decoded = null
        prefs.remove(KEY_SIGNING_OUT)
        forgetBrowserSignIn(prefs)
        prefs.remove(KEY_DOWNLOAD_TREE)
        prefs.remove(KEY_AUTH_KIND)
        prefs.remove(KEY_AUTH_TOKEN)
        prefs.remove(KEY_RENEWAL_TOKEN)
        prefs.remove(KEY_PENDING_ENROLLMENT)
        prefs.remove(KEY_USERNAME)
        prefs.remove(KEY_USER_ROLE)
        prefs.remove(KEY_NAVI_URL)
        prefs.remove(KEY_NAVI_USER)
        prefs.remove(KEY_NAVI_SALT)
        prefs.remove(KEY_NAVI_TOKEN)
        prefs.remove(KEY_NAVI_API_VERSION)
        prefs.remove(KEY_NAVI_CLIENT_NAME)
        prefs.remove(KEY_UI_LOCALE)
        prefs.remove(KEY_ENDLESS_ENABLED)
        prefs.remove(KEY_ENDLESS_FEEL)
        prefs.remove(KEY_ENDLESS_BATCH_SIZE)
        prefs.remove(KEY_ENDLESS_TRIGGER_REMAINING)
        prefs.remove(KEY_ENDLESS_INCLUDE_DISCOVERY)
    }

    suspend fun setDeviceName(name: String): String {
        val clean = name.trim().take(MAX_DEVICE_NAME_CHARS)
        val effective = clean.ifBlank { defaultDeviceName() }
        dataStore.edit {
            if (television && clean.isBlank()) it.remove(KEY_DEVICE_NAME) else it[KEY_DEVICE_NAME] = effective
        }
        return effective
    }

    suspend fun setOledMode(enabled: Boolean) {
        dataStore.edit { it[KEY_OLED_MODE] = enabled }
        writeOledModeSync(enabled)
    }

    suspend fun setFollowPlayingDevice(enabled: Boolean) {
        dataStore.edit { it[KEY_FOLLOW_PLAYING_DEVICE] = enabled }
    }

    suspend fun setLocalePreference(tag: String?) {
        val cleanTag = tag?.trim()?.takeIf { it.isNotEmpty() }
        dataStore.edit { prefs ->
            if (cleanTag == null) {
                prefs.remove(KEY_UI_LOCALE)
            } else {
                prefs[KEY_UI_LOCALE] = cleanTag
            }
        }
        syncLocaleMirror()
    }

    // A background snapshot may have read an older locale before a settings change.
    private suspend fun syncLocaleMirror() = localeMirrorMutex.withLock {
        LocalizedContext.writeSavedLocaleTag(context, localePreference.first())
    }

    private fun writeOledModeSync(enabled: Boolean) {
        runCatching {
            val prefs = (context.applicationContext ?: context)
                .getSharedPreferences(UI_SYNC_PREFS_NAME, Context.MODE_PRIVATE)
            if (!prefs.contains(UI_SYNC_KEY_OLED_MODE) ||
                prefs.getBoolean(UI_SYNC_KEY_OLED_MODE, false) != enabled
            ) {
                prefs.edit().putBoolean(UI_SYNC_KEY_OLED_MODE, enabled).apply()
            }
        }
    }

    suspend fun setOfflineOnly(enabled: Boolean) {
        dataStore.edit { it[KEY_OFFLINE_ONLY] = enabled }
    }

    suspend fun setLiveWeatherLocationEnabled(enabled: Boolean) {
        dataStore.edit { it[KEY_LIVE_WEATHER_LOCATION_ENABLED] = enabled }
    }

    suspend fun setLibrarySecondaryAction(action: LibrarySecondaryAction) {
        dataStore.edit { it[KEY_AUTO_SECONDARY_ACTION] = action.name }
    }

    suspend fun setQualityProfile(profileKey: String) {
        dataStore.edit { it[KEY_QUALITY_PROFILE] = profileKey }
    }

    suspend fun setReplayGainMode(modeKey: String) {
        val mode = ReplayGainMode.fromStorageKey(modeKey)
        dataStore.edit { prefs ->
            val previous = ReplayGainMode.fromStorageKey(prefs[KEY_REPLAY_GAIN_MODE])
            if (previous == mode) return@edit
            if (mode == ReplayGainMode.OFF) {
                prefs[KEY_LAST_ENABLED_REPLAY_GAIN_MODE] = previous.storageKey
            }
            prefs[KEY_REPLAY_GAIN_MODE] = mode.storageKey
        }
    }

    suspend fun setReplayGainPreampDb(preampDb: Float) {
        val sanitized = ReplayGainCalculator.sanitizePreampDb(preampDb)
        dataStore.edit { it[KEY_REPLAY_GAIN_PREAMP_DB] = sanitized }
    }

    suspend fun saveEndlessSettings(
        enabled: Boolean,
        feel: String,
        batchSize: Int,
        triggerRemaining: Int,
        includeDiscovery: Boolean,
        isCurrent: () -> Boolean,
    ) {
        dataStore.edit { prefs ->
            if (!isCurrent()) return@edit
            prefs[KEY_ENDLESS_ENABLED] = enabled
            prefs[KEY_ENDLESS_FEEL] = normalizeEndlessFeelKey(feel)
            prefs[KEY_ENDLESS_BATCH_SIZE] = batchSize.coerceIn(MIN_ENDLESS_BATCH_SIZE, MAX_ENDLESS_BATCH_SIZE)
            prefs[KEY_ENDLESS_TRIGGER_REMAINING] = triggerRemaining.coerceIn(
                MIN_ENDLESS_TRIGGER_REMAINING,
                MAX_ENDLESS_TRIGGER_REMAINING,
            )
            prefs[KEY_ENDLESS_INCLUDE_DISCOVERY] = includeDiscovery
        }
    }

    suspend fun setDownloadFolder(tree: Uri?) {
        if (tree != null) audioStorage.retainFolder(tree)
        // Existing downloads may still need the old folder's grant.
        dataStore.edit { prefs ->
            if (tree == null) prefs.remove(KEY_DOWNLOAD_TREE)
            else prefs[KEY_DOWNLOAD_TREE] = tree.toString()
        }
    }

    suspend fun setCacheMaxAudioBytes(maxBytes: Long) {
        if (maxBytes <= 0L) return
        dataStore.edit { it[KEY_CACHE_MAX_AUDIO_BYTES] = maxBytes }
    }

    suspend fun setAutoPinDriveMix(enabled: Boolean) {
        dataStore.edit { it[KEY_AUTO_PIN_DRIVE_MIX] = enabled }
    }

    suspend fun setAutoPinStarred(enabled: Boolean) {
        dataStore.edit { it[KEY_AUTO_PIN_STARRED] = enabled }
    }

    suspend fun setAutoPinWeeklyRadar(enabled: Boolean) {
        dataStore.edit { it[KEY_AUTO_PIN_WEEKLY_RADAR] = enabled }
    }

    suspend fun setAutoPinActiveSeasonal(enabled: Boolean) {
        dataStore.edit { it[KEY_AUTO_PIN_ACTIVE_SEASONAL] = enabled }
    }

    suspend fun setWifiOnlyAutoCache(enabled: Boolean) {
        dataStore.edit { it[KEY_WIFI_ONLY_AUTO_CACHE] = enabled }
    }

    suspend fun savePendingOidcFlow(
        serverUrl: String,
        codeVerifier: String,
        clientState: String,
        createdAtMs: Long,
        recoveryAccount: String? = null,
    ) {
        dataStore.edit { prefs ->
            if (recoveryAccount == null) prefs.remove(KEY_OIDC_RECOVERY)
            else prefs[KEY_OIDC_RECOVERY] = encryptSecret(recoveryAccount)
            prefs[KEY_PENDING_OIDC_SERVER_URL] = serverUrl.trim().trimEnd('/')
            prefs[KEY_PENDING_OIDC_VERIFIER] = encryptSecret(codeVerifier)
            prefs[KEY_PENDING_OIDC_STATE] = encryptSecret(clientState)
            prefs[KEY_PENDING_OIDC_CREATED_AT] = createdAtMs
        }
    }

    suspend fun readPendingOidcFlow(): PendingOidcFlow? {
        val prefs = dataStore.data.first()
        val serverUrl = prefs[KEY_PENDING_OIDC_SERVER_URL].orEmpty()
        val verifier = decryptSecret(prefs[KEY_PENDING_OIDC_VERIFIER].orEmpty())
        val state = decryptSecret(prefs[KEY_PENDING_OIDC_STATE].orEmpty())
        val createdAt = prefs[KEY_PENDING_OIDC_CREATED_AT] ?: 0L
        if (serverUrl.isBlank() || verifier.isBlank() || state.isBlank() || createdAt <= 0L) {
            return null
        }
        return PendingOidcFlow(
            serverUrl = serverUrl,
            codeVerifier = verifier,
            clientState = state,
            createdAtMs = createdAt,
            recoveryAccount = prefs[KEY_OIDC_RECOVERY]?.let(decryptSecret),
        )
    }

    suspend fun clearPendingOidcFlow() {
        dataStore.edit(::forgetBrowserSignIn)
    }

    private fun forgetBrowserSignIn(prefs: MutablePreferences) {
        prefs.remove(KEY_OIDC_RECOVERY)
        prefs.remove(KEY_PENDING_OIDC_SERVER_URL)
        prefs.remove(KEY_PENDING_OIDC_VERIFIER)
        prefs.remove(KEY_PENDING_OIDC_STATE)
        prefs.remove(KEY_PENDING_OIDC_CREATED_AT)
    }

    suspend fun addRecentSearch(query: String) {
        val clean = query.trim().replace("\n", " ")
        if (clean.length < 2) return
        dataStore.edit { prefs ->
            val current = prefs[KEY_RECENT_SEARCHES].orEmpty()
                .split("\n")
                .map { it.trim() }
                .filter { it.isNotEmpty() && !it.equals(clean, ignoreCase = true) }
            val updated = (listOf(clean) + current).take(MAX_RECENT_SEARCHES)
            prefs[KEY_RECENT_SEARCHES] = updated.joinToString("\n")
        }
    }

    suspend fun clearRecentSearches() {
        dataStore.edit { it.remove(KEY_RECENT_SEARCHES) }
    }

    companion object {
        private val localeMirrorMutex = Mutex()
        private const val MAX_RECENT_SEARCHES = 8
        private const val MAX_DEVICE_NAME_CHARS = 128
        private const val UI_SYNC_PREFS_NAME = "soulbeet_ui_sync"
        private const val UI_SYNC_KEY_OLED_MODE = "oled_mode"

        fun readOledModeSync(context: Context): Boolean =
            runCatching {
                (context.applicationContext ?: context)
                    .getSharedPreferences(UI_SYNC_PREFS_NAME, Context.MODE_PRIVATE)
                    .getBoolean(UI_SYNC_KEY_OLED_MODE, false)
            }.getOrDefault(false)

        private val KEY_SERVER_URL = stringPreferencesKey("server_url")
        private val KEY_SIGNING_OUT = booleanPreferencesKey("signing_out")
        private val KEY_AUTH_KIND = stringPreferencesKey("auth_kind")
        private val KEY_AUTH_TOKEN = stringPreferencesKey("auth_token")
        private val KEY_RENEWAL_TOKEN = stringPreferencesKey("renewal_token")
        private val KEY_PENDING_ENROLLMENT = stringPreferencesKey("pending_enrollment")
        private val KEY_USERNAME = stringPreferencesKey("username")
        private val KEY_USER_ROLE = stringPreferencesKey("user_role")
        private val KEY_NAVI_URL = stringPreferencesKey("navidrome_url")
        private val KEY_NAVI_USER = stringPreferencesKey("navidrome_user")
        private val KEY_NAVI_SALT = stringPreferencesKey("navidrome_salt")
        private val KEY_NAVI_TOKEN = stringPreferencesKey("navidrome_token")
        private val KEY_NAVI_API_VERSION = stringPreferencesKey("navidrome_api_version")
        private val KEY_NAVI_CLIENT_NAME = stringPreferencesKey("navidrome_client_name")
        private val KEY_DEVICE_ID = stringPreferencesKey("device_id")
        private val KEY_DEVICE_NAME = stringPreferencesKey("device_name")
        private val KEY_OLED_MODE = booleanPreferencesKey("oled_mode")
        private val KEY_FOLLOW_PLAYING_DEVICE = booleanPreferencesKey("follow_playing_device")
        private val KEY_UI_LOCALE = stringPreferencesKey("ui_locale")
        private val KEY_OFFLINE_ONLY = booleanPreferencesKey("offline_only")
        private val KEY_LIVE_WEATHER_LOCATION_ENABLED = booleanPreferencesKey("live_weather_location_enabled")
        private val KEY_AUTO_SECONDARY_ACTION = stringPreferencesKey("auto_secondary_action")
        private val KEY_QUALITY_PROFILE = stringPreferencesKey("quality_profile")
        private val KEY_REPLAY_GAIN_MODE = stringPreferencesKey("replay_gain_mode")
        private val KEY_LAST_ENABLED_REPLAY_GAIN_MODE = stringPreferencesKey("last_enabled_replay_gain_mode")
        private val KEY_REPLAY_GAIN_PREAMP_DB = floatPreferencesKey("replay_gain_preamp_db")
        private val KEY_ENDLESS_ENABLED = booleanPreferencesKey("endless_enabled")
        private val KEY_ENDLESS_FEEL = stringPreferencesKey("endless_feel")
        private val KEY_ENDLESS_BATCH_SIZE = intPreferencesKey("endless_batch_size")
        private val KEY_ENDLESS_TRIGGER_REMAINING = intPreferencesKey("endless_trigger_remaining")
        private val KEY_ENDLESS_INCLUDE_DISCOVERY = booleanPreferencesKey("endless_include_discovery")
        private val KEY_DOWNLOAD_TREE = stringPreferencesKey("download_tree")
        private val KEY_CACHE_MAX_AUDIO_BYTES = longPreferencesKey("cache_max_audio_bytes")
        private val KEY_AUTO_PIN_DRIVE_MIX = booleanPreferencesKey("auto_pin_drive_mix")
        private val KEY_AUTO_PIN_STARRED = booleanPreferencesKey("auto_pin_starred")
        private val KEY_AUTO_PIN_WEEKLY_RADAR = booleanPreferencesKey("auto_pin_weekly_radar")
        private val KEY_AUTO_PIN_ACTIVE_SEASONAL = booleanPreferencesKey("auto_pin_active_seasonal")
        private val KEY_WIFI_ONLY_AUTO_CACHE = booleanPreferencesKey("wifi_only_auto_cache")
        private val KEY_OIDC_RECOVERY = stringPreferencesKey("oidc_recovery_account")
        private val KEY_PENDING_OIDC_SERVER_URL = stringPreferencesKey("pending_oidc_server_url")
        private val KEY_PENDING_OIDC_VERIFIER = stringPreferencesKey("pending_oidc_verifier")
        private val KEY_PENDING_OIDC_STATE = stringPreferencesKey("pending_oidc_state")
        private val KEY_PENDING_OIDC_CREATED_AT = longPreferencesKey("pending_oidc_created_at")
        private val KEY_RECENT_SEARCHES = stringPreferencesKey("recent_searches")

        // Existing stores treated absent switches as enabled. Record both before the first device ID write.
        internal val autoDownloadMigration = object : DataMigration<Preferences> {
            override suspend fun shouldMigrate(currentData: Preferences): Boolean =
                currentData[KEY_AUTO_PIN_WEEKLY_RADAR] == null || currentData[KEY_AUTO_PIN_ACTIVE_SEASONAL] == null

            override suspend fun migrate(currentData: Preferences): Preferences {
                val oldDefault = currentData.asMap().isNotEmpty()
                return currentData.toMutablePreferences().apply {
                    this[KEY_AUTO_PIN_WEEKLY_RADAR] = currentData[KEY_AUTO_PIN_WEEKLY_RADAR] ?: oldDefault
                    this[KEY_AUTO_PIN_ACTIVE_SEASONAL] = currentData[KEY_AUTO_PIN_ACTIVE_SEASONAL] ?: oldDefault
                }
            }

            override suspend fun cleanUp() = Unit
        }

        private fun phoneDeviceName(): String {
            val brand = Build.MANUFACTURER.orEmpty().trim()
            val model = Build.MODEL.orEmpty().trim()
            return when {
                model.isBlank() -> "Android Phone"
                brand.isNotBlank() && !model.startsWith(brand, ignoreCase = true) -> "$brand $model"
                else -> model
            }
        }
    }
}

data class PendingOidcFlow(
    val serverUrl: String,
    val codeVerifier: String,
    val clientState: String,
    val createdAtMs: Long,
    val recoveryAccount: String? = null,
)

fun parseAudioQualityProfile(
    raw: String?,
    isUnmetered: Boolean = true,
): FfiAudioQualityProfile = resolveEffectiveAudioQuality(raw, isUnmetered)
