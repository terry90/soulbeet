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
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsNotSelected
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performSemanticsAction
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
import org.soulbeet.app.AppTab
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.data.AudioAnalysisTierUi
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.ContextualMixTrackUi
import org.soulbeet.app.data.DecadeFacetUi
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.MoodPreview
import org.soulbeet.app.data.PersistedAppConfig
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
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.UndoNoticeBar
import org.soulbeet.app.ui.screens.DiscoverScreen
import org.soulbeet.app.ui.screens.MoodBar
import org.soulbeet.app.ui.screens.choiceColumns
import org.soulbeet.app.ui.screens.offeredStyles
import org.soulbeet.app.ui.screens.openMoodRow
import org.soulbeet.media.AutoArtworkRenderer
import org.soulbeet.media.CoverArtContentProvider
import org.soulbeet.media.MediaPlaybackUiState
import java.io.File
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
        RuntimeEnvironment.setFontScale(fontScale)
        compose.setContent {
            view = LocalView.current
            val state = app.value
            val online = !state.config.offlineOnly
            val mood = vibe.value
            SoulbeetTheme {
                StudioScaffold(
                    topBar = {
                        SoulbeetTopAppBar(
                            title = "Discover", offlineOnly = !online, unreadNotifications = 0, activeTransfers = 0,
                            needsAttentionTransfers = 0, showConnectAction = false, isRemoteControlling = false,
                            onOpenConnect = {}, onOpenNotifications = {}, onOpenTransfers = {}, onToggleOffline = {},
                            onOpenSettings = {},
                        )
                    },
                    bottomBar = {
                        Column(Modifier.fillMaxWidth()) {
                            MoodBar(
                                stage = mood.moodStage(online), online = online, starting = mood.startingMood != null,
                                editing = mood.tuningMix != null, onPlay = { actions += "play" },
                                onRetry = { actions += "retry" }, onReset = { actions += "reset" },
                                onSave = { actions += "save" },
                            )
                            StudioBottomPanel(AppTab.DISCOVER, {}, "test.art", "song-5", true) { tint ->
                                MiniPlayer(
                                    state, MutableStateFlow(45_000L), "test.art", onExpand = {}, onOpenConnect = {},
                                    onTogglePlayPause = {}, onRecover = {}, onSeekTo = {}, onSkipNext = {}, onSkipPrevious = {},
                                    onContextAction = {}, onArtworkTint = tint,
                                )
                            }
                        }
                    },
                ) { padding ->
                    Box(Modifier.fillMaxSize()) {
                        DiscoverScreen(
                            state = state, artAuthority = "test.art", bottomContentPadding = padding,
                            onOpenMix = {}, onPlayMix = {}, onRefreshDiscover = {}, onPreviewTriageCard = {},
                            onKeepTriageCard = {}, onDropTriageCard = {}, onOpenCultureEditor = {}, onDismissCultureEditor = {},
                            onSaveCultureProfile = { _, _, _ -> }, onRetryCultureProfile = {}, onOpenAllMoments = {},
                            onDismissAllMoments = {}, onOpenTimeCapsules = {}, onDismissTimeCapsules = {},
                            onLoadInlineMixPreview = {}, onPlayMixTrackAt = { _, _, _ -> }, onStarTrack = {},
                            onAddToPlaylist = {}, onShareTrack = {}, onDismissNotice = {}, liveWeatherLocationEnabled = false,
                            onToggleLiveWeatherLocation = {}, onShowMessage = {}, vibeState = mood,
                            onApplyMoodPreset = { actions += "select ${it.id}" },
                            onQuickPlayMoodPreset = { actions += "start ${it.id}" },
                            onUpdateMoodFilter = { vibe.value = vibe.value.copy(filter = it) },
                            onResetMoodFilter = { actions += "reset" },
                            onPlayMoodPreviewTrack = { actions += "sample ${it.songId}" },
                            onClearTuningLivingMix = { actions += "save as new" },
                        )
                        UndoNoticeBar(state.undoNotice, {}, Modifier.align(Alignment.BottomCenter).undoNoticePlace(padding))
                    }
                }
            }
        }
    }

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
            "starting" to found.copy(startingMood = filter),
            "stale" to found.copy(moodPreview = found.moodPreview.asking().answered(filter, null)),
            "none" to found.copy(moodPreview = MoodPreview(filter, reply.copy(matchingCount = 0, tracks = emptyList()))),
            "loading" to VibeStudioUiState(discoverMode = DiscoverStudioMode.PLAY_A_MOOD, capabilitiesLoading = true),
            "failed" to VibeStudioUiState(discoverMode = DiscoverStudioMode.PLAY_A_MOOD, capabilitiesFailed = true),
        )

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
        compose.onNodeWithTag("MoodSave").assertIsEnabled().performClick()
        compose.runOnIdle { vibe.value = states.getValue("updating") }
        compose.onNodeWithText("Last preview: 142 songs").assertExists()
        compose.onNodeWithTag("MoodMain").assertIsNotEnabled()
        compose.onNodeWithTag("MoodSave").assertIsNotEnabled()
        compose.runOnIdle { vibe.value = states.getValue("starting") }
        compose.onNodeWithTag("MoodMain").assertIsEnabled().performClick()
        compose.onNodeWithTag("MoodSave").assertIsNotEnabled()
        compose.runOnIdle { vibe.value = states.getValue("stale") }
        compose.onNodeWithText("Your changes are still here").assertExists()
        compose.onNodeWithContentDescription("Retry").performClick()
        compose.runOnIdle { vibe.value = states.getValue("none") }
        compose.onNodeWithText("No songs match").assertExists()
        compose.onNodeWithContentDescription("Reset filters").performClick()
        compose.runOnIdle { vibe.value = states.getValue("failed") }
        compose.onNodeWithText("Couldn't load your mix").assertExists()
        compose.onNodeWithContentDescription("Retry").performClick()
        compose.runOnIdle {
            vibe.value = found
            app.value = app.value.copy(config = app.value.config.copy(offlineOnly = true))
        }
        compose.onNodeWithText("Your changes are still here").assertExists()
        compose.onAllNodesWithTag("MoodMain").assertCountEquals(0)
        compose.runOnIdle { assertEquals(listOf("play", "save", "retry", "reset", "retry"), actions) }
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

    private fun androidx.compose.ui.semantics.SemanticsNode.describedAs(start: String) =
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
        compose.onNodeWithText("Hearts and 4 stars up").assertExists()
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
