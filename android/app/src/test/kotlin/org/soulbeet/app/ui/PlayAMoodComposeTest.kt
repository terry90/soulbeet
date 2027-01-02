package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.os.SystemClock
import android.view.View
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsNode
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasAnyDescendant
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.StateRestorationTester
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import coil.imageLoader
import coil.memory.MemoryCache
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.robolectric.shadows.ShadowSystemClock
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.PlaybackOrigin
import org.soulbeet.app.R
import org.soulbeet.app.data.AudioAnalysisTierUi
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.ContextualMixTrackUi
import org.soulbeet.app.data.DecadeFacetUi
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.MixSelectionRulesUi
import org.soulbeet.app.data.MoodPreview
import org.soulbeet.app.data.NoAnswer
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.StartingMood
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.StyleFacetUi
import org.soulbeet.app.data.UndoHost
import org.soulbeet.app.data.UndoMessage
import org.soulbeet.app.data.UndoNotice
import org.soulbeet.app.data.VibeCapabilitiesUi
import org.soulbeet.app.data.VibeFeelUi
import org.soulbeet.app.data.VibeFilterUi
import org.soulbeet.app.data.VibePreviewResponseUi
import org.soulbeet.app.data.VibeRotationUi
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.data.defaultVibePresets
import org.soulbeet.app.data.moodTrouble
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.screens.DiscoverScreen
import org.soulbeet.app.ui.screens.MoodBar
import org.soulbeet.app.ui.screens.MoodRow
import org.soulbeet.app.ui.screens.SaveLivingMixSheet
import org.soulbeet.app.ui.screens.choiceColumns
import org.soulbeet.app.ui.screens.offeredStyles
import org.soulbeet.app.ui.screens.openMoodRow
import org.soulbeet.media.AutoArtworkRenderer
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.media.MediaPlaybackUiState
import java.io.File
import java.text.NumberFormat
import java.time.Duration
import java.util.Locale
import kotlin.math.abs

/** SOULBEET_SCREENSHOT_DIR saves the view with its bar, the player and the tabs at 2x. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class PlayAMoodComposeTest {
    @get:Rule val compose = createComposeRule()

    private val filter = VibeFilterUi(energyMax = 45, bpmMax = 105, feels = listOf(VibeFeelUi.CHILL, VibeFeelUi.LATE_NIGHT))
    private val songs = listOf(
        "Moth Lantern" to "Hollow Pines", "Wisteria" to "Hollow Pines", "Slow Orbit" to "Orchid Telegraph",
        "Paper Boats" to "Vela Norte", "Quiet Antenna" to "Vela Norte", "Velvet Horizon" to "Orchid Telegraph",
    ).mapIndexed { index, (title, artist) ->
        ContextualMixTrackUi("song-$index", null, artist, title, "Night Garden", 200L + index * 17, true)
    }
    private val reply = VibePreviewResponseUi(
        matchingCount = 142, eligibleTotal = 2_384, tier = AudioAnalysisTierUi.FULL_AUDIO, summary = "",
        summaryTags = emptyList(), tracks = songs, generatedTitle = "Late Night Calm",
    )
    private val capabilities = VibeCapabilitiesUi(
        tier = AudioAnalysisTierUi.FULL_AUDIO, analyzedTracks = 2_384, fullProfileTracks = 2_384, totalTracks = 2_384,
        availableStyles = listOf("Dream Pop", "Ambient", "Electronic", "Indie Rock", "Jazz", "Soul", "Trip Hop", "Folk")
            .mapIndexed { index, name -> StyleFacetUi(name, 412 - index * 37) },
        availableDecades = (1970..2020 step 10).map { DecadeFacetUi(it, "${it}s", it, it + 9, 120) },
    )
    private val found = VibeStudioUiState(
        discoverMode = DiscoverStudioMode.PLAY_A_MOOD, capabilities = capabilities, filter = filter,
        moodPreview = MoodPreview(asked = filter, response = reply),
    )
    private val vibe = mutableStateOf(found)
    private val app = mutableStateOf(
        AppUiState(
            isBooting = false,
            selectedTab = AppTab.DISCOVER,
            config = PersistedAppConfig(serverUrl = "https://music.example", authKind = StoredAuthKind.BEARER, authToken = "token"),
            playback = MediaPlaybackUiState(
                currentTrackId = "song", title = "Velvet Horizon", artist = "Orchid Telegraph", coverArtId = "song-5",
                isPlaying = true, playWhenReady = true, durationMs = 180_000L, bufferedPositionMs = 109_000L,
            ),
        ),
    )
    private val actions = mutableListOf<String>()
    private lateinit var view: View

    private val german: Boolean get() = Locale.getDefault().language == "de"

    @Before
    fun startWithClosedRows() {
        openMoodRow = null
        val context = RuntimeEnvironment.getApplication()
        val sleeves = listOf("late_night", "sunny_day", "deep_cuts", "focus", "drive", "morning")
        sleeves.forEachIndexed { index, slug ->
            val file = checkNotNull(AutoArtworkRenderer.renderOrGetCachedSleeve(context, slug))
            val key = MemoryCache.Key(CoverArtContentProvider.uriFor("test.art", "song-$index").toString())
            checkNotNull(context.imageLoader.memoryCache)[key] = MemoryCache.Value(BitmapFactory.decodeFile(file.path))
        }
    }

    private fun show(fontScale: Float = 1f) {
        compose.setContent {
            view = LocalView.current
            val state = app.value
            val online = !state.config.offlineOnly
            val mood = vibe.value
            val density = Density(LocalDensity.current.density, fontScale)
            CompositionLocalProvider(LocalDensity provides density) { SoulbeetTheme {
                StudioScaffold(
                    topBar = {
                        SoulbeetTopAppBar(
                            title = "Discover", offline = state.offlineShown, unreadNotifications = 0, activeTransfers = 0,
                            needsAttentionTransfers = 0, showConnectAction = false, isRemoteControlling = false,
                            onOpenConnect = {}, onOpenNotifications = {}, onOpenTransfers = {}, onGoOnline = {},
                            onOpenSettings = {},
                        )
                    },
                    bottomBar = {
                        Column(Modifier.fillMaxWidth()) {
                            MoodBar(
                                stage = mood.moodStage(state.config.moodTrouble()),
                                librarySongs = mood.moodPreview.librarySongs, tier = mood.capabilities?.tier,
                                starting = mood.startingMood, editing = mood.tuningMix != null,
                                onPlay = { actions += "play" }, onRetry = { actions += "retry" },
                                onReset = { actions += "reset" }, onGoOnline = { actions += "go online" },
                                onSave = { actions += "save" },
                            )
                            StudioBottomPanel(AppTab.DISCOVER, {}, "test.art", "song-5", true) { tint ->
                                MiniPlayer(
                                    state, MutableStateFlow(45_000L), "test.art", onExpand = {}, onOpenConnect = {},
                                    onTogglePlayPause = {}, onRecover = {}, onSeekTo = {}, onSkipNext = {}, onSkipPrevious = {},
                                    onArtworkTint = tint,
                                )
                            }
                        }
                    },
                ) { padding ->
                    Box(Modifier.fillMaxSize()) {
                        DiscoverScreen(
                            state = state, artAuthority = "test.art", bottomContentPadding = padding,
                            onOpenMix = {}, onPlayMix = {}, onStartMix = {}, onRefreshDiscover = {}, onPreviewTriageCard = {},
                            onOpenCultureEditor = {}, onDismissCultureEditor = {},
                            onSaveCultureProfile = { _, _, _ -> }, onRetryCultureProfile = {}, onOpenAllMoments = {},
                            onDismissAllMoments = {}, onOpenTimeCapsules = {}, onDismissTimeCapsules = {},
                            onLoadInlineMixPreview = {}, onPlayMixTrackAt = { _, _, _ -> },
                            onAddToPlaylist = {}, onShareTrack = {}, onDismissNotice = {}, liveWeatherLocationEnabled = false,
                            onToggleLiveWeatherLocation = {}, onShowMessage = {}, vibeState = mood,
                            onApplyMoodPreset = { actions += "select ${it.id}" },
                            onQuickPlayMoodPreset = { actions += "start ${it.id}" },
                            onUpdateMoodFilter = { vibe.value = vibe.value.copy(filter = it) },
                            onResetMoodFilter = { actions += "reset" },
                            onPlayMoodPreviewTrack = { actions += "sample ${it.songId}" },
                            onSaveAsNewLivingMix = { actions += "save as new" },
                            onTuneLivingMix = {
                                vibe.value = found.copy(tuningMix = it, filter = checkNotNull(it.selectionRules?.vibe))
                            },
                        )
                        UndoNoticeBar(state.undoNotice, {}, Modifier.align(Alignment.BottomCenter).undoNoticePlace(padding))
                    }
                }
            } }
        }
    }

    /** Long enough after the last press for the next one to be meant. */
    private fun pause() = ShadowSystemClock.advanceBy(Duration.ofMillis(500))

    private fun capture(name: String) {
        val folder = System.getenv("SOULBEET_SCREENSHOT_DIR") ?: return
        compose.waitForIdle()
        compose.mainClock.advanceTimeBy(450)
        val bitmap = compose.runOnIdle {
            Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888).also { view.draw(Canvas(it)) }
        }
        File(folder).mkdirs()
        File(folder, "$name.png").outputStream().use { check(bitmap.compress(Bitmap.CompressFormat.PNG, 100, it)) }
        bitmap.recycle()
    }

    private val states: Map<String, VibeStudioUiState>
        get() = mapOf(
            "selected" to found,
            "updating" to found.copy(moodPreview = found.moodPreview.asking()),
            "starting" to found.copy(startingMood = StartingMood(filter)),
            "stale" to found.copy(moodPreview = found.moodPreview.unanswered(filter, NoAnswer.FAILED)),
            "none" to found.copy(moodPreview = MoodPreview(filter, reply.copy(matchingCount = 0, tracks = emptyList()))),
            "empty" to found.copy(
                // What the server lists for a library without songs.
                capabilities = VibeCapabilitiesUi(),
                moodPreview = MoodPreview(filter, reply.copy(matchingCount = 0, eligibleTotal = 0, tracks = emptyList())),
            ),
            "loading" to VibeStudioUiState(discoverMode = DiscoverStudioMode.PLAY_A_MOOD, capabilitiesLoading = true),
            "failed" to VibeStudioUiState(
                discoverMode = DiscoverStudioMode.PLAY_A_MOOD, capabilitiesFailed = NoAnswer.FAILED,
            ),
            "signed-out" to VibeStudioUiState(
                discoverMode = DiscoverStudioMode.PLAY_A_MOOD, capabilitiesFailed = NoAnswer.SIGNED_OUT,
            ),
        )

    private val connected = app.value.config
    private val offlineOnly = connected.copy(offlineOnly = true)

    /** Scrolls a part into view and out from under the bar. */
    private fun SemanticsNodeInteraction.scrollClear(): SemanticsNodeInteraction {
        performScrollTo()
        val hidden = getUnclippedBoundsInRoot().bottom - bounds("MoodBar").top
        if (hidden > 0.dp) {
            compose.onNode(hasScrollAction() and SemanticsMatcher.keyIsDefined(SemanticsProperties.VerticalScrollAxisRange))
                .performSemanticsAction(SemanticsActions.ScrollBy) { it(0f, with(compose.density) { (hidden + 8.dp).toPx() }) }
        }
        return this
    }

    private fun bounds(tag: String) = compose.onNodeWithTag(tag, useUnmergedTree = true).getUnclippedBoundsInRoot()

    private fun nothingMovesBetweenStates(prefix: String) {
        show()
        val bar = bounds("MoodBar")
        val main = bounds("MoodMain")
        val save = bounds("MoodSave")
        assertEquals(72f, (bar.bottom - bar.top).value, 0.6f)
        assertEquals(16f, (bar.right - main.right).value, 0.6f)
        assertEquals(8f, (main.left - save.right).value, 0.6f)
        assertEquals(48f, (main.bottom - main.top).value, 0.6f)
        for ((name, state) in states) {
            compose.runOnIdle { vibe.value = state }
            capture("$prefix-$name")
            assertEquals(name, bar, bounds("MoodBar"))
            if (name in listOf("selected", "updating", "starting")) {
                assertEquals(name, main, bounds("MoodMain"))
                assertEquals(name, save, bounds("MoodSave"))
            }
        }
        for ((name, config) in listOf("offline" to offlineOnly, "no-server" to PersistedAppConfig())) {
            compose.runOnIdle {
                vibe.value = found
                app.value = app.value.copy(config = config)
            }
            capture("$prefix-$name")
            assertEquals(name, bar, bounds("MoodBar"))
        }
    }

    @Test
    fun theFirstLoadTakesTheRoomOfWhatFollows() {
        vibe.value = states.getValue("loading")
        show()
        val waiting = bounds("PlayAMood")
        val card = bounds("MoodFilters")
        val samples = bounds("MoodSamples")
        val title = compose.onNodeWithText("Checking your library…").getUnclippedBoundsInRoot().top
        compose.runOnIdle { vibe.value = found }
        for ((tag, room) in listOf("PlayAMood" to waiting, "MoodFilters" to card, "MoodSamples" to samples)) {
            val loaded = bounds(tag)
            assertEquals("$tag top", loaded.top.value, room.top.value, 0.6f)
            assertEquals("$tag bottom", loaded.bottom.value, room.bottom.value, 0.6f)
        }
        assertEquals(compose.onNodeWithText("142 songs match").getUnclippedBoundsInRoot().top.value, title.value, 0.6f)
    }

    @Test
    fun theBarKeepsItsPlaceInEveryState() = nothingMovesBetweenStates("android")

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun theBarKeepsItsPlaceOnASmallPhone() = nothingMovesBetweenStates("android-320")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun theBarKeepsItsPlaceInRussianOnASmallPhone() = nothingMovesBetweenStates("android-320-ru")

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun theBarKeepsItsPlaceInGerman() {
        assertTrue(german)
        nothingMovesBetweenStates("android-de")
    }

    @Test
    fun onlyASettledCountCanBePlayedAndEveryFailureHasOneWayOut() {
        show()
        compose.onNodeWithText("142 songs match").assertExists()
        compose.onNodeWithText("Plays up to 50").assertExists()
        compose.onNodeWithTag("MoodMain").assertIsEnabled().performClick()
        pause()
        compose.onNodeWithTag("MoodSave").assertIsEnabled().performClick()
        compose.runOnIdle { vibe.value = states.getValue("updating") }
        compose.onNodeWithText("Before: 142").assertExists()
        pause()
        compose.onNodeWithTag("MoodMain").assertIsNotEnabled().performClick()
        compose.onNodeWithTag("MoodSave").assertIsNotEnabled()
        pause()
        compose.runOnIdle { vibe.value = states.getValue("starting") }
        compose.onNodeWithTag("MoodMain").assertIsEnabled().performClick()
        compose.onNodeWithTag("MoodSave").assertIsNotEnabled()
        pause()
        compose.runOnIdle { vibe.value = states.getValue("stale") }
        compose.onNodeWithText("Your changes are still here").assertExists()
        compose.onNodeWithContentDescription("Retry").performClick()
        pause()
        compose.runOnIdle { vibe.value = states.getValue("none") }
        compose.onNodeWithText("No songs match").assertExists()
        compose.onNodeWithContentDescription("Reset filters").performClick()
        pause()
        compose.runOnIdle { vibe.value = states.getValue("failed") }
        compose.onNodeWithText("Couldn't load your mix").assertExists()
        compose.onNodeWithContentDescription("Retry").performClick()
        compose.runOnIdle { assertEquals(listOf("play", "save", "retry", "reset", "retry"), actions) }
        pause()
        compose.runOnIdle { vibe.value = states.getValue("signed-out") }
        compose.onNodeWithText("Session expired. Please log in again.").assertExists()
        compose.onNodeWithContentDescription("Retry").assertIsEnabled()
        // The button stays while it is asked again, held back.
        compose.runOnIdle { vibe.value = states.getValue("loading") }
        compose.onNodeWithContentDescription("Retry").assertIsNotEnabled()
        for (before in listOf("selected", "starting")) {
            compose.runOnIdle { vibe.value = states.getValue(before) }
            compose.waitForIdle()
            compose.runOnIdle { vibe.value = states.getValue("loading") }
            compose.onAllNodesWithTag("MoodMain").assertCountEquals(0)
        }
    }

    @Test
    fun offlineOnlyNoServerAndAnEmptyLibraryAreNoFailures() {
        app.value = app.value.copy(config = offlineOnly)
        show()
        fun noMoodCanStart() = compose.onNodeWithContentDescription("Play Deep Cuts").assertIsNotEnabled().performClick()
        compose.onNodeWithText("Offline only").assertExists()
        compose.onNodeWithText("Moods need a connection").assertExists()
        noMoodCanStart()
        compose.onNodeWithContentDescription("Go online").performClick()

        compose.runOnIdle { app.value = app.value.copy(config = PersistedAppConfig()) }
        compose.onNodeWithText("No server connected").assertExists()
        compose.onNodeWithText("Connect one in Settings").assertExists()
        compose.onAllNodesWithTag("MoodMain").assertCountEquals(0)
        noMoodCanStart()

        pause()
        compose.runOnIdle {
            app.value = app.value.copy(config = connected)
            vibe.value = states.getValue("empty")
        }
        compose.onNodeWithText("No songs to mix yet").assertExists()
        compose.onNodeWithText("Add or link your music").assertExists()
        noMoodCanStart()
        compose.onNodeWithContentDescription("Retry").performClick()
        compose.runOnIdle { assertEquals(listOf("go online", "retry"), actions) }
    }

    @Test
    fun aPressMeantForTheButtonBeforeStartsNothing() {
        vibe.value = states.getValue("none")
        show()
        val reset = bounds("MoodMain")
        compose.onNodeWithContentDescription("Reset filters").performClick()
        compose.runOnIdle { vibe.value = found }
        val play = bounds("MoodMain")
        assertTrue("both end at the same edge", play.right == reset.right && play.left < reset.right - 48.dp)
        compose.onNodeWithTag("MoodMain").performClick()
        compose.runOnIdle { assertEquals(listOf("reset"), actions) }
        pause()
        compose.onNodeWithTag("MoodMain").performClick()
        compose.runOnIdle { assertEquals(listOf("reset", "play"), actions) }

        compose.onNodeWithContentDescription("Play Deep Cuts").performClick().performClick()
        compose.runOnIdle { assertEquals(listOf("reset", "play", "start deep_cuts"), actions) }
    }

    @Test
    fun aPressMeantForTheButtonBeforeSavesNothing() {
        vibe.value = states.getValue("none")
        show()
        val reset = bounds("MoodMain")
        compose.onNodeWithContentDescription("Reset filters").performClick()
        compose.runOnIdle { vibe.value = found }
        assertTrue("Save comes where Reset filters stood", bounds("MoodSave").right > reset.left)
        compose.onNodeWithTag("MoodSave").performClick()
        compose.runOnIdle { assertEquals(listOf("reset"), actions) }
        pause()
        compose.onNodeWithTag("MoodSave").performClick()
        compose.runOnIdle { assertEquals(listOf("reset", "save"), actions) }
    }

    private fun counted(count: Int, library: Int): String {
        compose.runOnIdle {
            vibe.value = found.copy(
                moodPreview = MoodPreview(filter, reply.copy(matchingCount = count, eligibleTotal = library)),
            )
        }
        return NumberFormat.getIntegerInstance(Locale.getDefault()).format(count)
    }

    private fun everyCountStaysOnItsLine() {
        show()
        for (library in listOf(9, 99, 999, 9_999, 99_999, 999_999)) {
            // The widest numbers are a four and noughts.
            val widest = listOf(1, 4, 7, 40, 44, 400, 404, 4_000, 4_004, 40_000, 40_004, 400_000, 400_004)
            for (count in widest.filter { it <= library }) {
                val title = compose.onNodeWithText("${counted(count, library)} ", substring = true, useUnmergedTree = true)
                val (top, bottom) = title.getUnclippedBoundsInRoot().run { top to bottom }
                assertTrue("$count of $library takes ${bottom - top}", bottom - top < 30.dp)
            }
        }
    }

    @Test
    @Config(qualifiers = "de-w400dp-h844dp-xhdpi")
    fun theButtonsStayWhereTheyAreWhateverMatches() {
        show()
        fun places() = bounds("MoodSave") to bounds("MoodMain")
        fun preview(change: MoodPreview.() -> MoodPreview) =
            compose.runOnIdle { vibe.value = vibe.value.run { copy(moodPreview = moodPreview.change()) } }
        fun wide() = places().second.run { right - left }
        counted(142, library = 384)
        assertTrue("words beside the counts of a small library", wide() > 100.dp)
        counted(142, library = 2_384)
        val settled = places()
        assertEquals("a circle beside those of a large one", 48.dp, wide())
        for (count in listOf(7, 142, 2_384)) {
            counted(count, library = 2_384)
            assertEquals("$count", settled, places())
            preview { asking() }
            assertEquals("$count, updating", settled, places())
            preview { unanswered(filter, NoAnswer.FAILED) }
            preview { asking() }
            assertEquals("$count, asked again after a failure", settled, places())
        }
        compose.runOnIdle { vibe.value = found.copy(moodPreview = MoodPreview(), startingMood = StartingMood(filter)) }
        assertEquals("before the size is known", settled, places())
    }

    @Test
    @Config(qualifiers = "en-w360dp-h800dp-xhdpi")
    fun everyCountStaysOnItsLineInEnglish() = everyCountStaysOnItsLine()

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun everyCountStaysOnItsLineInGerman() {
        everyCountStaysOnItsLine()
        counted(2_384, library = 2_384)
        capture("android-de-many")
    }

    @Test
    @Config(qualifiers = "es-w390dp-h844dp-xhdpi")
    fun everyCountStaysOnItsLineInSpanish() = everyCountStaysOnItsLine()

    @Test
    fun aCountOfNothingIsNotNamed() {
        vibe.value = states.getValue("none")
        show()
        val title = compose.onNodeWithText("No songs match").getUnclippedBoundsInRoot().top
        compose.runOnIdle { vibe.value = states.getValue("none").run { copy(moodPreview = moodPreview.asking()) } }
        compose.onNodeWithText("Updating").assertExists()
        compose.onAllNodesWithText("Before:", substring = true).assertCountEquals(0)
        assertEquals(title, compose.onNodeWithText("Updating").getUnclippedBoundsInRoot().top)
    }

    @Test
    fun onlyThePressedButtonSaysThatTheMixIsStarting() {
        vibe.value = found.copy(startingMood = StartingMood(filter, card = "late_night_calm"))
        show()
        val turning = hasAnyDescendant(SemanticsMatcher.keyIsDefined(SemanticsProperties.ProgressBarRangeInfo))
        compose.onNodeWithContentDescription("Play Late Night Calm").assert(turning)
        compose.onNodeWithContentDescription("Play mix").assertExists()
        compose.onNodeWithTag("MoodSave").assertIsEnabled()
        compose.runOnIdle { vibe.value = states.getValue("starting") }
        compose.onNodeWithTag("MoodSave").assertIsNotEnabled()
        compose.onNodeWithContentDescription("Play Late Night Calm").assert(!turning)
        compose.onNodeWithContentDescription("Starting…").assertExists()
    }

    /** Every text on screen is whole: nothing is cut off and no line ends inside a word. */
    private fun everyWordIsWhole(within: String) {
        val texts = compose.onAllNodes(
            SemanticsMatcher.keyIsDefined(SemanticsActions.GetTextLayoutResult) and
                (hasAnyAncestor(hasTestTag(within)) or hasTestTag(within)),
            useUnmergedTree = true,
        ).fetchSemanticsNodes()
        assertTrue(texts.isNotEmpty())
        for (node in texts) {
            val layout = mutableListOf<TextLayoutResult>()
                .also { node.config[SemanticsActions.GetTextLayoutResult].action?.invoke(it) }.single()
            val text = layout.layoutInput.text.text
            val widest = (0 until layout.lineCount).maxOf { layout.getLineRight(it) - layout.getLineLeft(it) }
            val whole = !layout.didOverflowHeight && widest <= layout.size.width + 1f
            assertTrue("\"$text\" is cut off", whole && (0 until layout.lineCount).none(layout::isLineEllipsized))
            for (line in 0 until layout.lineCount - 1) {
                val end = layout.getLineEnd(line)
                assertTrue("\"$text\" breaks at $end", text[end - 1] in " \u00a0\u00ad-" || text.getOrNull(end) == ' ')
            }
        }
    }

    private fun largeTextLeavesEveryNameWhole(prefix: String) {
        show(fontScale = 2f)
        capture("$prefix-large")
        val cards = compose.onAllNodesWithTag("MoodCard").fetchSemanticsNodes()
        assertEquals("one card per line", 4, cards.map { it.positionInRoot.y }.distinct().size)
        assertEquals("one height", 1, cards.map { it.size.height }.distinct().size)
        everyWordIsWhole("MoodCard")
        for (name in states.keys) {
            compose.runOnIdle { vibe.value = states.getValue(name) }
            everyWordIsWhole("MoodBar")
        }
        compose.runOnIdle {
            vibe.value = found
            app.value = app.value.copy(config = offlineOnly)
        }
        everyWordIsWhole("MoodBar")
    }

    @Test
    @Config(qualifiers = "en-w390dp-h844dp-xhdpi")
    fun largeTextInEnglish() = largeTextLeavesEveryNameWhole("android-en")

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun largeTextInGerman() = largeTextLeavesEveryNameWhole("android-de")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun largeTextInRussian() = largeTextLeavesEveryNameWhole("android-ru")

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun largeTextInEnglishOnASmallPhone() = largeTextLeavesEveryNameWhole("android-320-en")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun largeTextInGermanOnASmallPhone() = largeTextLeavesEveryNameWhole("android-320-de")

    @Test
    @Config(qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun largeTextInRussianOnASmallPhone() = largeTextLeavesEveryNameWhole("android-320-ru")

    private fun everyWordOfTheBarIsWhole(prefix: String) {
        show()
        for ((name, state) in states) {
            compose.runOnIdle { vibe.value = state }
            capture("$prefix-$name")
            everyWordIsWhole("MoodBar")
        }
    }

    @Test
    @Config(qualifiers = "fr-w390dp-h844dp-xhdpi")
    fun theBarHasRoomForFrench() = everyWordOfTheBarIsWhole("android-fr")

    @Test
    @Config(qualifiers = "es-w390dp-h844dp-xhdpi")
    fun theBarHasRoomForSpanish() = everyWordOfTheBarIsWhole("android-es")

    @Test
    @Config(qualifiers = "fr-w320dp-h640dp-xhdpi")
    fun theBarHasRoomForFrenchOnASmallPhone() = everyWordOfTheBarIsWhole("android-320-fr")

    @Test
    @Config(qualifiers = "es-w320dp-h640dp-xhdpi")
    fun theBarHasRoomForSpanishOnASmallPhone() = everyWordOfTheBarIsWhole("android-320-es")

    private fun cellsOf(row: MoodRow, prefix: String): List<SemanticsNode> {
        openMoodRow = row
        show()
        compose.onAllNodes(isSelectable() and hasAnyAncestor(hasTestTag("MoodFilters"))).onLast().scrollClear()
        capture("$prefix-${row.name.lowercase()}")
        return choices()
    }

    private fun rotationCellsAreEqualWithTheirWordsInTheMiddle(prefix: String) {
        val cells = cellsOf(MoodRow.ROTATION, prefix)
        assertEquals(4, cells.size)
        assertEquals("one height", 1, cells.map { it.size.height }.distinct().size)
        for (cell in cells) {
            val words = compose.onAllNodes(
                SemanticsMatcher.keyIsDefined(SemanticsProperties.Text) and
                    SemanticsMatcher("in the cell") { it.boundsInRoot.center in cell.boundsInRoot },
                useUnmergedTree = true,
            ).fetchSemanticsNodes().map { it.boundsInRoot }
            val above = words.minOf { it.top } - cell.boundsInRoot.top
            val below = cell.boundsInRoot.bottom - words.maxOf { it.bottom }
            assertEquals("above and below", above, below, 2f)
        }
    }

    @Test
    @Config(qualifiers = "de-w390dp-h844dp-xhdpi")
    fun rotationCellsAreEqualInGerman() = rotationCellsAreEqualWithTheirWordsInTheMiddle("android-de")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun rotationCellsAreEqualInRussian() = rotationCellsAreEqualWithTheirWordsInTheMiddle("android-ru")

    @Test
    @Config(qualifiers = "fr-w390dp-h844dp-xhdpi")
    fun rotationCellsAreEqualInFrench() = rotationCellsAreEqualWithTheirWordsInTheMiddle("android-fr")

    @Test
    @Config(qualifiers = "ru-w390dp-h844dp-xhdpi")
    fun aLongAnyEraGetsAWiderCellInsteadOfASecondLine() {
        val cells = cellsOf(MoodRow.ERA, "android-ru")
        assertEquals("one height", 1, cells.map { it.size.height }.distinct().size)
        assertEquals("two columns", 2, cells.map { it.positionInRoot.x }.distinct().size)
    }

    @Test
    fun theLastCoverStandsAsFarFromTheEdgeAsTheFirst() {
        show()
        val last = compose.onNode(hasText(songs[5].title) and hasAnyAncestor(hasTestTag("MoodSamples")))
            .scrollClear().getUnclippedBoundsInRoot()
        val card = bounds("MoodSamples")
        // 40 high in a row of 55, and the edge of the card is 1 wide.
        assertEquals(14f + 1f, (card.bottom - (last.bottom - 7.5.dp)).value, 0.6f)
        assertEquals(14f + 1f, (last.left - card.left).value, 0.6f)
    }

    @Test
    fun aMixThatListsAllItsSongsSaysSo() {
        vibe.value = found.copy(moodPreview = MoodPreview(filter, reply.copy(matchingCount = 3, tracks = songs.take(3))))
        show()
        compose.onNodeWithText("In this mix").assertExists()
        compose.onNodeWithText("Some of them").assertDoesNotExist()
        compose.onNodeWithText("Plays all of them").assertExists()
        compose.runOnIdle {
            vibe.value = found.copy(moodPreview = MoodPreview(filter, reply.copy(matchingCount = 1, tracks = songs.take(1))))
        }
        compose.onNodeWithText("1 song matches").assertExists()
        compose.onNodeWithText("Plays all of them").assertDoesNotExist()
    }

    @Test
    fun aHandleSaysWhatItSetsAndWhereItStands() {
        vibe.value = found.copy(filter = filter.copy(bpmMin = 90))
        show()
        fun says(name: String, value: String) = compose.onNode(
            SemanticsMatcher("$name, $value") {
                it.config.getOrNull(SemanticsProperties.ContentDescription).orEmpty().any { said -> said == name } &&
                    it.config.getOrNull(SemanticsProperties.StateDescription) == value &&
                    it.config.contains(SemanticsActions.SetProgress)
            },
        ).assertExists()
        says("Minimum Pace BPM", "90 BPM")
        says("Maximum Pace BPM", "105 BPM")
        says("Maximum Energy", "Warm")
    }

    @Test
    fun aTypedNameSurvivesARotationAndANewerSuggestion() {
        val restored = StateRestorationTester(compose)
        var suggestion by mutableStateOf("Late Night Calm")
        restored.setContent {
            SoulbeetTheme {
                SaveLivingMixSheet(
                    editingMix = null, defaultTitle = suggestion, activeFilter = filter, isSaving = false,
                    errorMessage = null, onDismiss = {}, onSaveNew = {}, onUpdateExisting = { _, _, _, _, _, _, _ -> },
                )
            }
        }
        compose.onNodeWithText("Late Night Calm").performTextReplacement("Sunday Slow")
        compose.onNodeWithText("Schedule & Weather", substring = true).performClick()
        compose.onNodeWithText("Morning", substring = true).performScrollTo().performClick()
        restored.emulateSavedInstanceStateRestore()
        compose.onNodeWithText("Sunday Slow").assertExists()
        compose.onNodeWithText("Morning", substring = true).assertIsSelected()
        compose.runOnIdle { suggestion = "Quiet" }
        compose.onNodeWithText("Sunday Slow").assertExists()
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun resetComesAndGoesWithoutMovingTheTitle() {
        show()
        val title = compose.onNodeWithText("Schnelle Stimmungen").getUnclippedBoundsInRoot()
        compose.onNodeWithTag("MoodReset").assertIsEnabled()
        compose.runOnIdle { vibe.value = found.copy(filter = VibeFilterUi(), moodPreview = MoodPreview(VibeFilterUi(), reply)) }
        compose.onNodeWithTag("MoodReset").assertDoesNotExist()
        assertEquals(title, compose.onNodeWithText("Schnelle Stimmungen").getUnclippedBoundsInRoot())
    }

    @Test
    fun aCardLoadsItsSettingsAndOnlyItsTriangleStartsMusic() {
        show()
        val named = "Quiet, mellow tracks to wind down with"
        compose.onNode(SemanticsMatcher("late night") { it.describedAs("Select Late Night Calm. $named") }).assertIsSelected()
        val sunny = compose.onNode(SemanticsMatcher("sunny") { it.describedAs("Select Upbeat & Sunny.") })
        sunny.assertIsNotSelected().performClick()
        compose.onNodeWithContentDescription("Play Deep Cuts").performClick()
        compose.runOnIdle {
            assertEquals(listOf("select upbeat_sunny", "start deep_cuts"), actions)
            vibe.value = found.copy(filter = filter.copy(energyMax = 60))
        }
        compose.onNode(SemanticsMatcher("late night") { it.describedAs("Select Late Night Calm. $named") }).assertIsNotSelected()
    }

    @Test
    fun thePlayingMoodShowsPauseWhateverThePageHolds() {
        app.value = app.value.copy(playbackOrigin = PlaybackOrigin.Mood("deep_cuts"))
        show()
        val calm = compose.onNode(SemanticsMatcher("late night") { it.describedAs("Select Late Night Calm.") })
        val cuts = compose.onNode(SemanticsMatcher("deep cuts") { it.describedAs("Select Deep Cuts.") })
        compose.onNodeWithContentDescription("Pause · Deep Cuts").assertIsEnabled()
        compose.onNodeWithContentDescription("Play Late Night Calm").assertIsEnabled()
        calm.assertIsSelected()
        cuts.assertIsNotSelected()
        compose.runOnIdle {
            vibe.value = found.copy(
                filter = VibeFilterUi(styles = listOf("Jazz")),
                tuningMix = ContextualMixDefinitionUi("sunday", customName = "Sunday Slow"),
            )
        }
        compose.onNodeWithContentDescription("Pause · Deep Cuts").assertIsEnabled()
        calm.assertIsNotSelected()
        cuts.assertIsNotSelected()
    }

    private fun SemanticsNode.describedAs(start: String) =
        config.getOrNull(SemanticsProperties.ContentDescription)?.firstOrNull()?.startsWith(start) == true

    private fun choices() = compose.onAllNodes(isSelectable() and hasAnyAncestor(hasTestTag("PlayAMood")))
        .fetchSemanticsNodes().filter { it.config.getOrNull(SemanticsProperties.ContentDescription) == null }

    @Test
    fun oneRowIsOpenAtATimeAndChoosingMovesNothing() {
        show()
        compose.onNodeWithTag("MoodRow_feel").scrollClear().performClick()
        compose.onNodeWithText("2 of 6").assertExists()
        val before = choices()
        assertEquals(VibeFeelUi.PRIMARY.size, before.size)
        assertTrue(before.all { it.size.height / 2 >= 48 })
        assertEquals("equal columns", 1, before.map { it.size.width / 2 }.distinct().size)
        compose.onNodeWithText("Intimate").scrollClear()
        capture("android-rows")
        val still = choices().map { it.positionInRoot to it.size }
        compose.onNodeWithText("Warm").performClick()
        compose.onNodeWithText("3 of 6").assertExists()
        assertEquals(still, choices().map { it.positionInRoot to it.size })

        val rotation = compose.onNodeWithTag("MoodRow_rotation").scrollClear()
        val held = rotation.fetchSemanticsNode().boundsInRoot.top
        rotation.performClick()
        compose.onNodeWithText("Hearts, 4 stars up").assertExists()
        assertEquals(4, choices().size)
        assertTrue(abs(rotation.fetchSemanticsNode().boundsInRoot.top - held) < 2f)
        compose.onNodeWithText("Not heard lately").scrollClear()
        capture("android-rotation")
        compose.onNodeWithText("Not heard lately").performClick()
        compose.runOnIdle { assertEquals(VibeRotationUi.REDISCOVER, vibe.value.filter.rotation) }
        rotation.performClick()
        compose.runOnIdle { assertNull(openMoodRow) }
    }

    @Test
    fun theRestIsClosedAtTheLimit() {
        vibe.value = found.copy(filter = filter.copy(feels = VibeFeelUi.PRIMARY.take(6)))
        show()
        compose.onNodeWithTag("MoodRow_feel").scrollClear().performClick()
        compose.onNodeWithText("6 of 6").assertExists()
        compose.onNode(hasText("Acoustic") and isSelectable()).assertIsEnabled().assertIsSelected()
        compose.onNode(hasText("Intimate") and isSelectable()).assertIsNotEnabled().assertIsNotSelected()
    }

    @Test
    fun theEndsOfARangeStayApartAndTheOpenEndsAreNotSet() {
        show()
        val ends = SemanticsMatcher.keyIsDefined(SemanticsActions.SetProgress) and
            hasAnyAncestor(hasTestTag("MoodRange_ENERGY"))
        fun set(end: Int, value: Float) =
            compose.onAllNodes(ends)[end].performSemanticsAction(SemanticsActions.SetProgress) { it(value) }
        compose.onNodeWithTag("MoodRange_ENERGY").scrollClear()
        compose.onNodeWithText("Up to Warm").assertExists()
        set(0, 44f)
        compose.runOnIdle { assertEquals(41 to 45, vibe.value.filter.run { energyMin to energyMax }) }
        set(0, 0f)
        set(1, 100f)
        compose.runOnIdle { assertEquals(null to null, vibe.value.filter.run { energyMin to energyMax }) }
        compose.onNodeWithText("Any energy").assertExists()
    }

    @Test
    fun aSampleStartsOnlyWhileItBelongsToTheFilters() {
        show()
        compose.onNodeWithText("Moth Lantern").scrollClear().performClick()
        capture("android-samples")
        compose.runOnIdle { vibe.value = states.getValue("updating") }
        compose.onNodeWithText("Moth Lantern").performClick()
        compose.runOnIdle { assertEquals(listOf("sample song-0"), actions) }
    }

    @Test
    fun editingAndTheDropNoticeKeepClearOfTheBar() {
        vibe.value = found.copy(
            tuningMix = ContextualMixDefinitionUi(slug = "sunday-slow", kind = "moment", customName = "Sunday Slow"),
        )
        app.value = app.value.copy(
            undoNotice = UndoNotice(
                key = "remove:x", message = UndoMessage.Text(R.string.undo_dropped, "Paper Boats"),
                deadlineMs = SystemClock.elapsedRealtime() + UndoHost.UNDO_WINDOW_MS,
            ),
        )
        show()
        compose.onNodeWithText("Editing Sunday Slow").assertExists()
        compose.onNodeWithContentDescription("Update Living Mix").assertIsEnabled()
        val undo = compose.onNodeWithText("Undo").getUnclippedBoundsInRoot()
        assertEquals(16f, (bounds("MoodBar").top - undo.bottom).value, 2.6f)
        capture("android-editing")
        compose.onNodeWithText("Save as new").performClick()
        compose.runOnIdle { assertEquals(listOf("save as new"), actions) }
        // It waits for the same things as Save.
        val edited = vibe.value.tuningMix
        compose.runOnIdle { vibe.value = vibe.value.copy(startingMood = StartingMood(filter, card = "late_night_calm")) }
        compose.onNodeWithText("Save as new").assertIsEnabled()
        for (name in listOf("updating", "starting", "stale", "none", "empty")) {
            compose.runOnIdle { vibe.value = states.getValue(name).copy(tuningMix = edited) }
            compose.onNodeWithText("Save as new").assertIsNotEnabled().performClick()
        }
        compose.runOnIdle { assertEquals(listOf("save as new"), actions) }
    }

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun tuningAMixFarDownTheListOpensAtTheLineThatNamesIt() {
        val mixes = List(8) {
            ContextualMixDefinitionUi(
                slug = "mix-$it", kind = "moment", customName = "Sunday Slow $it", ownerUserId = "me",
                selectionRules = MixSelectionRulesUi(vibe = filter),
            )
        }
        vibe.value = VibeStudioUiState(discoverMode = DiscoverStudioMode.LIVING_MIXES, mixDefinitions = mixes)
        show()
        compose.onAllNodesWithText("Anpassen").onLast().scrollClear().performClick()
        val line = compose.onNodeWithText("Sunday Slow 7", substring = true).getUnclippedBoundsInRoot()
        assertTrue("under the title of the page", line.top >= 56.dp)
        assertTrue("above the bar", line.bottom <= bounds("MoodBar").top)
        capture("android-320-de-editing")
    }

    @Test
    fun theHeadingStandsAsNearToTheTabsAsTheBlocksBelowToEachOther() {
        show()
        val tab = compose.onNodeWithText("Play a Mood").getUnclippedBoundsInRoot()
        val heading = compose.onNodeWithText("Quick moods").getUnclippedBoundsInRoot()
        val gap = (heading.top - tab.bottom).value
        assertTrue("$gap", gap in 16f..24f)
    }

    @Test
    fun aBasicScanKeepsFeelAndALibraryScanTheRangesAway() {
        vibe.value = found.copy(
            capabilities = capabilities.copy(tier = AudioAnalysisTierUi.LIBRARY_ONLY),
            filter = VibeFilterUi(),
            moodPreview = MoodPreview(VibeFilterUi(), reply.copy(tier = AudioAnalysisTierUi.LIBRARY_ONLY)),
        )
        show()
        compose.onNodeWithText("Style, Era and Rotation for now").assertExists()
        capture("android-library")
        compose.onAllNodesWithTag("MoodRange_ENERGY").assertCountEquals(0)
        compose.onAllNodesWithTag("MoodRow_feel").assertCountEquals(0)
        compose.runOnIdle {
            vibe.value = vibe.value.copy(capabilities = capabilities.copy(tier = AudioAnalysisTierUi.BASIC_AUDIO))
        }
        compose.onNodeWithTag("MoodRange_ENERGY").assertExists()
        compose.onAllNodesWithTag("MoodRow_feel").assertCountEquals(0)
        capture("android-basic")
    }

    @Test
    fun columnsNeverSplitAChoice() {
        assertEquals(2, choiceColumns(330f, 150f, 8f, 4))
        assertEquals(1, choiceColumns(290f, 150f, 8f, 4))
        assertEquals(1, choiceColumns(100f, 150f, 8f, 4))
        assertEquals(3, choiceColumns(900f, 80f, 8f, 3))
    }

    @Test
    fun aStyleOfALivingMixCanAlwaysBeTakenOff() {
        val many = List(30) { StyleFacetUi("Style $it", 30 - it) }
        val offered = offeredStyles(many, listOf("style 25", "Skweee"))
        assertEquals(20, offered.size)
        assertEquals(listOf("Style 25", "Skweee"), offered.takeLast(2).map { it.label })
        assertEquals(4, defaultVibePresets().size)
    }
}
