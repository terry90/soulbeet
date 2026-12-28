package org.soulbeet.corebindings

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.core.CoreEventListener
import org.soulbeet.core.FfiClientConfig
import org.soulbeet.core.FfiDownloadRefusal
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.LibraryImportsListener
import org.soulbeet.core.SharedAudioStorage
import org.soulbeet.core.SoulbeetCoreHandle
import org.soulbeet.core.SoulbeetCoreHandleInterface
import org.soulbeet.core.TransferEventListener
import org.soulbeet.core.downloadRefusal
import org.soulbeet.core.keyedAlbum

/**
 * Idiomatic Kotlin facade over UniFFI's [SoulbeetCoreHandleInterface].
 *
 * Production Android code uses [UniFFiCoreClient] backed by the real Rust [SoulbeetCoreHandle];
 * JVM unit tests in `:android-media` and `:app` can supply a lightweight fake implementing
 * [CoreClient] without loading native `.so` libraries.
 */
interface CoreClient : SoulbeetCoreHandleInterface, AutoCloseable {
    /** [album] with the keys the core finds it by, for one that was put together outside the core. */
    fun keyed(album: FfiOnlineAlbumMatch): FfiOnlineAlbumMatch = album

    /** Why the server does not get a song, from the [body] of its answer. Null when it does not say. */
    fun refusal(body: String): FfiDownloadRefusal? = null
}

/**
 * Production [CoreClient] backed by a live Rust [SoulbeetCoreHandle].
 */
class UniFFiCoreClient(
    val handle: SoulbeetCoreHandle,
) : CoreClient, SoulbeetCoreHandleInterface by handle {
    override fun keyed(album: FfiOnlineAlbumMatch) = keyedAlbum(album)

    override fun refusal(body: String) = downloadRefusal(body)

    // Asked in passing, also by those who still hold the library of an account that signed out.
    // It throws once it is closed.
    override fun isOfflineOnly() = runCatching { handle.isOfflineOnly() }.getOrDefault(true)

    override fun setOfflineOnly(offlineOnly: Boolean) = quietly { handle.setOfflineOnly(offlineOnly) }

    override fun getActiveLocale() = runCatching { handle.getActiveLocale() }.getOrDefault("en")

    override fun setActiveLocale(bcp47: String) = quietly { handle.setActiveLocale(bcp47) }

    override fun getLocalePreference() = runCatching { handle.getLocalePreference() }.getOrNull()

    override fun oneStarDeletion() = runCatching { handle.oneStarDeletion() }.getOrNull()

    override fun setEventListener(listener: CoreEventListener) = quietly { handle.setEventListener(listener) }

    override fun setTransferListener(listener: TransferEventListener) = quietly { handle.setTransferListener(listener) }

    override fun setLibraryImportsListener(listener: LibraryImportsListener?) =
        quietly { handle.setLibraryImportsListener(listener) }

    private fun quietly(act: () -> Unit) {
        runCatching(act)
    }

    override fun close() {
        handle.close()
    }
}

/**
 * Process-wide holder for the shared [CoreClient] instance so `SoulbeetMediaLibraryService`,
 * `CoverArtContentProvider`, `OfflineSyncWorker`, and the Jetpack Compose `:app` UI all share
 * one single SQLite pool, offline cache, and Connect WebSocket handle.
 *
 * Supports cold-start synchronization via [registerInitializer] and [awaitOrNull] so headless
 * Android Auto or WorkManager wakeups cleanly await `Application.onCreate` initialization instead
 * of failing on a transient `null`.
 */
object SoulbeetCoreProvider {
    private val lock = Any()
    private val initMutex = Mutex()

    private val currentClient = MutableStateFlow<CoreClient?>(null)
    val clients: StateFlow<CoreClient?> = currentClient.asStateFlow()

    private var instance: CoreClient?
        get() = currentClient.value
        set(value) { currentClient.value = value }

    @Volatile
    private var initializer: (suspend () -> CoreClient?)? = null

    @Volatile
    private var explicitlyUnconfigured: Boolean = false

    @Volatile
    private var readyDeferred: CompletableDeferred<CoreClient?> = CompletableDeferred()

    /**
     * Returns the initialized [CoreClient], or `null` if the host app has not opened it yet.
     */
    fun getOrNull(): CoreClient? = instance

    /**
     * Returns `true` if the host app explicitly declared that no user/server credentials are
     * configured (e.g., logged out), distinguishing unconfigured state from transient cold start.
     */
    fun isExplicitlyUnconfigured(): Boolean = explicitlyUnconfigured

    /**
     * Registers a lazy cold-start initializer invoked on demand by [awaitOrNull] when no
     * [CoreClient] has been installed yet.
     */
    fun registerInitializer(block: suspend () -> CoreClient?) {
        synchronized(lock) {
            initializer = block
            explicitlyUnconfigured = false
        }
    }

    /**
     * Marks the provider as explicitly unconfigured (e.g., user logged out) and unblocks any
     * callers waiting in [awaitOrNull] with `null`.
     */
    fun markUnconfigured() {
        val deferred = synchronized(lock) {
            explicitlyUnconfigured = true
            readyDeferred
        }
        deferred.complete(null)
    }

    // Let the application finish local migrations even when a short-lived media request times out.
    suspend fun initializeOrNull(): CoreClient? = initMutex.withLock {
        instance?.let { return@withLock it }
        if (explicitlyUnconfigured) return@withLock null
        val initBlock = initializer ?: return@withLock null
        val created = initBlock() ?: return@withLock null
        if (initializer !== initBlock || explicitlyUnconfigured) return@withLock instance
        if (instance == null) install(created)
        instance
    }

    /**
     * Awaits the initialized [CoreClient] up to [timeoutMs].
     *
     * - Returns immediately if already installed.
     * - Invokes any registered [registerInitializer] once (coalescing concurrent callers).
     * - Otherwise awaits completion of the startup readiness signal up to [timeoutMs].
     */
    suspend fun awaitOrNull(timeoutMs: Long = DEFAULT_AWAIT_TIMEOUT_MS): CoreClient? {
        instance?.let { return it }
        if (explicitlyUnconfigured) return null

        if (initializer != null) {
            return withTimeoutOrNull(timeoutMs) { initializeOrNull() }
        }

        val deferred = readyDeferred
        return withTimeoutOrNull(timeoutMs) {
            deferred.await()
        } ?: instance
    }

    /**
     * Returns the initialized [CoreClient], throwing [IllegalStateException] if not initialized.
     */
    fun requireInstance(): CoreClient =
        instance ?: throw IllegalStateException(
            "SoulbeetCoreProvider has not been initialized. Call open(), openSync(), or install() first.",
        )

    /**
     * Synchronously opens and installs the shared [CoreClient] if not already initialized.
     * Safe to invoke from `Application.onCreate` or `ContentProvider` initialization paths.
     */
    fun openSync(config: FfiClientConfig, storage: SharedAudioStorage? = null): CoreClient {
        instance?.let { return it }
        val (result, deferred) = synchronized(lock) {
            instance?.let { return it }
            val created = UniFFiCoreClient(SoulbeetCoreHandle.openSync(config))
            storage?.let(created::setSharedAudioStorage)
            explicitlyUnconfigured = false
            instance = created
            created to readyDeferred
        }
        deferred.complete(result)
        return result
    }

    /**
     * Asynchronously opens and installs the shared [CoreClient] if not already initialized.
     */
    suspend fun open(
        config: FfiClientConfig,
        storage: SharedAudioStorage? = null,
        decorate: (CoreClient) -> CoreClient = { it },
    ): CoreClient {
        instance?.let { return it }
        val native = UniFFiCoreClient(SoulbeetCoreHandle.open(config))
        val opened = try {
            storage?.let(native::setSharedAudioStorage)
            // Older versions allowed automatic downloads over budget. Shared folders are now available.
            native.enforceCacheBudget()
            // The UI, player and workers must all see the same decorated instance from first use.
            decorate(native)
        } catch (error: Exception) {
            native.close()
            throw error
        }
        var discardNew = false
        val (winner, deferred) = synchronized(lock) {
            val existing = instance
            if (existing != null) {
                discardNew = true
                existing to readyDeferred
            } else {
                explicitlyUnconfigured = false
                instance = opened
                opened to readyDeferred
            }
        }
        deferred.complete(winner)
        if (discardNew) {
            runCatching { opened.shutdown() }
            runCatching { opened.close() }
        }
        return winner
    }

    /**
     * Installs an explicit [CoreClient] (used by dependency injection and unit tests).
     */
    fun install(client: CoreClient) {
        val deferred = synchronized(lock) {
            explicitlyUnconfigured = false
            instance = client
            readyDeferred
        }
        deferred.complete(client)
    }

    /**
     * Clears the active [CoreClient] reference, optionally closing it, and resets cold-start state.
     *
     * When [markUnconfigured] is `true`, marks the provider explicitly unconfigured BEFORE emitting
     * `null` on [clients] so collectors synchronously observe `isExplicitlyUnconfigured() == true`.
     */
    fun clear(closeExisting: Boolean = false, markUnconfigured: Boolean = false) {
        val (previous, previousDeferred) = synchronized(lock) {
            val prev = instance
            val prevDeferred = readyDeferred
            explicitlyUnconfigured = markUnconfigured
            initializer = null
            readyDeferred = CompletableDeferred<CoreClient?>().apply {
                if (markUnconfigured) complete(null)
            }
            instance = null
            prev to prevDeferred
        }
        if (markUnconfigured) {
            previousDeferred.complete(null)
        }
        if (closeExisting && previous != null) {
            runCatching { previous.close() }
        }
    }

    const val DEFAULT_AWAIT_TIMEOUT_MS: Long = 5_000L
}
