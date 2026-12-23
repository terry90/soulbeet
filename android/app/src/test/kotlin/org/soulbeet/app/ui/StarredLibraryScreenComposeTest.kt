package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.Density
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasScrollToNodeAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onFirst
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.patchTrackAcrossUiState
import org.soulbeet.app.restoreStarToggle
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.screens.LibraryScreen
import org.soulbeet.core.FfiTrack
import java.io.File
import kotlin.math.roundToInt

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class StarredLibraryScreenComposeTest {
    @get:Rule
    val compose = createComposeRule()

    private fun track(id: String, title: String, artist: String, starred: Boolean = true): FfiTrack =
        FfiTrack(
            id = id,
            title = title,
            artistId = "ar-$id",
            artistName = artist,
            albumId = "al-$id",
            albumName = "Album $title",
            trackNumber = 1L,
            discNumber = 1L,
            durationSecs = 215L,
            year = 2025L,
            genre = "Electronic",
            bitRate = 900L,
            suffix = "flac",
            contentType = "audio/flac",
            sizeBytes = 20_000_000L,
            coverArtId = null,
            path = "/music/$id.flac",
            starred = starred,
            userRating = 5L,
            playCount = 3L,
            lastPlayedAt = null,
            musicbrainzId = null,
            isDiscovery = false,
            rgTrackGain = null,
            rgAlbumGain = null,
            rgTrackPeak = null,
            rgAlbumPeak = null,
            updatedAt = 1_700_000_000L,
        )

    private fun captureIfRequested(view: View, name: String) {
        val dirPath = System.getenv("SOULBEET_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val dir = File(dirPath).apply { mkdirs() }
        val w = view.width.coerceAtLeast(1)
        val h = view.height.coerceAtLeast(1)
        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        view.draw(canvas)
        File(dir, "$name.png").outputStream().use { out ->
            bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
        }
        bmp.recycle()
    }

    @Test
    fun starredTabShowsPlayAllShuffleAndQueuesTracksInOrder() {
        val starred = listOf(
            track("t-new", "Midnight City", "M83"),
            track("t-mid", "Instant Crush", "Daft Punk"),
            track("t-old", "Nightcall", "Kavinsky"),
        )
        val state = AppUiState(
            isBooting = false,
            hasLoadedLibrarySnapshot = true,
            libraryCategory = LibraryCategory.STARRED,
            starredTracks = starred,
            offlineTrackIds = setOf("t-new", "t-old"),
        )

        var playAllLabel: String? = null
        var shuffleLabel: String? = null
        var tappedQueue: Triple<List<String>, Int, String>? = null
        lateinit var rootView: View

        compose.setContent {
            SoulbeetTheme {
                rootView = LocalView.current
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .width(390.dp)
                        .background(LocalSoulbeetColors.current.canvas),
                ) {
                    LibraryScreen(
                        state = state,
                        artAuthority = "org.soulbeet.app.art",
                        bottomContentPadding = PaddingValues(0.dp),
                        onSetOffline = {},
                        onSelectCategory = {},
                        onOpenPlaylist = {},
                        onOpenAlbum = {},
                        onOpenArtist = {},
                        onTogglePin = { _, _ -> },
                        onPlayQueue = { tracks, index, label ->
                            tappedQueue = Triple(tracks.map { it.id }, index, label)
                        },
                        onPlayTriageCard = {},
                        onRemoveTrack = {},
                        onAddToPlaylist = {},
                        onShareTrack = {},
                        onCreatePlaylist = { _, _ -> },
                        onLibraryTrackQueryChange = {},
                        onSelectLibraryTrackSort = {},
                        onToggleLibraryTrackSortOrder = {},
                        onLoadMoreLibraryTracks = {},
                        onRetryLibraryTracks = {},
                        onPlayAllLibraryTracks = {},
                        onPlayShuffledLibraryTracks = {},
                        onPlayAllStarredTracks = { label -> playAllLabel = label },
                        onPlayShuffledStarredTracks = { label -> shuffleLabel = label },
                    )
                }
            }
        }

        compose.waitForIdle()
        compose.onNodeWithText("3 tracks").assertIsDisplayed()
        compose.onNodeWithText("Play All").assertIsDisplayed()
        compose.onNodeWithText("Shuffle").assertIsDisplayed()
        compose.onNodeWithText("Midnight City").assertIsDisplayed()
        compose.onNodeWithText("Instant Crush").assertIsDisplayed()
        compose.onNodeWithText("Nightcall").assertIsDisplayed()

        captureIfRequested(rootView, "android-library-starred")

        compose.onNodeWithText("Play All").performClick()
        assertEquals("Starred", playAllLabel)

        compose.onNodeWithText("Shuffle").performClick()
        assertEquals("Starred", shuffleLabel)

        compose.onNodeWithText("Instant Crush").performClick()
        assertEquals(
            Triple(listOf("t-new", "t-mid", "t-old"), 1, "Starred"),
            tappedQueue,
        )
    }

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun starredTabGermanNarrowLargeTextFitsWithoutClipping() {
        val starred = listOf(
            track("t-new", "Midnight City", "M83"),
            track("t-mid", "Instant Crush", "Daft Punk"),
            track("t-old", "Nightcall", "Kavinsky"),
        )
        val state = AppUiState(
            isBooting = false,
            hasLoadedLibrarySnapshot = true,
            libraryCategory = LibraryCategory.STARRED,
            starredTracks = starred,
            offlineTrackIds = setOf("t-new", "t-old"),
        )
        lateinit var rootView: View

        compose.setContent {
            val baseDensity = LocalDensity.current
            CompositionLocalProvider(
                LocalDensity provides Density(baseDensity.density, fontScale = 1.5f),
            ) {
                SoulbeetTheme {
                    rootView = LocalView.current
                    Box(
                        modifier = Modifier
                            .fillMaxSize()
                            .background(LocalSoulbeetColors.current.canvas),
                    ) {
                        LibraryScreen(
                            state = state,
                            artAuthority = "org.soulbeet.app.art",
                            bottomContentPadding = PaddingValues(0.dp),
                            onSetOffline = {},
                            onSelectCategory = {},
                            onOpenPlaylist = {},
                            onOpenAlbum = {},
                            onOpenArtist = {},
                            onTogglePin = { _, _ -> },
                            onPlayQueue = { _, _, _ -> },
                            onPlayTriageCard = {},
                            onRemoveTrack = {},
                            onAddToPlaylist = {},
                            onShareTrack = {},
                            onCreatePlaylist = { _, _ -> },
                            onLibraryTrackQueryChange = {},
                            onSelectLibraryTrackSort = {},
                            onToggleLibraryTrackSortOrder = {},
                            onLoadMoreLibraryTracks = {},
                            onRetryLibraryTracks = {},
                            onPlayAllLibraryTracks = {},
                            onPlayShuffledLibraryTracks = {},
                        )
                    }
                }
            }
        }

        // The row of categories scrolls as well.
        compose.onAllNodes(hasScrollToNodeAction()).onFirst().performScrollToNode(hasText("Zufall"))
        compose.onNodeWithText("Alle abspielen").assertIsDisplayed()
        compose.onNodeWithText("Zufall").assertIsDisplayed()
        captureIfRequested(rootView, "android-library-starred-de-large")
    }

    @Test
    fun failedTogglePreservesConcurrentStarsUnstarsAndRatings() {
        val (a, b, c, d) = listOf("a", "b", "c", "d").map { track(it, it, "Artist") }
        val rated = c.copy(userRating = 2L)
        val before = AppUiState(starredTracks = listOf(a, b, c))
        val current = AppUiState(starredTracks = listOf(d, rated))
        val restored = restoreStarToggle(current, before, "b", wasStarred = true)
        assertEquals(listOf(d, b, rated), restored.starredTracks)
        val undone = restoreStarToggle(
            current.copy(starredTracks = listOf(d, a, rated)),
            before.copy(starredTracks = listOf(b, c)),
            "a",
            wasStarred = false,
        )
        assertEquals(listOf(d, rated), undone.starredTracks)
    }

    @Test
    fun patchTrackAcrossUiStatePrependsNewlyStarredTrackAndKeepsOrderOnRating() {
        val existing = track("t-1", "Alpha", "Artist A", starred = true)
        val unstarred = track("t-2", "Zebra", "Artist B", starred = false)
        val base = AppUiState(
            libraryTracks = listOf(existing, unstarred),
            starredTracks = listOf(existing),
        )

        val afterStar = patchTrackAcrossUiState(
            state = base,
            songId = "t-2",
            starred = true,
            rating = null,
            kept = null,
            dropped = false,
        )
        assertEquals(listOf("t-2", "t-1"), afterStar.starredTracks.map { it.id })
        assertEquals(true, afterStar.starredTracks.first().starred)

        // Rating an older starred track keeps its position in the list.
        val afterRate = patchTrackAcrossUiState(
            state = afterStar,
            songId = "t-1",
            starred = null,
            rating = 4,
            kept = null,
            dropped = false,
        )
        assertEquals(listOf("t-2", "t-1"), afterRate.starredTracks.map { it.id })
        assertEquals(4L, afterRate.starredTracks[1].userRating)

        val remoteRating = patchTrackAcrossUiState(
            state = afterStar,
            songId = "t-1",
            starred = true,
            rating = 4,
            kept = null,
            dropped = false,
        )
        assertEquals(afterRate.starredTracks, remoteRating.starredTracks)

        // Unstarring removes the track immediately.
        val afterUnstar = patchTrackAcrossUiState(
            state = afterRate,
            songId = "t-2",
            starred = false,
            rating = null,
            kept = null,
            dropped = false,
        )
        assertEquals(listOf("t-1"), afterUnstar.starredTracks.map { it.id })
    }
}
