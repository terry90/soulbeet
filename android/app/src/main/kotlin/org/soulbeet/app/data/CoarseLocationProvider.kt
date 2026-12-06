package org.soulbeet.app.data

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.location.Location
import android.location.LocationManager
import android.os.Build
import android.os.CancellationSignal
import android.os.SystemClock
import androidx.annotation.RequiresApi
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.coroutines.resume
import kotlin.math.round

data class CachedCoarseLocation(
    val lat: Double,
    val lon: Double,
    val isFresh: Boolean,
)

/**
 * Pure Android SDK coarse location reader for foreground-only Weather Mixes.
 *
 * Uses only [LocationManager] (no Google Play Services) with [Manifest.permission.ACCESS_COARSE_LOCATION]
 * and rounds coordinates to 0.1 degree (~11 km city-level accuracy) before they ever leave the device.
 */
object CoarseLocationProvider {

    private const val FRESH_LAST_KNOWN_MAX_AGE_MS: Long = 15L * 60L * 1_000L
    private const val FALLBACK_LAST_KNOWN_MAX_AGE_MS: Long = 60L * 60L * 1_000L
    private const val CLOCK_SKEW_TOLERANCE_MS: Long = 5_000L

    /**
     * Rounds a coordinate to 1 decimal place (0.1 degree, ~11 km) and normalizes -0.0 to 0.0.
     */
    fun roundToTenthDegree(value: Double): Double {
        if (!value.isFinite()) return value
        val rounded = round(value * 10.0) / 10.0
        return if (rounded == 0.0) 0.0 else rounded
    }

    /**
     * Validates raw coordinates (rejecting NaN, Infinity, out-of-range values, and uninitialized
     * (0.0, 0.0) fixes) and returns them rounded to 0.1 degree.
     */
    fun sanitizeCoarseCoordinates(lat: Double, lon: Double): Pair<Double, Double>? {
        if (!lat.isFinite() || !lon.isFinite()) return null
        if (lat !in -90.0..90.0 || lon !in -180.0..180.0) return null
        if (lat == 0.0 && lon == 0.0) return null
        return roundToTenthDegree(lat) to roundToTenthDegree(lon)
    }

    fun hasCoarseLocationPermission(context: Context): Boolean =
        ContextCompat.checkSelfPermission(
            context,
            Manifest.permission.ACCESS_COARSE_LOCATION,
        ) == PackageManager.PERMISSION_GRANTED

    /**
     * Synchronously reads the best cached last-known coarse (lat, lon) rounded to 0.1 degree
     * without blocking or triggering any active location fix.
     *
     * Returns null when permission is missing, providers are unavailable, or no valid recent
     * last-known location exists within [FALLBACK_LAST_KNOWN_MAX_AGE_MS].
     */
    @SuppressLint("MissingPermission")
    fun getCachedCoarseCoordinates(context: Context): CachedCoarseLocation? {
        if (!hasCoarseLocationPermission(context)) return null
        val lm = context.getSystemService(Context.LOCATION_SERVICE) as? LocationManager ?: return null

        val candidateProviders = buildList {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && isProviderEnabledSafe(lm, LocationManager.FUSED_PROVIDER)) {
                add(LocationManager.FUSED_PROVIDER)
            }
            if (isProviderEnabledSafe(lm, LocationManager.NETWORK_PROVIDER)) {
                add(LocationManager.NETWORK_PROVIDER)
            }
            if (isProviderEnabledSafe(lm, LocationManager.PASSIVE_PROVIDER)) {
                add(LocationManager.PASSIVE_PROVIDER)
            }
        }

        val nowNanos = SystemClock.elapsedRealtimeNanos()
        val nowWallMs = System.currentTimeMillis()
        var freshestAgeMs: Long = Long.MAX_VALUE
        var freshestCoords: Pair<Double, Double>? = null

        for (provider in candidateProviders) {
            val loc = runCatching { lm.getLastKnownLocation(provider) }.getOrNull() ?: continue
            val sanitized = sanitizeCoarseCoordinates(loc.latitude, loc.longitude) ?: continue
            val rawAgeMs = when {
                loc.elapsedRealtimeNanos > 0L -> (nowNanos - loc.elapsedRealtimeNanos) / 1_000_000L
                loc.time > 0L -> nowWallMs - loc.time
                else -> continue
            }
            if (rawAgeMs !in -CLOCK_SKEW_TOLERANCE_MS..FALLBACK_LAST_KNOWN_MAX_AGE_MS) continue
            val ageMs = rawAgeMs.coerceAtLeast(0L)

            if (ageMs < freshestAgeMs) {
                freshestAgeMs = ageMs
                freshestCoords = sanitized
            }
        }

        val coords = freshestCoords ?: return null
        return CachedCoarseLocation(
            lat = coords.first,
            lon = coords.second,
            isFresh = freshestAgeMs <= FRESH_LAST_KNOWN_MAX_AGE_MS,
        )
    }

    /**
     * Requests a fresh foreground coarse (lat, lon) fix asynchronously on API 30+ without
     * blocking callers that already have cached coordinates.
     */
    @SuppressLint("MissingPermission")
    suspend fun requestFreshCoarseCoordinates(
        context: Context,
        timeoutMs: Long = 3_000L,
    ): Pair<Double, Double>? {
        if (!hasCoarseLocationPermission(context)) return null
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return null
        val lm = context.getSystemService(Context.LOCATION_SERVICE) as? LocationManager ?: return null

        val activeProviders = buildList {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S &&
                isProviderEnabledSafe(lm, LocationManager.FUSED_PROVIDER)
            ) {
                add(LocationManager.FUSED_PROVIDER)
            }
            if (isProviderEnabledSafe(lm, LocationManager.NETWORK_PROVIDER)) {
                add(LocationManager.NETWORK_PROVIDER)
            }
        }
        val deadlineMs = SystemClock.elapsedRealtime() + timeoutMs
        for (provider in activeProviders) {
            val remainingMs = deadlineMs - SystemClock.elapsedRealtime()
            if (remainingMs <= 0L) break
            val live = requestCurrentLocationApi30(context, lm, provider, remainingMs)
            if (live != null) {
                sanitizeCoarseCoordinates(live.latitude, live.longitude)?.let { return it }
            }
        }
        return null
    }

    /**
     * Returns foreground coarse (lat, lon) rounded to 0.1 degree, or null if permission is not
     * granted, location providers are unavailable, or no fix can be obtained within [timeoutMs].
     */
    @SuppressLint("MissingPermission")
    suspend fun getCoarseCoordinates(
        context: Context,
        timeoutMs: Long = 3_000L,
    ): Pair<Double, Double>? {
        val cached = getCachedCoarseCoordinates(context)
        if (cached != null && cached.isFresh) {
            return cached.lat to cached.lon
        }
        return requestFreshCoarseCoordinates(context, timeoutMs)
            ?: cached?.let { it.lat to it.lon }
    }

    private fun isProviderEnabledSafe(lm: LocationManager, provider: String): Boolean =
        runCatching { lm.isProviderEnabled(provider) }.getOrDefault(false)

    @RequiresApi(Build.VERSION_CODES.R)
    @SuppressLint("MissingPermission")
    private suspend fun requestCurrentLocationApi30(
        context: Context,
        locationManager: LocationManager,
        provider: String,
        timeoutMs: Long,
    ): Location? {
        val signal = CancellationSignal()
        return try {
            withTimeoutOrNull(timeoutMs) {
                suspendCancellableCoroutine<Location?> { cont ->
                    cont.invokeOnCancellation { signal.cancel() }
                    try {
                        locationManager.getCurrentLocation(
                            provider,
                            signal,
                            context.mainExecutor,
                        ) { location ->
                            if (cont.isActive) {
                                cont.resume(location)
                            }
                        }
                    } catch (ce: CancellationException) {
                        throw ce
                    } catch (_: RuntimeException) {
                        if (cont.isActive) cont.resume(null)
                    }
                }
            }
        } finally {
            signal.cancel()
        }
    }
}
