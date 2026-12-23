package org.soulbeet.app.ui

import androidx.compose.foundation.layout.size
import android.os.SystemClock
import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.ExternalResource
import org.junit.rules.RuleChain
import org.junit.runner.RunWith
import org.robolectric.ParameterizedRobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.DecisionSong
import org.soulbeet.app.NoticeAction
import org.soulbeet.app.R
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.CollectionActions
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.TrackRow
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.screens.DetailsDialog
import org.soulbeet.app.ui.screens.FavoritesActions
import org.soulbeet.app.ui.screens.FavoritesLine
import org.soulbeet.app.ui.screens.OfflineCard
import org.soulbeet.app.ui.screens.RemoteArtistCard
import org.soulbeet.app.ui.screens.SettingsEndlessFeelChips
import org.soulbeet.core.FfiOnlineArtistMatch

/** A 320 dp phone with large text: no line is cut and no word breaks in the middle. */
@RunWith(ParameterizedRobolectricTestRunner::class)
@Config(sdk = [34])
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class NothingCutTest(private val language: String, private val scale: Float) {
    companion object {
        @JvmStatic
        @ParameterizedRobolectricTestRunner.Parameters(name = "{0} {1}")
        fun phones(): List<Array<Any>> = listOf("de-rDE", "fr-rFR", "ru-rRU", "es-rES").flatMap { language ->
            listOf(1.3f, 1.5f, 2f).map { arrayOf<Any>(language, it) }
        }
    }

    private val phone = object : ExternalResource() {
        override fun before() {
            RuntimeEnvironment.setQualifiers("$language-w320dp-h700dp-xhdpi")
            RuntimeEnvironment.setFontScale(scale)
        }
    }
    private val compose = createAndroidComposeRule<ComponentActivity>()

    @get:Rule val rules: RuleChain = RuleChain.outerRule(phone).around(compose)

    private fun show(side: Int = 16, content: @Composable () -> Unit) {
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.fillMaxWidth().padding(horizontal = side.dp)) { content() }
            }
        }
    }

    private fun texts(): List<SemanticsNode> = compose
        .onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult), useUnmergedTree = true)
        .fetchSemanticsNodes()

    private fun nothingCut() {
        compose.waitForIdle()
        val faults = texts().flatMap { node ->
            val results = mutableListOf<TextLayoutResult>()
            compose.runOnUiThread { node.config[SemanticsActions.GetTextLayoutResult].action?.invoke(results) }
            results.mapNotNull { layout ->
                val text = layout.layoutInput.text.text
                val lines = 0 until layout.lineCount
                val inWord = lines.take(layout.lineCount - 1).any {
                    val end = layout.getLineEnd(it)
                    end in 1 until text.length && text[end - 1].isLetterOrDigit() && text[end].isLetterOrDigit()
                }
                when {
                    lines.any { layout.isLineEllipsized(it) } || layout.didOverflowHeight -> "cut: $text in ${layout.size} of ${layout.layoutInput.constraints}"
                    !layout.layoutInput.softWrap && layout.multiParagraph.maxIntrinsicWidth > layout.size.width + 1f -> "cut: $text"
                    inWord -> "broken word: " + lines.joinToString("|") { text.substring(layout.getLineStart(it), layout.getLineEnd(it)) } +
                        " in ${layout.size.width} of ${layout.layoutInput.constraints.maxWidth}"
                    else -> null
                }
            }
        }
        assertTrue(faults.joinToString("\n"), faults.isEmpty())
    }

    private fun words(id: Int, vararg args: Any) = compose.activity.getString(id, *args)

    private fun said() = texts().flatMap { node ->
        node.config.getOrNull(SemanticsProperties.Text).orEmpty().map { it.text }
    }

    @Test
    fun aSongRowKeepsTitleAndArtist() {
        show {
            TrackRow(
                title = "Marée haute",
                artist = "Angèle Dubois",
                durationSecs = 241,
                coverArtId = null,
                artAuthority = "",
                onClick = {},
                song = DecisionSong("1", "Marée haute", "Angèle Dubois"),
                onAddToQueueClick = {},
            )
        }
        nothingCut()
    }

    @Test
    fun aSongThatWaitsForItsDecisionKeepsTitleAndArtist() {
        show {
            TrackRow(
                title = "Marée haute",
                artist = "Angèle Dubois",
                durationSecs = 241,
                coverArtId = null,
                artAuthority = "",
                onClick = {},
                song = DecisionSong("1", "Marée haute", "Angèle Dubois", discoveryTrackId = "d", isDiscovery = true),
                onAddToQueueClick = {},
            )
        }
        nothingCut()
    }

    @Test
    fun theOfflineCardKeepsItsNumbers() {
        show { OfflineCard(AppUiState(), onSetOffline = {}) }
        nothingCut()
    }

    @Test
    fun theUndoNoticeNamesTheSong() {
        val title = "Das Lied von der Erde"
        show {
            UndoNoticeBar(UndoNotice("k", UndoMessage.Text(R.string.undo_unfavorited, title), SystemClock.elapsedRealtime() + 10_000), onUndo = {})
        }
        nothingCut()
        assertTrue(said().toString(), said().any { title in it })
    }

    @Test
    fun anArtistTileKeepsItsNumber() {
        show { RemoteArtistCard(FfiOnlineArtistMatch("1", "Angèle", null, null, 42_500uL, null, "deezer"), onClick = {}) }
        nothingCut()
    }

    @Test
    fun playAndShuffleKeepWholeWords() {
        show { CollectionActions(enabled = true, onPlay = {}, onShuffle = {}, offline = { Box(Modifier.size(48.dp)) }, dots = { Box(Modifier.size(48.dp)) }) }
        nothingCut()
    }

    @Test
    fun theVarietyChoicesKeepWholeWords() {
        show(24) { SettingsEndlessFeelChips("balanced", onSelectEndlessFeel = {}) }
        nothingCut()
    }

    @Test
    fun aFailedRefreshOfFavoritesSaysWhy() {
        show {
            FavoritesLine(
                count = 12,
                held = false,
                refreshFailed = true,
                actions = FavoritesActions(onPlay = {}, onRetry = {}, onFindSong = {}, onGoOnline = {}),
            )
        }
        nothingCut()
    }

    @Test
    fun theLinkOfAMessageIsWhole() {
        show {
            FloatingNotice(
                UiNotice(
                    words(R.string.library_favorites_refresh_failed),
                    action = NoticeAction(compose.activity.resources.getQuantityString(R.plurals.playlists_review_open_refused, 3)) {},
                ),
                onDismiss = {},
            )
        }
        nothingCut()
    }

    @Test
    fun detailsOfATransferKeepWholeWords() {
        show {
            DetailsDialog(
                title = "Marée haute",
                facts = listOf(
                    R.string.downloads_label_result to listOf(words(R.string.android_share_result_failed)),
                    R.string.downloads_label_source to listOf(words(R.string.downloads_cancel_download)),
                    R.string.downloads_label_last_check to listOf(words(R.string.activity_reason_release_unfit)),
                ),
                output = null,
                onClose = {},
            )
        }
        nothingCut()
    }
}
