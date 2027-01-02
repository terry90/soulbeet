package org.soulbeet.app.ui

import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assert
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertHeightIsAtLeast
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertWidthIsAtLeast
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollToIndexAction
import androidx.compose.ui.test.hasStateDescription
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithContentDescription
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToIndex
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import org.soulbeet.app.AppUiState
import org.soulbeet.app.CatalogAsk
import org.soulbeet.app.CatalogSearch
import org.soulbeet.app.Clips
import org.soulbeet.app.ConnectRemoteControlTest
import org.soulbeet.app.FakeClipPhone
import org.soulbeet.app.MUSICBRAINZ
import org.soulbeet.app.MUSIC_RESULTS
import org.soulbeet.app.R
import org.soulbeet.app.RemoteAlbumDetailUi
import org.soulbeet.app.RemoteArtistDetailUi
import org.soulbeet.app.TrackAcquireState
import org.soulbeet.app.acquireTrackKey
import org.soulbeet.app.catalogAlbum
import org.soulbeet.app.catalogArtist
import org.soulbeet.app.catalogRows
import org.soulbeet.app.catalogSong
import org.soulbeet.app.clipAnswer
import org.soulbeet.app.data.FolderCheck
import org.soulbeet.app.theme.SoulbeetTheme
import org.soulbeet.app.ui.components.CatalogNoticeActions
import org.soulbeet.app.ui.components.LocalClips
import org.soulbeet.app.ui.screens.CatalogActions
import org.soulbeet.app.ui.screens.RemoteAlbumDetailSheet
import org.soulbeet.app.ui.screens.RemoteArtistDetailSheet
import org.soulbeet.app.ui.screens.SearchScreen
import org.soulbeet.core.FfiClipAnswer
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiClipReport.FAILED
import org.soulbeet.core.FfiClipReport.READY
import org.soulbeet.core.FfiClipReport.SOUNDING
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.core.FfiRemoteArtistDetail
import org.soulbeet.core.FfiSearchResults
import org.soulbeet.corebindings.CoreClient

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [34], qualifiers = "en-w390dp-h844dp-xhdpi")
class ClipButtonTest {
    @get:Rule val compose = createAndroidComposeRule<ComponentActivity>()

    private val time = StandardTestDispatcher()
    private val phone = FakeClipPhone()
    private val asked = mutableListOf<FfiClipAsk>()
    private var answer: FfiClipAnswer? = null
    private val core = object : CoreClient by ConnectRemoteControlTest.StubCoreClient(emptyMap()) {
        override suspend fun findClips(ask: FfiClipAsk): FfiClipAnswer {
            asked += ask
            return checkNotNull(answer)
        }
    }
    private val clips = Clips(
        CoroutineScope(time), { time }, { core }, { phone }, { phone }, { "FR" }, { time.scheduler.currentTime },
    )
    private var offered by mutableStateOf<Clips?>(clips)

    private val songs = listOf("Tidal Memory" to "a", "Rust and Salt" to "b", "Harbor Lights" to null, "Here Already" to "h")
        .map { (title, key) -> catalogSong(title).copy(key = key) }
    private var state by mutableStateOf(
        AppUiState(
            searchQuery = "tidal",
            folder = FolderCheck.READY,
            searchResults = FfiSearchResults(
                query = "tidal", offlineOnly = false, elapsedMs = 4uL,
                localTracks = emptyList(), localAlbums = emptyList(), localArtists = emptyList(),
                onlineTracks = songs, onlineAlbums = listOf(catalogAlbum("Driftwood Codes")),
                onlineArtists = emptyList(), remoteProvider = MUSICBRAINZ, remoteFallbackUsed = false,
            ),
            catalog = CatalogSearch().begin(CatalogAsk("tidal"))
                .answered(catalogRows(tracks = songs, albums = listOf(catalogAlbum("Driftwood Codes")))),
            ownedRemoteTrackIds = mapOf(acquireTrackKey(songs.last()) to "own"),
        ),
    )
    private val opened = mutableListOf<String>()
    private val actions = CatalogActions(
        pressSong = { opened += "slot" }, openSong = { opened += "song" }, openAlbum = { opened += "album" },
    )

    private fun show(view: Long, content: @Composable () -> Unit) {
        clips.show(view)
        compose.runOnUiThread {
            compose.activity.setContent {
                SoulbeetTheme { CompositionLocalProvider(LocalClips provides offered, content = content) }
            }
        }
        compose.waitForIdle()
    }

    private fun showSearch() = show(MUSIC_RESULTS) {
        SearchScreen(
            state = state, artAuthority = "test", bottomContentPadding = PaddingValues(bottom = 56.dp),
            onSubmitQuery = {}, onClearRecents = {}, onSelectFilter = {}, onPlayTrack = {}, onPressTrack = {}, onAddToPlaylist = {},
            onShareTrack = {}, onOpenAlbum = {}, onOpenArtist = {}, onOpenPlaylist = {}, catalog = actions,
            onSearchDeepCatalog = {}, noticeActions = CatalogNoticeActions({}, {}, {}, {}, {}, {}),
        )
    }

    private fun showArtist() = show(3L) {
        val artist = catalogArtist("Static Harbor")
        RemoteArtistDetailSheet(
            RemoteArtistDetailUi(
                artist, FfiRemoteArtistDetail(artist, MUSICBRAINZ, emptyList(), songs, listOf(catalogAlbum("Driftwood Codes")), true),
                isLoading = false, turn = 3L,
            ),
            state, actions, onDismiss = {}, onRetry = {}, onSettings = {},
        )
    }

    private fun showAlbum() = showAlbum(songs)

    private fun showAlbum(songs: List<FfiOnlineTrackMatch>) = show(4L) {
        RemoteAlbumDetailSheet(
            RemoteAlbumDetailUi(catalogAlbum("Driftwood Codes"), tracks = songs, isLoading = false, turn = 4L),
            state, actions, onDismiss = {}, onRetry = {}, onSettings = {},
        )
    }

    private fun pass(ms: Long) {
        time.scheduler.advanceTimeBy(ms)
        time.scheduler.runCurrent()
        compose.mainClock.advanceTimeBy(200)
        compose.waitForIdle()
    }

    private fun found(vararg keys: String, edition: String? = null) {
        answer = clipAnswer(keys.toList(), editions = edition?.let { mapOf("a" to it) }.orEmpty())
        pass(400)
    }

    private fun node(name: String) = compose.onNodeWithContentDescription(name)
    private val play get() = node("Preview Tidal Memory")
    private val stop get() = node("Stop preview of Tidal Memory")
    private fun SemanticsNodeInteraction.box(): Rect = fetchSemanticsNode().boundsInRoot

    private fun row(title: String) = compose.onNodeWithText(title, useUnmergedTree = true).box()

    /** Everything in the row beside the preview. */
    private fun places() = listOf("Tidal Memory", "Rust and Salt", "Here Already").map(::row) +
        listOf("Download and play Tidal Memory", "Download and play Rust and Salt", "Play Here Already").map { node(it).box() }

    private fun words(id: Int, vararg with: String) = compose.activity.getString(id, *with)
    private fun texts() =
        compose.onAllNodes(hasText("", substring = true), useUnmergedTree = true).fetchSemanticsNodes()

    /** Where every text and every button is, with the line under a notice. A text may end elsewhere, but not start there. */
    private fun everything() =
        texts().map { node -> node.boundsInRoot.run { listOf(left, top, bottom) } } +
            compose.onAllNodes(hasClickAction()).fetchSemanticsNodes().map { node -> node.boundsInRoot.run { listOf(left, top, right, bottom) } }

    private fun everyStateStandsStill(picture: String, view: Long, show: () -> Unit) {
        show()
        val before = places()
        val everything = everything()
        val button = play.box()
        play.assertIsNotEnabled().assertWidthIsAtLeast(44.dp).assertHeightIsAtLeast(44.dp)
        compose.saveScreen("clips-$picture-waiting")

        found("a", edition = "Tidal Memory (Deluxe)")
        play.assertIsEnabled().assert(hasStateDescription("Other edition: Tidal Memory (Deluxe)"))
        assertEquals("only a preview that was pressed says it on the screen", 0, notices())
        node("No preview for Rust and Salt").assertIsNotEnabled()
        node("No preview for Harbor Lights").assertIsNotEnabled()
        compose.saveScreen("clips-$picture-ready")
        assertEquals("the library plays it whole", 0, count("Here Already"))
        assertEquals("the song page and the rows ask for songs only", 0, count("Driftwood Codes"))
        assertEquals(listOf(listOf("a", "b")), asked.map { it.keys })

        play.performClick()
        compose.waitForIdle()
        assertEquals("it is Stop at once", button, stop.box())
        assertEquals("and the row says where it is from", 1, notices())
        assertEquals(everything, everything())
        compose.saveScreen("clips-$picture-starting")
        pass(180)
        stop.assertIsEnabled()
        compose.saveScreen("clips-$picture-busy")
        phone.says(1, READY, SOUNDING)
        pass(11_000)
        assertEquals(button, stop.box())
        compose.saveScreen("clips-$picture-playing")
        assertEquals(before, places())
        assertEquals(everything, everything())
        stop.assert(hasStateDescription("Other edition: Tidal Memory (Deluxe)"))
        assertEquals(1, notices())

        stop.performClick()
        pass(0)
        assertEquals(0, notices())
        assertEquals(button, play.box())
        clips.setOffline(true)
        pass(0)
        play.assertIsNotEnabled()
        compose.saveScreen("clips-$picture-offline")
        assertEquals(before, places())
        // Every one of them takes its press, whether it can do something or not.
        play.performClick()
        node("No preview for Rust and Salt").performClick()
        node("No preview for Harbor Lights").performClick()
        assertEquals(emptyList<String>(), opened)
        assertEquals(listOf("start 1", "sound 1", "stop 1"), phone.told)
        assertEquals("$view", 1, clips.ui.value.rows.size)
    }

    /** The rows that say on the screen where the preview is from, each right under a title. */
    private fun notices(): Int {
        val under = texts().map { it.boundsInRoot.run { left to bottom } }
        val notices = compose.onAllNodesWithTag("ClipNotice", useUnmergedTree = true).fetchSemanticsNodes()
        for (notice in notices) assertTrue(notice.boundsInRoot.run { left to top } in under)
        return notices.size
    }

    private fun count(title: String) =
        compose.onAllNodesWithContentDescription("review", substring = true).fetchSemanticsNodes()
            .count { node -> title in node.config.toString() }

    @Test
    fun inTheResultsOfMusic() = everyStateStandsStill("search", MUSIC_RESULTS, ::showSearch)

    @Test
    fun amongTheSongsOfAnArtist() = everyStateStandsStill("artist", 3L, ::showArtist)

    @Test
    fun amongTheSongsOfAnAlbum() = everyStateStandsStill("album", 4L, ::showAlbum)

    /** The same page in three languages, on two phones, with text of one and of two times its size. */
    private fun everywhere(check: (String) -> Unit) {
        for (language in listOf("en", "de", "ru")) for ((width, height) in listOf(320 to 640, 390 to 844)) for (scale in listOf(1, 2)) {
            RuntimeEnvironment.setQualifiers("$language-w${width}dp-h${height}dp-xhdpi")
            RuntimeEnvironment.setFontScale(scale.toFloat())
            check("$language-$width-${scale}x")
        }
    }

    @Test
    fun theNoticeTakesThePlaceOfTheArtistAndMovesNothing() = everywhere { name ->
        val editions = mapOf(
            "exact" to null,
            "other" to "Tidal Memory (20th Anniversary Super Deluxe Edition)",
            // Letters that the font of the app does not have, and that are higher.
            "far" to "潮の記憶（デラックス・エディション） ذاكرة المد ความทรงจำแห่งกระแสน้ำ",
        )
        for ((kind, edition) in editions) {
            clips.forget(MUSIC_RESULTS)
            compose.activityRule.scenario.recreate()
            showSearch()
            found("a", edition = edition)
            val still = everything()
            val notice = edition?.let { words(R.string.clip_other_edition, it) }
            val button = node(words(R.string.clip_play, "Tidal Memory"))
            button.performClick()
            pass(180)
            val attempt = phone.addresses.size
            for (state in listOf("waiting", "playing")) {
                if (state == "playing") {
                    phone.says(attempt, READY, SOUNDING)
                    pass(9_000)
                }
                val at = "$name $kind $state"
                assertEquals(at, still, everything())
                assertEquals(at, if (notice == null) 0 else 1, notices())
                val stop = node(words(R.string.clip_stop, "Tidal Memory"))
                notice?.let { stop.assert(hasStateDescription(it)) }
                assertEquals(at, emptyList<String>(), compose.brokenWords())
                if (kind != "far") compose.saveScreen("notice-$name-$kind-$state")
            }
            node(words(R.string.clip_stop, "Tidal Memory")).performClick()
            pass(0)
            assertEquals("$name $kind", still, everything())
        }
    }

    @Test
    fun theNoticeStandsAlsoWhereTheRowSaysHowItsDownloadGoes() {
        val asked = TrackAcquireState.InFlight(jobId = "job", title = songs[0].title, artist = songs[0].artist, plays = null)
        state = state.copy(trackAcquireStates = mapOf(acquireTrackKey(songs[0]) to asked))
        showSearch()
        found("a", edition = "Tidal Memory (Deluxe)")
        val still = everything()
        play.performClick()
        pass(0)
        assertEquals(1, notices())
        assertEquals(still, everything())
    }

    /** What somebody who cannot see the screen gets to hear of it, one entry for every place that says it. */
    private fun spoken(notice: String) = compose.onAllNodes(hasText(notice, substring = true) or hasStateDescription(notice))
        .fetchSemanticsNodes()

    @Test
    fun aScreenReaderSaysTheOtherEditionOnce() {
        val notice = "Other edition: Tidal Memory (Deluxe)"
        for (show in listOf(::showSearch, ::showArtist, ::showAlbum)) {
            show()
            found("a", edition = "Tidal Memory (Deluxe)")
            assertEquals("before the press", 1, spoken(notice).size)
            play.performClick()
            pass(0)
            assertEquals(1, notices())
            val places = spoken(notice).map { it.config.getOrNull(SemanticsProperties.ContentDescription) }
            assertEquals(listOf(listOf("Stop preview of Tidal Memory")), places)
            stop.performClick()
            pass(0)
        }
    }

    @Test
    fun strangeNamesAndASongThatIsListedTwiceMoveNothing() {
        val listed = listOf(songs[0], songs[0].copy(id = "again", nameKey = "again"), songs[1].copy(artist = ""))
        val rows = catalogRows(tracks = listed)
        state = state.copy(
            searchResults = state.searchResults?.copy(onlineTracks = listed),
            catalog = CatalogSearch().begin(CatalogAsk("tidal")).answered(rows),
        )
        val names = listOf("Driftwood Codes", "W".repeat(200), "Tidal\nMemory\r\n(Live)", "ذاكرة المد (نسخة فاخرة)", "潮の記憶".repeat(50))
        for ((turn, name) in names.withIndex()) {
            clips.forget(MUSIC_RESULTS)
            compose.activityRule.scenario.recreate()
            showSearch()
            answer = clipAnswer(listOf("a", "b"), editions = mapOf("a" to name, "b" to name))
            pass(400)
            val still = everything()
            val notice = "Other edition: " + name.replace(Regex("\\s+"), " ")
            compose.onAllNodesWithContentDescription("Preview Tidal Memory")[1].performClick()
            pass(180)
            assertEquals("both rows are the song that is heard: $name", 2, notices())
            compose.onAllNodes(hasStateDescription(notice)).assertCountEquals(3)
            assertEquals(still, everything())
            node("Preview Rust and Salt").performClick()
            pass(180)
            assertEquals("a row without an artist", 1, notices())
            assertEquals(still, everything())
            compose.saveScreen("notice-strange-$turn")
            phone.says(phone.addresses.size, FAILED)
            pass(0)
            assertEquals("it failed before it was heard", 0, notices())
            assertEquals(still, everything())
        }
    }

    @Test
    fun oneAfterTheOtherOnlyTheOneThatIsHeardSaysWhereItIsFrom() {
        showSearch()
        found("a", "b", edition = "Tidal Memory (Deluxe)")
        play.performClick()
        node("Preview Rust and Salt").performClick()
        pass(0)
        assertEquals(0, notices())
        play.performClick()
        pass(0)
        assertEquals(1, notices())
        node("Stop preview of Tidal Memory").assertIsEnabled()
        node("Preview Rust and Salt").assertIsEnabled()
    }

    @Test
    fun aRowThatWasOutOfSightStillSaysIt() {
        showAlbum(songs + List(40) { catalogSong("Song $it").copy(key = "k$it") })
        found("a", edition = "Tidal Memory (Deluxe)")
        play.performClick()
        phone.says(1, READY, SOUNDING)
        pass(1_000)
        val list = compose.onNode(hasScrollToIndexAction())
        list.performScrollToIndex(30)
        pass(500)
        assertEquals(0, notices())
        list.performScrollToIndex(0)
        pass(500)
        stop.assertIsEnabled()
        assertEquals(1, notices())
    }

    @Test
    fun aDownloadThatArrivesMovesNothingAndEndsThePreview() {
        showSearch()
        found("a")
        play.performClick()
        phone.says(1, READY, SOUNDING)
        val title = row("Tidal Memory")
        state = state.copy(ownedRemoteTrackIds = state.ownedRemoteTrackIds + (acquireTrackKey(songs[0]) to "new"))
        pass(0)
        assertEquals(0, count("Tidal Memory"))
        assertEquals("stop 1", phone.told.last())
        assertEquals(title, row("Tidal Memory"))
    }

    @Test
    fun withoutPreviewsThereIsNoButton() {
        for (show in listOf(::showSearch, ::showArtist, ::showAlbum)) {
            offered = clips
            show()
            val with = places().map { it.top }
            offered = null
            show()
            assertEquals("no row is higher for it", with, places().map { it.top })
            pass(1_000)
            compose.onAllNodesWithContentDescription("review", substring = true).assertCountEquals(0)
        }
    }

    @Test
    fun withReducedMotionNothingTurnsOrGrows() {
        Settings.Global.putFloat(compose.activity.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 0f)
        showSearch()
        found("a")
        play.performClick()
        pass(180)
        compose.saveScreen("clips-still-busy")
        phone.says(1, READY, SOUNDING)
        pass(3_000)
        compose.saveScreen("clips-still-playing")
    }

    /** The words of the button are only spoken, so a language moves nothing of the row. */
    private fun fits(name: String) {
        showSearch()
        found("a", "b")
        val button = node(compose.activity.getString(R.string.clip_play, "Tidal Memory")).box()
        assertEquals(44f * compose.density.density, button.width, 1f)
        val title = row("Tidal Memory")
        assertTrue("$title $button", title.right <= button.left)
        val dots = node(compose.activity.getString(R.string.android_common_more_options_item_cd, "Tidal Memory")).box()
        assertTrue("$dots", dots.right <= RuntimeEnvironment.getApplication().resources.displayMetrics.widthPixels)
        assertEquals(emptyList<String>(), compose.brokenWords())
        compose.saveScreen("clips-320-$name")
    }

    @Test @Config(sdk = [34], qualifiers = "en-w320dp-h640dp-xhdpi")
    fun onTheSmallestPhone() = fits("en")

    @Test @Config(sdk = [34], qualifiers = "de-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun germanWithLargeText() = fits("de-large")

    @Test @Config(sdk = [34], qualifiers = "ru-w320dp-h640dp-xhdpi", fontScale = 2f)
    fun russianWithLargeText() = fits("ru-large")

    @Test @Config(sdk = [34], qualifiers = "en-w1280dp-h800dp-land-xhdpi")
    fun onATablet() {
        showSearch()
        found("a")
        compose.saveScreen("clips-tablet")
    }
}
