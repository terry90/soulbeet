package org.soulbeet.app.ui

import android.content.Context
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.R
import org.soulbeet.app.ShareSheetUiState
import org.soulbeet.app.ShareTarget
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.ShareBottomSheet
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.core.FfiShareTracksResponse

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w390dp-h844dp-xhdpi")
class ShareSheetTest {
    @get:Rule val compose = createComposeRule()

    private val opening = ShareSheetUiState(ShareTarget.Track("1", "Glass Atlas", "Static Harbor", "Night Garden"))
    private val state = mutableStateOf(opening)
    private val actions = mutableListOf<String>()

    private fun string(id: Int): String =
        ApplicationProvider.getApplicationContext<Context>().resources.getString(id)

    private fun shareWith(people: Int): String = ApplicationProvider.getApplicationContext<Context>().resources
        .getQuantityString(R.plurals.android_plural_share_with_users, people, people)

    private fun people(count: Int, haveIt: Boolean = false) = opening.copy(
        isLoadingRecipients = false,
        recipients = List(count) { FfiShareRecipient("id$it", "Listener $it", if (haveIt) 1u else 0u, 1u) },
    )

    private fun open() {
        compose.setContent {
            SoulbeetTheme {
                ShareBottomSheet(
                    shareState = state.value, notice = null, onDismissNotice = {}, onDismiss = { actions += "close" },
                    onRetryLoadRecipients = { actions += "again" }, onSelectAllRecipients = {}, onClearRecipients = {},
                    onToggleRecipient = {}, onSubmitShare = { actions += "share" },
                )
            }
        }
        compose.focusSheet()
    }

    private fun button(words: String) = compose.onNode(hasText(words) and hasClickAction())

    /** The title at the top of the sheet and its button at the bottom. */
    private fun places(words: String): List<Rect> = listOf(
        compose.onAllNodesWithText(string(R.string.android_share_track_title)).onLast(),
        button(words),
    ).map { it.fetchSemanticsNode().boundsInRoot }

    private fun nothingMoves() {
        open()
        val share = string(R.string.android_common_share)
        val close = string(R.string.android_common_close)
        val loading = places(share)
        val failed = opening.copy(isLoadingRecipients = false, recipientsError = "Timed out")
        val chosen = people(12).let { it.copy(selectedRecipientIds = it.recipients.map { one -> one.userId }.toSet()) }
        val done = FfiShareTracksResponse("batch", false, 12uL, 0uL, 0uL, null, emptyList())
        for ((name, shown, words) in listOf(
            Triple("failed", failed, share),
            Triple("trying again", failed.copy(isLoadingRecipients = true), share),
            Triple("nobody", people(0), close),
            Triple("not to be shared", people(3).copy(shareableTrackCount = 0), close),
            Triple("everyone has it", people(3, haveIt = true), close),
            Triple("one", people(1), share),
            Triple("four", people(4), share),
            Triple("twelve", people(12), share),
            Triple("twelve chosen", chosen, shareWith(12)),
            Triple("sharing", chosen.copy(isSubmitting = true), string(R.string.android_share_sharing)),
            Triple("not shared", chosen.copy(submitError = "Disk full"), shareWith(12)),
            Triple("shared", chosen.copy(result = done), string(R.string.android_common_done)),
        )) {
            compose.runOnIdle { state.value = shown }
            assertEquals(name, loading, places(words))
        }
    }

    @Test
    fun `nothing moves in English`() = nothingMoves()

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun `nothing moves in Russian`() = nothingMoves()

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun `nothing moves in English on a narrow phone`() = nothingMoves()

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun `nothing moves in German on a narrow phone`() = nothingMoves()

    @Test
    @Config(qualifiers = "ru-w320dp-h2400dp-xhdpi")
    fun `nothing moves in Russian with large text`() {
        RuntimeEnvironment.setFontScale(2f)
        nothingMoves()
    }

    @Test
    fun `four people are seen at once and more scroll`() {
        state.value = people(12)
        open()
        val list = compose.onNode(hasScrollToNodeAction())
        val seen = list.fetchSemanticsNode().boundsInRoot
        val fourth = compose.onNode(hasText("Listener 3") and hasClickAction()).fetchSemanticsNode()
        assertEquals("the whole of it", 52f * 2, fourth.boundsInRoot.height, 0f)
        assertEquals("inside the list", true, fourth.boundsInRoot.bottom < seen.bottom)
        list.performScrollToNode(hasText("Listener 11"))
        assertEquals(seen, list.fetchSemanticsNode().boundsInRoot)
    }

    @Test
    fun `the button does what it says`() {
        open()
        button(string(R.string.android_common_share)).assertIsNotEnabled()
        compose.runOnIdle { state.value = opening.copy(isLoadingRecipients = false, recipientsError = "Timed out") }
        button(string(R.string.android_common_share)).assertIsNotEnabled()
        button(string(R.string.android_common_retry)).performClick()
        compose.runOnIdle { state.value = people(3).copy(selectedRecipientIds = setOf("id1")) }
        button(shareWith(1)).assertIsEnabled().performClick()
        compose.runOnIdle { state.value = people(0) }
        button(string(R.string.android_common_close)).performClick()
        assertEquals(listOf("again", "share", "close"), actions)
    }
}
