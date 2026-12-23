package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import android.os.Binder
import android.os.Looper
import android.os.SystemClock
import androidx.activity.ComponentDialog
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.R
import org.soulbeet.app.SourcePickFor
import org.soulbeet.app.allQueued
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.driftwoodCodes
import org.soulbeet.app.pickView

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(application = Application::class, sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class TransfersOverDownloadOptionsTest {
    @get:Rule val compose = createComposeRule()

    private fun back() {
        compose.runOnIdle {
            val inFront = ShadowDialog.getShownDialogs().last { it.isShowing } as ComponentDialog
            inFront.onBackPressedDispatcher.onBackPressed()
        }
        compose.waitForIdle()
    }

    private val store = ViewModelStore()

    @After
    fun endTheApp() {
        compose.runOnUiThread { store.clear() }
    }

    private val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
    private val album = SourcePickFor("driftwood", driftwoodCodes)

    /** The app of a listener who is signed in and has Download options open. */
    private fun appWithDownloadOptions(showTransfers: Boolean): MainViewModel {
        val app = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(app).setComponentNameAndServiceForBindService(ComponentName(app, "none"), Binder())
        val model = ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java]
        compose.waitUntil(20_000) {
            shadowOf(Looper.getMainLooper()).idle()
            !model.uiState.value.isBooting
        }
        compose.runOnUiThread {
            model.updateUiStateForTest {
                it.copy(
                    config = PersistedAppConfig(
                        serverUrl = "https://music.example.com", authKind = StoredAuthKind.BEARER, authToken = "token",
                    ),
                    showTransfersSheet = showTransfers,
                )
            }
            model.sourcePicks.open(core, album)
        }
        return model
    }

    @Test
    fun aMessageStandsAboveWhatCanBeTakenBack() {
        val model = appWithDownloadOptions(showTransfers = false)
        compose.setContent { SoulbeetApp(model) }
        fun change(change: () -> Unit) {
            compose.runOnIdle(change)
            compose.waitForIdle()
        }
        val message = compose.onNodeWithText("Queued \"Driftwood Codes\" (3 tracks) for download")
        val undo = compose.onNodeWithText("Undo")
        change { model.sourcePicks.hide() }
        val dropped = UndoMessage.Text(R.string.player_removed_song, "Cold Frame")
        change {
            val until = SystemClock.elapsedRealtime() + 60_000
            model.updateUiStateForTest { it.copy(undoNotice = UndoNotice("queue:1", dropped, until)) }
        }
        val alone = undo.assertIsDisplayed().getUnclippedBoundsInRoot()
        change { core.picks.opened.single().answers(pickView(), allQueued) }
        compose.saveScreen("options-message-above-undo")
        val above = message.assertIsDisplayed().getUnclippedBoundsInRoot()
        assertEquals(alone, undo.getUnclippedBoundsInRoot())
        assertTrue("$above, $alone", above.bottom <= alone.top)

        // Its time goes on while something else is in front of it.
        change { model.setShowTransfersSheet(true) }
        message.assertDoesNotExist()
        compose.mainClock.advanceTimeBy(7_500)
        change { model.setShowTransfersSheet(false) }
        message.assertDoesNotExist()
        assertNull(model.sourcePicks.notice.value)
    }

    @Test
    fun aTurnedPhoneKeepsTransfersInFrontOfDownloadOptions() {
        val model = appWithDownloadOptions(showTransfers = true)
        // Both are open in the first frame, as after a turn.
        compose.setContent { SoulbeetApp(model) }
        compose.focusSheet()
        compose.saveScreen("options-below-transfers")
        back()
        assertEquals(false, model.uiState.value.showTransfersSheet)
        assertEquals(album, model.sourcePicks.shown.value?.of)
        back()
        assertNull(model.sourcePicks.shown.value)
    }
}
