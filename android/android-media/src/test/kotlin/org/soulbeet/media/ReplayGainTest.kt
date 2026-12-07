package org.soulbeet.media

import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.audio.AudioProcessor.AudioFormat
import androidx.media3.common.util.UnstableApi
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.math.pow

@RunWith(RobolectricTestRunner::class)
@OptIn(UnstableApi::class)
class ReplayGainTest {

    @Test
    fun calculator_offModeAndMissingMetadataReturnUnity() {
        val rg = ReplayGainMetadata(
            trackGain = -9.0f,
            albumGain = -6.0f,
            trackPeak = 0.99f,
            albumPeak = 1.0f,
        )
        assertEquals(
            1.0f,
            ReplayGainCalculator.computeLinearGain(rg, ReplayGainMode.OFF, 4.0f, true),
            1e-5f,
        )
        assertEquals(
            1.0f,
            ReplayGainCalculator.computeLinearGain(null, ReplayGainMode.TRACK, 3.0f, false),
            1e-5f,
        )
        assertEquals(
            1.0f,
            ReplayGainCalculator.computeLinearGain(ReplayGainMetadata(), ReplayGainMode.ALBUM, 3.0f, true),
            1e-5f,
        )
    }

    @Test
    fun calculator_modesAndAutoContextSelectExpectedGain() {
        val rg = ReplayGainMetadata(
            trackGain = -10.0f,
            albumGain = -4.0f,
            trackPeak = 0.95f,
            albumPeak = 0.98f,
        )
        val expectedTrack = 10.0.pow(-10.0 / 20.0).toFloat()
        val expectedAlbum = 10.0.pow(-4.0 / 20.0).toFloat()

        assertEquals(
            expectedTrack,
            ReplayGainCalculator.computeLinearGain(rg, ReplayGainMode.TRACK, 0f, isAlbumContext = true),
            1e-5f,
        )
        assertEquals(
            expectedAlbum,
            ReplayGainCalculator.computeLinearGain(rg, ReplayGainMode.ALBUM, 0f, isAlbumContext = false),
            1e-5f,
        )
        assertEquals(
            expectedAlbum,
            ReplayGainCalculator.computeLinearGain(rg, ReplayGainMode.AUTO, 0f, isAlbumContext = true),
            1e-5f,
        )
        assertEquals(
            expectedTrack,
            ReplayGainCalculator.computeLinearGain(rg, ReplayGainMode.AUTO, 0f, isAlbumContext = false),
            1e-5f,
        )

        // Fallback when preferred gain is absent
        val albumOnly = ReplayGainMetadata(albumGain = -6.0f, albumPeak = 0.9f)
        assertEquals(
            10.0.pow(-6.0 / 20.0).toFloat(),
            ReplayGainCalculator.computeLinearGain(albumOnly, ReplayGainMode.TRACK, 0f, false),
            1e-5f,
        )
    }

    @Test
    fun calculator_preampPeakClippingPreventionAndSafetyClamps() {
        // +3 dB track + +3 dB preamp = +6 dB (~1.995x), capped by 1.0 / 0.8 = 1.25x
        val rg = ReplayGainMetadata(trackGain = 3.0f, trackPeak = 0.8f)
        assertEquals(
            1.25f,
            ReplayGainCalculator.computeLinearGain(rg, ReplayGainMode.TRACK, 3.0f, false, preventClipping = true),
            1e-5f,
        )
        assertEquals(
            10.0.pow(6.0 / 20.0).toFloat(),
            ReplayGainCalculator.computeLinearGain(rg, ReplayGainMode.TRACK, 3.0f, false, preventClipping = false),
            1e-5f,
        )

        // Safety clamp bounds (0.05..4.0) and NaN/Inf resilience
        assertEquals(
            ReplayGainCalculator.MAX_LINEAR_GAIN,
            ReplayGainCalculator.computeLinearGain(ReplayGainMetadata(trackGain = 50.0f), ReplayGainMode.TRACK, 0f, false),
            1e-5f,
        )
        assertEquals(
            ReplayGainCalculator.MIN_LINEAR_GAIN,
            ReplayGainCalculator.computeLinearGain(ReplayGainMetadata(trackGain = -80.0f), ReplayGainMode.TRACK, 0f, false),
            1e-5f,
        )
        assertEquals(
            1.0f,
            ReplayGainCalculator.computeLinearGain(
                ReplayGainMetadata(trackGain = Float.NaN, albumGain = Float.POSITIVE_INFINITY),
                ReplayGainMode.TRACK,
                Float.NaN,
                false,
            ),
            1e-5f,
        )
    }

    @Test
    fun audioProcessor_pcm16NegativeGainPositiveBoostAndClippingClamp() {
        val processor = ReplayGainAudioProcessor()
        val format = AudioFormat(48_000, 2, C.ENCODING_PCM_16BIT)
        assertEquals(format, processor.configure(format))

        // Negative gain (-6 dB ~ 0.5x) snapped via flush()
        processor.setTargetGain(0.5f)
        processor.flush()

        val inputAttenuate = ByteBuffer.allocateDirect(8).order(ByteOrder.nativeOrder()).apply {
            putShort(10_000)
            putShort(-10_000)
            putShort(20_000)
            putShort(-20_000)
            flip()
        }
        processor.queueInput(inputAttenuate)
        val outAttenuate = processor.output
        assertEquals(5_000.toShort(), outAttenuate.short)
        assertEquals((-5_000).toShort(), outAttenuate.short)
        assertEquals(10_000.toShort(), outAttenuate.short)
        assertEquals((-10_000).toShort(), outAttenuate.short)

        // Positive boost (2.0x) clamps cleanly at Short.MAX_VALUE / Short.MIN_VALUE
        processor.setTargetGain(2.0f)
        processor.flush()
        val inputBoost = ByteBuffer.allocateDirect(8).order(ByteOrder.nativeOrder()).apply {
            putShort(25_000)
            putShort(-25_000)
            putShort(5_000)
            putShort(-5_000)
            flip()
        }
        processor.queueInput(inputBoost)
        val outBoost = processor.output
        assertEquals(Short.MAX_VALUE, outBoost.short)
        assertEquals(Short.MIN_VALUE, outBoost.short)
        assertEquals(10_000.toShort(), outBoost.short)
        assertEquals((-10_000).toShort(), outBoost.short)
    }

    @Test
    fun audioProcessor_pcmFloatScalingAndClamp() {
        val processor = ReplayGainAudioProcessor()
        val format = AudioFormat(44_100, 2, C.ENCODING_PCM_FLOAT)
        assertEquals(format, processor.configure(format))

        processor.setTargetGain(2.0f)
        processor.flush()

        val input = ByteBuffer.allocateDirect(16).order(ByteOrder.nativeOrder()).apply {
            putFloat(0.25f)
            putFloat(-0.25f)
            putFloat(0.8f)
            putFloat(-0.9f)
            flip()
        }
        processor.queueInput(input)
        val out = processor.output
        assertEquals(0.5f, out.float, 1e-5f)
        assertEquals(-0.5f, out.float, 1e-5f)
        assertEquals(1.0f, out.float, 1e-5f)
        assertEquals(-1.0f, out.float, 1e-5f)
    }

    @Test
    fun audioProcessor_rampsSmoothlyWithoutClicksAndKeepsChannelsLocked() {
        val processor = ReplayGainAudioProcessor()
        // 48 kHz -> 15ms ramp = 720 frames
        val sampleRate = 48_000
        val format = AudioFormat(sampleRate, 2, C.ENCODING_PCM_FLOAT)
        processor.configure(format)
        processor.setTargetGain(1.0f)
        processor.flush()

        // Change gain live without flushing to exercise 15ms smooth ramping
        processor.setTargetGain(0.25f)

        val totalFrames = 800
        val input = ByteBuffer.allocateDirect(totalFrames * 2 * 4).order(ByteOrder.nativeOrder())
        for (i in 0 until totalFrames) {
            input.putFloat(1.0f)
            input.putFloat(1.0f)
        }
        input.flip()

        processor.queueInput(input)
        val out = processor.output
        var prev = 1.0f
        var midSample = 0f
        var settledSample = 0f
        for (frame in 0 until totalFrames) {
            val left = out.float
            val right = out.float
            assertEquals("Stereo channels must share identical gain on frame $frame", left, right, 1e-6f)
            assertTrue("Gain must decrease monotonically (frame $frame: $left <= $prev)", left <= prev + 1e-6f)
            assertTrue("Step must be gradual (frame $frame)", (prev - left) < 0.01f)
            prev = left
            if (frame == 360) midSample = left
            if (frame == totalFrames - 1) settledSample = left
        }
        assertTrue("Mid-ramp sample should be near ~0.625 (was $midSample)", midSample in 0.55f..0.70f)
        assertEquals(0.25f, settledSample, 1e-4f)
    }

    @Test
    fun audioProcessor_unsupportedEncodingIsInactivePassthrough() {
        val processor = ReplayGainAudioProcessor()
        val unsupported = AudioFormat(48_000, 2, C.ENCODING_PCM_24BIT)
        assertEquals(AudioFormat.NOT_SET, processor.configure(unsupported))
        assertFalse(processor.isActive)
    }

    @Test
    fun autoBrowseTree_mapTrackRoundTripsReplayGainAndAlbumContextExtras() {
        val track = FakeCoreClient.sampleTrack(
            id = "rg-track",
            rgTrackGain = -7.25f,
            rgAlbumGain = -5.5f,
            rgTrackPeak = 0.94f,
            rgAlbumPeak = 0.99f,
        )
        val item = AutoBrowseTree.mapTrack(
            track = track,
            artAuthority = "org.soulbeet.test.art",
            isAlbumContext = true,
        )
        val extras = item.mediaMetadata.extras
        val parsed = AutoBrowseTree.replayGainFromExtras(extras)
        assertNotNull(parsed)
        assertEquals(-7.25f, parsed!!.trackGain!!, 1e-5f)
        assertEquals(-5.5f, parsed.albumGain!!, 1e-5f)
        assertEquals(0.94f, parsed.trackPeak!!, 1e-5f)
        assertEquals(0.99f, parsed.albumPeak!!, 1e-5f)
        assertTrue(AutoBrowseTree.isAlbumContextFromExtras(extras))
    }

    @Test
    fun autoBrowseTree_inferAlbumContextRequiresTwoOrMoreTracksFromSameAlbumId() {
        val a1 = FakeCoreClient.sampleTrack(id = "t1").copy(albumId = "al-1")
        val a2 = FakeCoreClient.sampleTrack(id = "t2").copy(albumId = "al-1")
        val b1 = FakeCoreClient.sampleTrack(id = "t3").copy(albumId = "al-2")
        val noAlbum = FakeCoreClient.sampleTrack(id = "t4").copy(albumId = null)

        assertFalse(AutoBrowseTree.inferAlbumContext(emptyList()))
        assertFalse(AutoBrowseTree.inferAlbumContext(listOf(a1)))
        assertTrue(AutoBrowseTree.inferAlbumContext(listOf(a1, a2)))
        assertFalse(AutoBrowseTree.inferAlbumContext(listOf(a1, b1)))
        assertFalse(AutoBrowseTree.inferAlbumContext(listOf(noAlbum, noAlbum)))
    }
}
