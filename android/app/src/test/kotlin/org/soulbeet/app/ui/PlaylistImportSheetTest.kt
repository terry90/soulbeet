package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.inspector.WindowInspector
import androidx.activity.ComponentDialog
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsOff
import androidx.compose.ui.test.assertIsOn
import androidx.compose.ui.test.assertTouchHeightIsEqualTo
import androidx.compose.ui.test.assertTouchWidthIsEqualTo
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isHeading
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowDialog
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.R
import org.soulbeet.app.data.CommitPlaylistImportResult
import org.soulbeet.app.data.ImportFailure
import org.soulbeet.app.data.ImportOutcomeStatus
import org.soulbeet.app.data.ImportOutcomeUi
import org.soulbeet.app.data.ImportRefusal
import org.soulbeet.app.data.KeptImportUi
import org.soulbeet.app.data.PlaylistImportException
import org.soulbeet.app.data.PlaylistReviewUi
import org.soulbeet.app.data.ResolvedShareUrlUi
import org.soulbeet.app.data.ShareCaptureUiState
import org.soulbeet.app.data.SharePreviewTrackUi
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.LibraryScreen
import org.soulbeet.app.ui.screens.PlaylistImportActions
import org.soulbeet.app.ui.screens.PlaylistImportContent
import org.soulbeet.app.ui.screens.ShareCaptureSheet
import java.io.File

/** SOULBEET_SCREENSHOT_DIR saves every step of an import and the library page it starts from. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class PlaylistImportSheetTest {
    @get:Rule val compose = createComposeRule()

    private val titles = listOf(
        "Moth Lantern", "Wisteria", "Quiet Antenna", "Paper Lanterns", "Kiln Weather",
        "Solstice Echoes", "Low Water", "Brass Orchard", "Cold Frame",
    )
    private val songs = titles.mapIndexed { i, title ->
        SharePreviewTrackUi(
            index = i,
            artist = listOf("Hollow Pines", "Mira Vale", "Static Harbor")[i % 3],
            title = title,
            matchStatus = if (i < 2) "in_library" else if (i == 2) "fuzzy" else "missing",
            matchedLabel = "Static Harbor - Quiet Antenna (Live)".takeIf { i == 2 },
        )
    }
    private val collection = ResolvedShareUrlUi.Collection(
        platform = "spotify",
        sourceUrl = "https://open.spotify.com/playlist/1",
        title = "Night Garden Radio",
        tracks = songs,
    )
    private var imports = 0
    private var closed = 0
    private var putAside = 0
    private var opened = 0
    private val state = mutableStateOf(ShareCaptureUiState(isOpen = true, rawText = collection.sourceUrl))
    private var review: PlaylistReviewUi
        get() = state.value.review!!
        set(value) {
            state.value = state.value.copy(review = value)
        }

    private fun show(first: ShareCaptureUiState) {
        state.value = first
        compose.setContent {
            SoulbeetTheme {
                Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas))
                ShareCaptureSheet(
                    state = state.value,
                    onDismiss = { closed++ }, onRetry = {}, onSearchFallback = {}, onPlayTrackNow = {},
                    onAddOwnedTrackToQueue = {}, onAddTrackToLibrary = {},
                    playlistImport = PlaylistImportActions(
                        editLink = { state.value = state.value.copy(isEditingLink = true, review = null) },
                        readLink = { state.value = state.value.copy(isEditingLink = false, isResolving = true) },
                        rename = { review = review.rename(it) },
                        toggle = { review = review.toggle(it) },
                        toggleAll = { review = review.toggleAll() },
                        import = { imports++ },
                        openRefused = { review = review.openRefused() },
                        backToResult = { review = review.backToResult() },
                        openPlaylist = { opened++ },
                        openKept = { state.value = ShareCaptureUiState(isOpen = true, isImport = true, review = imported()) },
                        dropKept = { state.value = state.value.copy(kept = null) },
                        bringBackKept = { state.value = state.value.copy(kept = state.value.offered) },
                        putAside = { putAside++ },
                    ),
                )
            }
        }
    }

    private fun showReview(from: PlaylistReviewUi = PlaylistReviewUi(collection, hasFolder = true)) =
        show(state.value.copy(review = from))

    private fun imported() = PlaylistReviewUi(collection, hasFolder = true).importing("one")!!.answered(
        Result.success(
            CommitPlaylistImportResult(
                batchId = "batch-1", playlistId = "pl-1", playlistName = "Night Garden Radio",
                alreadyInLibrary = 2, queuedForDownload = 5, alreadyRunning = 1, refused = 1,
                outcomes = listOf(ImportOutcomeUi(4, ImportOutcomeStatus.REFUSED, ImportRefusal.DOWNLOAD_LIMIT, canRetry = true)),
            ),
        ),
    )

    private fun button(text: String) = compose.onNode(hasText(text) and hasClickAction())

    private fun list() = compose.onNode(SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange))

    private fun shoot(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        compose.waitForIdle()
        val view = WindowInspector.getGlobalWindowViews().last()
        val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        compose.runOnUiThread { view.draw(Canvas(bitmap)) }
        File(dir).mkdirs()
        File(dir, "$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    private fun words(id: Int) = RuntimeEnvironment.getApplication().getString(id)

    private fun tapAt(x: Dp, y: Dp) {
        val sheet = compose.onAllNodes(isRoot()).onLast()
        sheet.performTouchInput { click(Offset(x.toPx(), y.toPx())) }
        compose.waitForIdle()
    }

    private fun tapMiddle(place: DpRect) = tapAt((place.left + place.right) / 2, (place.top + place.bottom) / 2)

    /** The buttons that answer somewhere in [place]. */
    private fun buttonsAt(place: DpRect): List<String> {
        val buttons = compose.onAllNodes(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Button))
        return buttons.fetchSemanticsNodes().indices.mapNotNull { nth ->
            val at = buttons[nth].getUnclippedBoundsInRoot()
            val apart = at.right <= place.left || at.left >= place.right || at.bottom <= place.top || at.top >= place.bottom
            if (apart) null else "$at"
        }
    }

    private fun noButtonComesWhereALinkIsLookedUp() {
        val link = ShareCaptureUiState(isOpen = true, isImport = true, isEditingLink = true, rawText = collection.sourceUrl)
        show(link)
        val preview = button(words(R.string.playlists_preview_btn)).getUnclippedBoundsInRoot()
        val away = link.copy(linkFailure = ImportFailure.SERVICE_AWAY)
        compose.runOnIdle { state.value = away }
        assertEquals(preview, button(words(R.string.android_common_try_again)).getUnclippedBoundsInRoot())
        compose.runOnIdle { state.value = away.copy(isEditingLink = false, isImport = false) }
        val again = button(words(R.string.android_common_try_again)).getUnclippedBoundsInRoot()
        val songs = PlaylistReviewUi(collection, hasFolder = true)
        for (review in listOf(songs, songs.copy(hasFolder = false), imported(), imported().openRefused())) {
            compose.runOnIdle { state.value = link.copy(isEditingLink = false, review = review) }
            assertEquals(emptyList<String>(), buttonsAt(preview))
            assertEquals(emptyList<String>(), buttonsAt(again))
        }
        compose.runOnIdle { state.value = link }
        assertEquals(preview, button(words(R.string.playlists_preview_btn)).getUnclippedBoundsInRoot())
    }

    @Test
    fun aSecondTapOnPreviewReachesNoButtonOfTheReview() = noButtonComesWhereALinkIsLookedUp()

    @Test @Config(sdk = [34], qualifiers = "de-w390dp-h844dp-xhdpi")
    fun aSecondTapOnPreviewReachesNoButtonInGerman() = noButtonComesWhereALinkIsLookedUp()

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun aSecondTapOnPreviewReachesNoButtonOnASmallPhone() = noButtonComesWhereALinkIsLookedUp()

    @Test @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun aSecondTapOnPreviewReachesNoButtonOnASmallGermanPhone() = noButtonComesWhereALinkIsLookedUp()

    @Test
    fun aSecondTapOnBackKeepsTheRefusedSongs() {
        showReview(imported().openRefused())
        val back = button("Back").getUnclippedBoundsInRoot()
        tapMiddle(back)
        button("Review song").assertIsDisplayed()
        tapMiddle(back)
        assertEquals(0, closed)
        button("Review song").assertIsDisplayed()
        assertEquals(emptyList<String>(), buttonsAt(back))
    }

    @Test
    fun backEndsUnderCloseAndAnswersOverItsWholeHeight() {
        showReview()
        val close = compose.onNodeWithContentDescription("Close").getUnclippedBoundsInRoot()
        val back = button("Back").assertHeightIsAtLeast(48.dp).getUnclippedBoundsInRoot()
        assertEquals(370f, back.right.value, 0.5f)
        assertTrue("$close $back", back.top >= close.bottom)
        assertTrue("no song scrolls under it", list().getUnclippedBoundsInRoot().top >= back.bottom)
        for (y in listOf(back.top + 1.dp, back.bottom - 1.dp)) {
            compose.runOnIdle { state.value = state.value.copy(isEditingLink = false, review = PlaylistReviewUi(collection)) }
            tapAt(back.right - 2.dp, y)
            assertTrue("a tap at $y", state.value.isEditingLink)
        }
        assertEquals(0, closed)
    }

    @Test
    fun aRowTicksItsSongAndNothingElseMoves() {
        showReview()
        shoot("android-390-review")
        compose.onNodeWithText("Spotify · 9 songs").assertIsDisplayed()
        val button = button("Import 9 songs").getUnclippedBoundsInRoot()
        list().performScrollToNode(hasText("Cold Frame"))
        val row = compose.onNode(hasText("Cold Frame") and SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Checkbox))
        row.assertHeightIsAtLeast(56.dp).assertIsOn().performClick().assertIsOff()
        compose.onNodeWithText("2 in library · 5 to download · 1 to check").assertExists()
        assertEquals(button, button("Import 8 songs").getUnclippedBoundsInRoot())
        shoot("android-390-review-eight")
        list().performScrollToNode(hasText("Clear selection"))
        button("Clear selection").assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(button, button("Import songs").assertIsNotEnabled().getUnclippedBoundsInRoot())
    }

    @Test
    fun theButtonKeepsItsPlaceAndStrengthWhileTheImportRunsAndIgnoresPresses() {
        showReview()
        val before = button("Import 9 songs").performClick().getUnclippedBoundsInRoot()
        assertEquals(1, imports)
        compose.runOnIdle { review = review.importing("one")!! }
        assertEquals(before, button("Importing...").assertIsEnabled().performClick().getUnclippedBoundsInRoot())
        assertEquals(1, imports)
        shoot("android-390-importing")
    }

    @Test
    fun aRefusedNameStandsAboveTheButtonWithoutMovingItOrTheList() {
        showReview()
        val before = button("Import 9 songs").getUnclippedBoundsInRoot()
        val songs = list().getUnclippedBoundsInRoot()
        compose.runOnIdle {
            review = review.importing("one")!!.answered(Result.failure(PlaylistImportException(ImportFailure.NAME_TAKEN)))
        }
        compose.onNodeWithText("You already have a playlist with this name. Choose another name.").assertIsDisplayed()
        assertEquals(before, button("Import 9 songs").assertIsNotEnabled().getUnclippedBoundsInRoot())
        assertEquals(songs, list().getUnclippedBoundsInRoot())
        shoot("android-390-review-name-taken")
        compose.runOnIdle {
            review = review.rename("Night Garden 2").importing("two")!!
                .answered(Result.failure(PlaylistImportException(ImportFailure.NO_ANSWER)))
        }
        assertEquals(before, button("Check again").assertIsEnabled().getUnclippedBoundsInRoot())
        assertEquals(songs, list().getUnclippedBoundsInRoot())
        shoot("android-390-review-no-answer")
    }

    @Test
    fun theResultOpensOnlyTheRefusedSongAndTheSheetStaysAsHigh() {
        showReview()
        val top = compose.onNodeWithText("Send to Soulbeet").getUnclippedBoundsInRoot().top
        compose.runOnIdle { review = imported() }
        compose.onNodeWithText("8 of 9 songs added or queued").assertIsDisplayed()
        compose.onNodeWithText("2 in your library · 5 queued · 1 downloading").assertIsDisplayed()
        assertEquals(top, compose.onNodeWithText("Night Garden Radio").getUnclippedBoundsInRoot().top)
        button("View activity").assertHeightIsAtLeast(48.dp)
        shoot("android-390-result")
        button("Review song").performClick()
        compose.onNodeWithText("Kiln Weather").assertIsDisplayed()
        compose.onAllNodesWithText("Moth Lantern").fetchSemanticsNodes().let { assertTrue(it.isEmpty()) }
        button("Try 1 song again").assertIsEnabled()
        shoot("android-390-refused")
        button("Back").performClick()
        compose.onNodeWithText("1 song couldn't start").assertIsDisplayed()
    }

    @Test
    fun aLinkIsReadBehindGreyRows() {
        show(state.value.copy(isResolving = true))
        compose.onNodeWithContentDescription("Checking library...").assertExists()
        button("Import songs").assertIsNotEnabled()
        shoot("android-390-reading")
    }

    @Test
    fun aPastedLinkSaysUnderItsFieldWhyItCannotBeRead() {
        show(ShareCaptureUiState(isOpen = true, isImport = true, isEditingLink = true))
        button("Preview").assertIsNotEnabled()
        shoot("android-390-link")
        val before = button("Preview").getUnclippedBoundsInRoot()
        compose.runOnIdle {
            state.value = state.value.copy(rawText = "https://example.com/none", linkFailure = ImportFailure.UNUSABLE)
        }
        compose.onNodeWithText("This link doesn't lead to a playlist with songs.").assertIsDisplayed()
        assertEquals(before, button("Preview").assertIsEnabled().getUnclippedBoundsInRoot())
        shoot("android-390-link-failed")
    }

    @Test
    fun aSharedLinkThatCannotBeReadOffersTheLinkAndItsWords() {
        show(ShareCaptureUiState(isOpen = true, rawText = "Night Walk https://example.com/x", linkFailure = ImportFailure.UNUSABLE))
        button("Edit link").assertHeightIsAtLeast(48.dp)
        button("Search in Soulbeet").assertHeightIsAtLeast(48.dp)
        shoot("android-390-share-failed")
        compose.runOnIdle { state.value = state.value.copy(rawText = "https://example.com/x", linkFailure = ImportFailure.SERVICE_AWAY) }
        button("Try Again").assertIsDisplayed()
        compose.onNodeWithText("Search in Soulbeet").assertDoesNotExist()
    }

    private fun narrow(name: String, result: String) {
        showReview()
        shoot("$name-review")
        compose.runOnIdle { review = imported() }
        compose.onNodeWithText(result).assertIsDisplayed()
        shoot("$name-result")
        compose.runOnIdle { review = review.openRefused() }
        shoot("$name-refused")
    }

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun narrowEnglish() = narrow("android-320", "8 of 9 songs added or queued")

    @Test @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun narrowGerman() = narrow("android-320-de", "8 von 9 Titeln hinzugefügt oder eingereiht")

    @Test @Config(sdk = [34], qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun russian() {
        showReview()
        val title = compose.onNodeWithText("Moth Lantern", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val state = compose.onAllNodesWithText(words(R.string.playlists_review_state_library), useUnmergedTree = true)
            .onFirst().getUnclippedBoundsInRoot()
        assertTrue("$title $state", state.left >= title.right && state.right <= 370.dp)
        shoot("android-390-ru-review")
    }

    @Test @Config(sdk = [34], qualifiers = "en-w840dp-h1000dp-xhdpi")
    fun tablet() {
        showReview()
        val button = button("Import 9 songs").getUnclippedBoundsInRoot()
        assertTrue("$button", button.width in 560.dp..640.dp)
        assertEquals(420f, ((button.left + button.right) / 2).value, 1f)
        shoot("android-tablet-review")
    }

    /** Text twice as large: nothing is broken into slivers and several rows stay in sight. */
    private fun largeText(name: String) {
        showReview()
        val rows = compose.onAllNodes(SemanticsMatcher.expectValue(SemanticsProperties.Role, Role.Checkbox))
        val heights = rows.fetchSemanticsNodes().indices.map { rows[it].getUnclippedBoundsInRoot().height }
        val place = list().getUnclippedBoundsInRoot().height
        assertTrue("$heights in $place", heights[0] * 2 <= place)
        val title = compose.onNodeWithText("Moth Lantern", useUnmergedTree = true).getUnclippedBoundsInRoot()
        val state = compose.onAllNodesWithText(words(R.string.playlists_review_state_library), useUnmergedTree = true)
            .onFirst().getUnclippedBoundsInRoot()
        assertTrue("under the artist: $title $state", state.top >= title.bottom && state.left == title.left)
        val selected = RuntimeEnvironment.getApplication().resources.getQuantityString(R.plurals.playlists_review_selected, 9, 9)
        val count = compose.onNodeWithText(selected).getUnclippedBoundsInRoot()
        val clear = button(words(R.string.playlists_review_clear)).getUnclippedBoundsInRoot()
        assertTrue("$count", count.height <= 41.dp)
        assertTrue("$count $clear", clear.top >= count.bottom || clear.left >= count.right)
        assertEquals("on the right line", rows[0].getUnclippedBoundsInRoot().right - 20.dp, clear.right)
        shoot(name)
    }

    @Test @Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi", fontScale = 2f)
    fun largeTextEnglish() = largeText("android-390-large-text")

    @Test @Config(sdk = [34], qualifiers = "de-w390dp-h844dp-xhdpi", fontScale = 2f)
    fun largeTextGerman() = largeText("android-390-large-text-de")

    @Test @Config(sdk = [34], qualifiers = "fr-w390dp-h844dp-xhdpi", fontScale = 2f)
    fun largeTextFrench() = largeText("android-390-large-text-fr")

    @Test @Config(sdk = [34], qualifiers = "ru-w390dp-h844dp-xhdpi", fontScale = 2f)
    fun largeTextRussian() = largeText("android-390-large-text-ru")

    @Test @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun largeTextGermanOnASmallPhone() = largeText("android-320-large-text-de")

    @Test @Config(sdk = [34], qualifiers = "fr-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun largeTextFrenchOnASmallPhone() = largeText("android-320-large-text-fr")

    @Test @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun largeTextRussianOnASmallPhone() = largeText("android-320-large-text-ru")

    /** A phone on its side with the keyboard open. */
    @Test @Config(sdk = [34], qualifiers = "en-w844dp-h190dp-land-xhdpi")
    fun aShortSheetScrollsAsOneAndShowsTheFieldInUse() {
        showReview()
        val name = compose.onNode(hasSetTextAction())
        name.performTextInput("Late ")
        name.assertIsFocused().assertIsDisplayed()
        shoot("android-landscape-name")
        list().performScrollToNode(hasText("Import 9 songs"))
        button("Import 9 songs").assertIsDisplayed().performClick()
        assertEquals(1, imports)
        shoot("android-landscape-button")
    }

    @Test
    fun aNameInUseKeepsFocusWhenTheKeyboardLeavesLittleRoom() {
        val height = mutableStateOf(700.dp)
        state.value = state.value.copy(review = PlaylistReviewUi(collection, hasFolder = true))
        compose.setContent {
            SoulbeetTheme {
                Column(Modifier.height(height.value)) {
                    PlaylistImportContent(state.value, PlaylistImportActions(rename = { review = review.rename(it) }), {})
                }
            }
        }
        val name = compose.onNode(hasSetTextAction())
        name.performTextInput("Late ")
        for (left in listOf(240.dp, 700.dp)) {
            compose.runOnIdle { height.value = left }
            name.assertIsFocused().assertIsDisplayed()
        }
    }

    private fun systemBack() {
        compose.runOnIdle {
            (ShadowDialog.getLatestDialog() as ComponentDialog).onBackPressedDispatcher.onBackPressed()
        }
        compose.waitForIdle()
    }

    @Test
    fun systemBackGoesOneStep() {
        showReview(imported().openRefused())
        systemBack()
        compose.onNodeWithText("8 of 9 songs added or queued").assertIsDisplayed()
        assertEquals(0, putAside)
        systemBack()
        assertEquals("the result closes", 1, putAside)

        compose.runOnIdle { review = PlaylistReviewUi(collection, hasFolder = true).importing("one")!! }
        systemBack()
        assertEquals("a running import goes on without its sheet", 2, putAside)

        compose.runOnIdle { review = PlaylistReviewUi(collection, hasFolder = true) }
        systemBack()
        assertTrue(state.value.isEditingLink)
        systemBack()
        assertEquals(3, putAside)
        assertEquals(0, closed)
    }

    @Test
    fun theHeadingOfEachStepTakesFocus() {
        show(ShareCaptureUiState(isOpen = true, isImport = true, isEditingLink = true))
        compose.onNodeWithText("Import Playlist").assertIsFocused()
        compose.runOnIdle {
            state.value = state.value.copy(isEditingLink = false, review = PlaylistReviewUi(collection, hasFolder = true))
        }
        val name = compose.onNode(hasSetTextAction())
        name.performClick().assertIsFocused()
        compose.runOnIdle { review = imported() }
        compose.onNodeWithText("8 of 9 songs added or queued").assertIsFocused()
        button("Review song").performClick()
        compose.onNodeWithText("1 song couldn't start").assertIsFocused()
        compose.runOnIdle {
            review = review.toggle(4).retried(Result.failure(PlaylistImportException(ImportFailure.GONE)))
        }
        compose.onNodeWithText("1 song couldn't start").assertIsFocused()
    }

    /** The name was edited and the songs scrolled, so the title is a row out of sight. */
    private fun backInALowSheetGoesToTheLink() {
        showReview()
        compose.onNode(hasSetTextAction()).performTextInput("Late ")
        list().performScrollToNode(hasText("Cold Frame"))
        systemBack()
        assertTrue("the link", state.value.isEditingLink)
        compose.onNode(hasText(words(R.string.android_share_send_to)) and isHeading()).assertIsDisplayed().assertIsFocused()
    }

    @Test @Config(sdk = [34], qualifiers = "en-w640dp-h360dp-land-xhdpi")
    fun backInALowSheet() = backInALowSheetGoesToTheLink()

    @Test @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun backInLargeGermanText() = backInALowSheetGoesToTheLink()

    @Test @Config(sdk = [34], qualifiers = "ru-w360dp-h640dp-xhdpi", fontScale = 2f)
    fun backInLargeRussianText() = backInALowSheetGoesToTheLink()

    @Test @Config(sdk = [34], qualifiers = "en-w844dp-h190dp-land-xhdpi")
    fun goOnTheKeyboardReadsTheLinkBelowTheKeptLine() {
        show(ShareCaptureUiState(isOpen = true, isImport = true, isEditingLink = true, kept = kept, offered = kept, rawText = "https://example.com/1"))
        list().performScrollToNode(hasSetTextAction())
        compose.onNode(hasSetTextAction()).performImeAction()
        compose.waitForIdle()
        assertTrue("the link is read", state.value.isResolving)
        compose.onNode(hasText("Import Playlist") and isHeading()).assertIsDisplayed().assertIsFocused()
    }

    /** What a sheet of the given height shows once it is built again, as when the phone is turned. */
    private fun builtAgain(review: PlaylistReviewUi, height: Dp, meanwhile: PlaylistReviewUi = review) {
        // Not states: the sheet that goes sees nothing of the change.
        var room = 700.dp
        var shown = review
        val phone = StateRestorationTester(compose)
        phone.setContent {
            SoulbeetTheme {
                Column(Modifier.height(room)) {
                    PlaylistImportContent(ShareCaptureUiState(isOpen = true, review = shown), PlaylistImportActions(), {})
                }
            }
        }
        compose.waitForIdle()
        room = height
        shown = meanwhile
        phone.emulateSavedInstanceStateRestore()
        compose.waitForIdle()
    }

    @Test
    fun aTurnedPhoneShowsTheTitleAgainAndLeavesTheFocusAlone() {
        builtAgain(PlaylistReviewUi(collection, hasFolder = true), height = 300.dp)
        compose.onNode(hasText("Send to Soulbeet") and isHeading()).assertIsDisplayed().assertIsNotFocused()
        button("Back").assertIsDisplayed()
    }

    @Test
    fun anAnswerThatCameWhileThePhoneWasTurnedTakesTheFocus() {
        builtAgain(PlaylistReviewUi(collection, hasFolder = true).importing("one")!!, height = 300.dp, meanwhile = imported())
        compose.onNode(hasText("8 of 9 songs added or queued") and isHeading()).assertIsDisplayed().assertIsFocused()
        compose.onNode(hasText("Night Garden Radio") and isHeading()).assertIsDisplayed()
    }

    @Test
    fun theNameIsReadWithItsLabelAndItsText() {
        showReview()
        compose.onNode(hasSetTextAction()).assert(hasText("Playlist name")).assert(hasText("Night Garden Radio"))
    }

    private val kept = KeptImportUi(collection, imported().result!!)

    @Test
    fun songsThatCouldNotStartAreALineAboveTheLink() {
        show(ShareCaptureUiState(isOpen = true, isImport = true, isEditingLink = true, kept = kept, offered = kept))
        shoot("android-390-link-kept")
        val line = "\"Night Garden Radio\" imported. 1 song couldn't start. Review song"
        val preview = button("Preview").getUnclippedBoundsInRoot()
        val field = compose.onNode(hasSetTextAction()).getUnclippedBoundsInRoot()
        button(line).assertHeightIsAtLeast(48.dp)
        val dismiss = compose.onNodeWithContentDescription("Dismiss").assertHeightIsAtLeast(48.dp)
        dismiss.performClick()
        compose.onNodeWithText(line).assertDoesNotExist()
        assertEquals(field, compose.onNode(hasSetTextAction()).getUnclippedBoundsInRoot())
        shoot("android-390-link-kept-undo")
        button("Undo").assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(preview, button("Preview").getUnclippedBoundsInRoot())
        button(line).performClick()
        compose.onNodeWithText("8 of 9 songs added or queued").assertIsDisplayed()
    }

    @Test
    fun songsThatAllStartedMeanwhileLeaveTheirPlaceEmpty() {
        show(ShareCaptureUiState(isOpen = true, isImport = true, isEditingLink = true, kept = kept, offered = kept))
        val field = compose.onNode(hasSetTextAction()).getUnclippedBoundsInRoot()
        compose.runOnIdle { state.value = state.value.copy(kept = null) }
        compose.onNodeWithText("Undo").assertDoesNotExist()
        assertEquals(field, compose.onNode(hasSetTextAction()).getUnclippedBoundsInRoot())
    }

    @Test
    fun aSongRefusedAgainSaysSoAboveTheButton() {
        showReview(imported().openRefused())
        val before = button("Try 1 song again").getUnclippedBoundsInRoot()
        compose.runOnIdle {
            review = review.retried(
                Result.success(listOf(ImportOutcomeUi(4, ImportOutcomeStatus.REFUSED, ImportRefusal.DOWNLOAD_LIMIT, canRetry = true))),
            )
        }
        compose.onNodeWithText("1 song still couldn't start").assertIsDisplayed()
        assertEquals(before, button("Try 1 song again").assertIsEnabled().getUnclippedBoundsInRoot())
        shoot("android-390-refused-again")
    }

    @Test
    fun aCutPlaylistSaysSoOnItsOwnLine() {
        showReview(PlaylistReviewUi(collection.copy(truncatedNote = "raw words of the server"), hasFolder = true))
        val source = compose.onNodeWithText("Spotify · 9 songs").assertIsDisplayed().getUnclippedBoundsInRoot()
        val cut = compose.onNodeWithText("First 9 songs shown").assertIsDisplayed().getUnclippedBoundsInRoot()
        assertTrue("$source $cut", cut.top >= source.bottom && cut.left == source.left)
        shoot("android-390-review-cut")
    }

    @Test
    fun aPlaylistTheLostAnswerMadeIsOfferedInsteadOfAnotherName() {
        val asked = PlaylistReviewUi(collection, hasFolder = true).importing("one")!!
            .answered(Result.failure(PlaylistImportException(ImportFailure.NO_ANSWER)))
        showReview(asked.importing("two")!!.answered(Result.failure(PlaylistImportException(ImportFailure.NAME_TAKEN))))
        compose.onNodeWithText("This playlist is there now. Open it to see its songs.").assertIsDisplayed()
        button("Open playlist").performClick()
        assertEquals(1 to 0, opened to imports)
        shoot("android-390-already-there")
    }

    @Test
    fun songsOfTheLibraryAreNotSaidToGoOn() {
        val result = imported().result!!
        showReview(imported().copy(result = result.copy(queued = 0, running = 0)))
        compose.onNodeWithText("The others will continue.", substring = true).assertDoesNotExist()
    }

    private fun library(enabled: Boolean = true) = compose.setContent {
        SoulbeetTheme {
            Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) {
                LibraryScreen(
                    state = AppUiState(
                        isBooting = false,
                        hasLoadedLibrarySnapshot = true,
                        libraryCategory = LibraryCategory.PLAYLISTS,
                        playlistMutationInFlight = !enabled,
                    ),
                    artAuthority = "org.soulbeet.app.art",
                    bottomContentPadding = PaddingValues(0.dp),
                    onToggleOfflineOnly = {}, onSelectCategory = {}, onOpenPlaylist = {}, onOpenAlbum = {},
                    onOpenArtist = {}, onTogglePin = { _, _ -> }, onPlayQueue = { _, _, _ -> }, onPlayTriageCard = {},
                    onStarTrack = {}, onRemoveTrack = {}, onAddToPlaylist = {}, onShareTrack = {},
                    onCreatePlaylist = { _, _ -> }, onKeepDiscovery = {}, onDropDiscovery = {},
                    onLibraryTrackQueryChange = {}, onSelectLibraryTrackSort = {}, onToggleLibraryTrackSortOrder = {},
                    onLoadMoreLibraryTracks = {}, onRetryLibraryTracks = {}, onPlayAllLibraryTracks = {},
                    onPlayShuffledLibraryTracks = {},
                )
            }
        }
    }

    @Test
    fun bothLibraryChipsHaveTheirWordsWhereTheyFit() {
        library()
        val new = button("New Playlist").assertTouchHeightIsEqualTo(48.dp).getUnclippedBoundsInRoot()
        assertEquals(new.top, button("Import Playlist").getUnclippedBoundsInRoot().top)
        shoot("android-390-library")
    }

    @Test
    fun bothLibraryChipsWaitForAChangeOfAPlaylist() {
        library(enabled = false)
        button("New Playlist").assertIsNotEnabled()
        button("Import Playlist").assertIsNotEnabled()
    }

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun narrowLibrary() {
        library()
        for (chip in listOf("New Playlist", "Import Playlist")) {
            val at = button(chip).assertIsDisplayed().getUnclippedBoundsInRoot()
            assertTrue("$chip $at", at.left >= 16.dp && at.right <= 304.dp)
        }
        shoot("android-320-library")
    }

    @Test @Config(sdk = [34], qualifiers = "fr-w320dp-h640dp-xhdpi")
    fun aPlusWithoutWordsKeepsItsNameAndSaysItWhenHeld() {
        library()
        val plus = compose.onNodeWithContentDescription("Nouvelle Playlist")
        plus.assertTouchHeightIsEqualTo(48.dp).assertTouchWidthIsEqualTo(48.dp).assertIsDisplayed()
        assertEquals(16f, plus.getUnclippedBoundsInRoot().left.value, 0.5f)
        shoot("android-320-library-fr")
        plus.performTouchInput { longClick() }
        compose.onNodeWithText("Nouvelle Playlist").assertExists()
        assertTrue(button("Importer une playlist").getUnclippedBoundsInRoot().right <= 320.dp)
    }
}
