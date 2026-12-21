package org.soulbeet.media

import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata

/** Legacy MediaBrowser requests one unpaged list, then truncates it to a 256 KiB parcel. */
internal data class AutoTrackRange(val parent: String, val start: Int, val endExclusive: Int) {
    fun item(): MediaItem = MediaItem.Builder()
        .setMediaId("range:$start:$endExclusive:$parent")
        .setMediaMetadata(
            MediaMetadata.Builder()
                .setTitle("Songs ${start + 1}–$endExclusive")
                .setIsBrowsable(true)
                .setIsPlayable(false)
                .setMediaType(MediaMetadata.MEDIA_TYPE_FOLDER_MIXED)
                .build(),
        )
        .build()

    companion object {
        const val PAGE_SIZE = 40

        fun supports(id: String): Boolean =
            id.startsWith(AutoBrowseTree.PREFIX_PLAYLIST) || id.startsWith(AutoBrowseTree.PREFIX_ALBUM) ||
                id == AutoBrowseTree.LIB_OFFLINE || id == AutoBrowseTree.FOR_YOU_TRIAGE

        fun parse(id: String): AutoTrackRange? {
            if (!id.startsWith("range:")) return null
            val parts = id.split(':', limit = 4)
            if (parts.size != 4 || !supports(parts.last())) return null
            val start = parts[1].toIntOrNull() ?: return null
            val end = parts[2].toIntOrNull() ?: return null
            if (start < 0 || end <= start) return null
            return AutoTrackRange(parts.last(), start, end)
        }

        /** Bound each level even for very large collections. */
        fun folders(parent: String, start: Int, count: Int, slots: Int = PAGE_SIZE): List<MediaItem> {
            var width = PAGE_SIZE
            while (count.toLong() > width.toLong() * slots) width *= PAGE_SIZE
            return (0 until count step width).map { offset ->
                AutoTrackRange(parent, start + offset, start + offset + minOf(width, count - offset)).item()
            }
        }
    }
}
