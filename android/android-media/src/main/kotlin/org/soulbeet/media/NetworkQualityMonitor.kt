package org.soulbeet.media

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import org.soulbeet.core.FfiAudioQualityProfile

/**
 * Resolves the effective streaming/caching [FfiAudioQualityProfile] for a stored user preference
 * key (`auto`, `lossless_flac`, or `cellular_opus_160`) and current unmetered network state.
 *
 * `Smart Auto` (`auto`, the default for new installs) serves full Lossless FLAC on unmetered
 * Wi-Fi and Opus 160 kbps on metered / cellular networks.
 */
fun resolveEffectiveAudioQuality(
    profileKey: String?,
    isUnmetered: Boolean,
): FfiAudioQualityProfile = when (profileKey?.trim()?.lowercase()) {
    OfflineSyncWorker.PROFILE_LOSSLESS_FLAC -> FfiAudioQualityProfile.LosslessFlac
    OfflineSyncWorker.PROFILE_CELLULAR_OPUS_160 -> FfiAudioQualityProfile.CellularOpus160
    OfflineSyncWorker.PROFILE_AUTO, null, "" -> {
        if (isUnmetered) {
            FfiAudioQualityProfile.LosslessFlac
        } else {
            FfiAudioQualityProfile.CellularOpus160
        }
    }
    else -> {
        if (isUnmetered) {
            FfiAudioQualityProfile.LosslessFlac
        } else {
            FfiAudioQualityProfile.CellularOpus160
        }
    }
}

/**
 * Observes Android's active default network via [ConnectivityManager.NetworkCallback] and exposes
 * whether the current network is unmetered (Wi-Fi / Ethernet without metered flag) to drive
 * Smart Auto audio quality without polling.
 */
class NetworkQualityMonitor(
    context: Context,
    private val onUnmeteredChanged: (Boolean) -> Unit = {},
) {
    private val appContext: Context = context.applicationContext ?: context
    private val connectivityManager: ConnectivityManager? =
        appContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager

    private val _isUnmetered = MutableStateFlow(queryCurrentUnmetered())
    val isUnmetered: StateFlow<Boolean> = _isUnmetered.asStateFlow()

    @Volatile
    private var registered: Boolean = false

    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            refreshFromSystem()
        }

        override fun onCapabilitiesChanged(
            network: Network,
            networkCapabilities: NetworkCapabilities,
        ) {
            updateUnmetered(networkCapabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED))
        }

        override fun onLost(network: Network) {
            refreshFromSystem()
        }
    }

    fun start() {
        if (registered) return
        val cm = connectivityManager ?: return
        refreshFromSystem()
        try {
            cm.registerDefaultNetworkCallback(callback)
            registered = true
        } catch (_: Exception) {
            // Gracefully stay on synchronously queried state if registration is restricted.
            registered = false
        }
    }

    fun stop() {
        if (!registered) return
        registered = false
        val cm = connectivityManager ?: return
        runCatching { cm.unregisterNetworkCallback(callback) }
    }

    internal fun refreshFromSystem(): Boolean {
        val unmetered = queryCurrentUnmetered()
        updateUnmetered(unmetered)
        return unmetered
    }

    internal fun updateUnmetered(unmetered: Boolean) {
        val changed = _isUnmetered.value != unmetered
        _isUnmetered.value = unmetered
        if (changed) {
            onUnmeteredChanged(unmetered)
        }
    }

    // A transfer started on unmetered data may use a different format and network allowance.
    internal suspend fun prefetch(block: suspend (Boolean) -> Unit) {
        if (!isUnmetered.value) return block(false)
        coroutineScope {
            val transfer = launch(start = CoroutineStart.LAZY) { block(true) }
            val monitor = launch(start = CoroutineStart.UNDISPATCHED) {
                isUnmetered.first { !it }
                transfer.cancel()
            }
            transfer.join()
            monitor.cancel()
        }
    }

    private fun queryCurrentUnmetered(): Boolean {
        val cm = connectivityManager ?: return false
        return try {
            val active = cm.activeNetwork ?: return false
            val caps = cm.getNetworkCapabilities(active) ?: return false
            caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
        } catch (_: Exception) {
            false
        }
    }
}
