package org.soulbeet.media

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSource
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpUtil
import java.io.EOFException
import java.io.IOException
import java.util.BitSet

/**
 * Bytes already read by the player. Keep a bounded pool for playback and preloading in memory.
 * Media3 releases the next period on every seek, even when it will immediately prepare it again.
 * A prefix alone isn't enough: the Ogg extractor also probes the end before reading the audio.
 */
internal class StreamBuffer(private val pool: Pool = Pool()) {
    private class Page {
        val bytes = ByteArray(PAGE_SIZE)
        // A header read and an end probe can leave a hole within the same page.
        val present = BitSet(PAGE_SIZE)
    }

    // Share 12 MiB across streams. Media3 may prepare more than one short song ahead.
    // Evict whole streams so a partial chunked response can never masquerade as complete.
    internal class Pool {
        private val streams = LinkedHashSet<StreamBuffer>()
        private var pageCount = 0

        fun touch(stream: StreamBuffer) {
            streams.remove(stream)
            streams.add(stream)
        }

        fun allocate(stream: StreamBuffer) {
            touch(stream)
            if (pageCount >= 2 * MAX_PAGES) discard(streams.first())
            pageCount++
        }

        fun discard(stream: StreamBuffer) {
            streams.remove(stream)
            pageCount -= stream.pages.size
            stream.pages.clear()
            stream.size = -1L
        }
    }

    private val pages = mutableMapOf<Long, Page>()
    @Volatile var size = -1L
        private set

    fun setLength(length: Long) = synchronized(pool) {
        if (size >= 0L && size != length) pool.discard(this)
        size = length
    }

    fun finishChunked(length: Long) = synchronized(pool) {
        // Unknown-length streams cannot fill a gap with a byte range. Only advertise
        // the size once the entire response, including the last byte, is in memory.
        if (hasCompleteStream(length)) size = length else pool.discard(this)
    }

    fun hasCompleteStream(length: Long = size): Boolean = synchronized(pool) {
        if (length !in 1L..MAX_BYTES) return false
        var pos = 0L
        while (pos < length) {
            val page = pages[pos / PAGE_SIZE] ?: return false
            if (page.present.nextClearBit(0) < minOf(PAGE_SIZE.toLong(), length - pos)) return false
            pos += PAGE_SIZE
        }
        pool.touch(this)
        true
    }

    fun contains(position: Long): Boolean = synchronized(pool) {
        val page = pages[position / PAGE_SIZE] ?: return false
        pool.touch(this)
        page.present[(position % PAGE_SIZE).toInt()]
    }

    fun nextBufferedPosition(position: Long): Long? = synchronized(pool) {
        var next = Long.MAX_VALUE
        for ((index, page) in pages) {
            val base = index * PAGE_SIZE
            if (base + PAGE_SIZE <= position || base >= next) continue
            val start = page.present.nextSetBit((position - base).coerceAtLeast(0L).toInt())
            if (start >= 0) next = base + start
        }
        next.takeIf { it != Long.MAX_VALUE }
    }

    fun read(position: Long, target: ByteArray, offset: Int, length: Int): Int = synchronized(pool) {
        val page = pages[position / PAGE_SIZE] ?: return 0
        val start = (position % PAGE_SIZE).toInt()
        val count = minOf(length, page.present.nextClearBit(start) - start)
        if (count == 0) return 0
        page.bytes.copyInto(target, offset, start, start + count)
        count
    }

    fun write(position: Long, source: ByteArray, offset: Int, length: Int): Unit = synchronized(pool) {
        var copied = 0
        while (copied < length) {
            val pos = position + copied
            val index = pos / PAGE_SIZE
            val page = pages.getOrPut(index) {
                if (pages.size >= MAX_PAGES) return
                pool.allocate(this)
                Page()
            }
            val start = (pos % PAGE_SIZE).toInt()
            val count = minOf(PAGE_SIZE - start, length - copied)
            page.present.set(start, start + count)
            source.copyInto(page.bytes, start, offset + copied, offset + copied + count)
            copied += count
        }
    }

    private companion object {
        const val PAGE_SIZE = 64 * 1024
        const val MAX_PAGES = 96
        const val MAX_BYTES = PAGE_SIZE.toLong() * MAX_PAGES
    }
}

/** Created after the normal account, offline and session checks, once per source open. */
@OptIn(UnstableApi::class)
internal class BufferedStreamDataSource(
    private val upstream: DataSource,
    private val buffer: StreamBuffer,
    private val beforeResume: () -> Unit,
) : DataSource by upstream {
    private lateinit var spec: DataSpec
    private var position = 0L
    private var upstreamOpen = false
    private var upstreamEnd = C.LENGTH_UNSET.toLong()
    private var end = C.LENGTH_UNSET.toLong()

    override fun open(dataSpec: DataSpec): Long {
        spec = dataSpec
        position = spec.position
        val size = buffer.size
        if (size > position) {
            end = if (spec.length < 0L) size else minOf(size, position + spec.length)
            if (buffer.contains(position)) return end - position
        }
        return openUpstream()
    }

    private fun openUpstream(): Long {
        // A probe may already have fetched the end of the song. Fill only the gap.
        val next = buffer.nextBufferedPosition(position)?.takeIf { it > position && it < end }
        val request = if (next != null) {
            spec.subrange(position - spec.position, next - position)
        } else {
            spec.subrange(position - spec.position)
        }
        upstreamOpen = true
        // Media3's OkHttp source reports an unknown length for chunked byte ranges.
        val length = upstream.open(request).takeIf { it >= 0L }
            ?: HttpUtil.getContentLength(null, upstream.responseHeaders["Content-Range"]?.firstOrNull())
        upstreamEnd = if (length < 0L) C.LENGTH_UNSET.toLong() else position + length
        if (request.length < 0L && upstreamEnd >= 0L) {
            buffer.setLength(upstreamEnd)
        }
        if (end >= 0L && upstreamEnd != (next ?: end)) throw IOException("Stream length changed during playback")
        if (end < 0L) end = upstreamEnd
        return if (end < 0L) C.LENGTH_UNSET.toLong() else end - position
    }

    override fun getUri(): Uri? = if (upstreamOpen) upstream.uri else spec.uri

    override fun read(target: ByteArray, offset: Int, length: Int): Int {
        if (length == 0) return 0
        if (end >= 0L && position >= end) return C.RESULT_END_OF_INPUT
        if (upstreamOpen && upstreamEnd >= 0L && position >= upstreamEnd) close()
        if (!upstreamOpen) {
            val count = buffer.read(position, target, offset, minOf(length.toLong(), end - position).toInt())
            if (count > 0) {
                position += count
                return count
            }
            // The player has consumed the retained prefix. Resume at the first missing byte.
            beforeResume()
            openUpstream()
        }
        val count = upstream.read(target, offset, length)
        if (count > 0) {
            buffer.write(position, target, offset, count)
            position += count
        } else if (count == C.RESULT_END_OF_INPUT && position < upstreamEnd) {
            throw EOFException("Stream ended before the requested range was complete")
        } else if (count == C.RESULT_END_OF_INPUT && end < 0L && spec.position == 0L && spec.length < 0L) {
            // A cancelled or failed chunked transfer must never become seekable.
            buffer.finishChunked(position)
        }
        return count
    }

    override fun close() {
        if (upstreamOpen) upstream.close()
        upstreamOpen = false
    }
}
