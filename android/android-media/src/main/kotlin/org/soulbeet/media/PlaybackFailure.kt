package org.soulbeet.media

import androidx.annotation.StringRes
import androidx.media3.common.PlaybackException
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.ContentDataSource
import androidx.media3.datasource.FileDataSource
import androidx.media3.datasource.HttpDataSource
import org.soulbeet.core.FfiException

/** What helps against a [PlaybackFailure]. */
enum class FailureAction(@StringRes val label: Int) {
    RETRY(R.string.errors_retry),
    GO_ONLINE(R.string.player_go_online),
}

/** Why the current song does not play: the causes of `ui/src/playback_recovery.rs`. */
enum class PlaybackFailure(
    @StringRes val label: Int,
    @StringRes val detail: Int,
    val action: FailureAction?,
) {
    LOAD(R.string.player_failed_load, R.string.player_failed_load_detail, FailureAction.RETRY),
    OFFLINE(R.string.player_failed_offline, R.string.player_failed_offline_detail, FailureAction.RETRY),
    SERVER(R.string.player_failed_server, R.string.player_failed_server_detail, FailureAction.RETRY),
    OFFLINE_ONLY(
        R.string.player_failed_offline_only,
        R.string.player_failed_offline_only_detail,
        FailureAction.GO_ONLINE,
    ),
    /** Nothing in this app connects a music server, so the words say where, and Retry asks again. */
    NO_SERVER(R.string.player_failed_no_server, R.string.player_failed_no_server_tv, FailureAction.RETRY),
    MISSING(R.string.player_failed_missing, R.string.player_failed_missing_detail, null),
    ;

    companion object {
        fun fromSubsonicCode(code: Long): PlaybackFailure = when (code) {
            in 40L..44L -> NO_SERVER
            70L -> MISSING
            else -> LOAD
        }

        fun fromHttpStatus(status: Int): PlaybackFailure = when (status) {
            401, 403 -> NO_SERVER
            in 502..504 -> SERVER
            else -> LOAD
        }
    }
}

/** What stands in place of the artist while the current song does not play. */
sealed interface PlaybackNotice {
    @get:StringRes
    val label: Int

    @get:StringRes
    val detail: Int get() = label

    /** The player asks again without the listener. */
    data object Trying : PlaybackNotice {
        override val label = R.string.player_trying_again
    }

    /** The listener asked again. */
    data object Retrying : PlaybackNotice {
        override val label = R.string.player_retrying
    }

    data class Failed(val cause: PlaybackFailure) : PlaybackNotice {
        override val label get() = cause.label
        override val detail get() = cause.detail
    }
}

/** A song the player left for a saved one, with the [message] that says why. */
data class SkippedSong(val title: String, @StringRes val message: Int = R.string.player_skipped_to_saved)

/** Automatic attempts at the current song. They end after two, also when each plays for a moment. */
internal class AutomaticAttempts {
    private var used = 0
    private var failedAtMs = 0L

    /** The wait before the next attempt, or null when only the listener can help. */
    fun nextDelayMs(positionMs: Long): Long? {
        if (positionMs - failedAtMs >= SETTLED_MS) used = 0
        failedAtMs = positionMs
        return DELAYS_MS.getOrNull(used)?.also { used++ }
    }

    fun reset() {
        used = 0
        failedAtMs = 0L
    }

    companion object {
        const val FIRST_DELAY_MS = 1_000L
        private val DELAYS_MS = longArrayOf(FIRST_DELAY_MS, 2_000L)
        private const val SETTLED_MS = 30_000L
    }
}

/** The cause the listener reads. Never the message of [error], which can name the server. */
@UnstableApi
internal fun playbackFailureOf(error: Throwable, offlineOnly: Boolean, online: Boolean): PlaybackFailure {
    val unreachable = if (online) PlaybackFailure.SERVER else PlaybackFailure.OFFLINE
    for (cause in generateSequence(error) { it.cause }.take(8)) {
        return when (cause) {
            is StreamPolicyException -> cause.failure
            is OfflineTrackUnavailableException, is FfiException.Offline -> when {
                offlineOnly -> PlaybackFailure.OFFLINE_ONLY
                online -> PlaybackFailure.LOAD
                else -> PlaybackFailure.OFFLINE
            }
            is HttpDataSource.InvalidResponseCodeException -> PlaybackFailure.fromHttpStatus(cause.responseCode)
            is FfiException.ServerHttp -> PlaybackFailure.fromHttpStatus(cause.status.toInt())
            is FfiException.Subsonic -> PlaybackFailure.fromSubsonicCode(cause.code)
            is FfiException.NotConfigured -> PlaybackFailure.NO_SERVER
            is FfiException.Http -> unreachable
            is FileDataSource.FileDataSourceException,
            is ContentDataSource.ContentDataSourceException,
            -> PlaybackFailure.LOAD
            else -> continue
        }
    }
    val network = error is PlaybackException && PlaybackErrorPolicy.isNetworkFailure(error)
    return if (network) unreachable else PlaybackFailure.LOAD
}
