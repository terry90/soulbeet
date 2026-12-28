package org.soulbeet.app.ui

import android.graphics.Color
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTransferSnapshot
import androidx.compose.ui.test.isFocused
import androidx.compose.ui.test.performTextClearance
import androidx.compose.ui.test.assertIsNotFocused
import androidx.compose.ui.test.assertIsFocused
import androidx.compose.ui.test.click
import androidx.compose.ui.geometry.Offset
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.ViewCompat
import androidx.core.graphics.Insets
import android.view.ViewGroup
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.SemanticsPropertyKey
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnySibling
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasProgressBarRangeInfo
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performImeAction
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipeDown
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.DpRect
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.height
import androidx.compose.ui.unit.width
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.LibraryTracksStatus
import org.soulbeet.app.R
import org.soulbeet.app.TrackAcquireState
import org.soulbeet.app.data.LibraryImportsUiState
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.importCard
import org.soulbeet.app.libraryTracksQuery
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.FirstSongsActions
import org.soulbeet.app.ui.screens.HomeScreen
import org.soulbeet.app.ui.screens.KeepsTypedLink
import org.soulbeet.app.ui.screens.LibraryScreen
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiImportStatus
import org.soulbeet.core.FfiLibraryStats
import org.soulbeet.core.FfiNavidromeLink
import org.soulbeet.media.MediaPlaybackUiState
import org.soulbeet.media.R as MediaR
import kotlin.math.abs

/** SOULBEET_SCREENSHOT_DIR saves every state of Home without songs, with the bars around it. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class FirstSongsScreenTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val link = "https://open.spotify.com/playlist/night-walk"
    private val config = PersistedAppConfig(
        serverUrl = "https://music.example.com", authKind = StoredAuthKind.BEARER, authToken = "token", username = "alice",
    )

    private fun stats(songs: ULong = 0uL, whole: Boolean = true, navidrome: FfiNavidromeLink? = FfiNavidromeLink.LINKED) =
        FfiLibraryStats(
            trackCount = songs, albumCount = 0uL, artistCount = 0uL, playlistCount = 0uL,
            starredTrackCount = 0uL, pendingDiscoveryCount = 0uL, readWhole = whole, navidrome = navidrome,
        )

    private val none = AppUiState(
        isBooting = false, hasLoadedLibrarySnapshot = true, config = config, libraryStats = stats(), hasMusicFolder = true,
    )
    private val unread = none.copy(libraryStats = stats(whole = false))
    private val arriving = none.copy(
        trackAcquireStates = (1..18).associate {
            "song-$it" to TrackAcquireState.InFlight(artist = "Hollow Pines", title = "Song $it", plays = null)
        },
    )

    private val states = linkedMapOf(
        "reading" to unread.copy(isSyncing = true),
        "empty" to none,
        "typed" to none.copy(firstSongsLink = link),
        "arriving" to arriving,
        "no-folder" to none.copy(hasMusicFolder = false),
        "not-linked" to none.copy(libraryStats = stats(whole = false, navidrome = FfiNavidromeLink.NOT_LINKED)),
        "not-set-up" to none.copy(libraryStats = stats(whole = false, navidrome = FfiNavidromeLink.NOT_SET_UP)),
        "failed" to unread.copy(librarySyncFailed = true),
        "offline" to none.copy(config = config.copy(offlineOnly = true)),
        "not-played" to none.copy(libraryStats = stats(songs = 1_204uL)),
    )

    private val playlist = FfiPlaylist(
        id = "walks", name = "Walks", comment = null, owner = "alice", songCount = 5L, durationSecs = 1200L,
        coverArtId = null, isSmart = false, kind = "user", slug = null, changedAt = null, offlinePriority = false, updatedAt = 0L,
    )
    private val state = mutableStateOf(none)
    private val keyboard = mutableStateOf(0.dp)
    private val stood = mutableStateOf(false)
    private val asked = mutableListOf<String>()
    private val actions = FirstSongsActions(
        changeLink = { state.value = state.value.copy(firstSongsLink = it) },
        preview = { asked += "preview" },
        findSong = { asked += "find" },
        viewActivity = { asked += "activity" },
        openSettings = { asked += "settings ${it.tab}" },
        retry = { asked += "retry" },
        goOnline = { asked += "online" },
        openLibrary = { asked += "library" },
        check = { asked += "check" },
        stands = { stood.value = it },
    )
    private val restoring = StateRestorationTester(compose)

    private fun open(first: AppUiState = none, fontScale: Float = 1f, player: Boolean = true, tab: AppTab = AppTab.HOME) {
        state.value = first
        RuntimeEnvironment.setFontScale(fontScale)
        restoring.setContent { Page(player, tab) }
        compose.waitForIdle()
    }

    @Composable
    private fun Page(player: Boolean = true, tab: AppTab = AppTab.HOME) {
        val told = state.value.copy(firstSongsStood = stood.value)
        val now = if (player) told.copy(playback = playing) else told
        SoulbeetTheme {
            StudioScaffold(
                sessionPrompt = { SessionPrompt(now) { asked += "sign in" } },
                topBar = {
                    SoulbeetTopAppBar(
                        title = words(tab.labelRes()), offline = now.offlineShown,
                        unreadNotifications = 0, activeTransfers = now.activeTransfersCount, needsAttentionTransfers = 0,
                        showConnectAction = false, isRemoteControlling = false, onOpenConnect = {},
                        onOpenNotifications = {}, onOpenTransfers = {}, onGoOnline = {}, onOpenSettings = {},
                    )
                },
                bottomBar = {
                    Column(Modifier.fillMaxWidth().testTag("bars")) {
                        StudioBottomPanel(tab, {}, "test.art", null, player) { tint ->
                            MiniPlayer(
                                now, MutableStateFlow(45_000L), "test.art", onExpand = {}, onOpenConnect = {},
                                onTogglePlayPause = {}, onRecover = {}, onSeekTo = {}, onSkipNext = {}, onSkipPrevious = {},
                                onArtworkTint = tint,
                            )
                        }
                        // Stands in for the keyboard, which pushes the bars out of sight.
                        Box(Modifier.fillMaxWidth().height(keyboard.value))
                    }
                },
            ) { padding ->
                Box(Modifier.fillMaxSize()) {
                    if (tab == AppTab.HOME) {
                        HomeScreen(
                            state = now, artAuthority = "test.art", bottomContentPadding = padding, onResumeItem = {},
                            onOpenMix = {}, onPlayMix = {}, onOpenTriage = {}, onOpenPlaylist = {}, onPlayTrack = {},
                            onAddToPlaylist = {}, onShareTrack = {},
                            onTriggerSync = { state.value = state.value.copy(isSyncing = true) },
                            firstSongs = actions,
                        )
                    } else {
                        LibraryScreen(
                            state = now, artAuthority = "test.art", bottomContentPadding = padding,
                            onSetOffline = {}, onSelectCategory = {}, onOpenPlaylist = {}, onOpenAlbum = {},
                            onOpenArtist = {}, onTogglePin = { _, _ -> }, onPlayQueue = { _, _, _ -> },
                            onPlayTriageCard = {}, onRemoveTrack = {}, onAddToPlaylist = {},
                            onShareTrack = {}, onCreatePlaylist = { _, _ -> },
                            onImportPlaylist = { asked += "import" }, onFindSong = { asked += "find" },
                            onLibraryTrackQueryChange = {}, onSelectLibraryTrackSort = {},
                            onToggleLibraryTrackSortOrder = {}, onLoadMoreLibraryTracks = {}, onRetryLibraryTracks = {},
                            onPlayAllLibraryTracks = {}, onPlayShuffledLibraryTracks = {},
                        )
                    }
                }
            }
        }
    }

    private val playing = MediaPlaybackUiState(
        currentTrackId = "song", title = "Velvet Horizon", artist = "Orchid Telegraph", isPlaying = true,
        playWhenReady = true, durationMs = 180_000L,
    )

    private fun show(next: AppUiState) {
        compose.runOnIdle { state.value = next }
        compose.waitForIdle()
    }

    private fun words(id: Int) = RuntimeEnvironment.getApplication().getString(id)
    private val previewButton get() = compose.onNode(hasText(words(org.soulbeet.app.R.string.home_onboarding_playlist_preview_btn)) and hasClickAction())
    private val field get() = compose.onNode(hasSetTextAction())
    private val barsTop get() = compose.onNodeWithTag("bars").getUnclippedBoundsInRoot().top

    private fun exists(text: String): Boolean = compose.onAllNodes(hasText(text, substring = true)).fetchSemanticsNodes().isNotEmpty()

    @Test
    fun anExpiredSessionOffersSignInWithoutLeavingHome() {
        val expired = home(1_204uL).copy(needsSignIn = true)
        open(expired)
        compose.saveScreen("sign-in-needed")
        val playerTop = barsTop
        val signIn = compose.onNode(hasText(words(R.string.android_onboarding_sign_in)) and hasClickAction())
        compose.onNodeWithText(words(R.string.errors_session_expired)).assertIsDisplayed()
        signIn.assertHeightIsAtLeast(48.dp).performClick()
        assertEquals(listOf("sign in"), asked)
        show(expired.copy(config = config.copy(offlineOnly = true)))
        signIn.assertDoesNotExist()
        show(expired)
        signIn.assertIsDisplayed()
        show(expired.copy(needsSignIn = false))
        signIn.assertDoesNotExist()
        assertEquals("The player stays in place", playerTop, barsTop)
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun anExpiredSessionKeepsTheWholeActionAboveTheLibraryAtLargeText() {
        open(home(1_204uL).copy(needsSignIn = true), fontScale = 1.5f, tab = AppTab.LIBRARY)
        val message = compose.onNodeWithText(words(R.string.errors_session_expired), useUnmergedTree = true)
        val signIn = compose.onNodeWithText(words(R.string.android_onboarding_sign_in), useUnmergedTree = true)
        message.assertIsDisplayed()
        signIn.assertIsDisplayed()
        assertWholeAndAboveTheBars("The sign-in action", signIn.getUnclippedBoundsInRoot())
        compose.saveScreen("sign-in-needed-de-320")
    }

    @Test
    fun theGuideStandsOnlyWhereTheLibraryIsKnownToBeEmpty() {
        open()
        val guide = setOf("empty", "typed", "arriving", "no-folder", "not-linked", "not-set-up")
        for ((name, next) in states) {
            show(next)
            assertEquals(name, name in guide, exists("Preview tracks"))
            compose.saveScreen(name)
        }
        show(states.getValue("reading"))
        compose.onNodeWithContentDescription("Syncing your library...").assertExists()
        show(unread)
        compose.onNodeWithContentDescription("Syncing your library...").assertExists()
        assertEquals("no read has failed", false, exists("could not be loaded"))
        show(none.copy(hasLoadedLibrarySnapshot = false, libraryStats = null))
        assertEquals(false, exists("Preview tracks"))
    }

    @Test
    fun everyReasonHasItsWayOut() {
        open(states.getValue("failed"))
        compose.onNodeWithText("Your songs could not be loaded. Check the connection and try again.").assertExists()
        compose.onNodeWithText("Retry").performClick()
        show(states.getValue("offline"))
        val why = hasText("Offline only is on. Go online to see your songs.")
        compose.onNode(why).assertExists()
        // The bar above has one as well.
        compose.onNode(hasText("Go online") and hasAnySibling(why)).performClick()
        show(states.getValue("not-played"))
        compose.onNodeWithText("Open Library").performClick()
        compose.onNodeWithText("Find a song").performClick()
        compose.runOnIdle { assertEquals(listOf("retry", "online", "library", "find"), asked) }
    }

    @Test
    fun aPressWithoutALinkSaysSoAndMovesNothing() {
        open()
        compose.runOnIdle { assertEquals(listOf("check"), asked) }
        val before = previewButton.getUnclippedBoundsInRoot()
        val find = compose.onNodeWithText("Find a song").getUnclippedBoundsInRoot()
        previewButton.performClick()
        compose.onNodeWithText("Paste a", substring = true).assertExists()
        field.assert(SemanticsMatcher("says what is wrong") { it.config.getOrNull(SemanticsProperties.Error) != null })
        assertEquals(before, previewButton.getUnclippedBoundsInRoot())
        assertEquals(find, compose.onNodeWithText("Find a song").getUnclippedBoundsInRoot())
        compose.saveScreen("no-link")
        field.performTextInput(link)
        assertEquals(null, field.fetchSemanticsNode().config.getOrNull(SemanticsProperties.Error))
        previewButton.performClick()
        field.performImeAction()
        compose.runOnIdle { assertEquals(listOf("check", "preview", "preview"), asked) }
        assertEquals(link, state.value.firstSongsLink)
    }

    @Test
    fun whatIsMissingLeadsToThePageThatMendsIt() {
        val named = listOf<SemanticsPropertyKey<*>>(
            SemanticsProperties.Text, SemanticsProperties.EditableText, SemanticsProperties.ContentDescription,
        )
        val settings = SemanticsMatcher("is a link in a sentence") { node ->
            node.config.none { it.key in named }
        } and hasClickAction()
        open(states.getValue("no-folder"))
        assertTrue(exists("No music folder yet"))
        compose.onNode(settings).performClick()
        show(states.getValue("not-linked"))
        assertTrue(exists("Link your Navidrome account"))
        compose.onNode(settings).performClick()
        show(states.getValue("not-set-up"))
        assertTrue(exists("Your server needs Navidrome"))
        compose.onNode(settings).assertDoesNotExist()
        compose.runOnIdle { assertEquals(listOf("check", "settings library", "settings account"), asked) }
    }

    @Test
    fun theLateAnswerAboutTheFolderMovesNothing() {
        open(none.copy(hasMusicFolder = null))
        val find = compose.onNode(hasText("Find a song") and hasClickAction())
        val before = find.getUnclippedBoundsInRoot()
        for (folder in listOf(false, true)) {
            show(none.copy(hasMusicFolder = folder))
            assertEquals(before, find.getUnclippedBoundsInRoot())
        }
    }

    @Test
    fun theTitleSaysWhatArrivesAndNothingMoves() {
        open()
        val before = previewButton.getUnclippedBoundsInRoot()
        show(arriving)
        compose.onNodeWithText("18 songs", substring = true).assertExists()
        assertEquals(before, previewButton.getUnclippedBoundsInRoot())
        compose.onNodeWithText("View Activity", ignoreCase = true).performClick()
        compose.runOnIdle { assertEquals(listOf("check", "activity"), asked) }
    }

    @Test
    fun nothingTurnsWhileNobodyKnowsWhetherSongsStillArrive() {
        fun arrivingWhile(freshness: FfiFreshness) = arriving.copy(
            transferSnapshot = FfiTransferSnapshot(
                connected = freshness == FfiFreshness.LIVE, freshness = freshness, items = emptyList(),
                groups = emptyList(), history = emptyList(), activeCount = 0u, needsAttentionCount = 0u,
            ),
        )
        val turning = SemanticsMatcher.expectValue(SemanticsProperties.ProgressBarRangeInfo, ProgressBarRangeInfo.Indeterminate)
        open()
        for ((freshness, count) in listOf(FfiFreshness.LIVE to 1, FfiFreshness.STALE to 0)) {
            show(arrivingWhile(freshness))
            compose.onNodeWithText("18 songs", substring = true).assertExists()
            compose.onAllNodes(turning, useUnmergedTree = true).assertCountEquals(count)
        }
    }

    @Test
    fun aFolderThatIsImportedArrivesAsDownloadsDo() {
        open()
        val before = previewButton.getUnclippedBoundsInRoot()
        fun importing(status: FfiImportStatus) =
            none.copy(libraryImports = LibraryImportsUiState(cards = listOf(importCard(status))))
        show(importing(FfiImportStatus.PAUSED))
        compose.onNodeWithText(words(org.soulbeet.app.R.string.home_onboarding_folder_arriving)).assertDoesNotExist()
        show(importing(FfiImportStatus.RUNNING))
        compose.onNodeWithText(words(org.soulbeet.app.R.string.home_onboarding_folder_arriving)).assertExists()
        assertEquals(before, previewButton.getUnclippedBoundsInRoot())
        compose.onNodeWithText("View Activity", ignoreCase = true).performClick()
        compose.runOnIdle { assertEquals("activity", asked.last()) }
    }

    @Test
    fun theGreyBarsHaveTheSizeOfTheGuide() {
        open(states.getValue("failed"))
        val waiting = compose.onNode(hasText("Retry") and hasClickAction()).getUnclippedBoundsInRoot()
        show(none)
        val button = previewButton.getUnclippedBoundsInRoot()
        assertEquals(button, waiting)
    }

    /** In steps, because the main thread passes changes on only between them. Each has three whole frames, because the clock rounds up to one. */
    private fun pass(ms: Long) = repeat((ms / 48).toInt()) {
        compose.mainClock.advanceTimeBy(48)
        compose.waitForIdle()
    }

    @Test
    fun theFirstSongsWaitUntilTheListenerIsDone() {
        compose.mainClock.autoAdvance = false
        open()
        previewButton.performTouchInput {
            down(center)
            cancel()
        }
        val some = none.copy(libraryStats = stats(songs = 3uL))
        state.value = some
        pass(800)
        previewButton.assertExists()
        pass(1_200)
        assertEquals(false, exists("Preview tracks"))

        state.value = none.copy(firstSongsLink = link)
        pass(2_000)
        state.value = some.copy(firstSongsLink = link)
        pass(5_000)
        previewButton.assertExists()
        state.value = some
        pass(100)
        assertEquals(false, exists("Preview tracks"))
    }

    private fun home(songs: ULong, link: String = "") = none.copy(libraryStats = stats(songs = songs), firstSongsLink = link)

    @Test
    fun aTypedLinkStaysInSightWhateverTheLibraryDoes() {
        compose.mainClock.autoAdvance = false
        val unlinked = none.copy(libraryStats = stats(whole = false, navidrome = FfiNavidromeLink.NOT_LINKED), firstSongsLink = link)
        open(unlinked)
        for ((what, next) in listOf(
            "the account was linked" to unread.copy(isSyncing = true),
            "the read failed" to unread.copy(librarySyncFailed = true),
            "it is read again" to unread,
            "songs came" to home(3uL),
            "and went" to none,
            "with an import under way" to arriving,
        )) {
            state.value = next.copy(firstSongsLink = link)
            pass(4_000)
            previewButton.assertExists(what)
            field.assert(hasText(link))
        }
        state.value = home(3uL, link).copy(config = config.copy(offlineOnly = true))
        pass(4_000)
        assertEquals("nothing in it works offline", false, exists("Preview tracks"))
        state.value = home(3uL, link)
        pass(100)
        field.assert(hasText(link))
        state.value = home(3uL)
        pass(100)
        assertEquals(false, exists("Preview tracks"))
    }

    @Test
    @Config(qualifiers = "+qwerty")
    fun theFocusInTheFieldKeepsTheGuideUntilTheSongsWereAskedFor() {
        compose.mainClock.autoAdvance = false
        open()
        field.performClick()
        pass(4_000)
        state.value = home(3uL)
        pass(4_000)
        previewButton.assertExists()
        field.performTextInput(link)
        pass(4_000)
        // The import takes the link out of the field.
        state.value = home(3uL)
        pass(2_000)
        assertEquals(false, exists("Preview tracks"))
    }

    @Test
    fun greyBarsTakeThePlaceOfMusicForThreeSecondsAtMost() {
        compose.mainClock.autoAdvance = false
        val bars = compose.onNodeWithContentDescription("Syncing your library...")
        open(home(3uL))
        pass(2_000)
        state.value = arriving
        pass(2_500)
        bars.assertExists()
        assertEquals(false, exists("Preview tracks"))
        pass(1_000)
        previewButton.assertExists()

        state.value = home(3uL)
        pass(2_000)
        state.value = none
        pass(100)
        previewButton.assertExists()
        state.value = arriving
        pass(100)
        previewButton.assertExists()
    }

    @Test
    fun theGreyBarsSpinNoCircleUnlessThePageWasPulled() {
        val circles = { compose.onAllNodes(hasProgressBarRangeInfo(ProgressBarRangeInfo.Indeterminate)).fetchSemanticsNodes().size }
        compose.mainClock.autoAdvance = false
        open(states.getValue("reading"))
        pass(1_000)
        assertEquals(0, circles())
        state.value = unread
        pass(1_000)
        compose.onRoot().performTouchInput { swipeDown(startY = height * 0.3f, endY = height * 0.8f) }
        pass(1_000)
        assertTrue(state.value.isSyncing)
        assertEquals(1, circles())
    }

    /** The last thing drawn between the edges of [place], from the right: where it ends, and how high it is. */
    private fun lastInk(place: DpRect): Pair<Dp, Dp> {
        val screen = compose.drawScreen()
        val scale = compose.density.density
        val rows = (place.top.value * scale).toInt() + 8 until (place.bottom.value * scale).toInt() - 8
        val paper = screen.getPixel((place.left.value * scale).toInt() + 8, rows.first)
        fun ink(x: Int) = rows.filter { y ->
            val pixel = screen.getPixel(x, y)
            abs(Color.red(pixel) - Color.red(paper)) + abs(Color.green(pixel) - Color.green(paper)) > 60
        }
        var x = (place.right.value * scale).toInt() - 1
        while (ink(x).isEmpty()) x--
        val end = x
        val drawn = mutableSetOf<Int>()
        while (ink(x).isNotEmpty()) drawn += ink(x--)
        return ((end + 1) / scale).dp to ((drawn.max() - drawn.min() + 1) / scale).dp
    }

    @Test
    fun theArrowsEndOnTheLineOfTheCard() {
        open()
        val row = compose.onNode(hasText("Find a song") and hasClickAction()).getUnclippedBoundsInRoot()
        assertEquals(row.right.value, lastInk(row).first.value, 1f)
    }

    @Test
    @Config(qualifiers = "en-w320dp-h1200dp-xhdpi")
    fun textLongerThanTheFieldEndsWithDots() {
        val dots = { what: String ->
            val inside = field.getUnclippedBoundsInRoot().let { DpRect(it.left + 13.dp, it.top, it.right - 13.dp, it.bottom) }
            val (_, high) = lastInk(inside)
            assertTrue("$what ends $high high", high < 5.dp)
        }
        open(none.copy(firstSongsLink = "$link-and-all-the-way-back-home"))
        dots("The link")
        show(none)
        RuntimeEnvironment.setFontScale(2f)
        compose.activityRule.scenario.recreate()
        draw()
        dots("The example")
    }

    @Test
    fun theTypedLinkComesBackAfterAndroidEndedTheAppForTheSameAccountOnly() {
        var typed = none.copy(firstSongsLink = link)
        val now = mutableStateOf(typed)
        restoring.setContent {
            KeepsTypedLink(now.value, { now.value = now.value.copy(firstSongsLink = it) }, {})
            // The new process starts with nothing typed.
            DisposableEffect(Unit) { onDispose { now.value = typed } }
        }
        compose.waitForIdle()
        typed = none
        restoring.emulateSavedInstanceStateRestore()
        compose.runOnIdle { assertEquals(link, now.value.firstSongsLink) }

        typed = none.copy(config = config.copy(username = "bob"))
        restoring.emulateSavedInstanceStateRestore()
        compose.runOnIdle { assertEquals("", now.value.firstSongsLink) }
        typed = none
        restoring.emulateSavedInstanceStateRestore()
        compose.runOnIdle { assertEquals("", now.value.firstSongsLink) }
    }

    @Test
    fun whatWasTypedStaysWhenThePhoneTurnsAlsoAfterTheFirstSongs() {
        open()
        field.performTextInput(link)
        show(state.value.copy(libraryStats = stats(songs = 2uL)))
        restoring.emulateSavedInstanceStateRestore()
        field.assert(hasText(link))
    }

    // One block for every activity: what was saved only finds its way back to the same place.
    private fun draw() {
        compose.activityRule.scenario.onActivity { it.setContent { Page() } }
        compose.waitForIdle()
    }

    /** A new activity in the other direction, as when the phone turns. */
    private fun turn(size: String) {
        RuntimeEnvironment.setQualifiers("en-$size-xhdpi")
        compose.activityRule.scenario.recreate()
        draw()
    }

    private fun turnsAndTurnsBack(fontScale: Float) {
        val sizes = listOf("w844dp-h390dp-land", "w390dp-h844dp-port")
        state.value = none
        RuntimeEnvironment.setFontScale(fontScale)
        draw()
        previewButton.performScrollTo().performClick()
        for (size in sizes) {
            assertTrue(size, exists("Paste a"))
            turn(size)
        }
        assertTrue(exists("Paste a"))

        field.performScrollTo().performTextInput(link)
        compose.runOnIdle { keyboard.value = 200.dp }
        for (size in sizes) {
            turn(size)
            field.assert(hasText(link))
            previewButton.performScrollTo().performClick()
        }
        compose.runOnIdle { assertEquals(2, asked.count { it.startsWith("preview") }) }
    }

    @Test
    fun theGuideKeepsWhatWasTypedAndSaidWhenThePhoneTurns() = turnsAndTurnsBack(fontScale = 1f)

    @Test
    fun theGuideTurnsWithLargeTextToo() = turnsAndTurnsBack(fontScale = 2f)

    private fun assertWholeAndAboveTheBars(what: String, place: DpRect) {
        assertTrue("$what starts at ${place.top}", place.top >= 0.dp)
        assertTrue("$what ends at ${place.bottom}, the bars start at $barsTop", place.bottom <= barsTop)
    }

    @Test
    fun theButtonIsInSightWithoutScrolling() {
        open()
        assertWholeAndAboveTheBars("The button", previewButton.getUnclippedBoundsInRoot())
    }

    @Test
    fun whileTypingFieldAndButtonStayAboveTheKeyboard() {
        open()
        field.performClick()
        compose.runOnIdle { keyboard.value = 300.dp }
        compose.waitForIdle()
        assertWholeAndAboveTheBars("The button", previewButton.getUnclippedBoundsInRoot())
        assertWholeAndAboveTheBars("The field", field.getUnclippedBoundsInRoot())
        compose.saveScreen("keyboard")
    }

    @Test
    fun anEmptyLibraryOffersTheTwoWays() {
        val library = none.copy(
            libraryCategory = LibraryCategory.TRACKS,
            libraryTracksStatus = LibraryTracksStatus(shown = none.libraryTracksQuery),
        )
        open(library, tab = AppTab.LIBRARY)
        for (category in listOf(LibraryCategory.TRACKS, LibraryCategory.ARTISTS, LibraryCategory.ALBUMS)) {
            show(library.copy(libraryCategory = category))
            compose.saveScreen("library-${category.name.lowercase()}")
            if (category == LibraryCategory.TRACKS) {
                val message = compose.onNode(hasText("No tracks", substring = true))
                    .assert(SemanticsMatcher.keyIsDefined(SemanticsProperties.LiveRegion)).getUnclippedBoundsInRoot()
                val first = compose.onNode(hasText("Import a playlist") and hasClickAction()).getUnclippedBoundsInRoot()
                assertEquals(16f, (first.top - message.bottom).value, 1f)
            }
            compose.onNode(hasText("Import a playlist") and hasClickAction()).performScrollTo().performClick()
            compose.onNode(hasText("Find a song") and hasClickAction()).performScrollTo().performClick()
        }
        compose.runOnIdle { assertEquals(listOf("import", "find", "import", "find", "import", "find"), asked) }
        show(library.copy(libraryStats = stats(whole = false)))
        assertEquals(false, exists("Find a song"))
    }

    /** Every part keeps its whole text inside its own room, and the button stays in one place. */
    private fun everyStateFits(prefix: String, fontScale: Float = 1f) {
        open(fontScale = fontScale)
        val button = compose.onNode(
            hasClickAction() and (hasText(words(org.soulbeet.app.R.string.home_onboarding_playlist_preview_btn)) or hasText(words(MediaR.string.errors_retry))),
        )
        val place = button.getUnclippedBoundsInRoot()
        for ((name, next) in states) {
            show(next)
            compose.saveScreen("$prefix-$name")
            if (name !in setOf("reading", "offline", "not-played")) assertEquals(name, place, button.getUnclippedBoundsInRoot())
            val screen = compose.onNodeWithTag("bars").getUnclippedBoundsInRoot()
            compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.Text)).fetchSemanticsNodes().forEach { node ->
                val right = with(compose.density) { node.boundsInRoot.right.toDp() }
                assertTrue("$name: ${node.config.getOrNull(SemanticsProperties.Text)} ends at $right", right <= screen.right)
            }
        }
    }

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingIsCutOnASmallPhone() = everyStateFits("320")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun nothingIsCutInRussianOnASmallPhone() = everyStateFits("320-ru")

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun nothingIsCutInGerman() = everyStateFits("de")

    @Test
    fun nothingIsCutWithLargeText() = everyStateFits("large-text", fontScale = 2f)

    @Test
    @Config(qualifiers = "en-w800dp-h1280dp-xhdpi")
    fun nothingIsCutOnATablet() = everyStateFits("tablet")

    @Test
    fun aPastedLinkBringsTheGuideBackAfterAndroidEndedTheAppAboveMusicAndWhileReading() {
        var next = none
        restoring.setContent {
            KeepsTypedLink(state.value.copy(firstSongsStood = stood.value), actions.changeLink, actions.stands)
            Page(player = false)
            // The new process starts with nothing typed and nothing drawn.
            DisposableEffect(Unit) {
                onDispose {
                    state.value = next
                    stood.value = false
                }
            }
        }
        for ((what, after) in listOf("above the music" to home(3uL), "while the library is read" to unread.copy(isSyncing = true))) {
            show(none.copy(firstSongsLink = link))
            show(after.copy(firstSongsLink = link))
            previewButton.assertExists(what)
            next = after
            restoring.emulateSavedInstanceStateRestore()
            compose.waitForIdle()
            previewButton.assertExists(what)
            field.assert(hasText(link))
        }
    }

    /** As the keyboard on the screen takes [height] pixels, or none. */
    private fun softKeyboard(height: Int) = compose.runOnUiThread {
        val insets = WindowInsetsCompat.Builder()
            .setInsets(WindowInsetsCompat.Type.ime(), Insets.of(0, 0, 0, height))
            .setVisible(WindowInsetsCompat.Type.ime(), height > 0)
            .build()
        // Straight to the view of Compose: the window around it keeps insets for itself here.
        val page = compose.activity.findViewById<ViewGroup>(android.R.id.content).getChildAt(0) as ViewGroup
        ViewCompat.dispatchApplyWindowInsets(page.getChildAt(0), insets)
    }

    @Test
    fun theFocusInAnEmptyFieldCountsOnlyWhileTheKeyboardIsOpen() {
        compose.mainClock.autoAdvance = false
        open()
        field.performClick()
        softKeyboard(600)
        pass(4_000)
        state.value = home(3uL)
        pass(4_000)
        previewButton.assertExists()
        softKeyboard(0)
        pass(2_000)
        assertEquals(false, exists("Preview tracks"))
    }

    @Test
    @Config(qualifiers = "+qwerty")
    fun aPressOutsideTheGuideTakesTheFocusOutOfAnEmptyFieldOnly() {
        compose.mainClock.autoAdvance = false
        val elsewhere = {
            val find = compose.onNode(hasText("Find a song") and hasClickAction()).getUnclippedBoundsInRoot()
            compose.onRoot().performTouchInput { click(Offset(centerX, find.bottom.toPx() + 40.dp.toPx())) }
        }
        open()
        field.performClick()
        field.performTextInput(link)
        pass(100)
        elsewhere()
        pass(100)
        field.assertIsFocused()
        field.performTextClearance()
        pass(100)
        elsewhere()
        pass(4_000)
        field.assertIsNotFocused()
        state.value = home(3uL)
        pass(2_000)
        assertEquals(false, exists("Preview tracks"))
    }

    private fun focused(text: String) = compose.onNode(hasText(text) and isFocused())

    @Test
    fun theFocusGoesFromTheImportedFieldToTheHeadingThatTakesTheGuidesPlace() {
        compose.mainClock.autoAdvance = false
        val playlists = home(3uL).copy(playlists = listOf(playlist))
        open()
        field.performTextInput(link)
        pass(2_000)
        state.value = playlists.copy(firstSongsLink = link)
        pass(4_000)
        previewButton.assertExists()
        // The import takes the link out of the field.
        state.value = playlists
        pass(4_000)
        assertEquals(false, exists("Preview tracks"))
        focused(words(org.soulbeet.app.R.string.android_home_your_playlists)).assertExists()
    }

    @Test
    fun theFocusGoesToTheReasonWhenOfflineOnlyTakesTheGuideAway() {
        compose.mainClock.autoAdvance = false
        open()
        field.performClick()
        pass(2_000)
        state.value = states.getValue("offline")
        pass(1_000)
        focused(words(org.soulbeet.app.R.string.home_onboarding_unread_offline)).assertExists()
    }

    @Test
    fun aGuideThatLeavesWithoutTheFocusGivesItToNothing() {
        compose.mainClock.autoAdvance = false
        open()
        state.value = home(3uL).copy(playlists = listOf(playlist))
        pass(2_000)
        assertEquals(0, compose.onAllNodes(isFocused()).fetchSemanticsNodes().size)
    }
}
