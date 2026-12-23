package org.soulbeet.app.ui

import android.app.Application
import android.content.ComponentName
import android.os.Binder
import android.os.Looper
import androidx.activity.ComponentDialog
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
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
import org.soulbeet.app.SourcePickFor
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.driftwoodCodes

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

    @Test
    fun aTurnedPhoneKeepsTransfersInFrontOfDownloadOptions() {
        val app = ApplicationProvider.getApplicationContext<Application>()
        shadowOf(app).setComponentNameAndServiceForBindService(ComponentName(app, "none"), Binder())
        val model = MainViewModel(app)
        compose.waitUntil(20_000) {
            shadowOf(Looper.getMainLooper()).idle()
            !model.uiState.value.isBooting
        }
        val core = ConnectRemoteControlTest.StubCoreClient(tracks = emptyMap())
        val album = SourcePickFor("driftwood", driftwoodCodes)
        compose.runOnUiThread {
            model.updateUiStateForTest {
                it.copy(
                    config = PersistedAppConfig(
                        serverUrl = "https://music.example.com", authKind = StoredAuthKind.BEARER, authToken = "token",
                    ),
                    showTransfersSheet = true,
                )
            }
            model.sourcePicks.open(core, album)
        }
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
