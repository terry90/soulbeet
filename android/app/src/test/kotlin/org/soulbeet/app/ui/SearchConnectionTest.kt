package org.soulbeet.app.ui

import androidx.activity.ComponentActivity
import androidx.compose.runtime.Composable
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performScrollTo
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AlbumDownloadState
import org.soulbeet.app.AppUiState
import org.soulbeet.app.R
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.TrackAcquireState
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.albumDownloadKey
import org.soulbeet.app.catalogAlbum
import org.soulbeet.app.catalogSong
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.transferList
import org.soulbeet.app.ui.screens.CatalogActions
import org.soulbeet.app.ui.screens.RemoteAlbumDetailSheet
import org.soulbeet.core.FfiFreshness
import org.soulbeet.core.FfiStanding

/** A download in Search while the list of transfers is not up to date. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class SearchConnectionTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val freshness = mutableStateOf(FfiFreshness.LIVE)
    private var closed = 0
    private val album = catalogAlbum("Driftwood Codes")
    private val tracks = listOf("Lighthouse Arithmetic", "Tidal Memory").map { catalogSong(it) }
    private val named get() = RuntimeEnvironment.getApplication().getString(R.string.downloads_last_update, "41")
    private val runs = SemanticsMatcher("runs") {
        it.config.getOrElseNullable(SemanticsProperties.ProgressBarRangeInfo) { null } == ProgressBarRangeInfo.Indeterminate
    }

    private val sheet: @Composable () -> Unit = {
        SoulbeetTheme {
            RemoteAlbumDetailSheet(
                detail = RemoteAlbumDetailUi(album = album, tracks = tracks, isLoading = false),
                state = AppUiState(
                    folder = FolderCheck.READY,
                    albumDownloadStates = mapOf(
                        albumDownloadKey(album) to AlbumDownloadState.InFlight(
                            batchId = "batch", albumTitle = album.title, artist = album.artist, albumId = album.id,
                        ),
                    ),
                    trackAcquireStates = mapOf(
                        acquireTrackKey(tracks[0]) to TrackAcquireState.InFlight(
                            jobId = "job", artist = tracks[0].artist, title = tracks[0].title, plays = null,
                        ),
                    ),
                    transferSnapshot = transferList(
                        requests = mapOf("batch" to FfiStanding.Getting(41u), "job" to FfiStanding.Getting(41u)),
                    ).copy(freshness = freshness.value),
                ),
                actions = CatalogActions(),
                onDismiss = { closed += 1 },
                onRetry = {},
                onSettings = {},
            )
        }
    }

    private fun assertNothingMoves(name: String) {
        compose.setContent(sheet)
        compose.focusSheet()
        fun places() = (tracks.map { it.title } + "41%").map {
            compose.onAllNodesWithText(it, useUnmergedTree = true).onLast().performScrollTo().getUnclippedBoundsInRoot()
        }
        val live = places()
        compose.onNodeWithText(named, useUnmergedTree = true).assertDoesNotExist()

        compose.runOnIdle { freshness.value = FfiFreshness.STALE }
        compose.waitForIdle()
        compose.saveScreen(name)
        assertEquals(live, places())
        // The album and the song of it that was asked for by itself.
        compose.onAllNodesWithText(named, useUnmergedTree = true).assertCountEquals(2)
        compose.onNode(runs, useUnmergedTree = true).assertDoesNotExist()

        compose.runOnIdle { freshness.value = FfiFreshness.LIVE }
        compose.waitForIdle()
        assertEquals(live, places())
        compose.onNodeWithText(named, useUnmergedTree = true).assertDoesNotExist()
    }

    @Test
    fun whatIsKnownOfAnOldListSaysSoAndNothingMoves() = assertNothingMoves("search-gone")

    @Test
    @Config(qualifiers = "en-w320dp-h640dp-xhdpi")
    fun nothingMovesOnANarrowPhone() = assertNothingMoves("search-gone-320")

    @Test
    @Config(qualifiers = "de-w320dp-h640dp-xhdpi")
    fun nothingMovesInGermanOnANarrowPhone() = assertNothingMoves("search-gone-320-de")

    private fun assertStaysOverATurn() {
        freshness.value = FfiFreshness.STALE
        compose.setContent(sheet)
        compose.focusSheet()
        repeat(3) { turn ->
            if (turn > 0) compose.turnPhone(sheet)
            compose.onAllNodesWithText(named, useUnmergedTree = true).onLast().performScrollTo().assertIsDisplayed()
            compose.onNodeWithText(tracks[1].title, useUnmergedTree = true).performScrollTo().assertIsDisplayed()
        }
        assertEquals(0, closed)
    }

    @Test
    fun itStaysWhenThePhoneIsTurned() = assertStaysOverATurn()

    @Test
    fun itStaysWhenThePhoneIsTurnedWithTheLargestText() {
        RuntimeEnvironment.setFontScale(2f)
        assertStaysOverATurn()
    }
}
