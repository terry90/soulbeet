package org.soulbeet.media

import android.content.Context
import android.os.Bundle
import android.os.SystemClock
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.CommandButton
import androidx.media3.session.SessionCommand
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.corebindings.CoreClient
import java.util.UUID

/**
 * The second button. Track Radio is the default. Listeners can opt into a one-star rating and skip
 * in Settings, and on a Discovery song that button is Drop.
 */
enum class LibrarySecondaryAction {
    DISLIKE_SKIP,
    START_RADIO,
}

/**
 * Live curation state of the currently playing track used to compute the 2-slot custom action bar.
 */
data class TrackActionContext(
    val trackId: String,
    val isPendingDiscovery: Boolean,
    val isStarred: Boolean,
    val userRating: Int = 0,
    val discoveryTrackId: String? = null,
    /** It came with a seasonal mix and is not in the library yet. Its heart adds it there. */
    val isSeasonal: Boolean = false,
)

/** Late catalog IDs refine the write target without changing the displayed action. */
internal fun TrackActionContext.sameControls(other: TrackActionContext?): Boolean =
    other != null && copy(discoveryTrackId = other.discoveryTrackId) == other

/**
 * Legacy controllers replay the custom action string without the command's extras. Give each
 * displayed occurrence its own command IDs, including repeats of the same recording. The same
 * bindings feed the notification and Auto because older car hosts use the framework layout.
 */
@OptIn(UnstableApi::class)
internal class TrackActionBindings(
    val context: TrackActionContext?,
    val secondary: LibrarySecondaryAction,
    val generation: Long,
    val allowRadio: Boolean = true,
    resourceContext: Context? = null,
    val localeTag: String? = null,
) {
    private val id = UUID.randomUUID()
    private val actions = mutableMapOf<String, String>()
    private var pending = false

    @Volatile
    var active = true
        private set

    fun retire() {
        active = false
    }

    val layout = AutoCustomActions.buildCustomLayout(
        trackContext = context,
        secondaryLibraryAction = secondary,
        allowRadio = allowRadio,
        context = resourceContext,
    ) { command ->
        val key = "${command.customAction}/$id"
        actions[key] = command.customAction
        SessionCommand(key, Bundle.EMPTY)
    }

    /** Claim before any suspension, including waiting for the core to start. */
    fun claim(command: String, localTrackId: String?): String? {
        if (!active || context == null || pending) return null
        val action = actions[command] ?: command.takeIf {
            localTrackId == context.trackId && AutoCustomActions.PHONE_COMMANDS.any { it.customAction == command }
        } ?: return null
        pending = true
        return action
    }

    fun release() {
        pending = false
    }
}

/**
 * The approved time lock: a decision that changed the song puts the next one under the finger, and
 * for this long no press counts there.
 */
class SongDecisionLock(private val now: () -> Long = SystemClock::elapsedRealtime) {
    @Volatile
    private var until = 0L

    val isClosed: Boolean get() = now() < until

    fun close(forMs: Long = NEXT_SONG_LOCK_MS) {
        until = now() + forMs
    }

    companion object {
        const val NEXT_SONG_LOCK_MS = 600L
    }
}

@OptIn(UnstableApi::class)
object AutoCustomActions {

    /** Connection hint of the controller behind the app's own screens. */
    const val HINT_APP_SCREENS: String = "org.soulbeet.media.hint.APP_SCREENS"

    const val ACTION_KEEP_DISCOVERY: String = "org.soulbeet.media.action.KEEP_DISCOVERY"
    const val ACTION_SKIP_DISCOVERY: String = "org.soulbeet.media.action.SKIP_DISCOVERY"
    const val ACTION_DROP_DISCOVERY: String = "org.soulbeet.media.action.DROP_DISCOVERY"
    const val ACTION_STAR_TOGGLE: String = "org.soulbeet.media.action.STAR_TOGGLE"
    const val ACTION_DISLIKE_SKIP: String = "org.soulbeet.media.action.DISLIKE_SKIP"
    const val ACTION_START_RADIO: String = "org.soulbeet.media.action.START_RADIO"

    internal val MOVES_THE_BUTTONS = setOf(ACTION_KEEP_DISCOVERY, ACTION_DROP_DISCOVERY, ACTION_DISLIKE_SKIP)

    const val EXTRA_PLAYBACK_ONLY: String = "org.soulbeet.media.extra.PLAYBACK_ONLY"
    const val ACTION_SET_ENDLESS: String = "org.soulbeet.media.action.SET_ENDLESS"
    const val ACTION_SET_ENDLESS_FEEL: String = "org.soulbeet.media.action.SET_ENDLESS_FEEL"
    const val ACTION_REFRESH_ENDLESS: String = "org.soulbeet.media.action.REFRESH_ENDLESS"
    const val ACTION_PROMOTE_ENDLESS_ITEM: String = "org.soulbeet.media.action.PROMOTE_ENDLESS_ITEM"
    const val ACTION_MOVE_QUEUE_ITEM: String = "org.soulbeet.media.action.MOVE_QUEUE_ITEM"
    const val ACTION_ENQUEUE_NEXT: String = "org.soulbeet.media.action.ENQUEUE_NEXT"
    const val ACTION_ENQUEUE_LAST: String = "org.soulbeet.media.action.ENQUEUE_LAST"
    const val ACTION_REPLACE_UPCOMING: String = "org.soulbeet.media.action.REPLACE_UPCOMING"
    const val ACTION_CUT_QUEUE: String = "org.soulbeet.media.action.CUT_QUEUE"
    const val ACTION_RESTORE_QUEUE_CUT: String = "org.soulbeet.media.action.RESTORE_QUEUE_CUT"
    const val ACTION_FORGET_QUEUE_CUT: String = "org.soulbeet.media.action.FORGET_QUEUE_CUT"
    const val ACTION_LEAVE_PICKS: String = "org.soulbeet.media.action.LEAVE_PICKS"
    const val ACTION_PREPARE_PINNED_SHUFFLE: String = "org.soulbeet.media.action.PREPARE_PINNED_SHUFFLE"
    const val ACTION_SET_SLEEP_TIMER: String = "org.soulbeet.media.action.SET_SLEEP_TIMER"
    const val ACTION_EXTEND_SLEEP_TIMER: String = "org.soulbeet.media.action.EXTEND_SLEEP_TIMER"
    const val ACTION_CANCEL_SLEEP_TIMER: String = "org.soulbeet.media.action.CANCEL_SLEEP_TIMER"

    const val EXTRA_IS_ENDLESS: String = AutoBrowseTree.EXTRA_IS_ENDLESS
    const val EXTRA_REASON_LABEL: String = AutoBrowseTree.EXTRA_REASON_LABEL
    const val EXTRA_ENABLED: String = "org.soulbeet.extra.ENABLED"
    const val EXTRA_FEEL: String = "org.soulbeet.extra.FEEL"
    const val EXTRA_INDEX: String = "org.soulbeet.extra.INDEX"
    const val EXTRA_FROM_INDEX: String = "org.soulbeet.extra.FROM_INDEX"
    const val EXTRA_TO_INDEX: String = "org.soulbeet.extra.TO_INDEX"
    const val EXTRA_CUT_KEY: String = "org.soulbeet.extra.CUT_KEY"
    const val EXTRA_CUT_UP_NEXT: String = "org.soulbeet.extra.CUT_UP_NEXT"
    const val EXTRA_MEDIA_ITEMS: String = "org.soulbeet.extra.MEDIA_ITEMS"
    const val EXTRA_START_INDEX: String = "org.soulbeet.extra.START_INDEX"
    const val EXTRA_EXPECTED_COUNT: String = "org.soulbeet.extra.EXPECTED_COUNT"
    const val EXTRA_ERROR_MESSAGE: String = "org.soulbeet.extra.ERROR_MESSAGE"
    const val EXTRA_SLEEP_MINUTES: String = "org.soulbeet.extra.SLEEP_MINUTES"
    const val EXTRA_SLEEP_END_OF_TRACK: String = "org.soulbeet.extra.SLEEP_END_OF_TRACK"

    val COMMAND_KEEP_DISCOVERY: SessionCommand = SessionCommand(ACTION_KEEP_DISCOVERY, Bundle.EMPTY)
    val COMMAND_DROP_DISCOVERY: SessionCommand = SessionCommand(ACTION_DROP_DISCOVERY, Bundle.EMPTY)
    val COMMAND_SKIP_DISCOVERY: SessionCommand = SessionCommand(ACTION_SKIP_DISCOVERY, Bundle.EMPTY)
    val COMMAND_STAR_TOGGLE: SessionCommand = SessionCommand(ACTION_STAR_TOGGLE, Bundle.EMPTY)
    val COMMAND_DISLIKE_SKIP: SessionCommand = SessionCommand(ACTION_DISLIKE_SKIP, Bundle.EMPTY)
    val COMMAND_START_RADIO: SessionCommand = SessionCommand(ACTION_START_RADIO, Bundle.EMPTY)
    val COMMAND_SET_ENDLESS: SessionCommand = SessionCommand(ACTION_SET_ENDLESS, Bundle.EMPTY)
    val COMMAND_SET_ENDLESS_FEEL: SessionCommand = SessionCommand(ACTION_SET_ENDLESS_FEEL, Bundle.EMPTY)
    val COMMAND_REFRESH_ENDLESS: SessionCommand = SessionCommand(ACTION_REFRESH_ENDLESS, Bundle.EMPTY)
    val COMMAND_PROMOTE_ENDLESS_ITEM: SessionCommand = SessionCommand(ACTION_PROMOTE_ENDLESS_ITEM, Bundle.EMPTY)
    val COMMAND_MOVE_QUEUE_ITEM: SessionCommand = SessionCommand(ACTION_MOVE_QUEUE_ITEM, Bundle.EMPTY)
    val COMMAND_ENQUEUE_NEXT: SessionCommand = SessionCommand(ACTION_ENQUEUE_NEXT, Bundle.EMPTY)
    val COMMAND_ENQUEUE_LAST: SessionCommand = SessionCommand(ACTION_ENQUEUE_LAST, Bundle.EMPTY)
    val COMMAND_REPLACE_UPCOMING: SessionCommand = SessionCommand(ACTION_REPLACE_UPCOMING, Bundle.EMPTY)
    val COMMAND_CUT_QUEUE: SessionCommand = SessionCommand(ACTION_CUT_QUEUE, Bundle.EMPTY)
    val COMMAND_RESTORE_QUEUE_CUT: SessionCommand = SessionCommand(ACTION_RESTORE_QUEUE_CUT, Bundle.EMPTY)
    val COMMAND_FORGET_QUEUE_CUT: SessionCommand = SessionCommand(ACTION_FORGET_QUEUE_CUT, Bundle.EMPTY)
    val COMMAND_LEAVE_PICKS: SessionCommand = SessionCommand(ACTION_LEAVE_PICKS, Bundle.EMPTY)
    val COMMAND_PREPARE_PINNED_SHUFFLE: SessionCommand = SessionCommand(ACTION_PREPARE_PINNED_SHUFFLE, Bundle.EMPTY)
    val COMMAND_SET_SLEEP_TIMER: SessionCommand = SessionCommand(ACTION_SET_SLEEP_TIMER, Bundle.EMPTY)
    val COMMAND_EXTEND_SLEEP_TIMER: SessionCommand = SessionCommand(ACTION_EXTEND_SLEEP_TIMER, Bundle.EMPTY)
    val COMMAND_CANCEL_SLEEP_TIMER: SessionCommand = SessionCommand(ACTION_CANCEL_SLEEP_TIMER, Bundle.EMPTY)

    val PHONE_COMMANDS = listOf(
        COMMAND_KEEP_DISCOVERY,
        COMMAND_DROP_DISCOVERY,
        COMMAND_STAR_TOGGLE,
        COMMAND_START_RADIO,
    )

    val QUEUE_AND_TIMER_COMMANDS: List<SessionCommand> = listOf(
        COMMAND_SET_ENDLESS,
        COMMAND_SET_ENDLESS_FEEL,
        COMMAND_REFRESH_ENDLESS,
        COMMAND_PROMOTE_ENDLESS_ITEM,
        COMMAND_MOVE_QUEUE_ITEM,
        COMMAND_ENQUEUE_NEXT,
        COMMAND_ENQUEUE_LAST,
        COMMAND_REPLACE_UPCOMING,
        COMMAND_CUT_QUEUE,
        COMMAND_RESTORE_QUEUE_CUT,
        COMMAND_FORGET_QUEUE_CUT,
        COMMAND_LEAVE_PICKS,
        COMMAND_PREPARE_PINNED_SHUFFLE,
        COMMAND_SET_SLEEP_TIMER,
        COMMAND_EXTEND_SLEEP_TIMER,
        COMMAND_CANCEL_SLEEP_TIMER,
    )

    /**
     * Offer at most two actions. A downloads-only queue cannot start Track Radio.
     */
    fun buildCustomLayout(
        trackContext: TrackActionContext?,
        secondaryLibraryAction: LibrarySecondaryAction = LibrarySecondaryAction.START_RADIO,
        allowRadio: Boolean = true,
        context: Context? = null,
        bind: (SessionCommand) -> SessionCommand = { it },
    ): List<CommandButton> {
        if (trackContext == null) return emptyList()

        return if (trackContext.isPendingDiscovery) {
            listOf(
                CommandButton.Builder()
                    .setDisplayName(context?.getString(R.string.auto_action_keep) ?: "Keep")
                    .setIconResId(R.drawable.ic_soulbeet_keep)
                    .setSessionCommand(bind(COMMAND_KEEP_DISCOVERY))
                    .setEnabled(true)
                    .build(),
                when (secondaryLibraryAction) {
                    LibrarySecondaryAction.DISLIKE_SKIP -> CommandButton.Builder()
                        .setDisplayName(context?.getString(R.string.auto_action_drop) ?: "Drop")
                        .setIconResId(R.drawable.ic_soulbeet_thumb_down)
                        .setSessionCommand(bind(COMMAND_DROP_DISCOVERY))
                        .setEnabled(true)
                        .build()

                    LibrarySecondaryAction.START_RADIO -> CommandButton.Builder(CommandButton.ICON_NEXT)
                        .setDisplayName(context?.getString(R.string.auto_action_skip) ?: "Skip")
                        .setSessionCommand(bind(COMMAND_SKIP_DISCOVERY))
                        .setEnabled(true)
                        .build()
                },
            )
        } else {
            val heartLabel = when {
                trackContext.isStarred -> context?.getString(R.string.auto_action_unstar) ?: "Remove from favorites"
                trackContext.isSeasonal ->
                    context?.getString(R.string.auto_action_star_and_add) ?: "Add to favorites and library"
                else -> context?.getString(R.string.auto_action_star) ?: "Add to favorites"
            }
            val heartButton = CommandButton.Builder()
                .setDisplayName(heartLabel)
                .setIconResId(
                    if (trackContext.isStarred) {
                        R.drawable.ic_soulbeet_heart_filled
                    } else {
                        R.drawable.ic_soulbeet_heart_outline
                    },
                )
                .setSessionCommand(bind(COMMAND_STAR_TOGGLE))
                .setEnabled(true)
                .build()

            if (!allowRadio && secondaryLibraryAction == LibrarySecondaryAction.START_RADIO) {
                return listOf(heartButton)
            }
            val secondaryButton = when (secondaryLibraryAction) {
                LibrarySecondaryAction.DISLIKE_SKIP -> CommandButton.Builder()
                    .setDisplayName(context?.getString(R.string.auto_action_one_star_skip) ?: "1★ & Skip")
                    .setIconResId(R.drawable.ic_soulbeet_thumb_down)
                    .setSessionCommand(bind(COMMAND_DISLIKE_SKIP))
                    .setEnabled(true)
                    .build()

                LibrarySecondaryAction.START_RADIO -> CommandButton.Builder()
                    .setDisplayName(context?.getString(R.string.auto_action_track_radio) ?: "Track Radio")
                    .setIconResId(R.drawable.ic_soulbeet_radio)
                    .setSessionCommand(bind(COMMAND_START_RADIO))
                    .setEnabled(true)
                    .build()
            }

            listOf(heartButton, secondaryButton)
        }
    }

    /**
     * Extracts [TrackActionContext] from a Media3 [MediaItem]'s Soulbeet metadata extras.
     */
    fun contextFromMediaItem(mediaItem: MediaItem?): TrackActionContext? {
        if (mediaItem == null) return null
        val extras = mediaItem.mediaMetadata.extras
        val trackId = extras?.getString(AutoBrowseTree.EXTRA_TRACK_ID)
            ?.takeIf { it.isNotBlank() }
            ?: AutoBrowseTree.extractTrackId(mediaItem.mediaId).takeIf { it.isNotBlank() }
            ?: return null

        return TrackActionContext(
            trackId = trackId,
            isPendingDiscovery = extras?.getBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY, false) ?: false,
            isStarred = extras?.getBoolean(AutoBrowseTree.EXTRA_IS_STARRED, false) ?: false,
            userRating = extras?.getInt(AutoBrowseTree.EXTRA_RATING, 0) ?: 0,
            isSeasonal = extras?.getBoolean(AutoBrowseTree.EXTRA_IS_SEASONAL, false) ?: false,
        )
    }

    /** Rebuild the display line from the raw album, never from an old “Discovery” prefix. */
    internal fun withTrackContext(item: MediaItem, context: TrackActionContext): MediaItem {
        val original = contextFromMediaItem(item) ?: return item
        if (original.trackId != context.trackId || original == context.copy(discoveryTrackId = null)) return item
        val extras = item.mediaMetadata.extras?.let { Bundle(it) } ?: Bundle()
        extras.putBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY, context.isPendingDiscovery)
        extras.putBoolean(AutoBrowseTree.EXTRA_IS_SEASONAL, context.isSeasonal)
        extras.putBoolean(AutoBrowseTree.EXTRA_IS_STARRED, context.isStarred)
        extras.putInt(AutoBrowseTree.EXTRA_RATING, context.userRating)
        val metadata = item.mediaMetadata.buildUpon().setExtras(extras)
        if (original.isPendingDiscovery != context.isPendingDiscovery) {
            metadata.setAlbumTitle(
                AutoBrowseTree.buildNowPlayingContextLine(
                    albumName = extras.getString(AutoBrowseTree.EXTRA_RAW_ALBUM_NAME).orEmpty(),
                    sourceLabel = extras.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL),
                    isDiscovery = context.isPendingDiscovery,
                ),
            )
        }
        return item.buildUpon().setMediaMetadata(metadata.build()).build()
    }

    /**
     * Executes Android Auto custom actions against [CoreClient]'s offline-first outbox.
     *
     * Threading & consistency guarantees:
     * - Must be invoked on the main/player thread (`Dispatchers.Main.immediate`); ONLY `CoreClient`
     *   and outbox scheduling run on [ioDispatcher].
     * - Mutations are durably enqueued into SQLite **before** mutating in-memory context or
     *   refreshing the MediaSession custom layout, preventing UI desync if persistence fails.
     * - `onSkipToNext` returns `true` if playback advanced or `false` at the end of the queue.
     */
    class ActionHandler(
        private val core: CoreClient,
        private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
        private val secondaryLibraryActionProvider: () -> LibrarySecondaryAction = {
            LibrarySecondaryAction.START_RADIO
        },
        private val currentTrackContextProvider: () -> TrackActionContext?,
        private val onUpdateTrackContext: (TrackActionContext?) -> Unit,
        private val onRefreshCustomLayout: (List<CommandButton>) -> Unit,
        private val onSkipToNext: () -> Boolean,
        private val onRemoveTrackFromQueue: ((String) -> Boolean)? = null,
        private val onStartTrackRadio: suspend (String) -> Boolean = { true },
        private val onMutationEnqueued: () -> Unit = {},
        /** The heart took a seasonal song into the library as well. */
        private val onJoinedLibrary: () -> Unit = {},
        private val isCurrent: () -> Boolean = { true },
        private val canEnqueue: () -> Boolean = { true },
        private val contextProvider: () -> Context? = { null },
    ) {
        suspend fun handle(action: String): SessionResult {
            val current = currentTrackContextProvider()
                ?: return SessionResult(SessionError.ERROR_INVALID_STATE)

            fun stillCurrent() = isCurrent() && current.sameControls(currentTrackContextProvider())
            if (!stillCurrent()) return SessionResult(SessionError.ERROR_INVALID_STATE)
            if ((action == ACTION_KEEP_DISCOVERY || action == ACTION_DROP_DISCOVERY ||
                    action == ACTION_SKIP_DISCOVERY) && !current.isPendingDiscovery
            ) {
                return SessionResult(SessionError.ERROR_INVALID_STATE)
            }
            return when (action) {
                ACTION_SKIP_DISCOVERY -> {
                    onSkipToNext()
                    SessionResult(SessionResult.RESULT_SUCCESS)
                }

                ACTION_KEEP_DISCOVERY -> {
                    val discoveryId = withContext(ioDispatcher) {
                        resolveDiscoveryTrackId(current)
                    }
                    if (!stillCurrent()) return SessionResult(SessionError.ERROR_INVALID_STATE)
                    enqueueSafely(
                        FfiOutboxMutation.Keep(
                            songId = current.trackId,
                            discoveryTrackId = discoveryId,
                            targetFolderId = null,
                        ),
                    )?.let { return it }

                    val updated = current.copy(
                        isPendingDiscovery = false,
                        discoveryTrackId = discoveryId ?: currentTrackContextProvider()?.discoveryTrackId,
                    )
                    if (stillCurrent()) {
                        onUpdateTrackContext(updated)
                        onRefreshCustomLayout(
                            buildCustomLayout(
                                trackContext = updated,
                                secondaryLibraryAction = secondaryLibraryActionProvider(),
                                context = contextProvider(),
                            ),
                        )
                    }
                    notifyMutationEnqueued()
                    SessionResult(SessionResult.RESULT_SUCCESS)
                }

                ACTION_DROP_DISCOVERY -> {
                    val discoveryId = withContext(ioDispatcher) {
                        resolveDiscoveryTrackId(current)
                    }
                    if (!stillCurrent()) return SessionResult(SessionError.ERROR_INVALID_STATE)
                    enqueueSafely(
                        FfiOutboxMutation.Drop(
                            songId = current.trackId,
                            discoveryTrackId = discoveryId,
                            confirmDelete = false,
                        ),
                    )?.let { return it }

                    notifyMutationEnqueued()
                    if (stillCurrent()) {
                        val advanced = onRemoveTrackFromQueue?.invoke(current.trackId)
                            ?: onSkipToNext()
                        if (!advanced) {
                            onUpdateTrackContext(null)
                            onRefreshCustomLayout(emptyList())
                        }
                    }
                    SessionResult(SessionResult.RESULT_SUCCESS)
                }

                ACTION_STAR_TOGGLE -> {
                    val newStarred = !current.isStarred
                    val discoveryId = if (newStarred && current.isPendingDiscovery) {
                        withContext(ioDispatcher) { resolveDiscoveryTrackId(current) }
                    } else {
                        current.discoveryTrackId
                    }
                    val mutation = if (newStarred) {
                        FfiOutboxMutation.Star(
                            songId = current.trackId,
                            discoveryTrackId = discoveryId,
                        )
                    } else {
                        FfiOutboxMutation.Unstar(
                            songId = current.trackId,
                            discoveryTrackId = discoveryId,
                        )
                    }
                    if (!stillCurrent()) return SessionResult(SessionError.ERROR_INVALID_STATE)
                    enqueueSafely(mutation)?.let { return it }

                    val updated = current.copy(
                        isStarred = newStarred,
                        isPendingDiscovery = if (newStarred) false else current.isPendingDiscovery,
                        discoveryTrackId = discoveryId ?: currentTrackContextProvider()?.discoveryTrackId,
                        isSeasonal = if (newStarred) false else current.isSeasonal,
                    )
                    if (stillCurrent()) {
                        onUpdateTrackContext(updated)
                        onRefreshCustomLayout(
                            buildCustomLayout(
                                trackContext = updated,
                                secondaryLibraryAction = secondaryLibraryActionProvider(),
                                context = contextProvider(),
                            ),
                        )
                        if (newStarred && current.isSeasonal) onJoinedLibrary()
                    }
                    notifyMutationEnqueued()
                    SessionResult(SessionResult.RESULT_SUCCESS)
                }

                ACTION_DISLIKE_SKIP -> {
                    if (current.isPendingDiscovery) return SessionResult(SessionError.ERROR_INVALID_STATE)
                    enqueueSafely(
                        FfiOutboxMutation.Rate(
                            songId = current.trackId,
                            rating = 1u,
                            // A kept song can still have a preview ID for its listening history.
                            discoveryTrackId = current.discoveryTrackId.takeIf { current.isSeasonal },
                        ),
                    )?.let { return it }

                    notifyMutationEnqueued()
                    if (stillCurrent()) {
                        val updated = current.copy(userRating = 1)
                        onUpdateTrackContext(updated)
                        onRefreshCustomLayout(
                            buildCustomLayout(
                                trackContext = updated,
                                secondaryLibraryAction = secondaryLibraryActionProvider(),
                                context = contextProvider(),
                            ),
                        )
                        onSkipToNext()
                    }
                    SessionResult(SessionResult.RESULT_SUCCESS)
                }

                ACTION_START_RADIO -> {
                    val started = onStartTrackRadio(current.trackId)
                    if (started) {
                        SessionResult(SessionResult.RESULT_SUCCESS)
                    } else {
                        val extras = Bundle().apply {
                            putString(
                                EXTRA_ERROR_MESSAGE,
                                contextProvider()?.getString(R.string.auto_radio_no_similar)
                                    ?: "I couldn't find similar songs. Try another song.",
                            )
                        }
                        SessionResult(SessionError.ERROR_BAD_VALUE, extras)
                    }
                }

                else -> SessionResult(SessionError.ERROR_NOT_SUPPORTED)
            }
        }

        /** Return the failure to send to the controller, or null once the write is durable. */
        private suspend fun enqueueSafely(mutation: FfiOutboxMutation): SessionResult? =
            try {
                withContext(ioDispatcher) {
                    // The item may have changed while this work waited for an IO thread.
                    if (!canEnqueue()) return@withContext SessionResult(SessionError.ERROR_INVALID_STATE)
                    core.enqueueMutation(mutation)
                    null
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                SessionResult(SessionError.ERROR_IO)
            }

        private suspend fun notifyMutationEnqueued() {
            withContext(ioDispatcher) {
                onMutationEnqueued()
            }
        }

        private suspend fun resolveDiscoveryTrackId(context: TrackActionContext): String? {
            if (!context.discoveryTrackId.isNullOrBlank()) return context.discoveryTrackId
            return try {
                core.listDiscoveryTriage(pendingOnly = true)
                    .firstOrNull { it.songId == context.trackId }
                    ?.id
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                null
            }
        }
    }
}
