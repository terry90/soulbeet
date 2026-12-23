package org.soulbeet.app.ui

import android.content.ComponentName
import android.content.res.Configuration
import android.graphics.Insets
import android.provider.Settings
import android.view.WindowInsets
import android.view.inspector.WindowInspector
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.lifecycle.ViewModelProvider
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.ExternalResource
import org.junit.rules.RuleChain
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.MainActivity
import org.soulbeet.app.MainViewModel
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.data.AudioAnalysisTierUi
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.MoodPreview
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.VibeCapabilitiesUi
import org.soulbeet.app.data.VibeFilterUi
import org.soulbeet.app.data.VibePreviewResponseUi
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.media.SoulbeetMediaLibraryService

private const val PHONE = "en-w390dp-h844dp-port-xhdpi"
private const val SIDEWAYS = "en-w844dp-h390dp-land-xhdpi"

/** What a press does in the whole app, not only on its own page. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = PHONE)
class MoodInTheAppTest {
    private val compose = createAndroidComposeRule<MainActivity>()

    @get:Rule
    val rules: RuleChain = RuleChain.outerRule(object : ExternalResource() {
        override fun before() {
            val app = RuntimeEnvironment.getApplication()
            Settings.Global.putFloat(app.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f)
            // No player answers here.
            shadowOf(app).declareComponentUnbindable(ComponentName(app, SoulbeetMediaLibraryService::class.java))
        }
    }).around(compose)

    private val model get() = ViewModelProvider(compose.activity)[MainViewModel::class.java]

    private fun open(change: AppUiState.() -> AppUiState) {
        compose.waitUntil(10_000) { !model.uiState.value.isBooting }
        compose.runOnUiThread {
            model.updateUiStateForTest {
                it.copy(
                    isCompletingInitialSync = false,
                    config = it.config.copy(serverUrl = "http://127.0.0.1:9", authKind = StoredAuthKind.BEARER, authToken = "token"),
                ).change()
            }
        }
        compose.waitForIdle()
    }

    private fun shape(state: VibeStudioUiState) {
        fun member(owner: Any, name: String): Any =
            owner.javaClass.getDeclaredField(name).apply { isAccessible = true }.get(owner)!!
        @Suppress("UNCHECKED_CAST")
        val flow = member(member(model, "vibeStudioController"), "_state") as MutableStateFlow<VibeStudioUiState>
        compose.runOnUiThread { flow.value = state }
        compose.waitForIdle()
    }

    /** Brings it into view, also in a list that has scrolled past it. */
    private fun find(what: SemanticsMatcher): Boolean {
        fun isThere() = compose.onAllNodes(what).fetchSemanticsNodes().isNotEmpty()
        repeat(compose.onAllNodes(hasScrollToNodeAction()).fetchSemanticsNodes().size) { nth ->
            if (isThere()) return true
            runCatching { compose.onAllNodes(hasScrollToNodeAction())[nth].performScrollToNode(what) }
        }
        return isThere()
    }

    private fun press(what: SemanticsMatcher) {
        assertTrue("no ${what.description}", find(what))
        compose.onAllNodes(what).onLast().performSemanticsAction(SemanticsActions.OnClick)
        compose.waitForIdle()
    }

    @Test
    fun keepAndDropInTheLibrarySayThatAPickHasNoSongYet() {
        val pick = FfiDiscoveryTrack(
            id = "dt-1", songId = null, artist = "Vela Norte", title = "Silver Hours", album = null, folderPath = null,
            profileSlug = null, mixSlug = null, status = "pending", createdAt = "2026-12-01T12:00:00Z", expiresAt = null,
            reasonJson = null, excludeFromCoreTaste = false, updatedAt = 1L,
        )
        open {
            copy(
                selectedTab = AppTab.LIBRARY, libraryCategory = LibraryCategory.DISCOVERY,
                triageDeck = listOf(TriageCardItem(pick, track = null, isOfflineCached = false)),
            )
        }
        for (button in listOf("Keep Discovery track", "Drop Discovery track")) {
            compose.runOnUiThread { model.updateUiStateForTest { it.copy(notice = null) } }
            press(hasContentDescription(button))
            assertEquals(button, "This pick isn't ready yet.", model.uiState.value.notice?.message)
        }
    }

    private fun openKeyboard() {
        compose.runOnUiThread {
            val window = WindowInspector.getGlobalWindowViews().last()
            val keyboard = Insets.of(0, 0, 0, window.height * 2 / 5)
            window.dispatchApplyWindowInsets(
                WindowInsets.Builder().setInsets(WindowInsets.Type.ime(), keyboard)
                    .setVisible(WindowInsets.Type.ime(), true).build(),
            )
        }
        compose.waitForIdle()
    }

    private fun turn(qualifiers: String, text: Float) {
        // New qualifiers put the text back to its normal size.
        RuntimeEnvironment.setQualifiers(qualifiers)
        RuntimeEnvironment.setFontScale(text)
        val before = compose.activity
        compose.activityRule.scenario.recreate()
        compose.waitForIdle()
        assertTrue("It is the same activity", before !== compose.activity)
        val now = compose.activity.resources.configuration
        assertEquals(qualifiers == PHONE, now.orientation == Configuration.ORIENTATION_PORTRAIT)
        assertEquals(text, now.fontScale)
    }

    private fun aNewMixOfAnEditedOneKeepsItsTypedName(text: Float) {
        RuntimeEnvironment.setFontScale(text)
        open { copy(selectedTab = AppTab.DISCOVER) }
        val filter = VibeFilterUi(energyMax = 45)
        shape(
            VibeStudioUiState(
                discoverMode = DiscoverStudioMode.PLAY_A_MOOD, filter = filter,
                capabilities = VibeCapabilitiesUi(tier = AudioAnalysisTierUi.FULL_AUDIO, totalTracks = 2_384),
                moodPreview = MoodPreview(
                    filter, VibePreviewResponseUi(142, 2_384, AudioAnalysisTierUi.FULL_AUDIO, "", emptyList(), "Quiet", emptyList()),
                ),
                tuningMix = ContextualMixDefinitionUi("sunday", ownerUserId = "me", customName = "Sunday Slow"),
            ),
        )
        press(hasText("Save as new"))
        assertNull(model.vibeStudioState.value.tuningMix)
        val name = hasSetTextAction() and hasText("Mix Name")
        assertTrue("One press opens the sheet", find(name))
        compose.onAllNodes(hasText("Sunday Slow", substring = true)).assertCountEquals(0)
        compose.onNode(name).performTextReplacement("Low tide")
        for (qualifiers in listOf(SIDEWAYS, PHONE)) {
            openKeyboard()
            turn(qualifiers, text)
            assertTrue(qualifiers, find(name and hasText("Low tide")))
        }
    }

    @Test
    fun aNewMixOfAnEditedOneKeepsItsTypedName() = aNewMixOfAnEditedOneKeepsItsTypedName(1f)

    @Test
    fun aNewMixOfAnEditedOneKeepsItsTypedNameInLargeText() = aNewMixOfAnEditedOneKeepsItsTypedName(2f)
}
