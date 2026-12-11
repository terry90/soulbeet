package org.soulbeet.media

import android.os.SystemClock
import androidx.media3.common.Player
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.util.Locale

enum class SleepTimerMode {
    OFF,
    DURATION,
    END_OF_TRACK,
}

data class SleepTimerState(
    val mode: SleepTimerMode = SleepTimerMode.OFF,
    val endsAtElapsedMs: Long? = null,
    val remainingSeconds: Long = 0L,
) {
    val isActive: Boolean
        get() = mode != SleepTimerMode.OFF

    fun formatCompactLabel(): String = when (mode) {
        SleepTimerMode.OFF -> ""
        SleepTimerMode.END_OF_TRACK -> "END"
        SleepTimerMode.DURATION -> {
            val safeSecs = remainingSeconds.coerceAtLeast(0L)
            val mins = safeSecs / 60L
            val secs = safeSecs % 60L
            String.format(Locale.US, "%d:%02d", mins, secs)
        }
    }

    fun formatHumanRemaining(): String = when (mode) {
        SleepTimerMode.OFF -> "Off"
        SleepTimerMode.END_OF_TRACK -> "Pauses at end of current track"
        SleepTimerMode.DURATION -> {
            val safeSecs = remainingSeconds.coerceAtLeast(0L)
            val mins = safeSecs / 60L
            val secs = safeSecs % 60L
            if (mins > 0L) {
                String.format(Locale.US, "%d:%02d remaining", mins, secs)
            } else {
                "${secs}s remaining"
            }
        }
    }
}

/**
 * Service-hosted Sleep Timer surviving UI Activity closure.
 *
 * Supports timed countdowns (`15 / 30 / 45 / 60 min`, `+5 min` extend) with a smooth 5-second
 * volume fade-out before pausing and restoring volume to `1.0f`, plus `End of Track` mode which
 * pauses cleanly at the next automatic track boundary (or queue end).
 */
class SleepTimerController(
    private val scope: CoroutineScope,
    private val clockElapsedMs: () -> Long = { SystemClock.elapsedRealtime() },
    private val isPlaying: () -> Boolean,
    private val getVolume: () -> Float,
    private val setVolume: (Float) -> Unit,
    private val pausePlayer: () -> Unit,
    private val seekCurrentTrackToStart: () -> Unit = {},
    private val onStateChanged: (SleepTimerState) -> Unit = {},
) {
    private val _state = MutableStateFlow(SleepTimerState())
    val state: StateFlow<SleepTimerState> = _state.asStateFlow()

    private var timerJob: Job? = null
    private var savedRestoreVolume: Float = 1.0f
    private var isFadingOut: Boolean = false

    fun startDuration(minutes: Int) {
        val clampedMinutes = minutes.coerceIn(1, MAX_SLEEP_MINUTES)
        val durationMs = clampedMinutes * 60_000L
        val endsAt = clockElapsedMs() + durationMs
        restoreVolumeIfFading()
        startCountdownUntil(endsAt)
    }

    fun extend(minutes: Int) {
        val extraMinutes = minutes.coerceIn(1, MAX_SLEEP_MINUTES)
        val current = _state.value
        val now = clockElapsedMs()
        if (current.mode == SleepTimerMode.DURATION && current.endsAtElapsedMs != null) {
            restoreVolumeIfFading()
            val base = maxOf(now, current.endsAtElapsedMs)
            startCountdownUntil(base + extraMinutes * 60_000L)
        } else {
            startDuration(extraMinutes)
        }
    }

    fun startEndOfTrack() {
        timerJob?.cancel()
        timerJob = null
        restoreVolumeIfFading()
        publishState(
            SleepTimerState(
                mode = SleepTimerMode.END_OF_TRACK,
                endsAtElapsedMs = null,
                remainingSeconds = 0L,
            ),
        )
    }

    fun cancel() {
        timerJob?.cancel()
        timerJob = null
        restoreVolumeIfFading()
        if (_state.value.mode != SleepTimerMode.OFF) {
            publishState(SleepTimerState())
        }
    }

    /**
     * Called by [SoulbeetMediaLibraryService] on `onMediaItemTransition`.
     *
     * Triggers `END_OF_TRACK` pause on both automatic track advance (`AUTO`) and single-track
     * loop rollover (`REPEAT`). Manual skips (`SEEK` / `PLAYLIST_CHANGED`) deliberately keep
     * `END_OF_TRACK` armed for the newly chosen track.
     */
    fun onMediaItemTransition(reason: Int) {
        if (reason == Player.MEDIA_ITEM_TRANSITION_REASON_AUTO ||
            reason == Player.MEDIA_ITEM_TRANSITION_REASON_REPEAT
        ) {
            onAutoTrackTransition()
        }
    }

    /**
     * Called when an automatic or repeated track boundary is reached while `END_OF_TRACK` is armed.
     */
    fun onAutoTrackTransition() {
        if (_state.value.mode != SleepTimerMode.END_OF_TRACK) return
        timerJob?.cancel()
        timerJob = null
        restoreVolumeIfFading()
        pausePlayer()
        seekCurrentTrackToStart()
        publishState(SleepTimerState())
    }

    /**
     * Called by [SoulbeetMediaLibraryService] when ExoPlayer reaches `Player.STATE_ENDED`.
     */
    fun onPlaybackEnded() {
        if (_state.value.mode != SleepTimerMode.END_OF_TRACK) return
        timerJob?.cancel()
        timerJob = null
        restoreVolumeIfFading()
        pausePlayer()
        publishState(SleepTimerState())
    }

    fun onDestroy() {
        timerJob?.cancel()
        timerJob = null
        restoreVolumeIfFading()
        _state.value = SleepTimerState()
    }

    private fun startCountdownUntil(endsAtElapsedMs: Long) {
        timerJob?.cancel()
        val initialRemainingSecs = ((endsAtElapsedMs - clockElapsedMs()).coerceAtLeast(0L) + 999L) / 1000L
        publishState(
            SleepTimerState(
                mode = SleepTimerMode.DURATION,
                endsAtElapsedMs = endsAtElapsedMs,
                remainingSeconds = initialRemainingSecs,
            ),
        )

        timerJob = scope.launch {
            while (isActive) {
                val remainingMs = endsAtElapsedMs - clockElapsedMs()
                if (remainingMs <= 0L) {
                    finishDurationExpiry()
                    return@launch
                }
                val remainingSecs = (remainingMs + 999L) / 1000L
                if (_state.value.remainingSeconds != remainingSecs) {
                    publishState(
                        SleepTimerState(
                            mode = SleepTimerMode.DURATION,
                            endsAtElapsedMs = endsAtElapsedMs,
                            remainingSeconds = remainingSecs,
                        ),
                    )
                }
                if (remainingMs <= FADE_OUT_WINDOW_MS) {
                    runSmoothFadeOutAndPause(endsAtElapsedMs)
                    return@launch
                }
                val sleepStepMs = minOf(TICK_INTERVAL_MS, (remainingMs - FADE_OUT_WINDOW_MS).coerceAtLeast(50L))
                delay(sleepStepMs)
            }
        }
    }

    private suspend fun runSmoothFadeOutAndPause(endsAtElapsedMs: Long) {
        val currentVol = getVolume().coerceIn(0f, 1f)
        savedRestoreVolume = if (currentVol > 0.05f) currentVol else 1.0f
        isFadingOut = true
        try {
            val totalFadeMs = (endsAtElapsedMs - clockElapsedMs()).coerceIn(FADE_STEP_MS, FADE_OUT_WINDOW_MS)
            val steps = (totalFadeMs / FADE_STEP_MS).toInt().coerceAtLeast(1)
            for (step in 1..steps) {
                val remainingMs = (endsAtElapsedMs - clockElapsedMs()).coerceAtLeast(0L)
                val remainingSecs = (remainingMs + 999L) / 1000L
                if (_state.value.remainingSeconds != remainingSecs) {
                    publishState(
                        SleepTimerState(
                            mode = SleepTimerMode.DURATION,
                            endsAtElapsedMs = endsAtElapsedMs,
                            remainingSeconds = remainingSecs,
                        ),
                    )
                }
                if (isPlaying()) {
                    val fraction = (1f - step.toFloat() / steps.toFloat()).coerceIn(0f, 1f)
                    setVolume(savedRestoreVolume * fraction)
                }
                delay(FADE_STEP_MS)
            }
            finishDurationExpiry()
        } finally {
            if (isFadingOut) {
                setVolume(savedRestoreVolume.coerceIn(0.1f, 1.0f))
                isFadingOut = false
            }
        }
    }

    private fun finishDurationExpiry() {
        if (isPlaying()) {
            pausePlayer()
        }
        if (isFadingOut) {
            setVolume(savedRestoreVolume.coerceIn(0.1f, 1.0f))
            isFadingOut = false
        }
        timerJob = null
        publishState(SleepTimerState())
    }

    private fun restoreVolumeIfFading() {
        if (isFadingOut) {
            setVolume(savedRestoreVolume.coerceIn(0.1f, 1.0f))
            isFadingOut = false
        }
    }

    private fun publishState(newState: SleepTimerState) {
        _state.value = newState
        onStateChanged(newState)
    }

    companion object {
        const val FADE_OUT_WINDOW_MS: Long = 5_000L
        const val FADE_STEP_MS: Long = 100L
        const val TICK_INTERVAL_MS: Long = 1_000L
        const val MAX_SLEEP_MINUTES: Int = 240
    }
}
