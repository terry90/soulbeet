package org.soulbeet.media

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class StreamBufferTest {
    @Test
    fun severalShortPreloadsFitTogetherAndTheOldestStreamIsEvictedAsAWhole() {
        val pool = StreamBuffer.Pool()
        val block = ByteArray(64 * 1024)
        fun preload(count: Int) = StreamBuffer(pool).apply {
            repeat(count) { write(it * block.size.toLong(), block, 0, block.size) }
            finishChunked(count * block.size.toLong())
        }
        val current = preload(64)
        val next = preload(32)
        val third = preload(96)
        assertTrue(next.hasCompleteStream())
        assertTrue(third.hasCompleteStream())
        assertTrue(current.hasCompleteStream())
        preload(1)
        assertFalse(next.hasCompleteStream())
        assertFalse(next.contains(0L))
        assertTrue(current.hasCompleteStream())
        assertTrue(third.hasCompleteStream())
    }

    @Test
    fun disjointRangesNeverServeAnUnreadGap() {
        val buffer = StreamBuffer()
        val bytes = "0123456789".toByteArray()
        buffer.write(0L, bytes, 0, 3)
        buffer.write(8L, bytes, 8, 2)
        buffer.setLength(10L)
        assertTrue(buffer.contains(0L))
        assertTrue(buffer.contains(9L))
        assertEquals(8L, buffer.nextBufferedPosition(3L))
        assertFalse(buffer.contains(6L))
        assertEquals(0, buffer.read(6L, ByteArray(4), 0, 4))
        assertFalse(buffer.hasCompleteStream())
        buffer.write(0L, bytes, 0, 8)
        assertTrue(buffer.hasCompleteStream())
        val result = ByteArray(10)
        assertEquals(10, buffer.read(0L, result, 0, 10))
        assertArrayEquals(bytes, result)
    }

    @Test
    fun anOversizedChunkedResponseCannotMasqueradeAsACompleteFile() {
        val buffer = StreamBuffer()
        val block = ByteArray(64 * 1024)
        repeat(97) { index -> buffer.write(index * block.size.toLong(), block, 0, block.size) }
        buffer.finishChunked(97L * block.size)
        assertEquals(-1L, buffer.size)
        assertFalse(buffer.hasCompleteStream())
        assertFalse(buffer.contains(0L))
    }

    @Test
    fun partialReadsAtPageBoundariesPreserveTheExactBytes() {
        val buffer = StreamBuffer()
        val bytes = ByteArray(130_000) { (it % 239).toByte() }
        buffer.write(0L, bytes, 0, 10_000)
        buffer.write(10_000L, bytes, 10_000, 120_000)
        buffer.finishChunked(bytes.size.toLong())
        assertTrue(buffer.hasCompleteStream())
        val result = ByteArray(500)
        val count = buffer.read(65_400L, result, 0, result.size)
        assertEquals(result.size - count, buffer.read(65_400L + count, result, count, result.size - count))
        assertArrayEquals(bytes.copyOfRange(65_400, 65_900), result)
        buffer.setLength(100L)
        assertFalse(buffer.contains(0L))
    }
}
