package org.soulbeet.media

import androidx.media3.common.C
import androidx.media3.common.PlaybackException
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

@UnstableApi
internal object PlaybackErrorPolicy : DefaultLoadErrorHandlingPolicy() {
    override fun getRetryDelayMsFor(loadErrorInfo: LoadErrorInfo): Long =
        if (loadErrorInfo.exception is StreamPolicyException) C.TIME_UNSET
        else super.getRetryDelayMsFor(loadErrorInfo)

    fun shouldRetry(error: PlaybackException): Boolean {
        if (error.cause is StreamPolicyException || error.cause is OfflineTrackUnavailableException) return false
        if (error.errorCode == PlaybackException.ERROR_CODE_IO_BAD_HTTP_STATUS) {
            val httpCause = error.cause as? HttpDataSource.InvalidResponseCodeException
            return httpCause != null && httpCause.responseCode in setOf(502, 503, 504)
        }
        return isNetworkFailure(error)
    }

    fun shouldSkipToCachedTrack(error: PlaybackException, offline: Boolean): Boolean =
        error.cause !is StreamPolicyException &&
            (offline || error.cause is OfflineTrackUnavailableException || isNetworkFailure(error))

    internal fun isNetworkFailure(error: PlaybackException): Boolean =
        error.errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_FAILED ||
            error.errorCode == PlaybackException.ERROR_CODE_IO_NETWORK_CONNECTION_TIMEOUT ||
            error.errorCode == PlaybackException.ERROR_CODE_IO_UNSPECIFIED ||
            error.errorCode == PlaybackException.ERROR_CODE_TIMEOUT
}
