package org.soulbeet.app

import android.Manifest
import android.app.Application
import android.app.Notification
import android.app.NotificationManager
import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.InboxHeader.Failed
import org.soulbeet.app.data.ShareNotificationManager
import org.soulbeet.app.data.ShareNotificationStateStore
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiNotificationListPage
import org.soulbeet.core.FfiUserNotification
import org.soulbeet.corebindings.CoreClient
import java.io.File

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class ShareInboxTest {
    @get:Rule val folder = TemporaryFolder()

    private val app = ApplicationProvider.getApplicationContext<Application>()
    private val dispatcher = StandardTestDispatcher()
    private var server = Server()

    /** Keeps the messages, the newest first, and counts what it was asked to write. */
    private class Server(
        delegate: CoreClient = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap()),
    ) : CoreClient by delegate {
        var messages = listOf<FfiUserNotification>()
        val writes = mutableListOf<String>()

        /** What the next answers are, instead of the real ones. */
        val writeFails = ArrayDeque<Exception>()
        var listFails: Exception? = null

        /** Does what it is asked, and then the answer gets lost. */
        var losesAnswers = false
        var hold: CompletableDeferred<Unit>? = null

        val unread get() = messages.count { it.readAt == null }

        override suspend fun listNotifications(limit: UInt?, offset: UInt?, unreadOnly: Boolean?): FfiNotificationListPage {
            val page = FfiNotificationListPage(
                messages.take(limit!!.toInt()), unread.toULong(), null, messages.firstOrNull()?.id,
            )
            hold?.await()
            listFails?.let { throw it }
            return page
        }

        private suspend fun write(words: String, change: () -> Unit): ULong {
            writes += words
            hold?.await()
            writeFails.removeFirstOrNull()?.let { throw it }
            change()
            if (losesAnswers) throw FfiException.Http("connection reset")
            return unread.toULong()
        }

        private fun read(ids: Set<String>) {
            messages = messages.map { if (it.id in ids) it.copy(readAt = "2026-03-05T14:00:00Z") else it }
        }

        override suspend fun markAllNotificationsRead(upTo: String?): ULong = write("all up to $upTo") {
            read(messages.dropWhile { it.id != upTo }.mapTo(HashSet()) { it.id })
        }

        override suspend fun markNotificationsRead(ids: List<String>, all: Boolean): ULong =
            write("read $ids") { read(ids.toSet()) }

        override suspend fun dismissNotifications(ids: List<String>, all: Boolean): ULong =
            write("dismiss $ids") { messages = messages.filter { it.id !in ids } }
    }

    @Before
    fun allowAlerts() = shadowOf(app).grantPermissions(Manifest.permission.POST_NOTIFICATIONS)

    private fun TestScope.shareInbox(): ShareInbox {
        val data = PreferenceDataStoreFactory.create(scope = backgroundScope) {
            File(folder.root, "inbox-${System.nanoTime()}.preferences_pb")
        }
        val store = ShareNotificationStateStore(data)
        val io: () -> CoroutineDispatcher = { dispatcher }
        return ShareInbox(backgroundScope, app, io, { store }, core = { server })
    }

    private fun ShareInbox.dots() = state.value.inbox.shown.filter { it.unread }.map { it.message.id }
    private fun ShareInbox.ids() = state.value.inbox.shown.map { it.message.id }
    private val ShareInbox.header get() = state.value.inbox.header
    private val ShareInbox.unread get() = state.value.inbox.unread

    private fun alert(id: String) = ShareNotificationManager.postSingleShare(
        context = app, notificationId = id, batchId = "b-$id", title = "Mina shared a song", body = "Cold Frame",
    )

    /** The alerts themselves, without the line that groups them. */
    private fun alerts() = shadowOf(app.getSystemService(NotificationManager::class.java)).allNotifications
        .count { it.flags and Notification.FLAG_GROUP_SUMMARY == 0 }

    private val busy = FfiException.ServerHttp(503u, "Service Unavailable")

    @Test
    fun twoUnreadStayThroughARefusalAndGoWithTheRetry() = runTest(dispatcher) {
        server.messages = listOf(sharedSong("2", "Wisteria"), sharedSong("1", "Cold Frame"))
        server.writeFails += busy
        alert("1")
        alert("2")
        val inbox = shareInbox()
        inbox.open()
        runCurrent()
        assertEquals(InboxHeader.Unread, inbox.header)

        inbox.markAllRead()
        assertEquals(InboxHeader.Marking, inbox.header)
        assertEquals(listOf("2", "1"), inbox.dots())
        inbox.markAllRead()
        runCurrent()
        assertEquals(listOf("all up to 2"), server.writes)
        assertEquals(Failed(InboxTrouble.READ_ALL), inbox.header)
        assertEquals(listOf("2", "1") to 2, inbox.dots() to inbox.unread)
        assertEquals("The alerts stay with their messages", 2, alerts())

        inbox.close()
        inbox.open()
        runCurrent()
        assertEquals(Failed(InboxTrouble.READ_ALL), inbox.header)
        assertEquals(listOf("2", "1") to 2, inbox.dots() to inbox.unread)

        inbox.retry()
        runCurrent()
        assertEquals(listOf("all up to 2", "all up to 2"), server.writes)
        assertEquals(InboxHeader.Quiet, inbox.header)
        assertEquals(emptyList<String>() to 0, inbox.dots() to inbox.unread)
        assertEquals(0, alerts())
    }

    @Test
    fun moreThanTheListHoldsAreReadButNotWhatArrivesMeanwhile() = runTest(dispatcher) {
        server.messages = List(230) { sharedSong("${230 - it}", "Song ${230 - it}") }
        val inbox = shareInbox()
        inbox.open()
        runCurrent()
        assertEquals(230 to INBOX_PAGE, inbox.unread to inbox.ids().size)

        val held = CompletableDeferred<Unit>()
        server.hold = held
        inbox.markAllRead()
        runCurrent()
        val late = sharedSong("231", "Wisteria")
        server.messages = listOf(late) + server.messages
        inbox.arrived(late, showCard = true)
        server.hold = null
        held.complete(Unit)
        runCurrent()

        assertEquals(listOf("231") to 1, inbox.dots() to inbox.unread)
        assertEquals(1, server.unread)
        assertNull("The list is open", inbox.state.value.card)
    }

    @Test
    fun aLostAnswerIsLookedUpBeforeAnythingIsSentAgain() = runTest(dispatcher) {
        server.messages = listOf(sharedSong("2", "Wisteria"), sharedSong("1", "Cold Frame"))
        val inbox = shareInbox()
        inbox.open()
        runCurrent()

        server.losesAnswers = true
        inbox.dismiss("2")
        runCurrent()
        assertEquals(listOf("dismiss [2]"), server.writes)
        assertEquals(listOf("1") to InboxHeader.Unread, inbox.ids() to inbox.header)

        // Neither the answer nor the list comes through.
        server.listFails = FfiException.Http("connection reset")
        inbox.dismiss("1")
        runCurrent()
        assertEquals(Failed(InboxTrouble.DISMISS), inbox.header)
        assertEquals(listOf("1"), inbox.ids())
        server.listFails = null
        inbox.retry()
        runCurrent()
        assertEquals("It had worked", listOf("dismiss [2]", "dismiss [1]"), server.writes)
        assertEquals(emptyList<String>() to InboxList.EMPTY, inbox.ids() to inbox.state.value.inbox.list)
    }

    @Test
    fun aMessageThatCouldNotBeDismissedComesBackToItsPlace() = runTest(dispatcher) {
        server.messages = listOf(sharedSong("3", "Wisteria"), sharedSong("2", "Cold Frame"), sharedSong("1", "Moth Lantern"))
        server.writeFails += busy
        alert("2")
        val inbox = shareInbox()
        inbox.open()
        runCurrent()

        inbox.dismiss("2")
        assertEquals(listOf("3", "1"), inbox.ids())
        runCurrent()
        assertEquals(listOf("3", "2", "1"), inbox.ids())
        assertEquals(Failed(InboxTrouble.DISMISS) to 3, inbox.header to inbox.unread)
        assertEquals(1, alerts())
    }

    @Test
    fun anotherAccountGetsNothingOfTheLastOne() = runTest(dispatcher) {
        server.messages = listOf(sharedSong("1", "Cold Frame"))
        val held = CompletableDeferred<Unit>()
        server.hold = held
        val inbox = shareInbox()
        inbox.open()
        runCurrent()

        inbox.reset()
        server = Server().apply { messages = listOf(sharedSong("7", "Wisteria", sender = "Theo")) }
        inbox.reload()
        runCurrent()
        held.complete(Unit)
        runCurrent()
        assertEquals(listOf("7") to 1, inbox.ids() to inbox.unread)
    }

    @Test
    fun nothingIsSentAgainWhileTheListStaysAway() = runTest(dispatcher) {
        server.messages = listOf(sharedSong("1", "Cold Frame"))
        val inbox = shareInbox()
        inbox.open()
        runCurrent()

        server.losesAnswers = true
        server.listFails = FfiException.Http("connection reset")
        inbox.dismiss("1")
        runCurrent()
        inbox.retry()
        runCurrent()
        assertEquals(listOf("dismiss [1]"), server.writes)
        assertEquals(Failed(InboxTrouble.DISMISS), inbox.header)

        server.listFails = null
        inbox.retry()
        runCurrent()
        assertEquals(listOf("dismiss [1]"), server.writes)
        assertEquals(emptyList<String>() to InboxHeader.Quiet, inbox.ids() to inbox.header)
    }

    @Test
    fun aMessageReadBeforeTheListIsKnownLeavesTheOtherAlerts() = runTest(dispatcher) {
        server.messages = listOf(sharedSong("2", "Wisteria"), sharedSong("1", "Cold Frame"))
        server.listFails = busy
        alert("1")
        alert("2")
        val inbox = shareInbox()

        inbox.opened("b-1", "1")
        runCurrent()

        assertEquals(listOf("read [1]"), server.writes)
        assertEquals(1, alerts())
    }

    @Test
    fun aListThatFailedIsNotAnEmptyOne() = runTest(dispatcher) {
        server.listFails = busy
        val inbox = shareInbox()
        inbox.open()
        assertEquals(InboxList.LOADING, inbox.state.value.inbox.list)
        runCurrent()
        assertEquals(InboxList.FAILED to InboxHeader.Quiet, inbox.state.value.inbox.list to inbox.header)

        server.listFails = null
        inbox.retry()
        runCurrent()
        assertEquals(InboxList.EMPTY, inbox.state.value.inbox.list)
    }

    @Test
    fun aServerThatNeverAnswersIsGivenUpAfterAWhile() = runTest(dispatcher) {
        server.messages = listOf(sharedSong("1", "Cold Frame"))
        val inbox = shareInbox()
        inbox.open()
        runCurrent()
        server.hold = CompletableDeferred()
        inbox.markAllRead()
        advanceTimeBy(14_000)
        assertEquals(InboxHeader.Marking, inbox.header)
        advanceTimeBy(20_000)
        assertEquals(Failed(InboxTrouble.READ_ALL) to 1, inbox.header to inbox.unread)
    }

    @Test
    fun theCardCountsWhatCameAndPassesBy() = runTest(dispatcher) {
        val inbox = shareInbox()
        val (first, second) = sharedSong("1", "Cold Frame") to sharedSong("2", "Wisteria")
        inbox.arrived(first, showCard = true)
        inbox.arrived(second, showCard = true)
        inbox.arrived(second, showCard = true)
        assertEquals(LiveShares(second, count = 2, oneSender = true), inbox.state.value.card)
        inbox.arrived(sharedSong("3", "Moth Lantern", sender = "Theo"), showCard = true)
        assertEquals(false, inbox.state.value.card?.oneSender)
        advanceTimeBy(6_100)
        assertNull(inbox.state.value.card)
        assertTrue(inbox.unread == 3)
    }
}
