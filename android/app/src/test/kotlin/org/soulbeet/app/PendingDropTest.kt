package org.soulbeet.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.ListenerProtectionUi
import org.soulbeet.app.data.PendingDropAction
import org.soulbeet.app.data.PendingDropMode
import org.soulbeet.core.FfiOutboxMutation

class PendingDropTest {

    private fun mutations(mode: PendingDropMode) =
        PendingDropAction("song", "Cold Frame", "disc-song", mode).toMutations()

    @Test
    fun onlyALibraryDeletionConfirmsThatAFileMayGo() {
        assertEquals(
            listOf(FfiOutboxMutation.Drop("song", discoveryTrackId = "disc-song", confirmDelete = false)),
            mutations(PendingDropMode.DropDiscovery),
        )
        assertEquals(
            listOf(FfiOutboxMutation.Drop("song", discoveryTrackId = null, confirmDelete = true)),
            mutations(PendingDropMode.DeleteFromLibrary),
        )
        assertEquals(
            listOf(
                FfiOutboxMutation.Unstar("song", discoveryTrackId = null),
                FfiOutboxMutation.Rate("song", rating = 1u, discoveryTrackId = null),
            ),
            mutations(PendingDropMode.UnstarAndHide),
        )
    }

    @Test
    fun deleteGuardPreviewMapsAllFourBranchesCleanly() {
        val base = DeleteGuardPreviewUi(
            songId = "s1",
            trackTitle = "Title",
            trackArtist = "Artist",
            isPendingDiscovery = false,
            discoveryTrackId = null,
            canDelete = false,
            soleOwner = false,
            otherListeners = emptyList(),
            ownPlaylists = emptyList(),
            blockReason = null,
        )

        // 1. Pending Discovery -> DropDiscovery
        assertEquals(
            PendingDropMode.DropDiscovery,
            base.copy(isPendingDiscovery = true, discoveryTrackId = "d1").toPendingDropMode(),
        )

        // 2. Sole owner + deletable + online -> DeleteFromLibrary
        assertEquals(
            PendingDropMode.DeleteFromLibrary,
            base.copy(canDelete = true, soleOwner = true, offlineFallback = false).toPendingDropMode(),
        )

        // 3. Household listener protected -> UnstarAndHide
        val shared = base.copy(
            canDelete = false,
            soleOwner = false,
            otherListeners = listOf(ListenerProtectionUi("other_listener_mark", "Marie ★ 5")),
        )
        assertTrue(shared.hasHouseholdListenerProtection)
        assertEquals(PendingDropMode.UnstarAndHide, shared.toPendingDropMode())

        // 4. Hard blocked / offline fallback -> UnstarAndHide (even if canDelete were true offline)
        assertEquals(
            PendingDropMode.UnstarAndHide,
            base.copy(canDelete = true, soleOwner = true, offlineFallback = true).toPendingDropMode(),
        )
        val unreadable = base.copy(
            otherListeners = listOf(ListenerProtectionUi("unreadable_listener", "Could not inspect")),
        )
        assertFalse(unreadable.hasHouseholdListenerProtection)
        assertEquals(PendingDropMode.UnstarAndHide, unreadable.toPendingDropMode())
    }
}
