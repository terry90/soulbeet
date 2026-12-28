package org.soulbeet.app

import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.HttpRefusal
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.corebindings.CoreClient

/**
 * One renewal at a time across startup, the foreground, workers and the player. The server
 * decides whether the credential is valid. Its timestamp only tells us when to ask.
 */
internal class SessionRenewal(
    private val store: AppPreferencesStore,
    private val api: SoulbeetApiClient,
    private val client: () -> CoreClient?,
    private val signingOut: () -> Boolean,
    private val now: () -> Long = { System.currentTimeMillis() / 1000 },
) {
    private val mutex = Mutex()
    private var lastAttempt: PersistedAppConfig? = null
    private var retryAt = 0L
    private var refused = false

    /** Leave the current credential usable during outages. Never send a request for a departed account. */
    suspend fun current(request: PersistedAppConfig, rejected: Boolean = false): PersistedAppConfig? =
        mutex.withLock {
            if (!request.isConfigured || request.offlineOnly || signingOut()) return null
            val saved = store.getSnapshot()
            if (!saved.isConfigured || saved.offlineOnly || saved.account != request.account) return null
            if (!saved.sameSession(request)) return saved
            val expires = saved.sessionExpiresAtSeconds() ?: return saved
            val time = now()
            val canRecover = !saved.renewalToken.isNullOrEmpty()
            if (rejected && !canRecover) return saved
            if (!rejected && saved.renewalToken != null && expires > time + WEEK) return saved
            if (lastAttempt?.sameSession(saved) == true && time < retryAt) {
                if (rejected && !refused) throw IOException("Session renewal unavailable")
                return saved
            }
            val core = client() ?: return saved
            if (core.isOfflineOnly() || signingOut()) return null
            // Keep the same enrollment proof across interruptions, including a lost response.
            val enrollment = if (canRecover) null else store.pendingEnrollment(saved) ?: return null
            if (client() !== core || core.isOfflineOnly() || signingOut()) return null
            lastAttempt = saved
            retryAt = time + 60
            refused = false
            val next = api.renewSession(saved, enrollment).getOrElse { failure ->
                refused = (failure as? HttpRefusal)?.status == 401
                if (rejected && !refused) throw IOException("Session renewal unavailable")
                return saved
            }
            withContext(NonCancellable) {
                if (!install(core, saved, next) { store.renewSession(saved, next) }) return@withContext null
                lastAttempt = null
                next
            }
        }

    /** The native password request also changes the running client's access cookie. */
    suspend fun changePassword(core: CoreClient, currentPassword: String, newPassword: String): PersistedAppConfig? =
        mutex.withLock {
            val saved = store.getSnapshot()
            check(!signingOut() && client() === core && saved.isConfigured && !saved.offlineOnly)
            val token = core.changePassword(currentPassword, newPassword)?.takeIf { it.isNotBlank() } ?: return null
            val next = saved.copy(authKind = StoredAuthKind.COOKIE, authToken = token, renewalToken = null)
            withContext(NonCancellable) {
                check(!signingOut() && client() === core && store.replaceSession(saved, next))
            }
            next
        }

    /** A new login for the same listener leaves the open library, downloads and playback intact. */
    suspend fun replace(expected: PersistedAppConfig, next: PersistedAppConfig): Boolean = mutex.withLock {
        val core = client() ?: return false
        if (expected.account != next.account || !store.getSnapshot().sameSession(expected)) return false
        withContext(NonCancellable) {
            install(core, expected, next) { store.replaceSession(expected, next) }
        }
    }

    private suspend fun install(
        core: CoreClient,
        old: PersistedAppConfig,
        next: PersistedAppConfig,
        save: suspend () -> Boolean,
    ): Boolean {
        if (client() !== core || core.isOfflineOnly() || signingOut()) return false
        val before = old.toSoulbeetAuth()
        val after = next.toSoulbeetAuth()
        if (!core.renewSoulbeetAuth(before, after)) return false
        var committed = false
        try {
            committed = client() === core && !signingOut() && save()
            return committed
        } finally {
            if (!committed && client() === core && !signingOut()) core.renewSoulbeetAuth(after, before)
        }
    }

    /** Background maintenance is best effort. A failed write must never block local playback. */
    suspend fun maintain() {
        try {
            current(store.getSnapshot())
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            // The next foreground event, sync or online request can try again.
        }
    }

    private companion object {
        const val WEEK = 7 * 86_400L
    }
}
