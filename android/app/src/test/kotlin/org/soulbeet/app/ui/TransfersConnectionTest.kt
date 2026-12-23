package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.WindowManager
import android.view.inspector.WindowInspector
import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.assertIsNotDisplayed
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.click
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isRoot
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.requestFocus
import androidx.compose.ui.unit.dp
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.time.Duration
import kotlinx.coroutines.CompletableDeferred
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppUiState
import org.soulbeet.app.AskedOfImports
import org.soulbeet.app.R
import org.soulbeet.app.data.DiscardReviewUiState
import org.soulbeet.app.data.DiscardStep
import org.soulbeet.app.data.ImportWay
import org.soulbeet.app.data.MatchDraft
import org.soulbeet.app.data.MatchPickerUiState
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.edition
import org.soulbeet.app.matches
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.TransfersSheet
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiTransferAction
import org.soulbeet.core.FfiTransferGroup
import org.soulbeet.core.FfiTransferItem
import org.soulbeet.core.FfiTransferNote
import org.soulbeet.core.FfiTransferProblem
import org.soulbeet.core.FfiTransferSection
import org.soulbeet.core.FfiTransferSnapshot
import org.soulbeet.core.FfiTransferState

/** SOULBEET_SCREENSHOT_DIR saves what the sheet says about its connection. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class TransfersConnectionTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val state = mutableStateOf(AppUiState())
    private val asked = mutableListOf<String>()
    private var attempts = 0
    private var answer = CompletableDeferred(Unit)

    private fun item(title: String, artist: String, state: FfiTransferState, progress: Double = 100.0) = FfiTransferItem(
        id = title, item = "$title.flac", source = "peer", backend = "slskd", batchId = null, batchLabel = null,
        title = title, artist = artist, state = state, progress = progress, speedBps = 0.0, sizeBytes = 1000uL,
        transferredBytes = 1000uL, error = null, skipReason = null, candidateCount = null,
        canCancel = state == FfiTransferState.QUEUED || state == FfiTransferState.DOWNLOADING,
        needsAttention = state == FfiTransferState.NEEDS_MATCH, isActive = progress < 100.0,
        problem = null, menu = emptyList(), importSent = false, isChecking = false, details = null,
    )

    private fun group(
        title: String,
        section: FfiTransferSection,
        items: List<FfiTransferItem>,
        note: FfiTransferNote?,
        main: FfiTransferAction? = null,
        menu: List<FfiTransferAction> = emptyList(),
        percent: Int = 100,
    ) = FfiTransferGroup(
        groupId = title, batchId = null, isAlbum = items.size > 1, title = title, artist = items.first().artist,
        section = section, notes = listOfNotNull(note), percent = percent.toUByte(), items = items,
        activeCount = 0u, needsAttentionCount = 0u, completedCount = 0u,
        keptItem = items.first().item.takeIf { section == FfiTransferSection.NEEDS_MATCH },
        importSent = false, lossyService = null, removable = listOf(items.first().item), check = null,
        ending = items.first().state.takeIf { section == FfiTransferSection.COMPLETED },
        main = main, menu = menu, opensDetails = main == null && items.size == 1, details = noTransferDetails,
    )

    private val nightGarden = group(
        "Night Garden", FfiTransferSection.NEEDS_MATCH,
        listOf("Cold Frame", "Greenhouse Radio").map { item(it, "Hollow Pines", FfiTransferState.NEEDS_MATCH) },
        note = null, main = FfiTransferAction.CHOOSE_MATCH,
        menu = listOf(
            FfiTransferAction.MATCH_AGAIN, FfiTransferAction.CURRENT_TAGS,
            FfiTransferAction.DETAILS, FfiTransferAction.DISCARD,
        ),
    )
    private val glasshouse = group(
        "Glasshouse", FfiTransferSection.FAILED, listOf(item("Glasshouse", "Mira Vale", FfiTransferState.FAILED)),
        note = FfiTransferNote.Problem(FfiTransferProblem.SOURCE_OFFLINE), main = FfiTransferAction.REMOVE_FROM_LIST,
        menu = listOf(FfiTransferAction.DETAILS),
    )
    private val quietAntenna = group(
        "Quiet Antenna", FfiTransferSection.IN_PROGRESS,
        listOf(item("Quiet Antenna", "Senders", FfiTransferState.DOWNLOADING, progress = 41.0)),
        note = FfiTransferNote.Downloading(41u), percent = 41,
    )
    private val saltLamp = group(
        "Salt Lamp", FfiTransferSection.IN_PROGRESS,
        listOf(item("Salt Lamp", "Marrow Choir", FfiTransferState.ORGANIZING, progress = 99.0)),
        note = FfiTransferNote.Adding,
    )
    private val paperLanterns = group(
        "Paper Lanterns", FfiTransferSection.COMPLETED,
        listOf(item("Paper Lanterns", "Static Harbor", FfiTransferState.IN_LIBRARY)), note = null,
    )
    private val all = listOf(nightGarden, glasshouse, quietAntenna, saltLamp, paperLanterns)

    /** As the core tells it: an old list has an old share, and what changes something waits. */
    private fun listed(freshness: FfiFreshness, groups: List<FfiTransferGroup> = all): AppUiState {
        val shown = groups.map { group ->
            val percent = (group.notes.firstOrNull() as? FfiTransferNote.Downloading)?.percent
            if (freshness == FfiFreshness.LIVE) {
                group
            } else {
                group.copy(
                    notes = percent?.let { listOf(FfiTransferNote.LastUpdate(it)) } ?: group.notes,
                    held = (listOfNotNull(group.main) + group.menu) - FfiTransferAction.DETAILS,
                )
            }
        }
        return AppUiState(
            transferSnapshot = FfiTransferSnapshot(
                connected = freshness == FfiFreshness.LIVE, freshness = freshness,
                items = groups.flatMap { it.items }, groups = shown, history = listOf("Paper Lanterns.flac"),
                activeCount = 0u, needsAttentionCount = 0u,
            ),
        )
    }

    private val waiting = listed(FfiFreshness.UNANSWERED, emptyList())

    private val sheet: @Composable () -> Unit = {
        SoulbeetTheme {
            TransfersSheet(
                state = state.value,
                onDismiss = { asked += "close" },
                onStopTransfers = { asked += "stop" },
                onClearHistory = { asked += "clear" },
                onDismissTransfers = { asked += "dismiss" },
                onReviewDiscard = { _, _ -> asked += "review" },
                onCheckDiscardAgain = { asked += "check" },
                onConfirmDiscard = { asked += "delete" },
                onCloseDiscardReview = { asked += "keep" },
                onFindMatches = { asked += "match" },
                onCloseMatchPicker = { asked += "hide" },
                onEditMatchDraft = { item, change ->
                    val picker = state.value.matchPickers.getValue(item)
                    val changed = picker.copy(draft = picker.draft?.let(change))
                    state.value = state.value.copy(matchPickers = state.value.matchPickers + (item to changed))
                },
                onResolveImportChoice = { _, choice -> asked += "import ${(choice as FfiImportChoice.Candidate).id}" },
                onCheckLibrary = { asked += "look" },
                importActions = AskedOfImports(mutableListOf()),
                onDiagnose = { Result.failure(IllegalStateException()) },
                onReconnect = {
                    attempts += 1
                    answer.await()
                },
            )
        }
    }

    private fun show(first: AppUiState) {
        // Buttons take focus for a keyboard or a remote only.
        InstrumentationRegistry.getInstrumentation().setInTouchMode(false)
        state.value = first
        compose.setContent(sheet)
        compose.focusSheet()
    }

    private fun becomes(next: AppUiState) {
        compose.runOnIdle { state.value = next }
        compose.waitForIdle()
    }

    private fun text(id: Int) = RuntimeEnvironment.getApplication().getString(id)

    private fun save(name: String) {
        val dir = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        compose.waitForIdle()
        val bitmap = compose.runOnIdle {
            val views = WindowInspector.getGlobalWindowViews()
            val screen = views.maxBy { it.height }
            Bitmap.createBitmap(screen.width, screen.height, Bitmap.Config.ARGB_8888).also { bitmap ->
                val canvas = Canvas(bitmap)
                for (view in views) {
                    val params = view.layoutParams as WindowManager.LayoutParams
                    canvas.save()
                    canvas.translate(params.x.toFloat(), params.y.toFloat())
                    view.draw(canvas)
                    canvas.restore()
                }
            }
        }
        File(dir).mkdirs()
        File(dir, "android-$name.png").outputStream().use { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }
    }

    /** Where everything that has words is, in pixels. */
    private fun places(): Map<String, List<Rect>> {
        val found = mutableMapOf<String, MutableList<Rect>>()
        fun visit(node: SemanticsNode) {
            val said = node.config.getOrNull(SemanticsProperties.Text)?.joinToString { it.text }
                ?: node.config.getOrNull(SemanticsProperties.ContentDescription)?.joinToString()
            if (said != null) found.getOrPut(said) { mutableListOf() } += Rect(node.positionInRoot, node.size.run {
                androidx.compose.ui.geometry.Size(width.toFloat(), height.toFloat())
            })
            node.children.forEach(::visit)
        }
        compose.onAllNodes(isRoot(), useUnmergedTree = true).fetchSemanticsNodes().forEach(::visit)
        return found
    }

    private fun assertNothingMoves(name: String? = null) {
        val live = listed(FfiFreshness.LIVE)
        show(live)
        name?.let { save("$it-live") }
        val before = places()
        becomes(listed(FfiFreshness.STALE))
        name?.let { save("$it-gone") }
        val during = places()
        // Only the words of the status and of the share are other ones.
        val changed = before.keys - during.keys
        assertEquals(changed.toString(), 1, changed.size)
        for ((what, where) in before - changed) assertEquals(what, where, during[what])

        val retry = retryNow().assertHeightIsAtLeast(48.dp).assertWidthIsAtLeast(48.dp).getUnclippedBoundsInRoot()
        val title = compose.onNodeWithText(text(R.string.android_transfers_title), useUnmergedTree = true)
            .getUnclippedBoundsInRoot()
        val close = compose.onNodeWithContentDescription(text(R.string.android_common_close)).getUnclippedBoundsInRoot()
        assertEquals("the targets touch and never overlap", close.left.value, retry.right.value, 0.6f)
        assertTrue("$title $retry", retry.left + 8.dp >= title.right + 11.5.dp)

        becomes(live)
        // A screen reader hears that it is back, from a place nobody sees.
        val after = places()
        val connected = text(R.string.settings_status_connected)
        assertEquals(setOf(connected), after.keys - before.keys)
        assertTrue(after.getValue(connected).single().run { width <= 2f && height <= 2f })
        assertEquals(before, after - connected)
    }

    /** With its words where they have the room. */
    private fun retryNow() = compose.onNodeWithText(text(R.string.downloads_retry_now)).takeIf { it.isThere() }
        ?: compose.onNodeWithContentDescription(text(R.string.downloads_retry_now), substring = true)

    private fun SemanticsNodeInteraction.isThere() = runCatching { fetchSemanticsNode() }.isSuccess

    @Test
    fun nothingMovesWhenTheConnectionGoesOrComesBack() {
        assertNothingMoves("transfers-connection")
        becomes(listed(FfiFreshness.STALE))
        val further = quietAntenna.copy(notes = listOf(FfiTransferNote.Downloading(77u)), percent = 77u)
        becomes(listed(FfiFreshness.LIVE, listOf(nightGarden, glasshouse, further, paperLanterns)))
        assertTrue(compose.onNodeWithText("77%", substring = true).isThere())
        save("transfers-connection-back")
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingMovesOnANarrowPhone() = assertNothingMoves("transfers-connection-320")

    @Test
    @Config(qualifiers = "en-w360dp-h740dp-xhdpi")
    fun nothingMovesOnASmallPhone() = assertNothingMoves()

    @Test
    @Config(qualifiers = "en-w430dp-h932dp-xhdpi")
    fun nothingMovesOnALargePhone() = assertNothingMoves("transfers-connection-430")

    @Test
    @Config(qualifiers = "en-w800dp-h1280dp-xhdpi")
    fun nothingMovesOnATablet() = assertNothingMoves("transfers-connection-tablet")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun nothingMovesInGerman() = assertNothingMoves("transfers-connection-320-de")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun nothingMovesInRussian() = assertNothingMoves()

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun nothingMovesInRussianOnANarrowPhone() = assertNothingMoves("transfers-connection-320-ru")

    @Test
    fun nothingMovesWithLargerText() {
        RuntimeEnvironment.setFontScale(1.3f)
        assertNothingMoves()
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingMovesWithTheLargestText() {
        RuntimeEnvironment.setFontScale(2f)
        assertNothingMoves("transfers-connection-320-large")
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun nothingMovesWithTheLargestTextInGerman() {
        RuntimeEnvironment.setFontScale(2f)
        assertNothingMoves("transfers-connection-320-de-large")
    }

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun nothingMovesWithTheLargestTextInRussian() {
        RuntimeEnvironment.setFontScale(2f)
        assertNothingMoves("transfers-connection-320-ru-large")
    }

    @Test
    fun anOldListChangesNothingAndStaysReadable() {
        show(listed(FfiFreshness.STALE))
        compose.onNodeWithText("Last update · 41%").performScrollTo().assertIsDisplayed()
        val held = listOf(
            compose.onNodeWithText("Choose match"),
            compose.onNodeWithText("Remove from list"),
            compose.onNodeWithText("Clear history"),
            compose.onNodeWithContentDescription("Cancel download: Quiet Antenna"),
        )
        for (button in held) button.performScrollTo().assertIsNotEnabled().performTouchInput { click() }

        compose.onNodeWithContentDescription("More options for Night Garden").performScrollTo().performClick()
        compose.focusSheet()
        save("transfers-connection-menu")
        for (action in listOf("Try matching again", "Import with current tags", "Discard downloaded files…")) {
            compose.onNodeWithText(action).assertIsNotEnabled().performTouchInput { click() }
        }
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }
        compose.onNodeWithText("Details").assertIsEnabled().performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details for Night Garden").assertIsDisplayed()
        compose.onNodeWithText("Close").performClick()
        compose.onNodeWithText("Night Garden").performScrollTo().performClick()
        compose.onNodeWithText("Greenhouse Radio").performScrollTo().assertIsDisplayed()
        save("transfers-connection-album")

        // What was held back is not done later by itself, and works again.
        becomes(listed(FfiFreshness.LIVE))
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }
        // Long enough after the presses before, and after the songs that opened moved the rows.
        ShadowSystemClock.advanceBy(Duration.ofMillis(500))
        compose.mainClock.advanceTimeBy(500)
        for (button in held) button.performScrollTo().assertIsEnabled().performClick()
        compose.runOnIdle { assertEquals(listOf("match", "dismiss", "clear", "stop"), asked) }
    }

    private val editions = matches(edition("r1"), edition("r2", disambig = "Tour CD"))
    private val picker = mapOf("Cold Frame.flac" to MatchPickerUiState(MatchDraft.of(editions), isOpen = true))
    private val review = DiscardReviewUiState("Cold Frame.flac", "Night Garden", DiscardStep.Review("s1", listOf("a.flac")))

    @Test
    fun openMatchesImportNothingFromAnOldListAndKeepWhatIsChosen() {
        show(listed(FfiFreshness.STALE).copy(matchPickers = picker))
        val button = compose.onNodeWithText("Import selected edition")
        compose.onAllNodes(isSelectable())[1].performScrollTo().performClick().assertIsSelected()
        button.performScrollTo().assertIsNotEnabled().performTouchInput { click() }
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }

        becomes(state.value.copy(transferSnapshot = listed(FfiFreshness.LIVE).transferSnapshot))
        compose.runOnIdle { assertEquals("nothing is sent by itself", emptyList<String>(), asked) }
        compose.onAllNodes(isSelectable())[1].assertIsSelected()
        button.performScrollTo().assertIsEnabled().performClick()
        compose.runOnIdle { assertEquals(listOf("import r2"), asked) }
    }

    @Test
    fun openMatchesAndAnOpenReviewCanBeClosedOnAnOldList() {
        val old = listed(FfiFreshness.STALE).copy(matchPickers = picker)
        show(old)
        compose.onNodeWithText("Hide matches").performScrollTo().assertIsEnabled().performClick()
        compose.runOnIdle { assertEquals(listOf("hide"), asked) }

        becomes(old.copy(matchPickers = emptyMap(), discardReview = review))
        compose.focusSheet()
        compose.onNodeWithText("Delete 1 file").assertIsNotEnabled().performTouchInput { click() }
        compose.onNodeWithText("Keep files").assertIsEnabled().performClick()
        compose.runOnIdle { assertEquals(listOf("hide", "keep"), asked) }
    }

    @Test
    fun aPressAsksOnceAndIsSeenForASecond() {
        show(listed(FfiFreshness.STALE))
        val retry = compose.onNodeWithContentDescription("Retry now")
        val press = { retry.performTouchInput { click() } }
        repeat(3) { press() }
        assertEquals(1, attempts)
        retry.assertIsNotEnabled()
        compose.mainClock.autoAdvance = false
        save("transfers-connection-tapped")
        compose.mainClock.autoAdvance = true
        compose.mainClock.advanceTimeBy(1_100)
        retry.assertIsEnabled()

        // An attempt that takes longer is waited for.
        answer = CompletableDeferred()
        press()
        compose.mainClock.advanceTimeBy(5_000)
        press()
        assertEquals(2, attempts)
        retry.assertIsNotEnabled()
        answer.complete(Unit)
        compose.mainClock.advanceTimeBy(100)
        retry.assertIsEnabled()
    }

    @Test
    fun theFocusOfAButtonThatGoesIsOnTheTitle() {
        show(listed(FfiFreshness.STALE))
        compose.onNodeWithContentDescription("Retry now").requestFocus().assertIsFocused()
        becomes(listed(FfiFreshness.LIVE))
        compose.onNodeWithText("Transfers").assertIsFocused()
    }

    @Test
    fun theFocusOfTheFirstMessageIsOnTheTitleOnceTheListIsThere() {
        for (next in listOf(listed(FfiFreshness.LIVE), listed(FfiFreshness.LIVE, emptyList()))) {
            if (state.value.transferSnapshot == null) show(waiting) else becomes(waiting)
            compose.onNodeWithText("Retry now").requestFocus().assertIsFocused()
            becomes(next)
            compose.onNodeWithText("Transfers").assertIsFocused()
        }
    }

    @Test
    fun aPressMeantForTheMessageDoesNotReachTheListInItsPlace() {
        val failed = List(6) { nth ->
            glasshouse.copy(groupId = "failed $nth", title = "Glasshouse $nth", removable = listOf("$nth.flac"))
        }
        show(waiting)
        compose.mainClock.autoAdvance = false
        fun turnsInto(next: AppUiState) {
            compose.runOnIdle { state.value = next }
            compose.waitForIdle()
            compose.mainClock.advanceTimeBy(100)
        }
        turnsInto(listed(FfiFreshness.LIVE, failed))
        val whole = compose.onAllNodes(hasText("Remove from list")).fetchSemanticsNodes()
            .indexOfFirst { it.boundsInRoot.height >= it.size.height }
        val press = { compose.onAllNodes(hasText("Remove from list"))[whole].performTouchInput { click() } }
        press()
        compose.mainClock.advanceTimeBy(300)
        press()
        compose.mainClock.advanceTimeByFrame()
        assertEquals(emptyList<String>(), asked)

        compose.mainClock.advanceTimeBy(200)
        press()
        compose.mainClock.advanceTimeByFrame()
        assertEquals(listOf("dismiss"), asked)

        // Where rows come and go later, those that stay in their place take a press at once.
        ShadowSystemClock.advanceBy(Duration.ofMillis(500))
        turnsInto(listed(FfiFreshness.LIVE, failed.dropLast(1)))
        press()
        compose.mainClock.advanceTimeByFrame()
        assertEquals(listOf("dismiss", "dismiss"), asked)
    }

    @Test
    fun aListThatIsThereWhenTheSheetOpensTakesAPressAtOnce() {
        compose.mainClock.autoAdvance = false
        show(listed(FfiFreshness.LIVE))
        compose.mainClock.advanceTimeBy(100)
        compose.onNodeWithText("Remove from list").performTouchInput { click() }
        compose.mainClock.advanceTimeByFrame()
        assertEquals(listOf("dismiss"), asked)
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theTitleAndItsStatusStayWhileTheListScrolls() {
        show(listed(FfiFreshness.STALE))
        val before = compose.onNodeWithText("Transfers").getUnclippedBoundsInRoot()
        compose.onNodeWithText("Needs a match").assertIsDisplayed()
        compose.onNodeWithText("Paper Lanterns").performScrollTo()
        compose.onNodeWithText("Needs a match").assertIsNotDisplayed()
        save("transfers-connection-scrolled")
        assertEquals(before, compose.onNodeWithText("Transfers").assertIsDisplayed().getUnclippedBoundsInRoot())
        compose.onNodeWithContentDescription("Retry now").assertIsDisplayed()
        compose.onNodeWithContentDescription("Close").assertIsDisplayed()
    }

    /** To the side and back. What is open stays, and nothing was asked for by the way. */
    private fun assertStaysOverATurn(isThere: () -> Unit) {
        isThere()
        repeat(2) {
            compose.turnPhone(sheet)
            isThere()
        }
        compose.runOnIdle { assertEquals(emptyList<String>(), asked) }
    }

    private fun assertTheListStaysOverATurn() {
        show(waiting)
        compose.onNodeWithText("Retry now").performScrollTo().requestFocus()
        assertStaysOverATurn { compose.onNodeWithText("Reconnecting…").performScrollTo().assertIsDisplayed() }

        becomes(listed(FfiFreshness.STALE))
        compose.mainClock.advanceTimeBy(600)
        compose.onNodeWithText("Night Garden").performScrollTo().performClick()
        retryNow().requestFocus()
        assertStaysOverATurn {
            compose.onNodeWithText("Greenhouse Radio").performScrollTo().assertIsDisplayed()
            compose.onNodeWithText("Remove from list").assertIsNotEnabled()
            compose.onNodeWithText("Paper Lanterns").performScrollTo().assertIsDisplayed()
            retryNow().assertIsDisplayed()
        }
        becomes(listed(FfiFreshness.LIVE))
        compose.onNodeWithText("Transfers").assertIsDisplayed()
        compose.onNodeWithText("Greenhouse Radio").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun theListStaysWhenThePhoneIsTurned() = assertTheListStaysOverATurn()

    @Test
    fun theListStaysWhenThePhoneIsTurnedWithTheLargestText() {
        RuntimeEnvironment.setFontScale(2f)
        assertTheListStaysOverATurn()
    }

    private fun assertTheDialogsStayOverATurn() {
        val old = listed(FfiFreshness.STALE)
        show(old)
        compose.onNodeWithContentDescription("More options for Night Garden").performScrollTo().performClick()
        compose.focusSheet()
        compose.onNodeWithText("Details").performClick()
        compose.focusSheet()
        assertStaysOverATurn { compose.onNodeWithText("Details for Night Garden").assertIsDisplayed() }
        compose.onNodeWithText("Close").performClick()
        compose.onNodeWithText("Details for Night Garden").assertDoesNotExist()

        becomes(old.copy(discardReview = review))
        compose.focusSheet()
        assertStaysOverATurn {
            compose.onNodeWithText("Keep files").assertIsDisplayed().assertIsFocused()
            compose.onNodeWithText("Delete 1 file").assertIsNotEnabled()
        }
        // The files are gone, and with them the row whose menu had the focus.
        becomes(listed(FfiFreshness.LIVE, all - nightGarden))
        compose.onNodeWithText("Keep files").assertDoesNotExist()
        compose.onNodeWithText("Glasshouse").performScrollTo().assertIsDisplayed()
    }

    @Test
    fun theDialogsStayWhenThePhoneIsTurned() = assertTheDialogsStayOverATurn()

    @Test
    fun theDialogsStayWhenThePhoneIsTurnedWithTheLargestText() {
        RuntimeEnvironment.setFontScale(2f)
        assertTheDialogsStayOverATurn()
    }

    private fun assertWhatIsTypedStaysOverATurn() {
        val byLink = MatchDraft.of(editions).copy(waysOpen = true, openWay = ImportWay.LINK)
        val open = mapOf("Cold Frame.flac" to MatchPickerUiState(byLink, isOpen = true))
        show(listed(FfiFreshness.LIVE).copy(matchPickers = open))
        val release = "0f3c8a52"
        compose.onNode(hasSetTextAction()).performScrollTo().performTextInput(release)
        assertStaysOverATurn { compose.onNodeWithText(release).performScrollTo().assertIsDisplayed() }
    }

    @Test
    fun whatIsTypedStaysWhenThePhoneIsTurned() = assertWhatIsTypedStaysOverATurn()

    @Test
    fun whatIsTypedStaysWhenThePhoneIsTurnedWithTheLargestText() {
        RuntimeEnvironment.setFontScale(2f)
        assertWhatIsTypedStaysOverATurn()
    }

    /** In every state without a row the sheet is as high, so nothing jumps under a finger. */
    private fun assertOneHeight() {
        show(AppUiState())
        fun place(id: Int) = compose.onNodeWithText(text(id)).getUnclippedBoundsInRoot()
        val title = place(R.string.android_transfers_title)
        val close = compose.onNodeWithContentDescription(text(R.string.android_common_close)).getUnclippedBoundsInRoot()
        val words = place(R.string.downloads_checking).top
        val others = listOf(
            waiting,
            listed(FfiFreshness.LIVE, emptyList()),
            listed(FfiFreshness.OFF, emptyList()),
            AppUiState(config = PersistedAppConfig(offlineOnly = true)),
        )
        for (next in others) {
            becomes(next)
            assertEquals("$next", title, place(R.string.android_transfers_title))
            val cross = compose.onNodeWithContentDescription(text(R.string.android_common_close))
            assertEquals(close, cross.getUnclippedBoundsInRoot())
            if (next == waiting) assertEquals(words, place(R.string.downloads_reconnecting).top)
        }
    }

    @Test
    fun theSheetKeepsItsHeightUntilThereAreRows() = assertOneHeight()

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun theSheetKeepsItsHeightInGerman() = assertOneHeight()

    @Test
    @Config(qualifiers = "ru-w320dp-h1200dp-xhdpi")
    fun theSheetKeepsItsHeightWithTheLargestTextInRussian() {
        RuntimeEnvironment.setFontScale(2f)
        assertOneHeight()
    }

    /**
     * Here the text about an empty list needs more room than the message about the first one. The
     * screen is tall, because a sheet that fills it cannot grow.
     */
    @Test
    @Config(qualifiers = "fr-w320dp-h1200dp-xhdpi")
    fun theSheetKeepsItsHeightWithTheLargestTextInFrench() {
        RuntimeEnvironment.setFontScale(2f)
        assertOneHeight()
    }

    @Test
    fun aScreenReaderHearsThatTheFirstListIsLate() {
        show(AppUiState())
        val said = compose.onNodeWithText("Checking transfers…")
        said.assert(SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite))
        becomes(waiting)
        val late = compose.onNodeWithText("Reconnecting…")
        late.assert(SemanticsMatcher.expectValue(SemanticsProperties.LiveRegion, LiveRegionMode.Polite))
    }

    @Test
    fun beforeTheFirstListOnlyItsPlaceSaysHowItGoes() {
        fun without(freshness: FfiFreshness) = listed(freshness, emptyList())
        show(AppUiState())
        save("transfers-checking")
        compose.onNodeWithText("Checking transfers…").assertIsDisplayed()
        compose.onNodeWithText("Retry now").assertDoesNotExist()

        becomes(without(FfiFreshness.UNANSWERED))
        save("transfers-waiting")
        compose.onNodeWithText("Reconnecting…").assertIsDisplayed()
        compose.onNodeWithText("Waiting for the latest transfer list.").assertIsDisplayed()
        compose.onNodeWithContentDescription("Retry now").assertDoesNotExist()
        compose.onNodeWithText("Retry now").assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(1, attempts)
        compose.onNodeWithText("No active transfers").assertDoesNotExist()

        becomes(without(FfiFreshness.LIVE))
        save("transfers-empty")
        compose.onNodeWithText("No active transfers").assertIsDisplayed()

        // An empty list is still what was known last.
        becomes(without(FfiFreshness.STALE))
        compose.onNodeWithText("No active transfers").assertIsDisplayed()
        compose.onNodeWithContentDescription("Retry now").assertIsDisplayed()
    }

    @Test
    fun whoeverAsksForNoListIsNotReconnecting() {
        val old = listed(FfiFreshness.STALE)
        show(old.copy(config = PersistedAppConfig(offlineOnly = true)))
        save("transfers-offline-only")
        compose.onNodeWithText("Night Garden").assertDoesNotExist()
        compose.onNodeWithContentDescription("Retry now").assertDoesNotExist()

        becomes(listed(FfiFreshness.OFF, emptyList()))
        save("transfers-signed-out")
        compose.onNodeWithText("Session expired. Please log in again.").assertIsDisplayed()
        compose.onNodeWithText("Retry now").assertDoesNotExist()
    }
}
