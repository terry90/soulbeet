package org.soulbeet.app

import android.content.Context
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.data.ShareNotificationStateStore
import org.soulbeet.app.data.parseNotificationEpochSec
import org.soulbeet.app.data.toCachedSharePayload
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiNotificationListPage
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.media.SessionSignInRequired

/** How long a request may go without an answer. */
private const val ANSWER_WAIT_MS = 15_000L

/** A list can be outrun by what arrives, so it is asked for again, but not without end. */
private const val LOOKS = 3
private const val CARD_MS = 6_000L

/** What came in since the listener last looked. */
data class LiveShares(
    val last: FfiUserNotification,
    val count: Int = 1,
    val oneSender: Boolean = true,
)

data class ShareInboxUi(
    val inbox: Inbox = Inbox(),
    val isOpen: Boolean = false,
    val card: LiveShares? = null,
)

/** The messages about shared music. Runs on the main thread, as does everything here. */
class ShareInbox internal constructor(
    private val scope: CoroutineScope,
    private val context: Context,
    private val io: () -> CoroutineDispatcher,
    private val store: () -> ShareNotificationStateStore,
    /** Null while there is no server to ask. */
    private val core: () -> CoreClient?,
) {
    private sealed interface Answer<out T> {
        data class Done<T>(val value: T) : Answer<T>

        /** The server has not done it. */
        data object Refused : Answer<Nothing>

        /** The answer got lost, so it may have. */
        data object Unclear : Answer<Nothing>
    }

    private val current = MutableStateFlow(ShareInboxUi())
    val state: StateFlow<ShareInboxUi> = current.asStateFlow()

    private var cardJob: Job? = null
    private val inbox get() = current.value.inbox

    /**
     * Loads the list again: at the start, after a gap in the live connection, or when the server
     * says that it changed. Never takes back what is known since.
     */
    fun reload() {
        if (core() == null) return
        scope.launch { look() }
    }

    /** Another account or server, or none. */
    fun reset() {
        cardJob?.cancel()
        current.update { ShareInboxUi(inbox = it.inbox.reset()) }
    }

    /** It is loaded again each time it opens. */
    fun open() {
        hideCard()
        current.update { it.copy(isOpen = true) }
        reload()
    }

    fun close() = current.update { it.copy(isOpen = false) }

    /** A message over the live connection. */
    fun arrived(message: FfiUserNotification, showCard: Boolean) {
        val isNew = change { arrived(message) }
        val shown = current.value
        if (!isNew || !showCard || message.readAt != null || message.sharePayload == null || shown.isOpen) return
        val before = shown.card
        val card = if (before == null) {
            LiveShares(message)
        } else {
            val sameSender = before.last.sharePayload?.senderUsername == message.sharePayload?.senderUsername
            LiveShares(message, before.count + 1, before.oneSender && sameSender)
        }
        current.update { it.copy(card = card) }
        cardJob?.cancel()
        cardJob = scope.launch {
            delay(CARD_MS)
            hideCard()
        }
    }

    fun hideCard() {
        cardJob?.cancel()
        current.update { it.copy(card = null) }
    }

    /** The songs of a share are open, which reads its message. */
    fun opened(batchId: String, notificationId: String?) {
        val id = notificationId ?: inbox.messageOfBatch(batchId)?.id ?: return
        start(inbox.read(id))
    }

    fun markAllRead() = start(inbox.readAll())

    fun dismiss(id: String) = start(inbox.dismiss(id))

    /** Whatever the header says failed. */
    fun retry() {
        val write = inbox.retry()
        if (write == null) reload() else start(write)
    }

    private fun start(step: Pair<Inbox, InboxWrite>?) {
        val write = change { step ?: return }
        scope.launch { send(write) }
    }

    private inline fun <T> change(step: Inbox.() -> Pair<Inbox, T>): T {
        val (next, out) = inbox.step()
        current.update { it.copy(inbox = next) }
        return out
    }

    private suspend fun <T> ask(request: suspend (CoreClient) -> T): Answer<T> {
        val core = core() ?: return Answer.Refused
        return try {
            withTimeoutOrNull(ANSWER_WAIT_MS) { Answer.Done(withContext(io()) { request(core) }) }
                ?: Answer.Unclear
        } catch (e: CancellationException) {
            throw e
        } catch (_: SessionSignInRequired) {
            Answer.Refused
        } catch (e: FfiException) {
            if (e.isRefusal()) Answer.Refused else Answer.Unclear
        } catch (_: Exception) {
            Answer.Unclear
        }
    }

    /** Whether the list came. */
    private suspend fun look(): Boolean {
        repeat(LOOKS) {
            val ticket = change { look() }
            val answer = ask { it.listNotifications(INBOX_PAGE.toUInt(), 0u, unreadOnly = false) }
            if (answer !is Answer.Done) {
                current.update { it.copy(inbox = it.inbox.notListed(ticket)) }
                return false
            }
            if (!inbox.isOf(ticket)) return false
            if (!change { listed(ticket, answer.value) }) {
                keep(answer.value)
                clearAlerts(emptyList(), isCurrent = true)
                return true
            }
        }
        return true
    }

    private suspend fun send(first: InboxWrite) {
        var write = first
        var isDone = false
        var left: Int? = null
        if (write.unclear) {
            // Without the list nobody knows whether it was done, so it is not sent again yet.
            if (!look()) {
                current.update { it.copy(inbox = it.inbox.refuse(write)) }
                return
            }
            isDone = inbox.isDone(write)
        }
        if (!isDone) {
            when (val answer = ask { it.send(write.act) }) {
                is Answer.Done -> {
                    isDone = true
                    left = answer.value.toInt()
                }
                Answer.Refused -> write = write.copy(unclear = false)
                Answer.Unclear -> {
                    write = write.copy(unclear = true)
                    isDone = look() && inbox.isDone(write)
                }
            }
        }
        if (!isDone) {
            current.update { it.copy(inbox = it.inbox.refuse(write)) }
            return
        }
        val differs = change { confirm(write, left) ?: return }
        val isCurrent = !differs || look()
        val done = if (write.act is InboxAct.ReadAll) {
            inbox.rows.filterNot { it.unread }.map { it.message.id }
        } else {
            write.act.ids
        }
        clearAlerts(done, isCurrent)
    }

    /** What the alerts and a shared link without a connection are made of. */
    private suspend fun keep(page: FfiNotificationListPage) = withContext(io()) {
        val store = store()
        val payloads = page.items.mapNotNull { it.toCachedSharePayload() }
        if (payloads.isNotEmpty()) runCatching { store.cachePayloads(payloads) }
        val known = runCatching { store.getSnapshot() }.getOrNull()
        if (known != null && !known.baselineInitialized) {
            runCatching {
                store.markBaselineInitialized(
                    entries = page.items.mapNotNull { message ->
                        message.toCachedSharePayload()?.let { message.id to it.batchId }
                    }.toMap(),
                    lastCreatedAtEpochSec = page.items.mapNotNull { parseNotificationEpochSec(it.createdAt) }
                        .maxOrNull() ?: 0L,
                )
            }
        }
    }

    /** Android's own alerts go only here, once the server has said that their messages are read. */
    private suspend fun clearAlerts(done: List<String>, isCurrent: Boolean) {
        val unread = inbox.rows.filter { it.unread }.mapTo(HashSet()) { it.message.id }
        // With every unread message at hand, an alert of any other has nothing left to say.
        val knowsAll = isCurrent && unread.size == inbox.unread
        withContext(io()) {
            runCatching {
                if (knowsAll) {
                    ShareNotificationManager.reconcileActiveNotifications(context, unread)
                } else {
                    done.forEach { ShareNotificationManager.cancelForNotificationId(context, it) }
                }
            }
        }
    }
}

private val InboxAct.ids: List<String>
    get() = when (this) {
        is InboxAct.ReadAll -> emptyList()
        is InboxAct.Read -> ids
        is InboxAct.Dismiss -> ids
    }

/** Answers with the number of unread messages. */
private suspend fun CoreClient.send(act: InboxAct): ULong = when (act) {
    is InboxAct.ReadAll -> markAllNotificationsRead(act.upTo)
    is InboxAct.Read -> markNotificationsRead(act.ids, all = false)
    is InboxAct.Dismiss -> dismissNotifications(act.ids, all = false)
}

/** Without an answer from the server nobody knows, unless nothing was sent. */
private fun FfiException.isRefusal(): Boolean = when (this) {
    // Someone between the app and the server gave up waiting for it.
    is FfiException.ServerHttp -> status.toInt() !in listOf(408, 502, 504)
    is FfiException.Offline, is FfiException.NotConfigured, is FfiException.InvalidInput,
    is FfiException.Url,
    -> true
    else -> false
}
