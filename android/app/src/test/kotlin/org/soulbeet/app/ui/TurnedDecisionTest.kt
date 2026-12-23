package org.soulbeet.app.ui

import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.unit.dp
import java.time.Instant
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LocalSongDecisions
import org.soulbeet.app.SongDecision
import org.soulbeet.app.SongDecisions
import org.soulbeet.app.TriageCardItem
import org.soulbeet.app.playingSong
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.NewPicks
import org.soulbeet.app.ui.screens.NowPlayingSheet
import org.soulbeet.app.ui.screens.QueueActions
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.media.MediaPlaybackUiState

/** The phone is turned and turned back, which makes the activity anew each time. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-port-xhdpi")
class TurnedDecisionTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val waiting = AppUiState(
        isBooting = false,
        playback = MediaPlaybackUiState(
            currentTrackId = "song-a",
            coverArtId = "drive",
            title = "Paper Lanterns",
            artist = "Static Harbor",
            album = "Glass Atlas",
            durationMs = 252_000L,
            isPlaying = true,
            playWhenReady = true,
            isPendingDiscovery = true,
            isOfflineCached = true,
            queueTrackIds = listOf("song-a", "song-b"),
        ),
        currentDiscoveryInfo = FfiDiscoveryTrack(
            id = "pick-a",
            songId = "song-a",
            artist = "Static Harbor",
            title = "Paper Lanterns",
            album = "Glass Atlas",
            folderPath = null,
            profileSlug = "fresh_picks",
            mixSlug = null,
            status = "pending",
            createdAt = null,
            expiresAt = Instant.now().plusSeconds(9 * 86_400 + 3_600).toString(),
            reasonJson = null,
            excludeFromCoreTaste = false,
            updatedAt = 1_700_000_000L,
        ),
    )
    private val state = mutableStateOf(waiting)
    private val asked = mutableListOf<String>()
    private val decisions = SongDecisions { song, decision -> asked += "$decision ${song.trackId}" }
    private var page: @Composable () -> Unit = {}

    /** What a page leaves behind when its activity closes would hold up the tests after it. */
    @After
    fun leaveThePage() {
        compose.activityRule.scenario.onActivity { it.setContent {} }
        compose.waitForIdle()
    }

    private fun show(fontScale: Float, content: @Composable () -> Unit) {
        RuntimeEnvironment.setFontScale(fontScale)
        page = content
        turn("w390dp-h844dp-port")
    }

    private fun turn(qualifiers: String) {
        RuntimeEnvironment.setQualifiers("+$qualifiers")
        compose.activityRule.scenario.recreate()
        compose.activityRule.scenario.onActivity { activity ->
            activity.setContent {
                SoulbeetTheme { CompositionLocalProvider(LocalSongDecisions provides decisions) { page() } }
            }
        }
        compose.waitForIdle()
    }

    private fun turnAndBack(check: () -> Unit) {
        check()
        turn("w844dp-h390dp-land")
        check()
        turn("w390dp-h844dp-port")
        check()
    }

    @Composable
    private fun Player() = NowPlayingSheet(
        state = state.value,
        playbackPositionMs = MutableStateFlow(81_000L),
        artAuthority = "test.art",
        onDismiss = {}, onTogglePlayPause = {}, onRecover = {}, onSkipNext = {}, onSkipPrevious = {}, onSeekTo = {},
        onToggleShuffle = {}, onCycleRepeat = {}, onRate = {}, onAddToPlaylist = {}, onShareTrack = {},
        onClickPlayingFrom = {}, onClickTitleOrAlbum = {}, onClickArtist = {}, onToggleLyrics = {}, onFetchLyrics = {},
        onOpenQueue = {}, onDismissQueue = {}, queueActions = QueueActions(), onOpenConnect = {},
        onClaimActiveDevice = {}, onSetRemoteVolume = {}, onToggleRemoteMute = {},
    )

    private fun theDecisionGoesOn(fontScale: Float) {
        show(fontScale) { Player() }
        compose.onNodeWithTag("Decision2", useUnmergedTree = true).performScrollTo().performClick()
        compose.runOnIdle {
            assertEquals(listOf("KEEP song-a"), asked)
            assertTrue(decisions.begin(checkNotNull(state.value.playingSong), SongDecision.KEEP))
        }
        turnAndBack {
            compose.onNodeWithContentDescription("Pause").assertIsDisplayed()
            for (at in 0..2) {
                compose.onNodeWithTag("Decision$at", useUnmergedTree = true).performScrollTo().performClick()
            }
            compose.runOnIdle { assertEquals("one decision only", 1, asked.size) }
        }
    }

    @Test
    fun aDecisionInThePlayerGoesOnAndIsNotAskedForAgain() = theDecisionGoesOn(1f)

    @Test
    fun aDecisionInThePlayerGoesOnWithLargeText() = theDecisionGoesOn(2f)

    private fun theSleepTimerStays(fontScale: Float) {
        show(fontScale) { Player() }
        compose.onNodeWithContentDescription("Sleep Timer").performClick()
        turnAndBack { compose.onNodeWithText("End of Track").assertExists() }
    }

    @Test
    fun theSleepTimerStaysOpen() = theSleepTimerStays(1f)

    @Test
    fun theSleepTimerStaysOpenWithLargeText() = theSleepTimerStays(2f)

    private fun pick(id: String) = TriageCardItem(
        discovery = checkNotNull(waiting.currentDiscoveryInfo).copy(id = "pick-$id", songId = "song-$id", title = "Song $id"),
        track = null,
        isOfflineCached = false,
    )

    private fun theCardStaysOnItsSong(fontScale: Float) {
        val deck = AppUiState(
            isBooting = false,
            hasLoadedLibrarySnapshot = true,
            triageDeck = listOf(pick("a"), pick("b"), pick("c")),
        )
        show(fontScale) {
            Box(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
                NewPicks(deck, mixes = emptyList(), artAuthority = "test.art", onPreview = {})
            }
        }
        compose.onNodeWithText("Skip").performScrollTo().performClick()
        turnAndBack { compose.onNodeWithText("Song b").performScrollTo().assertIsDisplayed() }
        compose.onNodeWithTag("Decision0", useUnmergedTree = true).performScrollTo().performClick()
        compose.runOnIdle { assertEquals(listOf("DROP song-b"), asked) }
    }

    @Test
    fun undoAfterATurnBringsTheDroppedSongBackToTheCard() {
        val deck = mutableStateOf(listOf(pick("a"), pick("b"), pick("c")))
        show(1f) {
            Box(Modifier.verticalScroll(rememberScrollState()).padding(16.dp)) {
                NewPicks(
                    AppUiState(isBooting = false, hasLoadedLibrarySnapshot = true, triageDeck = deck.value),
                    mixes = emptyList(), artAuthority = "test.art", onPreview = {},
                )
            }
        }
        compose.runOnIdle { deck.value = listOf(pick("b"), pick("c")) }
        compose.onNodeWithText("Song b").assertExists()
        turn("w844dp-h390dp-land")
        compose.onNodeWithText("Song b").assertExists()
        compose.runOnIdle { deck.value = listOf(pick("a"), pick("b"), pick("c")) }
        compose.onNodeWithText("Song a").assertExists()
    }

    @Test
    fun theCardOnDiscoverStaysOnItsSong() = theCardStaysOnItsSong(1f)

    @Test
    fun theCardOnDiscoverStaysOnItsSongWithLargeText() = theCardStaysOnItsSong(2f)
}
