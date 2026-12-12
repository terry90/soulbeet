package org.soulbeet.app.data

import androidx.datastore.preferences.core.PreferenceDataStoreFactory
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class ShareNotificationStateStoreTest {

    @get:Rule
    val tempFolder = TemporaryFolder()

    private var fakeNowMs: Long = 1_700_000_000_000L

    private fun kotlinx.coroutines.test.TestScope.newStore(
        fileName: String = "share_notif_state.preferences_pb",
    ): ShareNotificationStateStore {
        val ds = PreferenceDataStoreFactory.create(
            scope = backgroundScope,
            produceFile = { File(tempFolder.root, fileName) },
        )
        return ShareNotificationStateStore(ds, clockMs = { fakeNowMs })
    }

    @Test
    fun defaultsAndNotificationsEnabledToggleWork() = runTest {
        val store = newStore()
        val initial = store.getSnapshot()
        assertEquals("", initial.accountScopeKey)
        assertFalse(initial.baselineInitialized)
        assertEquals(0L, initial.lastNotifiedCreatedAtEpochSec)
        assertTrue(initial.notifiedEntries.isEmpty())
        assertTrue(initial.notificationsEnabled)
        assertNull(initial.pendingDeepLink)
        assertTrue(initial.cachedPayloads.isEmpty())

        store.setNotificationsEnabled(false)
        assertFalse(store.isNotificationsEnabled())
        store.setNotificationsEnabled(true)
        assertTrue(store.isNotificationsEnabled())
    }

    @Test
    fun recordIfNewDeduplicatesAtomicallyAndCapsAt200EntriesFifo() = runTest {
        val store = newStore()

        assertTrue(store.recordIfNew("n-1", "b-1", createdAtEpochSec = 100L))
        assertFalse("Duplicate notificationId must return false", store.recordIfNew("n-1", "b-1", createdAtEpochSec = 200L))
        assertFalse("Blank notificationId must return false", store.recordIfNew("   ", "b-1"))

        for (i in 2..220) {
            assertTrue(store.recordIfNew("n-$i", "b-$i", createdAtEpochSec = i.toLong()))
        }

        val state = store.getSnapshot()
        assertEquals(ShareNotificationStateStore.MAX_NOTIFIED_ENTRIES, state.notifiedEntries.size)
        assertFalse("Oldest entries beyond 200 must be evicted", state.notifiedEntries.containsKey("n-1"))
        assertFalse(state.notifiedEntries.containsKey("n-20"))
        assertEquals("b-21", state.notifiedEntries["n-21"])
        assertEquals("b-220", state.notifiedEntries["n-220"])
        assertEquals(220L, state.lastNotifiedCreatedAtEpochSec)
    }

    @Test
    fun baselineAndBatchRecordTrackOnlyUnseenItems() = runTest {
        val store = newStore()
        store.markBaselineInitialized(
            entries = mapOf("n-1" to "b-1", "n-2" to "b-2"),
            lastCreatedAtEpochSec = 500L,
        )
        val afterBaseline = store.getSnapshot()
        assertTrue(afterBaseline.baselineInitialized)
        assertEquals(500L, afterBaseline.lastNotifiedCreatedAtEpochSec)

        val newlyAdded = store.recordBatchIfNew(
            entries = listOf("n-2" to "b-2", "n-3" to "b-3", "n-4" to "b-4"),
            maxCreatedAtEpochSec = 650L,
        )
        assertEquals(listOf("n-3" to "b-3", "n-4" to "b-4"), newlyAdded)
        assertEquals(650L, store.getSnapshot().lastNotifiedCreatedAtEpochSec)
    }

    @Test
    fun accountScopeSwitchResetsPerAccountFieldsAndPreservesSignedOutPendingDeepLink() = runTest {
        val store = newStore()
        // Signed-out tap before OIDC sign-in saves a pending deep link
        store.savePendingDeepLink(batchId = "batch-oidc", notificationId = "n-oidc", ttlMs = 60_000L)

        // First sign-in transitions "" -> "https://music.example.com|alice"
        assertTrue(store.ensureAccountScope("https://music.example.com/", "alice"))
        assertEquals(
            "https://music.example.com|alice",
            store.getSnapshot().accountScopeKey,
        )
        // Signed-out pending deep link survives initial sign-in!
        val pendingAfterSignIn = store.peekPendingDeepLink()
        assertNotNull(pendingAfterSignIn)
        assertEquals("batch-oidc", pendingAfterSignIn?.batchId)

        // Populate alice's state
        store.markBaselineInitialized(mapOf("n-a" to "b-a"), lastCreatedAtEpochSec = 900L)
        store.cachePayload(
            CachedShareNotificationPayload(
                batchId = "b-a",
                title = "Bob shared a track",
                body = "Teardrop · Massive Attack",
                senderUsername = "bob",
                leadSongId = "song-1",
                leadTitle = "Teardrop",
                leadArtist = "Massive Attack",
                leadAlbum = "Mezzanine",
            ),
        )
        store.setNotificationsEnabled(false)

        // Same scope (normalized) is a no-op
        assertFalse(store.ensureAccountScope("  https://music.example.com///  ", "  alice "))
        assertTrue(store.getSnapshot().baselineInitialized)
        assertEquals("b-a", store.getSnapshot().notifiedEntries["n-a"])

        // Switching to a different account resets all per-account state (including pending deep link)
        // while keeping device-level notificationsEnabled preference.
        assertTrue(store.ensureAccountScope("https://music.example.com", "bob"))
        val bobState = store.getSnapshot()
        assertEquals("https://music.example.com|bob", bobState.accountScopeKey)
        assertFalse(bobState.baselineInitialized)
        assertEquals(0L, bobState.lastNotifiedCreatedAtEpochSec)
        assertTrue(bobState.notifiedEntries.isEmpty())
        assertTrue(bobState.cachedPayloads.isEmpty())
        assertNull(bobState.pendingDeepLink)
        assertFalse(bobState.notificationsEnabled)
    }

    @Test
    fun burstDampeningSilencesAlertsWithin15Seconds() = runTest {
        val store = newStore()
        assertFalse("First alert must not be silenced", store.shouldSilenceBurstAndRecordAlert())

        fakeNowMs += 5_000L
        assertTrue("Second alert within 15s must be silenced", store.shouldSilenceBurstAndRecordAlert())

        fakeNowMs += 9_999L // 14,999ms total
        assertTrue("Alert at 14.999s must still be silenced", store.shouldSilenceBurstAndRecordAlert())

        fakeNowMs += 1L // 15,000ms total
        assertFalse("Alert at 15s boundary must alert normally", store.shouldSilenceBurstAndRecordAlert())
    }

    @Test
    fun pendingDeepLinkConsumesOnceAndRespectsTtlExpiry() = runTest {
        val store = newStore()
        store.savePendingDeepLink(batchId = "batch-1", notificationId = "n-1", ttlMs = 30_000L)

        fakeNowMs += 10_000L
        val consumed = store.consumePendingDeepLink()
        assertNotNull(consumed)
        assertEquals("batch-1", consumed?.batchId)
        assertEquals("n-1", consumed?.notificationId)
        assertNull("Second consume must return null", store.consumePendingDeepLink())

        store.savePendingDeepLink(batchId = "batch-expired", notificationId = null, ttlMs = 5_000L)
        fakeNowMs += 6_000L
        assertNull("Expired pending deep link must return null on peek", store.peekPendingDeepLink())
        assertNull("Expired pending deep link must return null on consume", store.consumePendingDeepLink())
    }

    @Test
    fun cachedPayloadsRoundTripAndClearForSignOutResetsAccountData() = runTest {
        val store = newStore()
        store.ensureAccountScope("https://music.local", "alice")
        store.setNotificationsEnabled(false)
        store.markBaselineInitialized(mapOf("n-1" to "b-1"), lastCreatedAtEpochSec = 42L)
        store.savePendingDeepLink("b-pending", "n-pending")

        val payload = CachedShareNotificationPayload(
            batchId = "b-1",
            title = "bob shared a track",
            body = "Angel · Massive Attack",
            senderUsername = "bob",
            leadSongId = "song-99",
            leadTitle = "Angel",
            leadArtist = "Massive Attack",
            leadAlbum = "Mezzanine",
        )
        store.cachePayload(payload)
        assertEquals(payload, store.getCachedPayload("b-1"))

        store.clearForSignOut()
        val afterSignOut = store.getSnapshot()
        assertEquals("", afterSignOut.accountScopeKey)
        assertFalse(afterSignOut.baselineInitialized)
        assertEquals(0L, afterSignOut.lastNotifiedCreatedAtEpochSec)
        assertTrue(afterSignOut.notifiedEntries.isEmpty())
        assertNull(afterSignOut.pendingDeepLink)
        assertTrue(afterSignOut.cachedPayloads.isEmpty())
        assertFalse("Device notificationsEnabled preference survives sign-out", afterSignOut.notificationsEnabled)
    }
}
