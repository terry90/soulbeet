package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.InboxHeader.Failed
import org.soulbeet.core.FfiNotificationListPage
import org.soulbeet.core.FfiUserNotification

/** The same cases as in `lib/shared/src/inbox.rs`. */
class InboxTest {

    private var inbox = Inbox()

    private fun message(n: Int, unread: Boolean) = FfiUserNotification(
        id = "n-$n",
        kind = "share_received",
        title = "",
        body = "",
        sharePayload = null,
        createdAt = "2026-12-12T12:00:00Z",
        readAt = if (unread) null else "2026-12-12T13:00:00Z",
    )

    /** The newest messages first: [unread] of them, then two that are read. */
    private fun page(newest: Int, unread: Int) = FfiNotificationListPage(
        items = List(unread + 2) { message(newest - it, it < unread) }.take(INBOX_PAGE),
        unreadCount = unread.toULong(),
        nextCursor = null,
        newestId = "n-$newest",
    )

    private fun opened(unread: Int) {
        inbox = Inbox()
        assertFalse(listed(look(), page(1_000, unread)))
    }

    private fun <T> now(step: Pair<Inbox, T>): T = step.second.also { inbox = step.first }

    private fun look() = now(inbox.look())
    private fun listed(look: InboxLook, page: FfiNotificationListPage) = now(inbox.listed(look, page))
    private fun arrived(message: FfiUserNotification) = now(inbox.arrived(message))
    private fun readAll() = now(inbox.readAll()!!)
    private fun read(id: String) = now(inbox.read(id)!!)
    private fun dismiss(id: String) = now(inbox.dismiss(id)!!)
    private fun retry() = now(inbox.retry()!!)
    private fun confirm(write: InboxWrite, left: Int) = now(inbox.confirm(write, left)!!)
    private fun refuse(write: InboxWrite) {
        inbox = inbox.refuse(write)
    }

    private val ids get() = inbox.shown.map { it.message.id }
    private val dots get() = inbox.shown.filter { it.unread }.map { it.message.id }

    @Test
    fun dotsStayThroughARefusalAndGoWithTheConfirmedRetry() {
        opened(2)
        assertEquals(InboxHeader.Unread, inbox.header)
        val write = readAll()
        assertEquals(InboxAct.ReadAll(upTo = "n-1000"), write.act)
        assertEquals(InboxHeader.Marking, inbox.header)
        assertNull("one press, one request", inbox.readAll())
        assertEquals(2 to 2, inbox.unread to dots.size)

        refuse(write)
        assertEquals(Failed(InboxTrouble.READ_ALL), inbox.header)
        assertEquals(2 to 2, inbox.unread to dots.size)

        val again = retry()
        assertEquals(write.act, again.act)
        assertEquals(InboxHeader.Marking, inbox.header)
        assertFalse(confirm(again, 0))
        assertEquals(InboxHeader.Quiet, inbox.header)
        assertEquals(0 to 0, inbox.unread to dots.size)
        assertEquals("the rows stay", 4, ids.size)
    }

    @Test
    fun markingCoversMoreThanTheRowsShownAndNothingThatArrivesLater() {
        opened(230)
        assertEquals(230 to INBOX_PAGE, inbox.unread to ids.size)
        val write = readAll()
        assertTrue(arrived(message(1_001, true)))
        assertEquals(231, inbox.unread)

        assertFalse(confirm(write, 1))
        assertEquals(listOf("n-1001"), dots)
        assertEquals(1 to InboxHeader.Unread, inbox.unread to inbox.header)
        assertEquals(InboxAct.ReadAll(upTo = "n-1001"), readAll().act)
    }

    @Test
    fun aShareThatCameWithAListAfterThePressKeepsItsDot() {
        opened(2)
        val write = readAll()
        listed(look(), page(1_001, 3))
        assertFalse(confirm(write, 1))
        assertEquals(listOf("n-1001"), dots)
    }

    @Test
    fun aRetryDoesNotCoverWhatArrivedAfterTheFirstPress() {
        opened(1)
        val write = readAll()
        refuse(write)
        arrived(message(1_001, true))
        val again = retry()
        assertEquals(write.act, again.act)
        confirm(again, 1)
        assertEquals(listOf("n-1001"), dots)
    }

    @Test
    fun aLiveMessageWinsOverAListThatWasAlreadyOnItsWay() {
        opened(1)
        val late = look()
        assertTrue(arrived(message(1_001, true)))
        assertTrue("asks once more", listed(late, page(1_000, 1)))
        assertEquals(2 to "n-1001", inbox.unread to ids[0])

        // A list that has the message already counts it once.
        val look = look()
        arrived(message(1_002, true))
        assertFalse(listed(look, page(1_002, 3)))
        assertEquals(3 to 5, inbox.unread to ids.size)
        assertFalse("the same message again is not new", arrived(message(1_002, true)))
        assertEquals(3, inbox.unread)
    }

    @Test
    fun anOlderListChangesNothing() {
        val first = look()
        listed(look(), page(1_000, 1))
        val shown = inbox
        assertFalse(listed(first, page(900, 9)))
        assertEquals(shown, inbox.notListed(first))
        assertEquals(shown, inbox)
    }

    @Test
    fun aListFromBeforeTheConfirmationBringsNoDotBack() {
        opened(230)
        val lateAll = look()
        confirm(readAll(), 0)
        assertTrue(listed(lateAll, page(1_000, 230)))
        assertEquals(0 to 0, inbox.unread to dots.size)

        opened(2)
        val late = look()
        val (read, gone) = read("n-1000") to dismiss("n-999")
        confirm(read, 1)
        confirm(gone, 0)
        assertTrue(listed(late, page(1_000, 2)))
        assertEquals(0 to listOf("n-1000", "n-998", "n-997"), inbox.unread to ids)
    }

    @Test
    fun answersForAnotherAccountChangeNothing() {
        opened(2)
        val (look, write) = look() to readAll()
        inbox = inbox.reset()
        assertEquals(InboxList.LOADING to 0, inbox.list to inbox.unread)
        listed(look(), page(50, 1))
        // The numbers of the new account start again, so the old press could look like this one.
        val mine = readAll()
        val shown = inbox
        listed(look, page(1_000, 2))
        assertNull(inbox.confirm(write, 0))
        refuse(write)
        assertEquals(shown, inbox)
        confirm(mine, 0)
        assertEquals(0, inbox.unread)
    }

    @Test
    fun aDismissedRowComesBackInItsPlaceOnlyWhenRefused() {
        opened(2)
        val write = dismiss("n-999")
        assertEquals(listOf("n-1000", "n-998", "n-997"), ids)
        assertEquals("the number waits for the server", 2, inbox.unread)
        assertNull(inbox.dismiss("n-999"))
        refuse(write)
        assertEquals(listOf("n-1000", "n-999", "n-998", "n-997"), ids)
        assertEquals(Failed(InboxTrouble.DISMISS), inbox.header)

        refuse(dismiss("n-998"))
        val both = retry()
        assertEquals(InboxAct.Dismiss(listOf("n-998", "n-999")), both.act)
        assertEquals(listOf("n-1000", "n-997"), ids)
        assertFalse(confirm(both, 1))
        assertEquals(1 to InboxHeader.Unread, inbox.unread to inbox.header)
    }

    @Test
    fun openingAMessageMarksItOnceAndARefusalKeepsTheDot() {
        opened(2)
        val write = read("n-1000")
        assertNull(inbox.read("n-1000"))
        assertNull("read already", inbox.read("n-998"))
        assertEquals(2, dots.size)
        refuse(write)
        assertEquals(Failed(InboxTrouble.READ), inbox.header)
        assertEquals(2, dots.size)

        // Opened again: the old failure is over, whatever this one brings.
        val second = read("n-1000")
        assertEquals(InboxHeader.Unread, inbox.header)
        confirm(second, 1)
        assertEquals(listOf("n-999") to 1, dots to inbox.unread)

        val marking = readAll()
        assertNull("it is being marked", inbox.read("n-999"))
        confirm(marking, 0)
        assertNotNull("a link can lead past the list", inbox.read("n-3"))
    }

    @Test
    fun aFailedLoadIsNotAnEmptyInbox() {
        val first = look()
        assertEquals(InboxList.LOADING, inbox.list)
        inbox = inbox.notListed(first)
        assertEquals(InboxList.FAILED to InboxHeader.Quiet, inbox.list to inbox.header)
        val second = look()
        assertEquals(InboxList.LOADING, inbox.list)
        listed(second, FfiNotificationListPage(emptyList(), 0uL, null, null))
        assertEquals(InboxList.EMPTY to InboxHeader.Quiet, inbox.list to inbox.header)

        opened(1)
        val third = look()
        inbox = inbox.notListed(third)
        assertEquals("the known rows stay", InboxList.ROWS, inbox.list)
        assertEquals(Failed(InboxTrouble.LIST), inbox.header)
    }

    @Test
    fun aWriteWithoutAnAnswerIsJudgedByTheList() {
        opened(2)
        val write = readAll()
        arrived(message(1_001, true))
        listed(look(), page(1_001, 3))
        assertFalse(inbox.isDone(write))
        listed(look(), page(1_001, 1))
        assertTrue(inbox.isDone(write))

        val read = write.copy(act = InboxAct.Read(listOf("n-3")))
        assertFalse("nobody can tell from this list", inbox.isDone(read))
        assertFalse(inbox.isDone(write.copy(act = InboxAct.Dismiss(listOf("n-1000")))))
    }

    @Test
    fun aFailureEndsWhenAnotherDeviceHasDoneIt() {
        opened(2)
        refuse(readAll())
        listed(look(), page(1_000, 2))
        assertEquals(Failed(InboxTrouble.READ_ALL), inbox.header)
        listed(look(), page(1_000, 0))
        assertEquals(InboxHeader.Quiet, inbox.header)
        assertNull(inbox.retry())
    }

    @Test
    fun aNumberThatDoesNotFitAsksForTheList() {
        opened(2)
        assertTrue("a share this app has not heard of", confirm(readAll(), 1))
        assertEquals(0, inbox.unread)
    }
}
