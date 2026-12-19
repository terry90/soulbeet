package org.soulbeet.media

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.Format
import androidx.media3.common.MimeTypes
import androidx.media3.common.util.UnstableApi
import androidx.media3.extractor.Extractor
import androidx.media3.extractor.ExtractorOutput
import androidx.media3.extractor.ExtractorsFactory
import androidx.media3.extractor.SeekMap
import androidx.media3.extractor.SeekPoint
import androidx.media3.extractor.TrackOutput
import androidx.media3.extractor.ogg.OggExtractor

@OptIn(UnstableApi::class)
internal class BufferedOggExtractors(
    private val delegate: ExtractorsFactory,
    private val sequentialDurationMs: (String) -> Long?,
) : ExtractorsFactory by delegate {
    override fun createExtractors(uri: Uri, responseHeaders: Map<String, List<String>>): Array<Extractor> {
        val extractors = delegate.createExtractors(uri, responseHeaders)
        val trackId = SoulbeetDataSourceFactory.extractTrackIdFromUri(uri) ?: return extractors
        return Array(extractors.size) { index ->
            val extractor = extractors[index]
            if (extractor is OggExtractor) {
                object : Extractor by extractor {
                    override fun getUnderlyingImplementation(): Extractor = extractor

                    override fun init(output: ExtractorOutput) {
                        extractor.init(OpusOutput(output) { sequentialDurationMs(trackId) })
                    }
                }
            } else {
                extractor
            }
        }
    }

    private class OpusOutput(
        private val output: ExtractorOutput,
        private val durationMs: () -> Long?,
    ) : ExtractorOutput by output {
        private var opus = false

        override fun track(id: Int, type: Int): TrackOutput {
            val track = output.track(id, type)
            if (type != C.TRACK_TYPE_AUDIO) return track
            return object : TrackOutput by track {
                override fun format(format: Format) {
                    opus = format.sampleMimeType == MimeTypes.AUDIO_OPUS
                    track.format(format)
                }
            }
        }

        override fun seekMap(seekMap: SeekMap) {
            val duration = if (opus && !seekMap.isSeekable) durationMs() else null
            if (duration == null || duration <= 0L || duration > Long.MAX_VALUE / 1_000L) {
                output.seekMap(seekMap)
                return
            }
            // Media3 checks retained samples only for seekable, finite media. On a miss,
            // decoding must start at the actual Ogg header, never an estimated byte offset.
            output.seekMap(object : SeekMap {
                override fun isSeekable() = true
                override fun getDurationUs() = duration * 1_000L
                override fun getSeekPoints(timeUs: Long) = SeekMap.SeekPoints(SeekPoint.START)
            })
        }
    }
}
