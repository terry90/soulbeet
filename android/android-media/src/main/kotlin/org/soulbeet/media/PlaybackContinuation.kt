package org.soulbeet.media

import android.os.Bundle
import androidx.media3.common.MediaItem
import org.soulbeet.core.FfiActiveDiscoveryPlay

/** A legacy continuation has no checkpoint and cannot gain preview permission on resume. */
data class PlaybackContinuation(
    val activePlay: FfiActiveDiscoveryPlay?,
    val wasPreview: Boolean = activePlay?.isPreview == true,
) {
    fun attachTo(item: MediaItem): MediaItem {
        val fields = Bundle()
        fields.putBoolean(TRANSFER, true)
        fields.putBoolean("wasPreview", wasPreview)
        activePlay?.let { play ->
            fields.putString("playId", play.playId)
            fields.putString("songId", play.songId)
            fields.putString("discoveryTrackId", play.discoveryTrackId)
            fields.putLong("startedAtMs", play.startedAtMs)
            fields.putString("expectedServer", play.expectedServer)
            fields.putString("expectedUserId", play.expectedUserId)
            play.generation?.let { fields.putLong("generation", it) }
            play.isPreview?.let { fields.putBoolean("isPreview", it) }
            fields.putLong("listenedMs", play.listenedMs.toLong())
            fields.putBoolean("submitted", play.submitted)
        }
        return item.buildUpon().setRequestMetadata(
            MediaItem.RequestMetadata.Builder().setExtras(fields).build(),
        ).build()
    }

    companion object {
        private const val TRANSFER = "org.soulbeet.media.TRANSFER"

        internal fun from(item: MediaItem?): PlaybackContinuation? {
            val fields = item?.requestMetadata?.extras ?: return null
            if (!fields.getBoolean(TRANSFER)) return null
            val wasPreview = fields.getBoolean("wasPreview")
            val playId = fields.getString("playId") ?: return PlaybackContinuation(null, wasPreview)
            return PlaybackContinuation(
                FfiActiveDiscoveryPlay(
                    playId = playId,
                    songId = fields.getString("songId").orEmpty(),
                    discoveryTrackId = fields.getString("discoveryTrackId"),
                    startedAtMs = fields.getLong("startedAtMs"),
                    expectedServer = fields.getString("expectedServer").orEmpty(),
                    expectedUserId = fields.getString("expectedUserId").orEmpty(),
                    generation = fields.getLong("generation").takeIf { fields.containsKey("generation") },
                    isPreview = fields.getBoolean("isPreview").takeIf { fields.containsKey("isPreview") },
                    listenedMs = fields.getLong("listenedMs").toULong(),
                    submitted = fields.getBoolean("submitted"),
                ),
                wasPreview,
            )
        }
    }
}
