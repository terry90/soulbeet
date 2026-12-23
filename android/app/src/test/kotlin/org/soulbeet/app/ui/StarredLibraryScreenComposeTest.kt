package org.soulbeet.app.ui

import android.graphics.Bitmap
import android.graphics.Canvas
import android.view.View
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.UriHandler
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.assertTextEquals
import androidx.compose.ui.test.getUnclippedBoundsInRoot
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isPopup
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.isSelected
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.test.performSemanticsAction
import androidx.compose.ui.text.TextLayoutResult
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.FavoritesStatus
import org.soulbeet.app.LibraryCategory
import org.soulbeet.app.PinDownloadProgress
import org.soulbeet.app.R
import org.soulbeet.app.data.OneStarUi
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.patchTrackAcrossUiState
import org.soulbeet.app.restoreStarToggle
import org.soulbeet.app.showHeart
import org.soulbeet.app.theme.LocalSoulbeetColors
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.LocalOpenOneStarDeletion
import org.soulbeet.app.ui.screens.LibraryScreen
import org.soulbeet.core.FfiCounted
import org.soulbeet.core.FfiLibraryInsights
import org.soulbeet.core.FfiPinState
import org.soulbeet.core.FfiPinTarget
import org.soulbeet.core.FfiPlayedSong
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack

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

    private fun picture(view: View): Bitmap {
        val w = view.width.coerceAtLeast(1)
        val h = view.height.coerceAtLeast(1)
        return Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888).also { view.draw(Canvas(it)) }
    }

    private fun captureIfRequested(view: View, name: String) {
        val dirPath = System.getenv("SOULBEET_SCREENSHOT_DIR")?.takeIf { it.isNotBlank() } ?: return
        val dir = File(dirPath).apply { mkdirs() }
        val bmp = picture(view)
        File(dir, "$name.png").outputStream().use { out ->
            bmp.compress(Bitmap.CompressFormat.PNG, 100, out)
        }
        bmp.recycle()
    }

    private val songs = listOf(
        track("t-new", "Midnight City", "M83"),
        track("t-mid", "Instant Crush", "Daft Punk"),
        track("t-old", "Nightcall", "Kavinsky"),
    )
    private val favorites = AppUiState(
        isBooting = false,
        hasLoadedLibrarySnapshot = true,
        libraryCategory = LibraryCategory.STARRED,
        starredTracks = songs,
        favorites = FavoritesStatus(linked = true, known = true),
        offlineTrackIds = setOf("t-new", "t-old"),
    )
    private val shown = mutableStateOf(favorites)
    private val scale = mutableFloatStateOf(1f)
    private val done = mutableListOf<String>()
    private lateinit var rootView: View

    private fun showLibrary(state: AppUiState = favorites) {
        shown.value = state
        val links = object : UriHandler {
            override fun openUri(uri: String) {
                done += "open $uri"
            }
        }
        compose.setContent {
            CompositionLocalProvider(
                LocalDensity provides Density(LocalDensity.current.density, fontScale = scale.floatValue),
                LocalUriHandler provides links,
                LocalOpenOneStarDeletion provides { done += "manage" },
            ) {
                SoulbeetTheme {
                    rootView = LocalView.current
                    Box(Modifier.fillMaxSize().background(LocalSoulbeetColors.current.canvas)) {
                        LibraryScreen(
                            state = shown.value,
                            artAuthority = "org.soulbeet.app.art",
                            bottomContentPadding = PaddingValues(0.dp),
                            onToggleOfflineOnly = { done += "offline" },
                            onSelectCategory = {
                                done += it.name
                                shown.value = shown.value.copy(libraryCategory = it)
                            },
                            onOpenPlaylist = {},
                            onOpenAlbum = {},
                            onOpenArtist = {},
                            onTogglePin = { _, _ -> },
                            onPlayQueue = { tracks, index, label ->
                                done += "queue ${tracks.joinToString { it.id }} from $index of $label"
                            },
                            onPlayTriageCard = {},
                            onTakeOffFavorites = { track ->
                                done += "off ${track.id}"
                                shown.value = showHeart(shown.value, track.id, starred = false)
                            },
                            onPlayStarredTrack = { id, label -> done += "$id of $label" },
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
                            onPlayAllStarredTracks = { done += "all of $it" },
                            onPlayShuffledStarredTracks = { done += "shuffled $it" },
                            onTriggerSync = { done += "sync" },
                            onFindSong = { done += "search" },
                            onRetryStats = { done += "count" },
                            onRetryOneStar = { done += "ask again" },
                            onPlaySong = { done += "play $it" },
                        )
                    }
                }
            }
        }
        compose.waitForIdle()
    }

    private fun taken(): List<String> = compose.runOnIdle { done.toList().also { done.clear() } }

    private fun hearts() = compose.onAllNodesWithContentDescription("Favorited")

    @Test
    fun starredTabShowsPlayAllShuffleAndQueuesTracksInOrder() {
        showLibrary()
        compose.onNodeWithText("3 songs").assertIsDisplayed()
        for (song in songs) compose.onNodeWithText(song.title).assertIsDisplayed()
        captureIfRequested(rootView, "android-library-starred")

        compose.onNodeWithText("Play All").performClick()
        compose.onNodeWithText("Shuffle").performClick()
        compose.onNodeWithText("Instant Crush").performClick()
        assertEquals(
            listOf("all of Favorites", "shuffled Favorites", "t-mid of Favorites"),
            taken(),
        )
    }

    @Test
    fun songsStandOnThePageMarginAndNothingMovesWhileTheyLoad() {
        showLibrary(favorites.copy(starredTracks = emptyList(), hasLoadedLibrarySnapshot = false))
        val line = compose.onNodeWithText("Play All").getUnclippedBoundsInRoot()
        compose.onNodeWithText("Play All").assertIsNotEnabled()
        compose.onNodeWithContentDescription("Loading favorites...").assertExists()
        captureIfRequested(rootView, "android-library-favorites-loading")
        compose.runOnIdle { shown.value = favorites }

        assertEquals(line, compose.onNodeWithText("Play All").getUnclippedBoundsInRoot())
        val titles = songs.map { compose.onNodeWithText(it.title, useUnmergedTree = true).getUnclippedBoundsInRoot() }
        assertEquals("cover 44 and 12 after the margin", 72f, titles[0].left.value, 0.6f)
        assertEquals("one row to the next", 64f, (titles[1].top - titles[0].top).value, 0.6f)
        assertEquals(64f, (titles[2].top - titles[1].top).value, 0.6f)
    }

    @Test
    fun onlyAServerThatAnsweredMakesTheListEmpty() {
        val none = favorites.copy(starredTracks = emptyList())
        showLibrary(none.copy(favorites = FavoritesStatus()))
        compose.onNodeWithContentDescription("Loading favorites...").assertExists()
        val server = PersistedAppConfig(serverUrl = "https://music.example/")
        for ((state, title, button, press) in listOf(
            Case(FavoritesStatus(linked = false), "Connect your music library", "Connect Navidrome",
                "open https://music.example/settings?tab=account"),
            Case(FavoritesStatus(linked = true, outdated = true), "Couldn’t load favorites", "Retry", "sync"),
            Case(FavoritesStatus(linked = true, known = true), "Your favorite songs", "Find a song", "search"),
        )) {
            compose.runOnIdle { shown.value = none.copy(favorites = state, config = server) }
            compose.onNodeWithText(title).assertIsDisplayed()
            compose.onNodeWithText("Play All").assertIsNotEnabled()
            captureIfRequested(rootView, "android-library-favorites-${press.substringBefore(' ')}")
            compose.onNodeWithText(button).performClick()
            assertEquals(listOf(press), taken())
        }
        compose.runOnIdle {
            shown.value = none.copy(favorites = FavoritesStatus(linked = true), config = server.copy(offlineOnly = true))
        }
        compose.onNodeWithText("Your favorite songs").assertDoesNotExist()
        compose.onNodeWithText("No favorite is saved on this device. Go online to see them all.").assertIsDisplayed()
        captureIfRequested(rootView, "android-library-favorites-offline")
    }

    private data class Case(val status: FavoritesStatus, val title: String, val button: String, val press: String)

    @Test
    fun aFailedRefreshKeepsTheSongsAndOffersToTryAgain() {
        showLibrary(favorites.copy(favorites = FavoritesStatus(linked = true, known = true, outdated = true)))
        val song = compose.onNodeWithText("Midnight City").getUnclippedBoundsInRoot()
        compose.onNodeWithText("Couldn’t refresh").assertIsDisplayed()
        compose.onNodeWithText("3 songs").assertDoesNotExist()
        captureIfRequested(rootView, "android-library-favorites-refresh-failed")
        compose.onNodeWithContentDescription("Retry").performClick()
        assertEquals(listOf("sync"), taken())
        compose.runOnIdle { shown.value = favorites }
        assertEquals(song, compose.onNodeWithText("Midnight City").getUnclippedBoundsInRoot())
    }

    @Test
    fun aHeartTakenOffTakesTheSongAndASecondTapSparesTheNext() {
        showLibrary()
        val place = hearts()[0].getUnclippedBoundsInRoot()
        hearts()[0].performClick()
        compose.onNodeWithText("2 songs").assertIsDisplayed()
        assertEquals("the next song took the place", place, hearts()[0].getUnclippedBoundsInRoot())
        hearts()[0].performClick()
        assertEquals(listOf("off t-new"), taken())
        rest()
        hearts()[0].performClick()
        rest()
        hearts()[0].performClick()
        assertEquals(listOf("off t-mid", "off t-old"), taken())
        compose.onNodeWithText("Your favorite songs").assertIsDisplayed()
        compose.onNodeWithText("Play All").assertIsNotEnabled()
    }

    /** The rows that slid can be pressed again. */
    private fun rest() {
        compose.mainClock.advanceTimeBy(600)
        compose.waitForIdle()
    }

    @Test
    fun onlyThePlaceThatSlidUnderTheFingerIsPassedOver() {
        val more = songs + track("t-last", "Teardrop", "Massive Attack")
        showLibrary(favorites.copy(starredTracks = more))
        hearts()[0].performClick()
        compose.onNodeWithText("Instant Crush").performClick()
        assertEquals("the row that slid is not meant", listOf("off t-new"), taken())
        hearts()[1].performClick()
        assertEquals("another place is", listOf("off t-old"), taken())
        compose.onNodeWithText("Teardrop").performClick()
        assertEquals(emptyList<String>(), taken())
        rest()
        compose.onNodeWithText("Teardrop").performClick()
        assertEquals(listOf("t-last of Favorites"), taken())
    }

    private fun theLineKeepsItsButtons(playAll: String, shuffle: String, retry: String) {
        showLibrary()
        val app = RuntimeEnvironment.getApplication()
        val why = app.getString(R.string.library_favorites_refresh_failed)
        val language = app.resources.configuration.locales[0].language
        fun place(name: String) = compose.onNode(
            hasClickAction() and (hasText(name) or hasContentDescription(name)),
        ).assertIsDisplayed().getUnclippedBoundsInRoot()
        for (size in listOf(1f, 1.5f, 2f)) {
            val percent = "${(size * 100).toInt()}"
            compose.runOnIdle {
                scale.floatValue = size
                shown.value = favorites
            }
            val names = listOf(playAll, shuffle)
            fun places() = names.map(::place) + compose.onNodeWithText(songs[0].title).getUnclippedBoundsInRoot()
            val before = places()
            captureIfRequested(rootView, "android-library-line-$language-$percent")
            for (busy in listOf(false, true)) {
                compose.runOnIdle {
                    shown.value = favorites.copy(
                        favorites = FavoritesStatus(linked = true, known = true, outdated = true),
                        isSyncing = busy,
                    )
                }
                assertEquals("$percent percent", before, places())
                val layouts = mutableListOf<TextLayoutResult>()
                compose.onNodeWithText(why).performSemanticsAction(SemanticsActions.GetTextLayoutResult) { it(layouts) }
                assertFalse("$why at $percent percent", layouts.single().hasVisualOverflow)
                val again = place(retry)
                assertEquals("48 high", 48f, (again.bottom - again.top).value, 0.6f)
                assertTrue("$again beside ${before[0]}", again.right <= before[0].left)
                compose.onNode(hasClickAction() and (hasText(retry) or hasContentDescription(retry))).performClick()
                assertEquals(if (busy) emptyList() else listOf("sync"), taken())
            }
            captureIfRequested(rootView, "android-library-line-$language-$percent-failed")
        }
    }

    private fun downloadIconsEndOnTheMargin(width: Int) {
        val playlists = listOf("Road Trip", "Quiet Evenings", "Morning Run").map { name ->
            FfiPlaylist(
                id = name, name = name, comment = null, owner = null, songCount = 3L, durationSecs = 600L,
                coverArtId = null, isSmart = false, kind = "user", slug = null, changedAt = null,
                offlinePriority = false, updatedAt = 1L,
            )
        }
        fun target(place: Int) = FfiPinTarget.Playlist(playlists[place].id)
        showLibrary(
            favorites.copy(
                libraryCategory = LibraryCategory.PLAYLISTS,
                playlists = playlists,
                pinnedTargets = listOf(FfiPinState(target(1), 1L)),
                pinningTargets = mapOf(target(2) to PinDownloadProgress(2, 3)),
            ),
        )
        val picture = picture(rootView)
        val dots = picture.width / width.toFloat()
        for (playlist in playlists) {
            val button = compose.onAllNodes(hasContentDescription(playlist.name, substring = true) and hasClickAction())
                .onLast().assertIsDisplayed().getUnclippedBoundsInRoot()
            val rows = (((button.top.value + 12) * dots).toInt()..((button.bottom.value - 12) * dots).toInt())
            val last = (0 until picture.width).last { x -> rows.any { picture.getPixel(x, it) != picture.getPixel(0, it) } }
            assertEquals(playlist.name, width - 16f, (last + 1) / dots, 1f)
        }
        captureIfRequested(rootView, "android-library-playlists-$width")
    }

    @Test
    fun theDownloadIconsEndWhereThePageEnds() = downloadIconsEndOnTheMargin(390)

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi")
    fun theDownloadIconsEndWhereANarrowPageEnds() = downloadIconsEndOnTheMargin(320)

    @Test
    fun aFailureChangesNoButton() = theLineKeepsItsButtons("Play All", "Shuffle", "Retry")

    @Test
    @Config(sdk = [34], qualifiers = "de-w390dp-h844dp-xhdpi")
    fun aFailureChangesNoButtonInGerman() = theLineKeepsItsButtons("Alle abspielen", "Zufall", "Erneut versuchen")

    @Test
    @Config(sdk = [34], qualifiers = "ru-w320dp-h960dp-xhdpi")
    fun aFailureChangesNoButtonInRussianOnANarrowPhone() =
        theLineKeepsItsButtons("Слушать все", "Перемешать", "Повторить")

    @Test
    @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi")
    fun wordsOfTheButtonsGoWhereTheLineIsNarrow() {
        scale.floatValue = 1.5f
        showLibrary()
        compose.onNodeWithText("3 Titel").assertIsDisplayed()
        for (name in listOf("Alle abspielen", "Zufall")) {
            compose.onNodeWithText(name).assertDoesNotExist()
            compose.onNodeWithContentDescription(name).assertIsDisplayed().assertIsEnabled()
        }
        captureIfRequested(rootView, "android-library-starred-de-large")
    }

    @Test
    fun oneButtonOpensEverySectionAndMarksTheCurrent() {
        showLibrary()
        val names = listOf(
            "Playlists", "Tracks", "Albums", "Artists", "Favorites", "Discovery", "Stats", "Cached",
        )
        compose.onNodeWithText("Favorites").performClick()
        val options = compose.onAllNodes(isSelectable() and hasAnyAncestor(isPopup()))
        options.assertCountEquals(names.size)
        for ((nth, name) in names.withIndex()) options[nth].assertTextEquals(name)
        options[4].assertIsSelected()
        captureIfRequested(rootView, "android-library-sections")
        options[6].performClick()
        assertEquals(listOf("STATS"), taken())
        compose.onAllNodes(isSelectable() and hasAnyAncestor(isPopup())).assertCountEquals(0)
        compose.onNodeWithText("Stats").assertIsDisplayed()
    }

    @Test
    @Config(sdk = [34], qualifiers = "en-w640dp-h320dp-land-xhdpi")
    fun aLowPageOpensTheSectionsAtTheCurrentOne() {
        showLibrary(favorites.copy(libraryCategory = LibraryCategory.OFFLINE))
        compose.onNodeWithText("Library").performClick()
        compose.onNode(isSelected() and hasAnyAncestor(isPopup())).assertIsDisplayed().assertTextEquals("Cached")
    }

    @Test
    fun statisticsStandInOneColumnAndFailWithARetry() {
        val stats = favorites.copy(libraryCategory = LibraryCategory.STATS)
        showLibrary(stats.copy(libraryInsightsFailed = true))
        compose.onNodeWithText("Couldn’t load statistics").assertIsDisplayed()
        compose.onNodeWithText("Retry").performClick()
        val insights = FfiLibraryInsights(
            tracks = 1_444u, albums = 122u, artists = 86u, durationSecs = 371_000u, plays = 9_120u,
            ratedTracks = 361u, averageRating = 3.9, ratingDistribution = listOf(4u, 20u, 97u, 140u, 100u),
            genres = listOf(FfiCounted("Electronic", 410u), FfiCounted("Jazz", 96u)),
            topArtists = listOf(FfiCounted("Avery Lane", 318u)),
            topSongs = listOf(FfiPlayedSong("t-new", "Midnight City", "M83", 41u)),
        )
        compose.runOnIdle { shown.value = stats.copy(libraryInsights = insights) }
        compose.onNodeWithText("1,444").assertExists()
        compose.onNodeWithText("122 albums · 86 artists").assertExists()
        compose.onNodeWithText("4d 7h runtime").assertExists()
        captureIfRequested(rootView, "android-library-stats")
        compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText("Midnight City"))
        captureIfRequested(rootView, "android-library-stats-end")
        compose.onNodeWithText("Midnight City").performScrollTo().performClick()
        assertEquals(listOf("count", "play t-new"), taken())

        // Whether one star deletes, where the ratings are counted.
        for ((state, words, button) in listOf(
            Triple(OneStarUi(enabled = true), "One-star deletion is on", "Manage"),
            Triple(OneStarUi(enabled = false), "One-star deletion is off", "Manage"),
            Triple(OneStarUi(), "Couldn’t check deletion settings", "Retry"),
        )) {
            compose.runOnIdle { shown.value = stats.copy(libraryInsights = insights, oneStar = state) }
            compose.onNode(hasScrollToIndexAction()).performScrollToNode(hasText(words))
            compose.onNodeWithText(words).performScrollTo().assertIsDisplayed()
            compose.onNodeWithText(button).performClick()
        }
        assertEquals(listOf("manage", "manage", "ask again"), taken())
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
