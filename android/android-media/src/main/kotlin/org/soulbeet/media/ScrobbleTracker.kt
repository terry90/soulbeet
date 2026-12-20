package org.soulbeet.media

import org.soulbeet.core.FfiActiveDiscoveryPlay
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.core.FfiDiscoveryPlay
import org.soulbeet.core.FfiOutboxMutation
import java.util.UUID

data class ScrobbleEvent(
    val songId: String,
    val playedAtUnixSec: Long,
    val preview: FfiDiscoveryPlay? = null,
) {
    fun toOutboxMutation(): FfiOutboxMutation.Scrobble {
        check(preview == null)
        return FfiOutboxMutation.Scrobble(songId, true, playedAtUnixSec)
    }
}

/** Accumulates monotonic playing time, independent of media position, buffering and seeks. */
class ScrobbleTracker(
    private val clockEpochMs: () -> Long = System::currentTimeMillis,
    private val monotonicClockMs: () -> Long = { System.nanoTime() / 1_000_000L },
    private val history: () -> FfiDiscoveryHistory? = { null },
) {
    private var currentTrackId: String? = null
    private var duration = 0L
    private var sinceMs: Long? = null
    private var preview: Boolean? = null
    private var discoveryId: String? = null
    private var play: FfiActiveDiscoveryPlay? = null
    private var sessionId: String? = null
    private var legacyResume = false
    private var frozen = false

    fun activeTrackId(): String? = currentTrackId
    fun hasScrobbled(): Boolean = play?.submitted == true
    fun isCurrentTrackDiscovery(): Boolean = preview == true
    fun awaitingClassification(): Boolean = currentTrackId != null && preview == null
    fun accumulatedPlayMs(): Long {
        val base = play?.listenedMs?.toLong() ?: 0L
        val since = sinceMs ?: return base
        return base + (monotonicClockMs() - since).coerceIn(0L, Long.MAX_VALUE - base)
    }

    fun snapshot(): FfiActiveDiscoveryPlay? = play?.copy(
        listenedMs = accumulatedPlayMs().toULong(),
        isPreview = preview,
        discoveryTrackId = discoveryId,
    )

    fun onTrackStarted(
        trackId: String,
        durationMs: Long = 0L,
        isPlaying: Boolean = false,
        isPendingDiscovery: Boolean? = false,
        discoveryTrackId: String? = null,
        resumed: Boolean = false,
        activePlay: FfiActiveDiscoveryPlay? = null,
    ) {
        reset()
        currentTrackId = trackId
        duration = durationMs.coerceAtLeast(0L)
        val restored = activePlay?.takeIf {
            it.songId == trackId && it.playId.isNotBlank() && it.startedAtMs > 0 &&
                it.listenedMs <= Long.MAX_VALUE.toULong()
        }
        preview = when {
            restored?.isPreview == true || isPendingDiscovery == true -> true
            else -> restored?.isPreview ?: isPendingDiscovery
        }
        discoveryId = restored?.discoveryTrackId ?: discoveryTrackId
        legacyResume = resumed && restored == null
        if (restored != null) {
            val policy = history()
            sessionId = policy?.sessionId
            play = restored
            verifyConsent(policy)
        }
        if (isPlaying) startClock(trackId)
    }

    private fun startClock(trackId: String) {
        if (play == null) {
            val policy = history()
            sessionId = policy?.sessionId
            play = FfiActiveDiscoveryPlay(
                playId = UUID.randomUUID().toString(),
                songId = trackId,
                discoveryTrackId = discoveryId,
                startedAtMs = clockEpochMs(),
                expectedServer = policy?.server.orEmpty(),
                expectedUserId = policy?.userId.orEmpty(),
                generation = policy?.takeIf { it.enabled && !legacyResume }?.generation,
                isPreview = preview,
                listenedMs = 0uL,
                submitted = false,
            )
        }
        sinceMs = monotonicClockMs()
    }

    // Once revoked, this occurrence cannot be reauthorized by a later settings change.
    private fun verifyConsent(policy: FfiDiscoveryHistory?) {
        val active = play ?: return
        if (active.generation == null || active.submitted) return
        if (policy == null || !policy.enabled || policy.generation != active.generation ||
            policy.userId != active.expectedUserId || policy.server != active.expectedServer ||
            policy.sessionId != sessionId
        ) {
            play = active.copy(generation = null)
        }
    }

    fun markPendingDiscovery(trackId: String, discoveryTrackId: String? = null) {
        if (currentTrackId != trackId || hasScrobbled()) return
        preview = true
        if (discoveryId == null) discoveryId = discoveryTrackId
    }

    fun markLibraryTrack(trackId: String) {
        if (currentTrackId == trackId && preview == null) preview = false
    }

    fun freezeTransfer(playId: String, freeze: Boolean): FfiActiveDiscoveryPlay? {
        if (play?.playId != playId) return null
        verifyConsent(history())
        play = snapshot()
        sinceMs = null
        frozen = freeze
        return play
    }

    fun onPlayingStateChanged(isPlaying: Boolean, durationMs: Long = duration): ScrobbleEvent? =
        onTick(isPlaying, durationMs)

    fun onTick(
        isPlaying: Boolean = sinceMs != null,
        durationMs: Long = duration,
    ): ScrobbleEvent? {
        val id = currentTrackId ?: return null
        if (durationMs > 0L) duration = durationMs
        if (frozen) return null
        if (isPlaying && sinceMs == null) startClock(id)
        val elapsed = accumulatedPlayMs()
        sinceMs = if (isPlaying) monotonicClockMs() else null
        play = play?.copy(listenedMs = elapsed.toULong())
        if (play?.generation != null && preview != false) verifyConsent(history())
        val active = play ?: return null
        val isPreview = preview ?: return null
        if (active.submitted || duration < MIN_SCROBBLE_DURATION_MS) return null
        if (elapsed < minOf(duration / 2L + duration % 2L, SCROBBLE_MAX_THRESHOLD_MS)) return null

        val report = if (isPreview) {
            FfiDiscoveryPlay(
                playId = active.playId,
                songId = id,
                discoveryTrackId = discoveryId,
                startedAtMs = active.startedAtMs,
                generation = active.generation ?: return null,
                expectedUserId = active.expectedUserId,
                expectedServer = active.expectedServer,
                expectedSessionId = sessionId ?: return null,
            )
        } else null
        play = active.copy(submitted = true)
        return ScrobbleEvent(id, active.startedAtMs / 1_000L, report)
    }

    fun reset() {
        currentTrackId = null
        duration = 0L
        sinceMs = null
        preview = null
        discoveryId = null
        play = null
        sessionId = null
        legacyResume = false
        frozen = false
    }

    companion object {
        const val MIN_SCROBBLE_DURATION_MS: Long = 30_000L
        const val SCROBBLE_MAX_THRESHOLD_MS: Long = 240_000L
    }
}
