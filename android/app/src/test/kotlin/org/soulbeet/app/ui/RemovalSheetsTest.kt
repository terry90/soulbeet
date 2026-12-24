package org.soulbeet.app.ui

import android.provider.Settings
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AlbumDeletionUi
import org.soulbeet.app.R
import org.soulbeet.app.SongRemovalUi
import org.soulbeet.app.UiNotice
import org.soulbeet.app.data.AlbumDeleteGuardPreviewUi
import org.soulbeet.app.data.DeleteGuardPreviewUi
import org.soulbeet.app.data.ListenerProtectionUi
import org.soulbeet.app.data.ServerAnswerException
import org.soulbeet.app.data.deletionWords
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.AlbumDeleteGuardSheet
import org.soulbeet.app.ui.components.FloatingNotice
import org.soulbeet.app.ui.components.MultiListenerGuardSheet
import org.soulbeet.media.LocalizedContext

/** Cancel of the sheets that delete an album or a song, from the check to every answer. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class RemovalSheetsTest {
    @get:Rule val compose = createComposeRule()

    private val done = mutableListOf<String>()
    private val listeners = List(12) { ListenerProtectionUi("other_listener_mark", "Listener $it") }

    private fun album(deletable: Int = 0, protected: Int = 0, blocked: Int = 0) = AlbumDeleteGuardPreviewUi(
        albumId = "al-1", albumName = "Night Garden", artist = "Hollow Pines", totalTracks = 24,
        deletableTracks = deletable, pendingDiscoveryTracks = 0, protectedTracks = protected, hardBlockedTracks = blocked,
        deletableBytes = deletable * 9_000_000L, otherListeners = if (protected > 0) listeners else emptyList(),
        ownPlaylists = emptyList(), blockReasons = if (blocked > 0) listOf("The file is in use") else emptyList(),
    )

    private val albumAnswers = listOf(
        "Delete Album" to album(deletable = 24), "Delete 12 Tracks" to album(deletable = 12, protected = 9, blocked = 3),
        "Hide from my mixes" to album(protected = 24), null to album(blocked = 24),
    )

    private fun song(own: Boolean = false, discovery: Boolean = false, others: List<ListenerProtectionUi> = emptyList()) =
        DeleteGuardPreviewUi(
            songId = "s1", trackTitle = "Cold Frame", trackArtist = "Hollow Pines", isPendingDiscovery = discovery,
            discoveryTrackId = null, canDelete = own, soleOwner = own, otherListeners = others, ownPlaylists = emptyList(),
            blockReason = null,
        )

    private val songAnswers = listOf(
        "Delete Track" to song(own = true), "Drop Track" to song(discovery = true),
        "Hide from my mixes" to song(others = listeners),
    )

    private val seasonal = song(discovery = true).copy(isSeasonal = true)

    /** Nothing is checked, so it asks at once. */
    @Test
    fun aSeasonalSongLeavesItsMixAndNotTheLibrary() {
        compose.setContent {
            SoulbeetTheme {
                MultiListenerGuardSheet(
                    SongRemovalUi("s1", "Cold Frame", "Hollow Pines", seasonal), oneStarMayDelete = true,
                    onDismiss = { done += "cancel" }, onConfirm = { done += "remove" },
                )
            }
        }
        compose.focusSheet()
        compose.saveScreen("song-removal-mix")
        compose.onNodeWithText("Remove from this mix?").assertIsDisplayed()
        compose.onNodeWithText("Soulbeet looks for another song to take its place. Your library does not change.").assertIsDisplayed()
        for (word in listOf("Discovery", "Drop", "Delete")) compose.onAllNodesWithText(word, substring = true, ignoreCase = true).assertCountEquals(0)
        assertEquals(listOf("Cancel", "Remove from mix"), buttons().map { it.words() })
        button("Remove from mix").performClick()
        button("Cancel").performClick()
        compose.runOnIdle { assertEquals(listOf("remove", "cancel"), done) }
    }

    private fun button(word: String) = compose.onNode(hasClickAction() and hasText(word))

    private fun buttons(): List<SemanticsNode> = compose.onAllNodes(hasClickAction() and hasText("", substring = true)).fetchSemanticsNodes()

    private fun SemanticsNode.words() = config[SemanticsProperties.Text].joinToString("") { it.text }

    /** Shows the check, then every answer, and presses where Cancel was each time. [name] saves pictures. */
    private fun <T> cancelStays(
        answers: List<Pair<String?, T>>, font: Float, name: String?, sheet: @Composable (T?) -> Unit,
    ) {
        Settings.Global.putFloat(
            RuntimeEnvironment.getApplication().contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f,
        )
        RuntimeEnvironment.setFontScale(font)
        // Buttons take focus only from a keyboard.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        val found = mutableStateOf<T?>(null)
        compose.setContent { SoulbeetTheme { sheet(found.value) } }
        compose.focusSheet()
        assertEquals(listOf("Cancel"), buttons().map { it.words() })
        name?.let { compose.saveScreen("$it-checking") }
        val cancel = buttons().single().boundsInRoot
        button("Cancel").performSemanticsAction(SemanticsActions.RequestFocus)
        for ((offer, answer) in answers) {
            compose.runOnIdle { found.value = answer }
            compose.waitForIdle()
            name?.let { compose.saveScreen("$it-${offer?.filter(Char::isLetter) ?: "blocked"}".lowercase()) }
            val leave = if (offer == null) "Close" else "Cancel"
            assertEquals("$offer", listOfNotNull(leave, offer), buttons().map { it.words() })
            assertEquals("$offer", cancel, buttons().first().boundsInRoot)
            button(leave).assertIsFocused()
            compose.onAllNodes(isRoot()).onLast().performTouchInput { click(cancel.center) }
            compose.runOnIdle {
                assertEquals("$offer", listOf("cancel"), done)
                done.clear()
                found.value = null
            }
            compose.waitForIdle()
            assertEquals(cancel, buttons().single().boundsInRoot)
        }
        // The room of the other button is empty until there is something to remove.
        compose.runOnIdle { found.value = answers.first().second }
        compose.waitForIdle()
        val red: Offset = buttons().last().boundsInRoot.center
        compose.runOnIdle { found.value = null }
        compose.waitForIdle()
        compose.onAllNodes(isRoot()).onLast().performTouchInput { click(red) }
        compose.runOnIdle { assertEquals(emptyList<String>(), done) }
    }

    private fun albumStays(font: Float = 1f, name: String? = null) = cancelStays(albumAnswers, font, name) { found ->
        AlbumDeleteGuardSheet(
            AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines", found), oneStarMayDelete = true,
            onDismiss = { done += "cancel" }, onConfirm = { done += "remove" },
        )
    }

    @Test
    fun aDeletionThatRunsCanBeLeftWhereCancelWas() {
        val busy = mutableStateOf(false)
        compose.setContent {
            SoulbeetTheme {
                AlbumDeleteGuardSheet(
                    AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines", album(deletable = 24), busy = busy.value), oneStarMayDelete = false,
                    onDismiss = { done += "leave" }, onConfirm = { done += "remove" },
                )
            }
        }
        compose.focusSheet()
        val cancel = buttons().first().boundsInRoot
        compose.runOnIdle { busy.value = true }
        compose.waitForIdle()
        assertEquals("Close", buttons().first().words())
        assertEquals(cancel, buttons().first().boundsInRoot)
        button("Close").performClick()
        compose.runOnIdle { assertEquals(listOf("leave"), done) }
    }

    @Test
    fun aDeletionWithoutAnAnswerSaysThatItIsStillBeingChecked() {
        val asked = AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines", album(deletable = 12, protected = 9, blocked = 3), busy = true)
        val shown = mutableStateOf(asked)
        compose.setContent { SoulbeetTheme { AlbumDeleteGuardSheet(shown.value, false, onDismiss = { done += "leave" }, onConfirm = {}) } }
        compose.focusSheet()
        fun places() = buttons().map { it.boundsInRoot }
        val before = places()
        compose.runOnIdle { shown.value = asked.copy(looking = true) }
        compose.waitForIdle()
        compose.onNodeWithText("Checking album files...").assertIsDisplayed()
        compose.onNodeWithText("The server has not said whether the album was deleted. Soulbeet keeps checking.").assertIsDisplayed()
        compose.onNodeWithText("Permanent delete from disk", substring = true).assertDoesNotExist()
        assertEquals(listOf("Close", "Deleting..."), buttons().map { it.words() })
        assertEquals(before, places())
        compose.saveScreen("album-removal-looking")
        button("Close").performClick()
        compose.runOnIdle { assertEquals(listOf("leave"), done) }
    }

    /** Texts with a word that is wider than its room, as "before|after". On a phone only a hyphen could help them. */
    private fun brokenWords(): List<String> {
        val texts = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult))
        return texts.fetchSemanticsNodes().flatMap { node ->
            val layouts = mutableListOf<TextLayoutResult>()
            node.config[SemanticsActions.GetTextLayoutResult].action!!(layouts)
            val layout = layouts.single()
            val text = layout.layoutInput.text.text
            (0 until layout.lineCount - 1).map { layout.getLineEnd(it) }
                .filter { text[it - 1] != ' ' && text[it - 1] != '-' }
                .map { "${text.substring(0, it)}|${text.substring(it)}" }
        }
    }

    /** On the smallest phone with the largest text. */
    private fun wordsStayWhole(language: String) {
        RuntimeEnvironment.setFontScale(2f)
        val album = mutableStateOf(AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines"))
        val song = mutableStateOf<SongRemovalUi?>(null)
        compose.setContent {
            SoulbeetTheme {
                song.value?.let { MultiListenerGuardSheet(it, false, {}, {}) } ?: AlbumDeleteGuardSheet(album.value, false, {}, {})
            }
        }
        compose.focusSheet()
        val found = albumAnswers.map { it.second } + album(deletable = 20).copy(pendingDiscoveryTracks = 4)
        val albums = listOf(album.value) + found.flatMap {
            val asked = album.value.copy(preview = it)
            listOf(asked, asked.copy(busy = true), asked.copy(busy = true, looking = true))
        }
        val songs = (listOf(null, seasonal) + songAnswers.map { it.second }).map { SongRemovalUi("s1", "Cold Frame", "Hollow Pines", it) }
        val broken = mutableSetOf<String>()
        for ((index, shown) in (albums + songs).withIndex()) {
            compose.runOnIdle { if (shown is AlbumDeletionUi) album.value = shown else song.value = shown as SongRemovalUi }
            compose.waitForIdle()
            broken += brokenWords()
            compose.saveScreen("removal-$language-$index")
        }
        assertEquals(emptySet<String>(), broken)
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun noEnglishWordIsTornApart() = wordsStayWhole("en")

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun noGermanWordIsTornApart() = wordsStayWhole("de")

    @Test
    @Config(sdk = [34], qualifiers = "fr-w320dp-h640dp-xhdpi")
    fun noFrenchWordIsTornApart() = wordsStayWhole("fr")

    @Test
    @Config(sdk = [34], qualifiers = "es-w320dp-h640dp-xhdpi")
    fun noSpanishWordIsTornApart() = wordsStayWhole("es")

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun noRussianWordIsTornApart() = wordsStayWhole("ru")

    private fun onlyTheNameIsCut() {
        val name = "The Rise and Fall of the Red Kite Island"
        val said = listOf("en", "de", "fr", "es", "ru").flatMap { language ->
            val words = LocalizedContext.wrap(RuntimeEnvironment.getApplication(), language)
            val refused = ServerAnswerException(409, "delete_blocked_by_other_user")
            listOf(
                UiNotice(words.getString(R.string.library_partly_deleted_toast, 20, 24, name)),
                UiNotice(words.getString(R.string.library_kept_hidden_toast, name)),
                UiNotice(refused.deletionWords(words, name, stillThere = true), isError = true),
                UiNotice(refused.deletionWords(words, name, stillThere = false), isError = true),
            )
        }
        val shown = mutableStateOf<UiNotice?>(null)
        compose.setContent { SoulbeetTheme { FloatingNotice(shown.value) {} } }
        val cut = said.filter { notice ->
            compose.runOnIdle { shown.value = notice }
            compose.waitForIdle()
            val layouts = mutableListOf<TextLayoutResult>()
            compose.onNodeWithText(notice.message).performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
            val end = layouts.single().run { getLineEnd(lineCount - 1, visibleEnd = true) }
            val at = notice.message.lastIndexOf(name)
            // The first letter of the name shows as well, and what follows it is at most a bracket.
            end <= at || (notice.message.length - at - name.length > 1 && end < notice.message.length)
        }
        assertEquals(emptyList<UiNotice>(), cut)
    }

    @Test
    fun ofWhatIsSaidAfterADeletionOnlyTheNameIsCut() = onlyTheNameIsCut()

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun ofWhatIsSaidAfterADeletionOnlyTheNameIsCutOnASmallPhone() = onlyTheNameIsCut()

    private fun songStays(font: Float = 1f, name: String? = null) = cancelStays(songAnswers, font, name) { found ->
        MultiListenerGuardSheet(
            SongRemovalUi("s1", "Cold Frame", "Hollow Pines", found), oneStarMayDelete = true,
            onDismiss = { done += "cancel" }, onConfirm = { done += "remove" },
        )
    }

    @Test
    fun theResultOfTheCheckIsReadOut() {
        val found = mutableStateOf<AlbumDeleteGuardPreviewUi?>(null)
        compose.setContent {
            SoulbeetTheme {
                AlbumDeleteGuardSheet(AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines", found.value), oneStarMayDelete = false, {}, {})
            }
        }
        val heading = compose.onNode(SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite))
        heading.assertTextEquals("Checking album files...")
        compose.runOnIdle { found.value = album(protected = 24) }
        heading.assertTextEquals("Shared Library Album")
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theCountOfFilesKeepsItsUnitAndItsDistance() {
        compose.setContent {
            SoulbeetTheme {
                AlbumDeleteGuardSheet(AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines", album(deletable = 24)), oneStarMayDelete = false, {}, {})
            }
        }
        val label = compose.onNodeWithText("Permanent delete from disk", substring = true).getUnclippedBoundsInRoot()
        val count = compose.onNode(hasText("24 (", substring = true) and hasText("MB)", substring = true))
        val layouts = mutableListOf<TextLayoutResult>()
        count.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        assertEquals(1, layouts.single().lineCount)
        val gap = count.getUnclippedBoundsInRoot().left - label.right
        assertTrue("$gap", gap >= 8.dp - 0.5.dp)
    }

    @Test
    fun theCountOfFilesGoesBelowWhenLargeTextLeavesNoRoomForAWord() {
        RuntimeEnvironment.setFontScale(2f)
        compose.setContent {
            SoulbeetTheme {
                AlbumDeleteGuardSheet(AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines", album(deletable = 24)), oneStarMayDelete = false, {}, {})
            }
        }
        val label = compose.onNodeWithText("Permanent delete from disk", substring = true)
        val layouts = mutableListOf<TextLayoutResult>()
        label.performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
        val text = layouts.single()
        val lines = (0 until text.lineCount).map { text.layoutInput.text.substring(text.getLineStart(it), text.getLineEnd(it)) }
        assertTrue("$lines", lines.dropLast(1).all { it.endsWith(" ") })
        val count = compose.onNode(hasText("24 (", substring = true) and hasText("MB)", substring = true))
        assertTrue(count.getUnclippedBoundsInRoot().top >= label.getUnclippedBoundsInRoot().bottom)
    }

    @Test
    fun hidingSaysThatOneStarCanDeleteUnlessThatIsOff() {
        val shown = mutableStateOf(false to true)
        val hide = "Hide from my mixes"
        val album = albumAnswers.first { it.first == hide }.second
        val song = songAnswers.first { it.first == hide }.second
        compose.setContent {
            SoulbeetTheme {
                val (ofAlbum, mayDelete) = shown.value
                if (ofAlbum) {
                    AlbumDeleteGuardSheet(
                        AlbumDeletionUi("al-1", "Night Garden", "Hollow Pines", album), mayDelete, {}, {},
                    )
                } else {
                    MultiListenerGuardSheet(SongRemovalUi("s1", "Cold Frame", "Hollow Pines", song), mayDelete, {}, {})
                }
            }
        }
        for (ofAlbum in listOf(false, true)) for (mayDelete in listOf(true, false)) {
            compose.runOnIdle { shown.value = ofAlbum to mayDelete }
            compose.waitForIdle()
            compose.onAllNodesWithText("While one-star deletion is on", substring = true)
                .assertCountEquals(if (mayDelete) 1 else 0)
            button(hide).assertExists()
        }
    }

    @Test
    fun cancelOfAnAlbumStaysOnAPhone() = albumStays(name = "album-removal")

    @Test
    fun cancelOfASongStaysOnAPhone() = songStays(name = "song-removal")

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun cancelOfAnAlbumStaysOnASmallPhoneWithLargeText() = albumStays(font = 2f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun cancelOfASongStaysOnASmallPhoneWithLargeText() = songStays(font = 2f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w720dp-h360dp-land-xhdpi")
    fun cancelOfAnAlbumStaysOnAPhoneHeldSideways() = albumStays()

    @Test
    @Config(sdk = [34], qualifiers = "en-w720dp-h360dp-land-xhdpi")
    fun cancelOfASongStaysOnAPhoneHeldSideways() = songStays()

    @Test
    @Config(sdk = [34], qualifiers = "en-w840dp-h1100dp-xhdpi")
    fun cancelOfAnAlbumStaysOnATablet() = albumStays(font = 1.5f)

    @Test
    @Config(sdk = [34], qualifiers = "en-w840dp-h1100dp-xhdpi")
    fun cancelOfASongStaysOnATablet() = songStays(font = 1.5f)
}
