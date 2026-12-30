package org.soulbeet.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import java.util.concurrent.atomic.AtomicBoolean

/** Tells when the device has a network again, or another one, and once when it starts with one. */
internal class NetworkWatch(context: Context, private val onNetwork: () -> Unit, private val onLost: () -> Unit = {}) {
    private val networks = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
    private val isRunning = AtomicBoolean(false)
    private val callback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) = onNetwork()
        override fun onLost(network: Network) = onLost()
    }

    fun start() {
        if (!isRunning.compareAndSet(false, true)) return
        // Android refuses it to an app that holds too many. Asking on return still works then.
        if (runCatching { networks?.registerDefaultNetworkCallback(callback) }.isFailure) {
            isRunning.set(false)
        } else if (networks != null && networks.activeNetwork == null) {
            onLost()
        }
    }

    fun stop() {
        if (isRunning.compareAndSet(true, false)) runCatching { networks?.unregisterNetworkCallback(callback) }
    }
}
