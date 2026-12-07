package org.soulbeet.media

import kotlin.math.pow

/**
 * User-selected ReplayGain loudness normalization mode, mirroring `shared::replaygain::ReplayGainMode`.
 */
enum class ReplayGainMode(
    val storageKey: String,
    val label: String,
    val description: String,
) {
    OFF(
        storageKey = "off",
        label = "Off",
        description = "Disable automatic loudness normalization.",
    ),
    TRACK(
        storageKey = "track",
        label = "Track",
        description = "Normalize every track to a consistent perceived loudness.",
    ),
    ALBUM(
        storageKey = "album",
        label = "Album",
        description = "Preserve album dynamics using album gain when available.",
    ),
    AUTO(
        storageKey = "auto",
        label = "Auto",
        description = "Use album gain for full albums, and track gain for playlists, mixes, and shuffle.",
    );

    companion object {
        fun fromStorageKey(raw: String?): ReplayGainMode =
            when (raw?.trim()?.lowercase()) {
                "off", "no", "none" -> OFF
                "album" -> ALBUM
                "auto" -> AUTO
                else -> TRACK
            }
    }
}

/**
 * ReplayGain loudness tags carried on a track (in dB for gains, linear ratio for peaks).
 */
data class ReplayGainMetadata(
    val trackGain: Float? = null,
    val albumGain: Float? = null,
    val trackPeak: Float? = null,
    val albumPeak: Float? = null,
) {
    fun isEmpty(): Boolean =
        trackGain == null && albumGain == null && trackPeak == null && albumPeak == null
}

/**
 * Pure ReplayGain gain-to-linear calculator mirroring `lib/shared/src/replaygain.rs`.
 */
object ReplayGainCalculator {
    const val MIN_PREAMP_DB: Float = -6.0f
    const val MAX_PREAMP_DB: Float = 6.0f
    const val MIN_LINEAR_GAIN: Float = 0.05f
    const val MAX_LINEAR_GAIN: Float = 4.0f

    fun sanitizePreampDb(preampDb: Float): Float =
        if (preampDb.isFinite()) preampDb.coerceIn(MIN_PREAMP_DB, MAX_PREAMP_DB) else 0.0f

    fun computeLinearGain(
        rg: ReplayGainMetadata?,
        mode: ReplayGainMode,
        preampDb: Float,
        isAlbumContext: Boolean,
        preventClipping: Boolean = true,
    ): Float {
        if (mode == ReplayGainMode.OFF || rg == null) {
            return 1.0f
        }

        val preferAlbum = when (mode) {
            ReplayGainMode.OFF -> return 1.0f
            ReplayGainMode.ALBUM -> true
            ReplayGainMode.TRACK -> false
            ReplayGainMode.AUTO -> isAlbumContext
        }

        val trackGain = rg.trackGain?.takeIf { it.isFinite() }
        val albumGain = rg.albumGain?.takeIf { it.isFinite() }
        val trackPeak = rg.trackPeak?.takeIf { it.isFinite() && it > 0.0f }
        val albumPeak = rg.albumPeak?.takeIf { it.isFinite() && it > 0.0f }

        val selectedGain: Float?
        val matchingPeak: Float?
        if (preferAlbum) {
            if (albumGain != null) {
                selectedGain = albumGain
                matchingPeak = albumPeak
            } else if (trackGain != null) {
                selectedGain = trackGain
                matchingPeak = trackPeak
            } else {
                selectedGain = null
                matchingPeak = null
            }
        } else {
            if (trackGain != null) {
                selectedGain = trackGain
                matchingPeak = trackPeak
            } else if (albumGain != null) {
                selectedGain = albumGain
                matchingPeak = albumPeak
            } else {
                selectedGain = null
                matchingPeak = null
            }
        }

        val gainDb = selectedGain ?: return 1.0f
        val safePreamp = if (preampDb.isFinite()) preampDb else 0.0f
        val totalDb = gainDb + safePreamp
        if (!totalDb.isFinite()) {
            return 1.0f
        }

        var linear = 10.0.pow((totalDb / 20.0).toDouble()).toFloat()
        if (linear.isNaN()) {
            return 1.0f
        }

        if (preventClipping && matchingPeak != null) {
            val maxNoClip = 1.0f / matchingPeak
            if (maxNoClip.isFinite() && maxNoClip > 0.0f) {
                linear = minOf(linear, maxNoClip)
            }
        }

        return linear.coerceIn(MIN_LINEAR_GAIN, MAX_LINEAR_GAIN)
    }
}
