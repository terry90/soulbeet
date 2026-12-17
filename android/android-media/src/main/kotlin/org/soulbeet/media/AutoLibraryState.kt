package org.soulbeet.media

import android.net.Uri
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.SessionError
import kotlinx.coroutines.CancellationException
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import java.io.File

internal fun String.offlineDocumentUri(): Uri? =
    if (startsWith("content://")) Uri.parse(this) else null

fun FfiDownloadOutcome.isPlayableOffline(): Boolean {
    if (sizeBytes == 0uL) return false
    // listOfflineTracks already checked the provider's read access and document size.
    // Reopening every document here would duplicate those checks for each browse request.
    localPath.offlineDocumentUri()?.let { return !it.authority.isNullOrBlank() && it.pathSegments.isNotEmpty() }
    return File(localPath).run { isFile && canRead() && length().toULong() == sizeBytes }
}

@OptIn(UnstableApi::class)
internal object AutoLibraryState {
    // A legacy host keeps its original root capabilities for the whole connection.
    // Allow searches while opening. Only a known signed-out state disables them.
    fun supportsSearch(): Boolean = !SoulbeetCoreProvider.isExplicitlyUnconfigured()

    fun unavailable(): SessionError =
        if (SoulbeetCoreProvider.isExplicitlyUnconfigured()) {
            SessionError(SessionError.ERROR_SESSION_SETUP_REQUIRED, "When parked, sign in to Soulbeet on your phone.")
        } else {
            SessionError(SessionError.ERROR_INVALID_STATE, "Soulbeet is opening. Try again in a moment.")
        }

    // MediaBrowserCompat discards most LibraryResult error messages. Give it a visible
    // status row while leaving the system resumption carousel empty.
    fun unavailablePage(parentId: String, page: Int, pageSize: Int): List<MediaItem> {
        val parent = AutoBrowseTree.unscopedId(parentId)
        if (parent == AutoBrowseTree.RECENT_ROOT_ID) return emptyList()
        val message = if (SoulbeetCoreProvider.isExplicitlyUnconfigured()) {
            hint(parent, "Set up Soulbeet", "When parked, sign in on your phone.")
        } else {
            hint(parent, "Opening Soulbeet", "Try again in a moment.")
        }
        return AutoBrowseTree.paginate(listOf(message), page, pageSize)
    }

    // Legacy browsers detach the search request. Only the result-count callback
    // releases it, including when initialization times out or the user is signed out.
    suspend fun completeSearch(
        load: suspend () -> Int?,
        notify: suspend (Int) -> Unit,
    ): SessionError? {
        var count: Int? = null
        val error = try {
            count = load()
            if (count == null) unavailable() else null
        } catch (e: CancellationException) {
            throw e
        } catch (_: Exception) {
            SessionError(SessionError.ERROR_IO, "Couldn’t search your music. Please try again.")
        }
        notify(count ?: 0)
        return error
    }

    /** Explain an empty start or downloads screen without offering an unplayable song. */
    suspend fun emptyHint(core: CoreClient, parent: String, offlineOnly: Boolean): MediaItem? {
        if (parent != AutoBrowseTree.LIB_OFFLINE && parent != AutoBrowseTree.TAB_FOR_YOU) return null
        val downloads = parent == AutoBrowseTree.LIB_OFFLINE || offlineOnly
        val (title, subtitle) = when {
            downloads && core.listOfflineTracks().none { it.isPlayableOffline() } ->
                "No downloads yet" to "When parked, save music on your phone."
            parent == AutoBrowseTree.LIB_OFFLINE -> return null
            core.listTracks(null, FfiTrackSort.TITLE, true, false, false, 1u, 0u).totalCount == 0uL ->
                "Your library is empty" to "When parked, add music on your phone."
            else -> "No mixes yet" to "Find your music in Library."
        }
        return hint(parent, title, subtitle)
    }

    private fun hint(parent: String, title: String, subtitle: String): MediaItem =
        MediaItem.Builder()
            .setMediaId("empty:$parent")
            .setMediaMetadata(
                MediaMetadata.Builder()
                    .setTitle(title)
                    .setDisplayTitle(title)
                    .setSubtitle(subtitle)
                    .setIsPlayable(false)
                    .setIsBrowsable(false)
                    .build(),
            )
            .build()
}
