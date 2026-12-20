package org.soulbeet.app

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.DiscoveryMixSettings
import org.soulbeet.core.FfiDiscoveryMix
import org.soulbeet.core.FfiDiscoveryMixSettings
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xxhdpi")
class DiscoveryMixEditorTest {
    @get:Rule val compose = createComposeRule()

    private val mix = FfiDiscoveryMix("Balanced", true, "Road trip", 10u, 7u)
    private val initial = FfiDiscoveryMixSettings(
        true, true, true,
        listOf(
            FfiDiscoveryMix("Conservative", true, "Familiar", 32u, 5u),
            mix,
            FfiDiscoveryMix("Adventurous", false, "New sounds", 12u, 21u),
        ),
        "alice", "session", false,
    )
    private var server: FfiDiscoveryMixSettings? = initial
    private var online = true
    private var reads = 0
    private var writes = 0
    private var fail = false
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        override suspend fun discoveryMixSettings(): FfiDiscoveryMixSettings? {
            reads++
            check(!fail)
            return server
        }

        override suspend fun setDiscoveryMixSettings(
            expected: FfiDiscoveryMixSettings,
            updated: FfiDiscoveryMixSettings,
        ): FfiDiscoveryMixSettings {
            writes++
            assertEquals(server, expected)
            server = updated
            check(!fail)
            return updated
        }
    }

    @Test
    fun openNamedMixAndSaveCountFromDiscoveryWithoutChangingOtherValues() {
        val editor = DiscoveryMixEditor(CoroutineScope(Dispatchers.Unconfined), { Dispatchers.Unconfined }, { core }, { online })
        compose.setContent {
            SoulbeetTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    DiscoveryMixSettings(editor, offline = false)
                }
            }
        }
        compose.onNodeWithText("Road trip").performScrollTo().assertHeightIsAtLeast(48.dp).performClick()
        compose.onNodeWithText("10").performScrollTo().performTextReplacement("51")
        compose.onNodeWithText("Save").assertIsNotEnabled()
        compose.onNodeWithText("51").performTextReplacement("16")
        compose.onNodeWithText("7").performScrollTo().performTextReplacement("3")
        compose.onNodeWithText("A shorter review period", substring = true).assertExists()
        compose.onNodeWithText("3").performTextReplacement("7")
        compose.onNodeWithText("Familiar").performScrollTo().performClick()
        compose.onNodeWithText("32").performScrollTo().performTextReplacement("40")
        compose.onNodeWithText("Road trip").performScrollTo().performClick()
        compose.onNodeWithText("16").assertExists()
        assertEquals(0, writes)
        compose.onNodeWithText("Save").performScrollTo().performClick()
        compose.onNodeWithContentDescription("Familiar").performScrollTo().performClick()
        compose.onNodeWithText("Cancel").performClick()
        compose.runOnIdle {
            assertEquals(1, writes)
            assertEquals(1, reads)
            assertEquals(initial.mixes.map { if (it == mix) mix.copy(trackCount = 16u) else it }, server?.mixes)
            assertEquals("40", editor.state.value.drafts["Conservative"]?.count)
        }
    }

    @Test
    fun turningOffSeasonalWhileDiscoveryIsOffOnlyListsSeasonalMixes() {
        server = initial.copy(enabled = false)
        val editor = DiscoveryMixEditor(CoroutineScope(Dispatchers.Unconfined), { Dispatchers.Unconfined }, { core }, { online })
        compose.setContent {
            SoulbeetTheme {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    DiscoveryMixSettings(editor, offline = false)
                }
            }
        }
        compose.onNodeWithText("Seasonal mixes").performScrollTo().performClick()
        val inDialog = hasAnyAncestor(isDialog())
        compose.onNode(inDialog and hasText("Seasonal mixes")).assertExists()
        compose.onNode(inDialog and hasText("Familiar")).assertDoesNotExist()
        compose.onNode(inDialog and hasText("Road trip")).assertDoesNotExist()
        compose.onNode(hasText("Turn off") and hasClickAction()).performClick()
        compose.runOnIdle {
            assertEquals(1, writes)
            assertEquals(initial.copy(enabled = false, seasonal = false), server)
        }
    }

    @Test
    fun failedReadLostSaveAndAccountSwitchCannotRepeatWriteOrLeakADraft() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val editor = DiscoveryMixEditor(this, { dispatcher }, { core }, { online })
        online = false
        editor.open()
        advanceUntilIdle()
        assertEquals(0, reads)
        online = true
        server = null
        editor.open()
        advanceUntilIdle()
        assertFalse(editor.state.value.editable)
        fail = true
        editor.refresh()
        advanceUntilIdle()
        assertTrue(editor.state.value.failed)
        server = initial
        fail = false
        editor.refresh()
        editor.refresh()
        advanceUntilIdle()
        editor.open()
        assertEquals(3, reads)
        editor.expand(mix.profile)
        val draft = MixDraft(count = "34")
        editor.edit(mix.profile, draft)
        fail = true
        val updated = initial.copy(mixes = initial.mixes.map { if (it == mix) requireNotNull(draft.applyTo(it)) else it })
        editor.save(initial, updated, mix.profile)
        editor.save(initial, updated, mix.profile)
        advanceUntilIdle()
        assertTrue(editor.state.value.failed)
        assertEquals(draft, editor.state.value.drafts[mix.profile])
        editor.save(initial, updated, mix.profile)
        fail = false
        editor.refresh()
        advanceUntilIdle()
        assertEquals(updated, editor.state.value.settings)
        assertEquals(1, writes)
        server = initial.copy(userId = "bob", sessionId = "new")
        editor.refresh()
        advanceUntilIdle()
        assertTrue(editor.state.value.drafts.isEmpty())
        assertNull(editor.state.value.expanded)
        editor.refresh()
        editor.reset()
        advanceUntilIdle()
        assertNull(editor.state.value.settings)
    }

    @Test
    fun invalidEditsDoNotBlockAnUntouchedLegacyValue() {
        assertNull(MixDraft(days = "0").applyTo(mix))
        assertNull(MixDraft(days = "91").applyTo(mix))
        assertNull(MixDraft(count = "999999999999").applyTo(mix))
        assertNull(MixDraft(name = "   ").applyTo(mix))
        val legacy = mix.copy(days = 112u)
        assertEquals(legacy.copy(name = "Morning"), MixDraft(name = " Morning ").applyTo(legacy))
    }
}
