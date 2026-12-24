package org.soulbeet.app

import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.app.data.WaitingRemovalStore
import org.soulbeet.app.data.notRemovedNotice

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en", manifest = Config.NONE)
class WaitingRemovalTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val dropped = PendingDropAction("s1", "Moth Lantern", "d1", PendingDropMode.DropDiscovery)
    private val deleted = PendingDropAction("s2", "Slow Harbour", null, PendingDropMode.DeleteFromLibrary)
    private val hidden = PendingDropAction("s3", "Tin Weather", null, PendingDropMode.UnstarAndHide)

    private val fromMix = PendingDropAction("s4", "Snow Line", "d4", PendingDropMode.DropDiscovery, isSeasonal = true)

    @Test
    fun aRemovalOutlivesTheAppAndStaysWithItsAccount() {
        val file = folder.root.resolve("waiting_removals.json")
        WaitingRemovalStore(file).run {
            remember("anna", dropped)
            remember("anna", dropped)
            remember("ben", dropped)
            remember("anna", deleted)
        }
        val nextStart = WaitingRemovalStore(file)
        assertEquals(listOf(dropped, deleted), nextStart.ofAccount("anna"))
        assertTrue(nextStart.forget("anna", dropped))
        assertFalse(nextStart.forget("anna", dropped))
        assertEquals(listOf(deleted), nextStart.ofAccount("anna"))
        nextStart.forget("anna", deleted)
        assertEquals(listOf(dropped), nextStart.ofAccount("ben"))
        nextStart.forget("ben", dropped)
        assertFalse(file.exists())
    }

    @Test
    fun aNoteFromBeforeSeasonalSongsWereKnownIsStillRead() {
        val file = folder.root.resolve("waiting_removals.json")
        file.writeText(
            """[{"account":"anna","track_id":"s1","discovery_track_id":"d1","title":"Moth Lantern","mode":"DropDiscovery"}]""",
        )
        val store = WaitingRemovalStore(file)
        assertEquals(listOf(dropped), store.ofAccount("anna"))
        store.remember("anna", fromMix)
        assertEquals(listOf(dropped, fromMix), WaitingRemovalStore(file).ofAccount("anna"))
    }

    @Test
    fun aDamagedFileLosesNothingButItself() {
        val file = folder.newFile("waiting_removals.json").apply { writeText("{ not json") }
        val store = WaitingRemovalStore(file)
        assertEquals(emptyList<PendingDropAction>(), store.ofAccount("anna"))
        store.remember("anna", hidden)
        assertEquals(listOf(hidden), WaitingRemovalStore(file).ofAccount("anna"))
    }

    @Test
    fun theListenerHearsWhatDidNotGetThrough() {
        val context = RuntimeEnvironment.getApplication()
        assertNull(notRemovedNotice(context, emptyList()))
        assertEquals("“Slow Harbour” wasn’t deleted", notRemovedNotice(context, listOf(deleted)))
        assertEquals("“Moth Lantern” wasn’t dropped", notRemovedNotice(context, listOf(dropped)))
        assertEquals("“Snow Line” wasn’t removed from the mix", notRemovedNotice(context, listOf(fromMix)))
        assertEquals("2 songs weren’t removed", notRemovedNotice(context, listOf(dropped, deleted)))
    }

    private val server = AnsweringServer()
    private val signedIn = server.signedIn

    @Test
    fun onlyAConfirmedDeletionAsksForTheFile() = runBlocking {
        val api = server.client(200)
        for (action in listOf(dropped, deleted, hidden)) assertTrue(api.sendRemoval(signedIn, action))
        assertEquals(listOf("drop", "drop", "star", "rate"), server.sent.map { it.first.substringAfterLast('/') })
        val bodies = server.sent.map { JSONObject(it.second).getJSONObject("req") }
        assertEquals(listOf(false, true), bodies.take(2).map { it.getBoolean("confirm_delete") })
        assertEquals("d1", bodies[0].getString("discovery_track_id"))
        assertFalse(bodies[2].getBoolean("starred"))
        assertEquals(1, bodies[3].getInt("rating"))
        assertFalse(server.client(503).sendRemoval(signedIn, deleted))
        assertFalse(server.client(0).sendRemoval(signedIn, deleted))
    }

    @Test
    fun leavingDoesNotWaitForAServerThatNeverAnswers() = runBlocking {
        val api = server.client(200) { Thread.sleep(20_000) }
        val started = System.nanoTime()
        withTimeoutOrNull(200) { launch { api.sendRemoval(signedIn, deleted) } }
        assertTrue((System.nanoTime() - started) / 1_000_000 < 5_000)
    }

    @Test
    fun aDeletionIsOnlyCalledLostWhileTheSongIsThere() = runBlocking {
        suspend fun hasSong(code: Int, answer: String) = server.client(code, answer).hasSong(signedIn, "s2")
        assertEquals(true, hasSong(200, """{"can_delete":true}"""))
        assertEquals(true, hasSong(200, """{"can_delete":false,"other_listeners":[{"kind":"playlist"}]}"""))
        assertNull(hasSong(200, """{"can_delete":false,"block_reason":"unreadable"}"""))
        assertEquals(false, hasSong(409, refusal("unknown_handle")))
        assertNull(hasSong(409, refusal("navidrome_unreachable")))
        assertNull(hasSong(0, ""))
        assertEquals("/api/curation/guard-preview/s2", server.sent.last().first)
    }
}
