package org.soulbeet.media

import androidx.media3.common.Player
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class SleepTimerControllerTest {

    @Test
    fun durationModeFadesOutPausesAndRestoresVolume() = runTest {
        var volume = 1.0f
        var playing = true
        var pauseCalls = 0
        val recordedVolumes = mutableListOf<Float>()

        val controller = SleepTimerController(
            scope = backgroundScope,
            clockElapsedMs = { testScheduler.currentTime },
            isPlaying = { playing },
            getVolume = { volume },
            setVolume = { v ->
                volume = v
                recordedVolumes.add(v)
            },
            pausePlayer = {
                pauseCalls++
                playing = false
            },
        )

        controller.startDuration(minutes = 1)
        runCurrent()
        assertEquals(SleepTimerMode.DURATION, controller.state.value.mode)
        assertEquals(60L, controller.state.value.remainingSeconds)
        assertEquals("1:00", controller.state.value.formatCompactLabel())

        // Advance past the 60s countdown + fade window
        advanceTimeBy(61_000L)
        runCurrent()

        assertEquals(1, pauseCalls)
        assertFalse(playing)
        assertEquals(SleepTimerMode.OFF, controller.state.value.mode)
        assertEquals(1.0f, volume, 0.001f)
        assertTrue(
            "Expected smooth fade-out steps below 0.5f before restoring volume",
            recordedVolumes.any { it < 0.5f },
        )
    }

    @Test
    fun extendDuringFadeRestoresVolumeAndExtendsCountdown() = runTest {
        var volume = 1.0f
        var playing = true

        val controller = SleepTimerController(
            scope = backgroundScope,
            clockElapsedMs = { testScheduler.currentTime },
            isPlaying = { playing },
            getVolume = { volume },
            setVolume = { volume = it },
            pausePlayer = { playing = false },
        )

        controller.startDuration(minutes = 1)
        runCurrent()
        // Advance into the 5-second fade window (57s elapsed -> 3s left)
        advanceTimeBy(57_000L)
        runCurrent()
        assertTrue("Volume should be fading down", volume < 0.9f)

        // Extend by +5 min mid-fade -> volume restores immediately and timer stays active
        controller.extend(minutes = 5)
        runCurrent()
        assertEquals(1.0f, volume, 0.001f)
        assertEquals(SleepTimerMode.DURATION, controller.state.value.mode)
        assertTrue(controller.state.value.remainingSeconds >= 300L)
        assertTrue(playing)

        controller.cancel()
        runCurrent()
        assertEquals(SleepTimerMode.OFF, controller.state.value.mode)
    }

    @Test
    fun endOfTrackPausesAndSeeksToStartOnAutoTransition() = runTest {
        var paused = false
        var soughtToStart = false

        val controller = SleepTimerController(
            scope = backgroundScope,
            clockElapsedMs = { testScheduler.currentTime },
            isPlaying = { !paused },
            getVolume = { 1.0f },
            setVolume = {},
            pausePlayer = { paused = true },
            seekCurrentTrackToStart = { soughtToStart = true },
        )

        controller.startEndOfTrack()
        assertEquals(SleepTimerMode.END_OF_TRACK, controller.state.value.mode)
        assertEquals("END", controller.state.value.formatCompactLabel())

        controller.onAutoTrackTransition()
        assertTrue(paused)
        assertTrue(soughtToStart)
        assertEquals(SleepTimerMode.OFF, controller.state.value.mode)
    }

    @Test
    fun endOfTrackTriggersOnRepeatAndAutoButIgnoresManualSeek() = runTest {
        var pauseCalls = 0
        var seekToStartCalls = 0

        val controller = SleepTimerController(
            scope = backgroundScope,
            clockElapsedMs = { testScheduler.currentTime },
            isPlaying = { true },
            getVolume = { 1.0f },
            setVolume = {},
            pausePlayer = { pauseCalls++ },
            seekCurrentTrackToStart = { seekToStartCalls++ },
        )

        controller.startEndOfTrack()
        // Manual skip or playlist replacement must keep END_OF_TRACK armed
        controller.onMediaItemTransition(Player.MEDIA_ITEM_TRANSITION_REASON_SEEK)
        controller.onMediaItemTransition(Player.MEDIA_ITEM_TRANSITION_REASON_PLAYLIST_CHANGED)
        assertEquals(0, pauseCalls)
        assertEquals(0, seekToStartCalls)
        assertEquals(SleepTimerMode.END_OF_TRACK, controller.state.value.mode)

        // REPEAT_MODE_ONE rollover triggers END_OF_TRACK pause and reset
        controller.onMediaItemTransition(Player.MEDIA_ITEM_TRANSITION_REASON_REPEAT)
        assertEquals(1, pauseCalls)
        assertEquals(1, seekToStartCalls)
        assertEquals(SleepTimerMode.OFF, controller.state.value.mode)

        // AUTO transition also triggers END_OF_TRACK pause and reset
        controller.startEndOfTrack()
        controller.onMediaItemTransition(Player.MEDIA_ITEM_TRANSITION_REASON_AUTO)
        assertEquals(2, pauseCalls)
        assertEquals(2, seekToStartCalls)
        assertEquals(SleepTimerMode.OFF, controller.state.value.mode)
    }

    @Test
    fun onDestroyCancelsFadeAndRestoresVolume() = runTest {
        var volume = 1.0f

        val controller = SleepTimerController(
            scope = backgroundScope,
            clockElapsedMs = { testScheduler.currentTime },
            isPlaying = { true },
            getVolume = { volume },
            setVolume = { volume = it },
            pausePlayer = {},
        )

        controller.startDuration(minutes = 1)
        advanceTimeBy(58_000L)
        runCurrent()
        assertTrue(volume < 0.8f)

        controller.onDestroy()
        assertEquals(1.0f, volume, 0.001f)
        assertEquals(SleepTimerMode.OFF, controller.state.value.mode)
    }
}
