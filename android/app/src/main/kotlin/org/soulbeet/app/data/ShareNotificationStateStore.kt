package org.soulbeet.app.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.MutablePreferences
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.booleanPreferencesKey
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.longPreferencesKey
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import org.json.JSONArray
import org.json.JSONObject

private val Context.shareNotificationDataStore: DataStore<Preferences> by preferencesDataStore(
    name = ShareNotificationStateStore.DATASTORE_NAME,
)

data class PendingShareDeepLink(
    val batchId: String,
    val notificationId: String?,
    val expiresAtMs: Long,
)

data class CachedShareNotificationPayload(
    val batchId: String,
    val title: String,
    val body: String,
    val senderUsername: String,
    val leadSongId: String? = null,
    val leadTitle: String? = null,
    val leadArtist: String? = null,
    val leadAlbum: String? = null,
)

data class ShareNotificationState(
    val accountScopeKey: String = "",
    val baselineInitialized: Boolean = false,
    val lastNotifiedCreatedAtEpochSec: Long = 0L,
    val notifiedEntries: Map<String, String> = emptyMap(),
    val notificationsEnabled: Boolean = true,
    val lastAlertTimestampMs: Long = 0L,
    val pendingDeepLink: PendingShareDeepLink? = null,
    val cachedPayloads: Map<String, CachedShareNotificationPayload> = emptyMap(),
)

/**
 * Dedicated Preferences DataStore for share-notification deduplication, baseline tracking,
 * mute settings, burst dampening, OIDC-resilient pending deep links, and offline fallback
 * payload summaries.
 *
 * Kept strictly separate from [AppPreferencesStore] so background WorkManager polls and
 * notification receipts never wake `AppPreferencesStore.configFlow` collectors.
 */
class ShareNotificationStateStore internal constructor(
    private val dataStore: DataStore<Preferences>,
    private val clockMs: () -> Long = System::currentTimeMillis,
) {
    constructor(context: Context) : this(
        dataStore = (context.applicationContext ?: context).shareNotificationDataStore,
        clockMs = System::currentTimeMillis,
    )

    val stateFlow: Flow<ShareNotificationState> = dataStore.data.map { prefs ->
        decodeState(prefs)
    }

    val notificationsEnabledFlow: Flow<Boolean> = dataStore.data.map { prefs ->
        prefs[KEY_NOTIFICATIONS_ENABLED] ?: true
    }

    suspend fun getSnapshot(): ShareNotificationState = stateFlow.first()

    suspend fun isNotificationsEnabled(): Boolean = notificationsEnabledFlow.first()

    suspend fun setNotificationsEnabled(enabled: Boolean) {
        dataStore.edit { prefs ->
            prefs[KEY_NOTIFICATIONS_ENABLED] = enabled
        }
    }

    /**
     * Ensures stored per-account notification state belongs to `(serverUrl, username)`.
     *
     * When the account scope changes, per-account deduplication, baseline, burst timestamp, and
     * cached payloads are reset automatically. When transitioning from a blank (signed-out) scope
     * to a signed-in account, any saved [PendingShareDeepLink] is preserved so deep links tapped
     * before OIDC/login complete smoothly; when switching directly between two different accounts,
     * the previous account's pending deep link is cleared.
     *
     * @return `true` if the account scope changed and per-account state was reset.
     */
    suspend fun ensureAccountScope(serverUrl: String, username: String): Boolean {
        val targetScope = scopeKey(serverUrl, username)
        var resetPerformed = false
        dataStore.edit { prefs ->
            val currentScope = prefs[KEY_ACCOUNT_SCOPE].orEmpty()
            if (currentScope != targetScope) {
                resetPerAccountFields(
                    prefs = prefs,
                    clearPendingDeepLink = currentScope.isNotBlank(),
                )
                prefs[KEY_ACCOUNT_SCOPE] = targetScope
                resetPerformed = true
            }
        }
        return resetPerformed
    }

    /**
     * Seeds the initial baseline silently (without alerting) and marks `baselineInitialized = true`.
     */
    suspend fun markBaselineInitialized(
        entries: Map<String, String> = emptyMap(),
        lastCreatedAtEpochSec: Long = 0L,
    ) {
        dataStore.edit { prefs ->
            prefs[KEY_BASELINE_INITIALIZED] = true
            if (entries.isNotEmpty()) {
                val merged = decodeNotifiedEntries(prefs[KEY_NOTIFIED_ENTRIES])
                for ((notifId, batchId) in entries) {
                    val cleanId = notifId.trim()
                    val cleanBatch = batchId.trim()
                    if (cleanId.isNotEmpty() && cleanBatch.isNotEmpty()) {
                        merged[cleanId] = cleanBatch
                    }
                }
                trimToCap(merged, MAX_NOTIFIED_ENTRIES)
                prefs[KEY_NOTIFIED_ENTRIES] = encodeNotifiedEntries(merged)
            }
            val prevMax = prefs[KEY_LAST_NOTIFIED_CREATED_AT] ?: 0L
            if (lastCreatedAtEpochSec > prevMax) {
                prefs[KEY_LAST_NOTIFIED_CREATED_AT] = lastCreatedAtEpochSec
            }
        }
    }

    /**
     * Atomically checks whether [notificationId] has already been recorded and inserts
     * `notificationId -> batchId` inside a single `dataStore.edit` transaction.
     *
     * @return `true` if [notificationId] was new and recorded; `false` if blank or already seen.
     */
    suspend fun recordIfNew(
        notificationId: String,
        batchId: String,
        createdAtEpochSec: Long = 0L,
    ): Boolean {
        val cleanNotifId = notificationId.trim()
        val cleanBatchId = batchId.trim()
        if (cleanNotifId.isEmpty() || cleanBatchId.isEmpty()) return false

        var inserted = false
        dataStore.edit { prefs ->
            val map = decodeNotifiedEntries(prefs[KEY_NOTIFIED_ENTRIES])
            if (!map.containsKey(cleanNotifId)) {
                map[cleanNotifId] = cleanBatchId
                trimToCap(map, MAX_NOTIFIED_ENTRIES)
                prefs[KEY_NOTIFIED_ENTRIES] = encodeNotifiedEntries(map)
                val prevMax = prefs[KEY_LAST_NOTIFIED_CREATED_AT] ?: 0L
                if (createdAtEpochSec > prevMax) {
                    prefs[KEY_LAST_NOTIFIED_CREATED_AT] = createdAtEpochSec
                }
                inserted = true
            }
        }
        return inserted
    }

    /**
     * Atomically records a batch of `(notificationId, batchId)` pairs inside a single
     * `dataStore.edit` transaction, returning only the pairs that were newly seen.
     */
    suspend fun recordBatchIfNew(
        entries: List<Pair<String, String>>,
        maxCreatedAtEpochSec: Long = 0L,
    ): List<Pair<String, String>> {
        if (entries.isEmpty()) return emptyList()
        val newlyRecorded = ArrayList<Pair<String, String>>()
        dataStore.edit { prefs ->
            val map = decodeNotifiedEntries(prefs[KEY_NOTIFIED_ENTRIES])
            for ((rawNotifId, rawBatchId) in entries) {
                val notifId = rawNotifId.trim()
                val batchId = rawBatchId.trim()
                if (notifId.isEmpty() || batchId.isEmpty()) continue
                if (!map.containsKey(notifId)) {
                    map[notifId] = batchId
                    newlyRecorded.add(notifId to batchId)
                }
            }
            if (newlyRecorded.isNotEmpty()) {
                trimToCap(map, MAX_NOTIFIED_ENTRIES)
                prefs[KEY_NOTIFIED_ENTRIES] = encodeNotifiedEntries(map)
            }
            val prevMax = prefs[KEY_LAST_NOTIFIED_CREATED_AT] ?: 0L
            if (maxCreatedAtEpochSec > prevMax) {
                prefs[KEY_LAST_NOTIFIED_CREATED_AT] = maxCreatedAtEpochSec
            }
        }
        return newlyRecorded
    }

    /**
     * Evaluates 15-second burst dampening atomically:
     * - If another share notification alerted within [burstWindowMs], returns `true` (caller
     *   should post silently).
     * - Otherwise records [nowMs] as `lastAlertTimestampMs` and returns `false` (caller should
     *   alert normally).
     */
    suspend fun shouldSilenceBurstAndRecordAlert(
        nowMs: Long = clockMs(),
        burstWindowMs: Long = DEFAULT_BURST_WINDOW_MS,
    ): Boolean {
        var shouldSilence = false
        dataStore.edit { prefs ->
            val lastAlert = prefs[KEY_LAST_ALERT_TIMESTAMP_MS] ?: 0L
            val elapsed = nowMs - lastAlert
            if (lastAlert > 0L && elapsed in 0L until burstWindowMs) {
                shouldSilence = true
            } else {
                prefs[KEY_LAST_ALERT_TIMESTAMP_MS] = nowMs
                shouldSilence = false
            }
        }
        return shouldSilence
    }

    suspend fun recordAlertTimestamp(nowMs: Long = clockMs()) {
        dataStore.edit { prefs ->
            prefs[KEY_LAST_ALERT_TIMESTAMP_MS] = nowMs
        }
    }

    suspend fun savePendingDeepLink(
        batchId: String,
        notificationId: String?,
        ttlMs: Long = DEFAULT_PENDING_DEEP_LINK_TTL_MS,
        nowMs: Long = clockMs(),
    ) {
        val cleanBatchId = batchId.trim()
        if (cleanBatchId.isEmpty()) return
        val cleanNotifId = notificationId?.trim()?.takeIf { it.isNotEmpty() }
        val expiresAt = nowMs + ttlMs.coerceAtLeast(1_000L)
        dataStore.edit { prefs ->
            prefs[KEY_PENDING_DEEP_LINK_BATCH_ID] = cleanBatchId
            if (cleanNotifId != null) {
                prefs[KEY_PENDING_DEEP_LINK_NOTIF_ID] = cleanNotifId
            } else {
                prefs.remove(KEY_PENDING_DEEP_LINK_NOTIF_ID)
            }
            prefs[KEY_PENDING_DEEP_LINK_EXPIRES_AT] = expiresAt
        }
    }

    suspend fun peekPendingDeepLink(nowMs: Long = clockMs()): PendingShareDeepLink? {
        val pending = decodePendingDeepLink(dataStore.data.first()) ?: return null
        return pending.takeIf { it.expiresAtMs > nowMs }
    }

    /**
     * Atomically reads and clears any saved [PendingShareDeepLink], returning `null` if absent
     * or expired relative to [nowMs].
     */
    suspend fun consumePendingDeepLink(nowMs: Long = clockMs()): PendingShareDeepLink? {
        var result: PendingShareDeepLink? = null
        dataStore.edit { prefs ->
            val pending = decodePendingDeepLink(prefs)
            clearPendingDeepLinkFields(prefs)
            if (pending != null && pending.expiresAtMs > nowMs) {
                result = pending
            }
        }
        return result
    }

    suspend fun clearPendingDeepLink() {
        dataStore.edit { prefs ->
            clearPendingDeepLinkFields(prefs)
        }
    }

    suspend fun cachePayload(payload: CachedShareNotificationPayload) {
        cachePayloads(listOf(payload))
    }

    suspend fun cachePayloads(payloads: List<CachedShareNotificationPayload>) {
        if (payloads.isEmpty()) return
        dataStore.edit { prefs ->
            val map = decodeCachedPayloads(prefs[KEY_CACHED_PAYLOADS])
            for (payload in payloads) {
                val cleanBatchId = payload.batchId.trim()
                if (cleanBatchId.isEmpty()) continue
                // Re-insert so recently updated batches move to the most-recent tail.
                map.remove(cleanBatchId)
                map[cleanBatchId] = payload.copy(batchId = cleanBatchId)
            }
            trimToCap(map, MAX_CACHED_PAYLOADS)
            prefs[KEY_CACHED_PAYLOADS] = encodeCachedPayloads(map)
        }
    }

    suspend fun getCachedPayload(batchId: String): CachedShareNotificationPayload? {
        val cleanBatchId = batchId.trim()
        if (cleanBatchId.isEmpty()) return null
        val prefs = dataStore.data.first()
        return decodeCachedPayloads(prefs[KEY_CACHED_PAYLOADS])[cleanBatchId]
    }

    /**
     * Clears all account-scoped state (dedup map, baseline, pending deep link, burst timestamp,
     * and cached payloads) while preserving the device-level `notificationsEnabled` toggle.
     */
    suspend fun clearForSignOut() {
        dataStore.edit { prefs ->
            prefs.remove(KEY_ACCOUNT_SCOPE)
            resetPerAccountFields(prefs, clearPendingDeepLink = true)
        }
    }

    private fun resetPerAccountFields(
        prefs: MutablePreferences,
        clearPendingDeepLink: Boolean,
    ) {
        prefs.remove(KEY_BASELINE_INITIALIZED)
        prefs.remove(KEY_LAST_NOTIFIED_CREATED_AT)
        prefs.remove(KEY_NOTIFIED_ENTRIES)
        prefs.remove(KEY_LAST_ALERT_TIMESTAMP_MS)
        prefs.remove(KEY_CACHED_PAYLOADS)
        if (clearPendingDeepLink) {
            clearPendingDeepLinkFields(prefs)
        }
    }

    private fun clearPendingDeepLinkFields(prefs: MutablePreferences) {
        prefs.remove(KEY_PENDING_DEEP_LINK_BATCH_ID)
        prefs.remove(KEY_PENDING_DEEP_LINK_NOTIF_ID)
        prefs.remove(KEY_PENDING_DEEP_LINK_EXPIRES_AT)
    }

    private fun decodeState(prefs: Preferences): ShareNotificationState = ShareNotificationState(
        accountScopeKey = prefs[KEY_ACCOUNT_SCOPE].orEmpty(),
        baselineInitialized = prefs[KEY_BASELINE_INITIALIZED] ?: false,
        lastNotifiedCreatedAtEpochSec = prefs[KEY_LAST_NOTIFIED_CREATED_AT] ?: 0L,
        notifiedEntries = decodeNotifiedEntries(prefs[KEY_NOTIFIED_ENTRIES]),
        notificationsEnabled = prefs[KEY_NOTIFICATIONS_ENABLED] ?: true,
        lastAlertTimestampMs = prefs[KEY_LAST_ALERT_TIMESTAMP_MS] ?: 0L,
        pendingDeepLink = decodePendingDeepLink(prefs),
        cachedPayloads = decodeCachedPayloads(prefs[KEY_CACHED_PAYLOADS]),
    )

    private fun decodePendingDeepLink(prefs: Preferences): PendingShareDeepLink? {
        val batchId = prefs[KEY_PENDING_DEEP_LINK_BATCH_ID]?.trim().orEmpty()
        val expiresAt = prefs[KEY_PENDING_DEEP_LINK_EXPIRES_AT] ?: 0L
        if (batchId.isEmpty() || expiresAt <= 0L) return null
        val notifId = prefs[KEY_PENDING_DEEP_LINK_NOTIF_ID]?.trim()?.takeIf { it.isNotEmpty() }
        return PendingShareDeepLink(
            batchId = batchId,
            notificationId = notifId,
            expiresAtMs = expiresAt,
        )
    }

    companion object {
        const val DATASTORE_NAME: String = "soulbeet_notifications_state"
        const val MAX_NOTIFIED_ENTRIES: Int = 200
        const val MAX_CACHED_PAYLOADS: Int = 50
        const val DEFAULT_BURST_WINDOW_MS: Long = 15_000L
        const val DEFAULT_PENDING_DEEP_LINK_TTL_MS: Long = 15 * 60 * 1_000L

        fun scopeKey(serverUrl: String, username: String): String {
            val cleanServer = serverUrl.trim().trimEnd('/')
            val cleanUser = username.trim()
            return "$cleanServer|$cleanUser"
        }

        private val KEY_ACCOUNT_SCOPE = stringPreferencesKey("account_scope_key")
        private val KEY_BASELINE_INITIALIZED = booleanPreferencesKey("baseline_initialized")
        private val KEY_LAST_NOTIFIED_CREATED_AT = longPreferencesKey("last_notified_created_at_epoch_sec")
        private val KEY_NOTIFIED_ENTRIES = stringPreferencesKey("notified_entries_json")
        private val KEY_NOTIFICATIONS_ENABLED = booleanPreferencesKey("notifications_enabled")
        private val KEY_LAST_ALERT_TIMESTAMP_MS = longPreferencesKey("last_alert_timestamp_ms")
        private val KEY_PENDING_DEEP_LINK_BATCH_ID = stringPreferencesKey("pending_deep_link_batch_id")
        private val KEY_PENDING_DEEP_LINK_NOTIF_ID = stringPreferencesKey("pending_deep_link_notif_id")
        private val KEY_PENDING_DEEP_LINK_EXPIRES_AT = longPreferencesKey("pending_deep_link_expires_at_ms")
        private val KEY_CACHED_PAYLOADS = stringPreferencesKey("cached_payloads_json")

        private fun <K, V> trimToCap(map: LinkedHashMap<K, V>, maxEntries: Int) {
            while (map.size > maxEntries) {
                val iterator = map.entries.iterator()
                if (!iterator.hasNext()) break
                iterator.next()
                iterator.remove()
            }
        }

        private fun decodeNotifiedEntries(raw: String?): LinkedHashMap<String, String> {
            val out = LinkedHashMap<String, String>()
            if (raw.isNullOrBlank()) return out
            runCatching {
                val arr = JSONArray(raw)
                for (i in 0 until arr.length()) {
                    val obj = arr.optJSONObject(i) ?: continue
                    val id = obj.optString("id", "").trim()
                    val batchId = obj.optString("batch_id", "").trim()
                    if (id.isNotEmpty() && batchId.isNotEmpty()) {
                        out[id] = batchId
                    }
                }
            }
            trimToCap(out, MAX_NOTIFIED_ENTRIES)
            return out
        }

        private fun encodeNotifiedEntries(entries: Map<String, String>): String {
            val arr = JSONArray()
            for ((id, batchId) in entries) {
                arr.put(
                    JSONObject()
                        .put("id", id)
                        .put("batch_id", batchId),
                )
            }
            return arr.toString()
        }

        private fun decodeCachedPayloads(raw: String?): LinkedHashMap<String, CachedShareNotificationPayload> {
            val out = LinkedHashMap<String, CachedShareNotificationPayload>()
            if (raw.isNullOrBlank()) return out
            runCatching {
                val arr = JSONArray(raw)
                for (i in 0 until arr.length()) {
                    val obj = arr.optJSONObject(i) ?: continue
                    val batchId = obj.optString("batch_id", "").trim()
                    if (batchId.isEmpty()) continue
                    out[batchId] = CachedShareNotificationPayload(
                        batchId = batchId,
                        title = obj.optString("title", ""),
                        body = obj.optString("body", ""),
                        senderUsername = obj.optString("sender_username", ""),
                        leadSongId = obj.optStringOrNull("lead_song_id"),
                        leadTitle = obj.optStringOrNull("lead_title"),
                        leadArtist = obj.optStringOrNull("lead_artist"),
                        leadAlbum = obj.optStringOrNull("lead_album"),
                    )
                }
            }
            trimToCap(out, MAX_CACHED_PAYLOADS)
            return out
        }

        private fun encodeCachedPayloads(payloads: Map<String, CachedShareNotificationPayload>): String {
            val arr = JSONArray()
            for (payload in payloads.values) {
                arr.put(
                    JSONObject()
                        .put("batch_id", payload.batchId)
                        .put("title", payload.title)
                        .put("body", payload.body)
                        .put("sender_username", payload.senderUsername)
                        .put("lead_song_id", payload.leadSongId ?: JSONObject.NULL)
                        .put("lead_title", payload.leadTitle ?: JSONObject.NULL)
                        .put("lead_artist", payload.leadArtist ?: JSONObject.NULL)
                        .put("lead_album", payload.leadAlbum ?: JSONObject.NULL),
                )
            }
            return arr.toString()
        }

        private fun JSONObject.optStringOrNull(key: String): String? {
            if (!has(key) || isNull(key)) return null
            return optString(key, "").trim().takeIf { it.isNotEmpty() }
        }
    }
}
