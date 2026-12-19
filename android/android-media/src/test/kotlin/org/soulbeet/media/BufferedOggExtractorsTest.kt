package org.soulbeet.media

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.extractor.DiscardingTrackOutput
import androidx.media3.extractor.Extractor
import androidx.media3.extractor.ExtractorOutput
import androidx.media3.extractor.ExtractorsFactory
import androidx.media3.extractor.ForwardingSeekMap
import androidx.media3.extractor.SeekMap
import androidx.media3.extractor.SeekPoint
import androidx.media3.extractor.TrackOutput
import androidx.media3.extractor.mp3.Mp3Extractor
import androidx.media3.extractor.ogg.OggExtractor
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class BufferedOggExtractorsTest {
    private val uri = SoulbeetDataSourceFactory.trackUri("song/1")
    private val unknown = SeekMap.Unseekable(C.TIME_UNSET)

    private fun extract(mime: String, nativeMap: SeekMap, duration: (String) -> Long?): SeekMap {
        val ogg = object : OggExtractor() {
            override fun init(output: ExtractorOutput) {
                output.track(0, C.TRACK_TYPE_AUDIO).format(Format.Builder().setSampleMimeType(mime).build())
                output.endTracks()
                output.seekMap(nativeMap)
            }
        }
        val factory = BufferedOggExtractors(ExtractorsFactory { arrayOf(ogg) }, duration)
        lateinit var result: SeekMap
        factory.createExtractors(uri, emptyMap()).single().init(object : ExtractorOutput {
            override fun track(id: Int, type: Int): TrackOutput = DiscardingTrackOutput()
            override fun endTracks() = Unit
            override fun seekMap(seekMap: SeekMap) { result = seekMap }
        })
        return result
    }

    @Test
    fun sequentialOpusUsesSegmentDurationAndAlwaysRestartsAtByteZeroOnAMiss() {
        val map = extract(MimeTypes.AUDIO_OPUS, unknown) { id ->
            assertEquals("song/1", id)
            110_000L
        }
        assertTrue(map.isSeekable)
        assertEquals(110_000_000L, map.durationUs)
        for (target in listOf(0L, 17_000_000L, 105_000_000L)) {
            assertEquals(SeekMap.SeekPoints(SeekPoint.START), map.getSeekPoints(target))
        }
    }

    @Test
    fun nativeMapsAndOtherOggCodecsNeverRequestASequentialDuration() {
        val native = object : ForwardingSeekMap(unknown) {
            override fun isSeekable() = true
        }
        assertSame(native, extract(MimeTypes.AUDIO_OPUS, native) { error("Already seekable") })
        assertSame(unknown, extract(MimeTypes.AUDIO_VORBIS, unknown) { error("Not Opus") })
    }

    @Test
    fun absentAndInvalidSegmentLengthsLeaveTheStreamUnseekable() {
        for (duration in listOf(null, 0L, -1L, Long.MAX_VALUE)) {
            assertSame(unknown, extract(MimeTypes.AUDIO_OPUS, unknown) { duration })
        }
    }

    @Test
    fun onlyInternalTrackUrisAndOggExtractorsAreWrapped() {
        val ogg = OggExtractor()
        val mp3 = Mp3Extractor()
        val delegate = ExtractorsFactory { arrayOf<Extractor>(ogg, mp3) }
        val factory = BufferedOggExtractors(delegate) { error("Unexpected duration lookup") }
        assertSame(ogg, factory.createExtractors().first())
        assertSame(ogg, factory.createExtractors(Uri.parse("https://example.test/live"), emptyMap()).first())
        assertSame(mp3, factory.createExtractors(uri, emptyMap()).last())
    }
}
