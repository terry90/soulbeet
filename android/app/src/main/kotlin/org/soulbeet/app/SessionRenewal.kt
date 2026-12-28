package org.soulbeet.app

import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.HttpRefusal
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.core.FfiCatalogMiss
import org.soulbeet.core.FfiCatalogWhy
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SessionSignInRequired

/** Renewal failed before the requested operation could run. */
internal class SessionRenewalUnavailable(cause: Throwable? = null) : IOException("Session renewal unavailable", cause)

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
    private data class FailedAttempt(val session: PersistedAppConfig, val retryAt: Long)
    @Volatile
    private var lastFailure: FailedAttempt? = null
    private val refused = MutableStateFlow<PersistedAppConfig?>(null)
    val rejected = refused.asStateFlow()

    fun needsSignIn(config: PersistedAppConfig) = refused.value?.sameSession(config) == true

    private fun reset() {
        lastFailure = null
        refused.value = null
    }

    suspend fun forget() = mutex.withLock { reset() }

    /** A pairing code may have been created with a token renewed after the sheet opened. */
    suspend fun departing(request: PersistedAppConfig): PersistedAppConfig? {
        if (!signingOut()) return null
        val saved = store.sessionSnapshot().takeIf { it.isConfigured } ?: store.leavingAccount()
        return saved?.takeIf { it.isConfigured && it.account == request.account }
    }

    /** A late answer must never sign out the listener who replaced this session. */
    private suspend fun reject(saved: PersistedAppConfig): Nothing {
        if (!signingOut() && store.sessionSnapshot().sameSession(saved)) {
            refused.value = saved
            throw SessionSignInRequired()
        }
        throw IOException("Session changed")
    }

    /** An outage can delay renewal while access is still valid. Never send a known expired token. */
    suspend fun current(
        request: PersistedAppConfig,
        rejected: Boolean = false,
        manual: Boolean = false,
    ): PersistedAppConfig? {
        // A pull may retry a previous outage immediately, but joins a renewal already in flight.
        val retry = if (manual) lastFailure else null
        return mutex.withLock { resolve(request, rejected, retry) }
    }

    private suspend fun resolve(
        request: PersistedAppConfig,
        rejected: Boolean,
        retry: FailedAttempt?,
    ): PersistedAppConfig? {
        if (!request.isConfigured || request.offlineOnly || signingOut()) return null
        val saved = store.sessionSnapshot()
        if (!saved.isConfigured || saved.offlineOnly || saved.account != request.account) return null
        if (needsSignIn(saved)) throw SessionSignInRequired()
        val denied = rejected && saved.sameSession(request)
        val expires = saved.sessionExpiresAtSeconds()
        if (expires == null) {
            if (denied) reject(saved)
            return saved
        }
        val time = now()
        if (!denied && saved.renewalToken != null && expires > time + WEEK) return saved
        val required = denied || expires <= time
        val previous = lastFailure
        if (previous != null && previous !== retry && previous.session.sameSession(saved) && time < previous.retryAt) {
            if (required) throw SessionRenewalUnavailable()
            return saved
        }
        val core = client() ?: return if (required) null else saved
        if (core.isOfflineOnly() || signingOut()) return null
        // Keep the same enrollment proof across interruptions, including a lost response.
        val enrollment = if (!saved.renewalToken.isNullOrEmpty()) null else store.pendingEnrollment(saved) ?: return null
        if (client() !== core || core.isOfflineOnly() || signingOut()) return null
        val next = api.renewSession(saved, enrollment).getOrElse { failure ->
            if (failure is CancellationException) throw failure
            if (client() !== core || core.isOfflineOnly() || signingOut()) return null
            // A valid key pasted from another device may be unable to enroll a second time.
            if ((failure as? HttpRefusal)?.status == 401 && (required || api.sessionRejected(saved))) {
                reject(saved)
            }
            lastFailure = FailedAttempt(saved, time + 60)
            if (required) throw SessionRenewalUnavailable(failure)
            return saved
        }
        return withContext(NonCancellable) {
            if (!install(core, saved, next) { store.renewSession(saved, next) }) return@withContext null
            next
        }
    }

    private fun Exception.unauthorized() = when (this) {
        is HttpRefusal -> status == 401
        is FfiException.ServerHttp -> status.toInt() == 401
        is FfiCatalogMiss.Missed -> end.why == FfiCatalogWhy.SIGNED_OUT
        else -> false
    }

    /** Retry one read after rotation. A refused write can renew access for the next operation only. */
    suspend fun <T> authenticated(
        config: PersistedAppConfig,
        retry: Boolean,
        send: suspend (PersistedAppConfig) -> T,
    ): T = execute(config, retry, mixed = false, send)

    private suspend fun <T> execute(
        config: PersistedAppConfig,
        retry: Boolean,
        mixed: Boolean,
        send: suspend (PersistedAppConfig) -> T,
    ): T {
        val active = current(config) ?: throw IOException("Session changed")
        // Persisting a rotation must finish even when its caller left. The request must not start.
        currentCoroutineContext().ensureActive()
        val renewed = try {
            return send(active)
        } catch (failure: Exception) {
            if (!failure.unauthorized() || (mixed && !api.sessionRejected(active))) throw failure
            if (active.authToken != config.authToken) {
                // Already renewed for this request. A second rotation would just create a loop.
                mutex.withLock { reject(active) }
            }
            val next = current(active, rejected = true)
            if (!retry || next == null || next.authToken == active.authToken) throw failure
            next
        }
        currentCoroutineContext().ensureActive()
        try {
            return send(renewed)
        } catch (failure: Exception) {
            if (failure.unauthorized() && (!mixed || api.sessionRejected(renewed))) {
                mutex.withLock {
                    if (!signingOut() && store.sessionSnapshot().sameSession(renewed)) refused.value = renewed
                }
            }
            throw failure
        }
    }

    private fun checkCore(core: CoreClient) {
        if (client() !== core || signingOut()) throw IOException("Session changed")
    }

    suspend fun prepareCore(core: CoreClient, request: PersistedAppConfig? = null, manual: Boolean = false) {
        checkCore(core)
        val config = request ?: store.sessionSnapshot()
        if (config.isConfigured && current(config, manual = manual) == null) throw IOException("Session changed")
        checkCore(core)
    }

    suspend fun <T> withCore(
        core: CoreClient,
        retry: Boolean = false,
        mixed: Boolean = false,
        send: suspend () -> T,
    ): T {
        checkCore(core)
        val config = store.sessionSnapshot()
        // The first bootstrap verifies login credentials before they are saved.
        if (!config.isConfigured) return send()
        return execute(config, retry, mixed) {
            checkCore(core)
            send()
        }
    }

    /** The native core only returns these headers for this account's exact built-in proxy stream. */
    suspend fun recoverPlaybackSession(core: CoreClient, url: String, rejected: List<FfiHttpHeader>): Boolean {
        if (rejected.isEmpty() || core !== client() || core.isOfflineOnly() || signingOut()) return false
        val saved = store.sessionSnapshot()
        if (!saved.isConfigured || saved.offlineOnly || needsSignIn(saved)) return false
        if (core.playbackSessionHeaders(url) != rejected || !api.sessionRejected(saved)) return false
        val next = current(saved, rejected = true) ?: return false
        return next.authToken != saved.authToken && core === client() && !core.isOfflineOnly() && !signingOut()
    }

    /** The native password request also changes the running client's access cookie. */
    suspend fun changePassword(core: CoreClient, currentPassword: String, newPassword: String): PersistedAppConfig? {
        checkCore(core)
        val active = current(store.sessionSnapshot()) ?: return null
        return mutex.withLock {
            val saved = store.sessionSnapshot()
            checkCore(core)
            check(!saved.offlineOnly && saved.sameSession(active) && !needsSignIn(saved))
            val token = core.changePassword(currentPassword, newPassword)?.takeIf { it.isNotBlank() } ?: return null
            val next = saved.copy(authKind = StoredAuthKind.COOKIE, authToken = token, renewalToken = null)
            withContext(NonCancellable) {
                check(!signingOut() && client() === core && store.replaceSession(saved, next))
                reset()
            }
            next
        }
    }

    /** A new login for the same listener leaves the open library, downloads and playback intact. */
    suspend fun replace(expected: PersistedAppConfig, next: PersistedAppConfig): Boolean = mutex.withLock {
        val core = client() ?: return false
        if (expected.account != next.account || !store.sessionSnapshot().sameSession(expected)) return false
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
            if (committed) reset()
            return committed
        } finally {
            if (!committed && client() === core && !signingOut()) core.renewSoulbeetAuth(after, before)
        }
    }

    /** Background maintenance is best effort. A failed write must never block local playback. */
    suspend fun maintain() {
        try {
            current(store.sessionSnapshot())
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
