package org.soulbeet.app

import org.soulbeet.core.FfiNotificationListPage
import org.soulbeet.core.FfiUserNotification

/** Asked for with every list. The sheet shows no more than this. */
internal const val INBOX_PAGE = 50

data class InboxRow(
    val message: FfiUserNotification,
    val unread: Boolean,
    /** When this app first knew it. */
    val known: Long,
    /** When it arrived live, 0 when it came with a list. */
    val live: Long = 0,
    /** When the server confirmed here that it is read. */
    val read: Long = 0,
)

sealed interface InboxAct {
    /** Everything up to the newest message known at the press. */
    data class ReadAll(val upTo: String?) : InboxAct
    data class Read(val ids: List<String>) : InboxAct
    data class Dismiss(val ids: List<String>) : InboxAct
}

/** A press on its way to the server. */
data class InboxWrite(
    val account: Long,
    val number: Long,
    val pressed: Long,
    val act: InboxAct,
    /** It was sent before and no answer came, so the server may have done it. */
    val unclear: Boolean = false,
)

/** A request for the list. */
data class InboxLook(val account: Long, val number: Long, val moment: Long)

enum class InboxTrouble { READ_ALL, READ, DISMISS, LIST }

/** What stands between the title and Close. */
sealed interface InboxHeader {
    data object Quiet : InboxHeader
    data object Unread : InboxHeader
    data object Marking : InboxHeader
    data class Failed(val trouble: InboxTrouble) : InboxHeader
}

enum class InboxList { LOADING, FAILED, EMPTY, ROWS }

/**
 * What this app knows about the messages of its listener. A message counts as read only once the
 * server has confirmed it, and an answer that is older than what is known already takes nothing
 * back. The other clients share `lib/shared/src/inbox.rs`. The two change together.
 */
data class Inbox(
    val unread: Int = 0,
    val rows: List<InboxRow> = emptyList(),
    private val account: Long = 0,
    /** Counts presses, arrivals and confirmations. */
    private val moment: Long = 0,
    private val looks: Long = 0,
    private val listed: Long = 0,
    private val writesBegun: Long = 0,
    private val loaded: Boolean = false,
    private val listFailed: Boolean = false,
    private val newest: String? = null,
    private val writes: List<InboxWrite> = emptyList(),
    private val trouble: InboxWrite? = null,
    private val dismissed: Map<String, Long> = emptyMap(),
    private val allRead: Long = 0,
    private val confirmed: Long = 0,
) {
    /** Another account or another server: nothing known counts any more, and no answer under way. */
    fun reset() = Inbox(account = account + 1)

    /** The rows without those whose dismissal is under way. */
    val shown: List<InboxRow>
        get() {
            val leaving = writes.flatMap { (it.act as? InboxAct.Dismiss)?.ids.orEmpty() }
            return rows.filter { it.message.id !in leaving }
        }

    /** The message that told of this shared music. */
    fun messageOfBatch(batchId: String): FfiUserNotification? =
        rows.map { it.message }.firstOrNull { it.sharePayload?.batchId == batchId }

    val header: InboxHeader
        get() = when {
            isMarking -> InboxHeader.Marking
            trouble != null -> InboxHeader.Failed(
                when (trouble.act) {
                    is InboxAct.ReadAll -> InboxTrouble.READ_ALL
                    is InboxAct.Read -> InboxTrouble.READ
                    is InboxAct.Dismiss -> InboxTrouble.DISMISS
                },
            )
            loaded && listFailed -> InboxHeader.Failed(InboxTrouble.LIST)
            loaded && unread > 0 -> InboxHeader.Unread
            else -> InboxHeader.Quiet
        }

    val list: InboxList
        get() = when {
            shown.isNotEmpty() -> InboxList.ROWS
            loaded -> InboxList.EMPTY
            listFailed -> InboxList.FAILED
            else -> InboxList.LOADING
        }

    fun look(): Pair<Inbox, InboxLook> {
        val look = InboxLook(account, looks + 1, moment)
        return copy(looks = look.number, listFailed = false) to look
    }

    fun isOf(look: InboxLook): Boolean = look.account == account

    /**
     * Whether the list has to be asked for once more, because it was on its way while something
     * arrived or was confirmed here.
     */
    fun listed(look: InboxLook, page: FfiNotificationListPage): Pair<Inbox, Boolean> {
        if (!isOf(look) || look.number <= listed) return this to false
        val gone = dismissed.filterValues { it > look.moment }
        var count = page.unreadCount.toInt()
        val fromPage = page.items.mapNotNull { message ->
            val listedUnread = message.readAt == null
            if (message.id in gone) {
                if (listedUnread) count--
                return@mapNotNull null
            }
            val before = row(message.id)
            val readSince = before != null && !before.unread && before.read > look.moment
            if (listedUnread && readSince) count--
            InboxRow(
                message = message,
                unread = listedUnread && !readSince,
                known = before?.known ?: moment,
                live = before?.live ?: 0,
                read = before?.read ?: 0,
            )
        }
        val ids = fromPage.mapTo(HashSet()) { it.message.id }
        val arrived = rows.filter { it.live > look.moment && it.message.id !in ids }
        val next = arrived + fromPage
        val again = arrived.isNotEmpty() || confirmed > look.moment
        val after = copy(
            listed = look.number,
            loaded = true,
            listFailed = false,
            dismissed = gone,
            rows = next,
            newest = if (arrived.isEmpty()) page.newestId else newest,
            unread = if (allRead > look.moment) {
                next.count { it.unread }
            } else {
                count.coerceAtLeast(0) + arrived.count { it.unread }
            },
        )
        val settled = !again && trouble != null && after.isDone(trouble)
        return (if (settled) after.copy(trouble = null) else after) to again
    }

    fun notListed(look: InboxLook): Inbox =
        if (isOf(look) && look.number == looks) copy(listFailed = true) else this

    /** A message over the live connection. Whether it is new here. */
    fun arrived(message: FfiUserNotification): Pair<Inbox, Boolean> {
        if (message.id in dismissed) return this to false
        val isUnread = message.readAt == null
        val before = row(message.id)
        if (before != null) {
            val readNow = before.unread && !isUnread
            return copy(
                unread = if (readNow) (unread - 1).coerceAtLeast(0) else unread,
                rows = rows.map {
                    if (it === before) it.copy(message = message, unread = it.unread && !readNow) else it
                },
            ) to false
        }
        val now = moment + 1
        return copy(
            moment = now,
            newest = message.id,
            unread = unread + if (isUnread) 1 else 0,
            rows = listOf(InboxRow(message, isUnread, known = now, live = now)) + rows,
        ) to true
    }

    fun readAll(): Pair<Inbox, InboxWrite>? {
        if (!loaded || unread == 0 || isMarking) return null
        val kept = trouble.takeIf { it?.act is InboxAct.Dismiss }
        return copy(trouble = kept).begin(InboxAct.ReadAll(newest))
    }

    /** The message was opened. It need not be in the list: a link can lead to an older one. */
    fun read(id: String): Pair<Inbox, InboxWrite>? {
        val known = row(id)
        if (known != null && !known.unread) return null
        val underWay = writes.any { write ->
            when (val act = write.act) {
                is InboxAct.ReadAll -> known != null && known.known <= write.pressed
                is InboxAct.Read -> id in act.ids
                is InboxAct.Dismiss -> id in act.ids
            }
        }
        if (underWay) return null
        return forgetTrouble(listOf(id), dismissed = false).begin(InboxAct.Read(listOf(id)))
    }

    fun dismiss(id: String): Pair<Inbox, InboxWrite>? {
        if (shown.none { it.message.id == id }) return null
        return forgetTrouble(listOf(id), dismissed = true).begin(InboxAct.Dismiss(listOf(id)))
    }

    /** The same press once more, with the same newest message as then. */
    fun retry(): Pair<Inbox, InboxWrite>? {
        val write = trouble?.copy(number = writesBegun + 1) ?: return null
        return copy(trouble = null, writesBegun = write.number, writes = writes + write) to write
    }

    /** Whether the list as it is now shows that the server has done it. */
    fun isDone(write: InboxWrite): Boolean = when (val act = write.act) {
        is InboxAct.ReadAll -> unread <= rows.count { it.unread && it.known > write.pressed }
        is InboxAct.Read -> unread == 0 || act.ids.all { row(it)?.unread == false }
        is InboxAct.Dismiss -> act.ids.all { row(it) == null }
    }

    /**
     * The server has done it and says how many are unread. Whether the list has to be asked for
     * again, because that is not the number known here. Null when nobody waits for it any more.
     */
    fun confirm(write: InboxWrite, left: Int?): Pair<Inbox, Boolean>? {
        val ended = end(write) ?: return null
        val now = moment + 1
        val open = ended.copy(moment = now, confirmed = now)
        val after = when (val act = write.act) {
            is InboxAct.ReadAll -> {
                val next = rows.map {
                    if (it.known <= write.pressed) it.copy(unread = false, read = now) else it
                }
                open.copy(
                    rows = next,
                    allRead = now,
                    unread = next.count { it.unread },
                    trouble = trouble.takeIf { it?.act is InboxAct.Dismiss },
                )
            }
            is InboxAct.Read -> {
                val opened = rows.filter { it.unread && it.message.id in act.ids }
                open.copy(
                    rows = rows.map { if (it in opened) it.copy(unread = false, read = now) else it },
                    unread = (unread - opened.size).coerceAtLeast(0),
                ).forgetTrouble(act.ids, dismissed = false)
            }
            is InboxAct.Dismiss -> open.copy(
                rows = rows.filter { it.message.id !in act.ids },
                unread = (unread - rows.count { it.unread && it.message.id in act.ids }).coerceAtLeast(0),
                dismissed = dismissed + act.ids.associateWith { now },
            ).forgetTrouble(act.ids, dismissed = true).forgetTrouble(act.ids, dismissed = false)
        }
        return after to (left != null && left != after.unread)
    }

    /** The server refused it, or nobody knows. Nothing shown was taken back. */
    fun refuse(write: InboxWrite): Inbox {
        val ended = end(write) ?: return this
        val old = trouble ?: return ended.copy(trouble = write)
        val (before, act) = old.act to write.act
        val both = write.unclear || old.unclear
        val next = when {
            before is InboxAct.ReadAll && act is InboxAct.Read -> old
            before is InboxAct.Read && act is InboxAct.Read ->
                write.copy(act = InboxAct.Read((act.ids + before.ids).distinct()), unclear = both)
            before is InboxAct.Dismiss && act is InboxAct.Dismiss ->
                write.copy(act = InboxAct.Dismiss((act.ids + before.ids).distinct()), unclear = both)
            else -> write
        }
        return ended.copy(trouble = next)
    }

    private fun row(id: String): InboxRow? = rows.firstOrNull { it.message.id == id }

    private val isMarking: Boolean get() = writes.any { it.act is InboxAct.ReadAll }

    private fun begin(act: InboxAct): Pair<Inbox, InboxWrite> {
        val write = InboxWrite(account, writesBegun + 1, moment, act)
        // What becomes known from here on was not there at the press.
        return copy(writesBegun = write.number, moment = moment + 1, writes = writes + write) to write
    }

    private fun end(write: InboxWrite): Inbox? {
        if (write.account != account || writes.none { it.number == write.number }) return null
        return copy(writes = writes.filter { it.number != write.number })
    }

    private fun forgetTrouble(done: List<String>, dismissed: Boolean): Inbox {
        val write = trouble ?: return this
        val act = write.act
        val left = when {
            act is InboxAct.Read && !dismissed -> (act.ids - done.toSet()).ifEmpty { null }?.let(InboxAct::Read)
            act is InboxAct.Dismiss && dismissed -> (act.ids - done.toSet()).ifEmpty { null }?.let(InboxAct::Dismiss)
            else -> return this
        }
        return copy(trouble = left?.let { write.copy(act = it) })
    }
}
