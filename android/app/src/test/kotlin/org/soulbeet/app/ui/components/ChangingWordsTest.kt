package org.soulbeet.app.ui.components

import android.content.Context
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.R
import org.soulbeet.app.ShareSheetUiState
import org.soulbeet.app.ShareTarget
import org.soulbeet.app.theme.LocalSoulbeetTypography
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.focusSheet
import org.soulbeet.app.ui.screens.ShareBottomSheet
import org.soulbeet.core.FfiShareRecipient
import org.soulbeet.media.LocalizedContext

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "w390dp-h844dp-xhdpi")
class ChangingWordsTest {
    @get:Rule val compose = createComposeRule()

    private fun bounds(node: SemanticsNodeInteraction): Rect = node.fetchSemanticsNode().boundsInRoot
    private fun place(): Rect = bounds(compose.onNodeWithTag("place"))

    /** What a screen reader finds. */
    private fun read(text: String) = compose.onAllNodesWithText(text)

    /** The words of a place without the merged button around them. The shown ones come last. */
    private fun shown(text: String) = compose.onAllNodesWithText(text, useUnmergedTree = true).onLast()

    private fun inLanguage(localeTag: String): Context =
        LocalizedContext.wrap(ApplicationProvider.getApplicationContext(), localeTag)

    @Composable
    private fun InLanguage(localeTag: String, content: @Composable () -> Unit) {
        val context = LocalizedContext.wrap(LocalContext.current, localeTag)
        CompositionLocalProvider(
            LocalContext provides context,
            LocalConfiguration provides context.resources.configuration,
        ) { SoulbeetTheme(content = content) }
    }

    private fun aPlaceAsWideAsItsLongestWord(localeTag: String) {
        val context = inLanguage(localeTag)
        val save = context.getString(R.string.android_common_save)
        val retry = context.getString(R.string.android_common_retry)
        val saving = context.getString(R.string.android_share_sharing)
        val all = listOf(save, retry, saving)
        val showing = mutableStateOf(save)
        compose.setContent {
            InLanguage(localeTag) {
                val style = LocalSoulbeetTypography.current.body
                Column {
                    Box(Modifier.testTag("place")) {
                        ChangingWords(listOf(save, retry), showing.value, working = saving, style = style)
                    }
                    all.forEach { word ->
                        Box(Modifier.testTag(word)) {
                            ChangingWords(emptyList(), word, working = saving.takeIf { it == word }, style = style)
                        }
                    }
                }
            }
        }
        val widest = all.maxOf { bounds(compose.onNodeWithTag(it)).width }
        for (word in all + "") {
            compose.runOnIdle { showing.value = word }
            assertEquals("$localeTag $word", widest, place().width, 0f)
            for (other in all) read(other).assertCountEquals(if (other == word) 2 else 1)
        }
    }

    @Test fun `a place is as wide as its longest word in English`() = aPlaceAsWideAsItsLongestWord("en")

    @Test fun `a place is as wide as its longest word in Russian`() = aPlaceAsWideAsItsLongestWord("ru")

    private fun aMessageAsHighAsTheLongest(localeTag: String) {
        val short = inLanguage(localeTag).getString(R.string.android_share_sharing)
        val long = inLanguage(localeTag).getString(R.string.android_share_empty_all)
        val showing = mutableStateOf(short)
        compose.setContent {
            InLanguage(localeTag) {
                Box(Modifier.width(120.dp).testTag("place")) {
                    ChangingWords(
                        words = listOf(short, long),
                        showing = showing.value,
                        modifier = Modifier.fillMaxWidth(),
                        style = LocalSoulbeetTypography.current.bodySm,
                        contentAlignment = Alignment.TopStart,
                    )
                }
            }
        }
        val calm = place()
        val top = bounds(shown(short))
        compose.runOnIdle { showing.value = long }
        assertEquals(calm, place())
        assertTrue("$localeTag ${bounds(shown(long))}", bounds(shown(long)).height > top.height)
        assertEquals("$localeTag starts on the same line", top.topLeft, bounds(shown(long)).topLeft)
        compose.runOnIdle { showing.value = "" }
        assertEquals("$localeTag stays while there is nothing to say", calm, place())
    }

    @Test fun `a message is as high as the longest sentence in English`() = aMessageAsHighAsTheLongest("en")

    @Test fun `a message is as high as the longest sentence in Russian`() = aMessageAsHighAsTheLongest("ru")

    private fun shareButtonStays() {
        val sent = mutableListOf<Set<String>>()
        val people = List(3) { FfiShareRecipient("id$it", "Listener $it", 0u, 1u) }
        val state = mutableStateOf(
            ShareSheetUiState(
                target = ShareTarget.Track("1", "Glass Atlas", "Static Harbor", "Night Garden"),
                recipients = people,
                isLoadingRecipients = false,
            ),
        )
        compose.setContent {
            SoulbeetTheme {
                ShareBottomSheet(
                    shareState = state.value, notice = null, onDismissNotice = {}, onDismiss = {},
                    onRetryLoadRecipients = {}, onSelectAllRecipients = {}, onClearRecipients = {},
                    onToggleRecipient = {}, onSubmitShare = { sent += state.value.selectedRecipientIds },
                )
            }
        }
        compose.focusSheet()
        val resources = ApplicationProvider.getApplicationContext<Context>().resources
        val left = (1..3).map { count ->
            compose.runOnIdle {
                state.value = state.value.copy(selectedRecipientIds = people.take(count).map { it.userId }.toSet())
            }
            val words = resources.getQuantityString(R.plurals.android_plural_share_with_users, count, count)
            read(words).assertCountEquals(1)
            bounds(shown(words)).left
        }
        compose.runOnIdle { state.value = state.value.copy(isSubmitting = true) }
        val sharing = resources.getString(R.string.android_share_sharing)
        assertEquals(setOf(bounds(shown(sharing)).left), left.toSet())
        compose.onNodeWithText(sharing).assertIsEnabled().performClick()
        assertTrue("a second tap sends nothing", sent.isEmpty())
    }

    @Test
    fun `the share button keeps its words in place in English`() = shareButtonStays()

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun `the share button keeps its words in place in Russian`() = shareButtonStays()
}
