package org.soulbeet.media

import androidx.media3.common.C
import androidx.media3.common.PlaybackException
import androidx.media3.common.Tracks
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.HttpDataSource
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy.LoadErrorInfo

@UnstableApi
internal class StreamPolicyException(
    message: String,
    dataSpec: DataSpec,
    val failure: PlaybackFailure = PlaybackFailure.LOAD,
) :
    HttpDataSource.HttpDataSourceException(
        message,
        dataSpec,
        PlaybackException.ERROR_CODE_IO_NO_PERMISSION,
        HttpDataSource.HttpDataSourceException.TYPE_OPEN,
    )

/** Decides by the cause the listener reads, so an attempt never contradicts the message. */
@UnstableApi
internal object PlaybackErrorPolicy : DefaultLoadErrorHandlingPolicy() {
    override fun getRetryDelayMsFor(loadErrorInfo: LoadErrorInfo): Long {
        val error = loadErrorInfo.exception
        val settled = when (playbackFailureOf(error, offlineOnly = false, online = true)) {
            PlaybackFailure.NO_SERVER, PlaybackFailure.MISSING -> true
            else -> error is StreamPolicyException
        }
        return if (settled) C.TIME_UNSET else super.getRetryDelayMsFor(loadErrorInfo)
    }

    /** Whether the cause can pass without the listener. */
    fun shouldRetry(failure: PlaybackFailure): Boolean =
        failure == PlaybackFailure.SERVER || failure == PlaybackFailure.OFFLINE

    fun shouldSkipToCachedTrack(error: PlaybackException, failure: PlaybackFailure, offline: Boolean): Boolean =
        error.cause !is StreamPolicyException && when (failure) {
            PlaybackFailure.LOAD -> offline || error.cause is OfflineTrackUnavailableException
            PlaybackFailure.OFFLINE_ONLY -> true
            else -> shouldRetry(failure)
        }

    /** Whether this device cannot read the format of the song, which another format can solve. */
    fun isFormatFailure(error: PlaybackException): Boolean =
        error.errorCode == PlaybackException.ERROR_CODE_PARSING_CONTAINER_UNSUPPORTED ||
            error.errorCode == PlaybackException.ERROR_CODE_DECODER_INIT_FAILED ||
            error.errorCode == PlaybackException.ERROR_CODE_DECODING_FORMAT_UNSUPPORTED ||
            error.errorCode == PlaybackException.ERROR_CODE_DECODING_FORMAT_EXCEEDS_CAPABILITIES

    /** Media3 plays a song it has no decoder for as silence, without an error. */
    fun isSilent(tracks: Tracks): Boolean =
        tracks.containsType(C.TRACK_TYPE_AUDIO) && !tracks.isTypeSupported(C.TRACK_TYPE_AUDIO, true)

    internal fun isNetworkFailure(error: PlaybackException): Boolean =
        error.errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED ||
            error.errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT ||
            error.errorCode == PlaybackException.ERROR_CODE_IO_UNSPECIFIED ||
            error.errorCode == PlaybackException.ERROR_CODE_TIMEOUT
}
