package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.os.Bundle
import android.os.Looper
import androidx.glance.GlanceId
import androidx.glance.action.actionParametersOf
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.media3.session.CommandButton
import androidx.media3.session.MediaController
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.SessionError
import androidx.media3.session.SessionResult
import androidx.media3.session.SessionToken
import androidx.test.core.app.ApplicationProvider
import java.time.Duration
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowToast
import org.soulbeet.app.data.AppPreferencesStore
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.widget.SoulbeetWidgetUpdater
import org.soulbeet.app.widget.WidgetContextAction
import org.soulbeet.app.widget.WidgetDropAction
import org.soulbeet.app.widget.WidgetPlaybackSnapshot
import org.soulbeet.app.widget.WidgetSong
import org.soulbeet.core.FfiActiveDiscoveryPlay
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDrainReport
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiOutboxMutation
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiRefusedDecision
import org.soulbeet.core.FfiSyncReport
import org.soulbeet.core.FfiTrack
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.LibrarySecondaryAction
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** The app and the lock screen decide about the same song. The car has the buttons of the lock screen. */
@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class LockScreenDecisionTest {
    private val repository get() = SoulbeetMediaRepository.shared
    private val dispatcher = StandardTestDispatcher()

    @get:Rule
    val models = MainViewModelRule(dispatcher)

    /** Changes the song like the local database does when a decision is written down. */
    private class Core(val stub: ConnectRemoteControlTest.StubCoreClient, vararg songs: FfiTrack) : CoreClient by stub {
        val songs = ConcurrentHashMap(songs.associateBy { it.id })
        val sent = CopyOnWriteArrayList<FfiOutboxMutation>()

        /** Reading a song takes until this is done. The answer is what stood there before. */
        @Volatile
        var slow: CompletableDeferred<Unit>? = null

        /** A refresh of the lists, which has read what waits, stops here until this is done. */
        @Volatile
        var slowRefresh: CompletableDeferred<Unit>? = null

        @Volatile
        var refreshWaits = false

        override suspend fun listOfflineTracks(): List<FfiDownloadOutcome> {
            slowRefresh?.let {
                refreshWaits = true
                it.await()
            }
            return stub.listOfflineTracks()
        }

        override suspend fun getTrack(trackId: String): FfiTrack? = songs[trackId].also { slow?.await() }

        override suspend fun getTracksByIds(ids: List<String>) = ids.mapNotNull { songs[it] }

        override suspend fun listDiscoveryTriage(pendingOnly: Boolean): List<FfiDiscoveryTrack> =
            songs.values.filter { it.isDiscovery }.map {
                FfiDiscoveryTrack(
                    id = "pick-${it.id}", songId = it.id, artist = it.artistName, title = it.title, album = it.albumName,
                    folderPath = null, profileSlug = "fresh_picks", mixSlug = "winter_holiday".takeIf { _ -> it.isSeasonal },
                    status = "pending", createdAt = null,
                    expiresAt = null, reasonJson = null, excludeFromCoreTaste = false, updatedAt = 0L,
                )
            }

        /** The song had begun before, and nobody knew yet if that was a preview. */
        override suspend fun loadPlaybackSession() = FfiPersistedPlaybackSession(
            listOf("song", "next"), 0u, 0uL, false, null, 1L,
            activePlay = FfiActiveDiscoveryPlay("play", "song", null, 1L, "", "", null, null, 0uL, false),
        )

        override suspend fun enqueueMutation(mutation: FfiOutboxMutation): Long {
            sent += mutation
            when (mutation) {
                is FfiOutboxMutation.Keep -> songs.computeIfPresent(mutation.songId) { _, it -> it.copy(isDiscovery = false) }
                is FfiOutboxMutation.Star ->
                    songs.computeIfPresent(mutation.songId) { _, it -> it.copy(isDiscovery = false, starred = true) }
                is FfiOutboxMutation.Unstar -> songs.computeIfPresent(mutation.songId) { _, it -> it.copy(starred = false) }
                is FfiOutboxMutation.Rate ->
                    songs.computeIfPresent(mutation.songId) { _, it -> it.copy(userRating = mutation.rating.toLong()) }
                else -> Unit
            }
            return sent.size.toLong()
        }

        /** The changes were sent. The server will not take what was decided about [refused]. */
        fun answered(refused: String? = null) {
            refused?.let(songs::get)?.let { song ->
                songs[song.id] = song.copy(isDiscovery = true)
                stub.refused = listOf(refusal(song))
            }
            checkNotNull(stub.capturedEventListener).onOutboxDrained(FfiDrainReport(0uL, 1uL, 0uL, null))
        }

        fun synced() = checkNotNull(stub.capturedEventListener)
            .onSyncCompleted(FfiSyncReport(false, 0uL, 0uL, 1uL, 0uL, 1uL, 0uL, emptyList()))
    }

    private companion object {
        fun refusal(song: FfiTrack) =
            FfiRefusedDecision(song.id, "pick-${song.id}", song.title, song.artistName, waitsAgain = true)
    }

    private class Phone(val vm: MainViewModel, val core: Core, val lockScreen: MediaController) {
        val buttons get() = lockScreen.customLayout.map { it.displayName.toString() }
        val song get() = checkNotNull(vm.uiState.value.playingSong)
        fun decide(decision: SongDecision) = vm.decisions.decide(song, decision)
    }

    private fun waitFor(what: String, done: () -> Boolean) =
        waitForPlayer(what, stepMs = 20L, mostMs = 6_000L, pass = ::pass, done = done)

    /** The clock of the phone and the one of the coroutines on Main go on together. */
    private fun pass(ms: Long) {
        shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(ms))
        dispatcher.scheduler.advanceTimeBy(ms)
        dispatcher.scheduler.runCurrent()
    }

    private fun settle() = repeat(20) {
        pass(50L)
        Thread.sleep(4L)
    }

    private fun Phone.press(button: CommandButton): Int {
        val answer = lockScreen.sendCustomCommand(checkNotNull(button.sessionCommand), Bundle.EMPTY)
        waitFor("an answer") { answer.isDone }
        return answer.get().resultCode
    }

    private fun Phone.shows(vararg names: String) {
        waitFor("${names.toList()}, not $buttons") { buttons == names.toList() }
        settle()
        assertEquals("it stays", names.toList(), buttons)
    }

    private fun playing(
        isDiscovery: Boolean,
        secondary: LibrarySecondaryAction = LibrarySecondaryAction.DISLIKE_SKIP,
        slow: CompletableDeferred<Unit>? = null,
        nextIsDiscovery: Boolean = true,
        signedIn: Boolean = false,
        refusedBefore: Boolean = false,
        isSeasonal: Boolean = false,
        check: Phone.() -> Unit,
    ) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val account = AppPreferencesStore(app, { it }, { it })
        runBlocking {
            // Not in the player: the settings come later on a slow machine and would take its place there.
            account.setLibrarySecondaryAction(secondary)
            if (signedIn) account.saveSession("http://127.0.0.1:9", StoredAuthKind.BEARER, "token", "listener")
        }
        val core = Core(
            ConnectRemoteControlTest.StubCoreClient(emptyMap()),
            sampleTrack("song", "Paper Lanterns", "Static Harbor").copy(isDiscovery = isDiscovery, isSeasonal = isSeasonal),
            sampleTrack("next", "Moth Lantern", "Hollow Pines").copy(isDiscovery = nextIsDiscovery),
        )
        core.slow = slow
        if (refusedBefore) core.stub.refused = listOf(refusal(core.songs.getValue("song")))
        val store = ViewModelStore()
        repository.reset()
        SoulbeetApplication.setForegroundForTesting(true)
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        var lockScreen: MediaController? = null
        try {
            val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
            val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
            shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
            val vm = models.own(ViewModelProvider(store, ViewModelProvider.AndroidViewModelFactory(app))[MainViewModel::class.java])
            vm.coreClientProvider = { core }
            val connecting = MediaController.Builder(app, SessionToken(app, name)).buildAsync()
            waitFor("the song") {
                connecting.isDone && !vm.uiState.value.isBooting && vm.uiState.value.playback.currentTrackId == "song"
            }
            lockScreen = connecting.get()
            Phone(vm, core, lockScreen).check()
        } finally {
            slow?.complete(Unit)
            lockScreen?.release()
            store.clear()
            service.destroy()
            SoulbeetCoreProvider.clear()
            repository.reset()
            SoulbeetApplication.setForegroundForTesting(false)
        }
    }

    @Test
    fun aSongKeptInTheAppCanNoLongerBeDroppedOnTheLockScreen() = playing(isDiscovery = true) {
        shows("Keep", "Drop")
        val drop = lockScreen.customLayout[1]
        decide(SongDecision.KEEP)
        shows("Add to favorites", "1★ & Skip")
        assertFalse(
            "the car reads it from the song",
            checkNotNull(lockScreen.currentMediaItem?.mediaMetadata?.extras).getBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY),
        )

        assertNotEquals("a late Drop", SessionResult.RESULT_SUCCESS, press(drop))
        assertEquals(listOf<FfiOutboxMutation>(FfiOutboxMutation.Keep("song", "pick-song", null)), core.sent)
        assertEquals("song", vm.uiState.value.playback.currentTrackId)
    }

    /** It leaves with its season. But it is no song of the library yet, so its play is a preview. */
    @Test
    fun nobodyIsAskedToKeepOrDropASeasonalSong() = playing(isDiscovery = true, isSeasonal = true) {
        shows("Add to favorites and library", "1★ & Skip")
        assertFalse(song.isDiscovery)
        waitFor("a preview") { vm.uiState.value.playback.activePlay?.isPreview == true }

        decide(SongDecision.FAVORITE)
        shows("Remove from favorites", "1★ & Skip")
        assertEquals("song", (core.sent.single() as FfiOutboxMutation.Star).songId)
    }

    @Test
    fun aSeasonalSongIsNotAskedAboutAfterASyncOrARefusalEither() =
        playing(isDiscovery = true, isSeasonal = true, signedIn = true) {
            shows("Add to favorites and library", "1★ & Skip")
            core.synced()
            shows("Add to favorites and library", "1★ & Skip")
            assertTrue(song.isSeasonal && !song.isDiscovery)

            val mix = SoulbeetApiClient().parseContextualMix(JSONObject("""{"slug": "winter_holiday", "kind": "seasonal"}"""))
            vm.updateUiStateForTest {
                it.copy(selectedMixDetail = MixDetailUi(mix, listOf(core.songs.getValue("song")), isLoading = false))
            }
            decide(SongDecision.ADD_TO_LIBRARY)
            waitFor("its place in the library") { !song.isSeasonal && core.sent.singleOrNull() is FfiOutboxMutation.Keep }
            core.synced()
            shows("Add to favorites", "1★ & Skip")
            val inMix = vm.uiState.value.selectedMixDetail?.tracks.orEmpty().map { it.id to it.isDiscovery }
            assertEquals("it stays in its mix", listOf("song" to false), inMix)
            core.answered(refused = "song")
            waitFor("the message") { vm.uiState.value.notice?.isError == true }
            shows("Add to favorites and library", "1★ & Skip")
            assertTrue(song.isSeasonal && !song.isDiscovery)
        }

    @Test
    fun theHeartOnTheLockScreenSaysThatASeasonalSongJoinedTheLibrary() = playing(isDiscovery = true, isSeasonal = true) {
        fun line() = lockScreen.mediaMetadata.artist.toString()
        shows("Add to favorites and library", "1★ & Skip")
        assertEquals("Static Harbor", line())
        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        waitFor("the words, not ${line()}") { line() == "Added to favorites and your library" }
        waitFor("the artist again") { line() == "Static Harbor" }
        waitFor("the app follows") { song.isStarred && !song.isSeasonal }

        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        shows("Add to favorites", "1★ & Skip")
        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        shows("Remove from favorites", "1★ & Skip")
        assertEquals("an ordinary heart says nothing", "Static Harbor", line())
    }

    /** Its mix came from the server, and nothing here says yet that it is a seasonal song. */
    @Test
    fun aSeasonalSongFromItsMixStaysSeasonalBeforeTheSyncKnowsIt() = playing(isDiscovery = false, signedIn = true) {
        shows("Add to favorites", "1★ & Skip")
        repository.updateTrackContext(checkNotNull(repository.playbackState.value.toTrackActionContext()).copy(isSeasonal = true))
        shows("Add to favorites and library", "1★ & Skip")
        core.synced()
        shows("Add to favorites and library", "1★ & Skip")
        assertTrue("the player offers Add to library", song.isSeasonal && !song.isDiscovery)
        decide(SongDecision.ADD_TO_LIBRARY)
        shows("Add to favorites", "1★ & Skip")
        assertFalse(song.isSeasonal)
    }

    @Test
    fun aLockScreenRatingAfterPromotionTargetsTheLibrarySong() =
        playing(isDiscovery = true, signedIn = true, isSeasonal = true) {
            shows("Add to favorites and library", "1★ & Skip")
            waitFor("pending row before promotion") { vm.uiState.value.currentDiscoveryInfo != null }
            core.songs.computeIfPresent("song") { _, it -> it.copy(isDiscovery = false, isSeasonal = false) }
            core.synced()
            waitFor("synced") { vm.uiState.value.currentTrackDetails?.isDiscovery == false && vm.uiState.value.currentDiscoveryInfo == null }
            shows("Add to favorites", "1★ & Skip")
            assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[1]))
            waitFor("the one-star rating") { core.sent.any { it is FfiOutboxMutation.Rate } }
            val rating = core.sent.filterIsInstance<FfiOutboxMutation.Rate>().single()
            assertEquals("song", rating.songId)
            assertEquals(null, rating.discoveryTrackId)
        }

    @Test
    fun promotionWithoutAStoredRowRestoresTheOneStarWarning() = playing(isDiscovery = true, signedIn = true, isSeasonal = true) {
        shows("Add to favorites and library", "1★ & Skip")
        core.stub.oneStarKnown = true
        core.songs.computeIfPresent("song") { _, it -> it.copy(isDiscovery = false, isSeasonal = false, starred = false) }
        core.synced()
        waitFor("synced") { vm.uiState.value.currentTrackDetails?.isDiscovery == false && vm.uiState.value.currentDiscoveryInfo == null }
        shows("Add to favorites", "1★ & Skip")
        val seasonal = song.isSeasonal
        vm.rateTrack("song", 1, vm.uiState.value.effectiveDiscoveryInfo?.id)
        settle()
        assertTrue("seasonal=$seasonal, sent=${core.sent}, undo=${vm.uiState.value.undoNotice}",
            core.sent.isEmpty() && !seasonal && vm.uiState.value.undoNotice != null)
    }

    @Test
    fun aSeasonalPromotionCanArriveBeforeTheLocalTrackIsIndexed() =
        playing(isDiscovery = true, signedIn = true, isSeasonal = true) {
            shows("Add to favorites and library", "1★ & Skip")
            waitFor("pending row before promotion") { vm.uiState.value.currentDiscoveryInfo != null }
            val removed = mutableListOf<String>()
            vm.removeUpcomingTrackFromQueueAction = { removed += it }
            // The mix supplied the playing song and the pending row arrived before the track.
            val track = checkNotNull(core.songs.remove("song"))
            vm.updateUiStateForTest { it.copy(currentTrackDetails = null) }
            core.synced()
            settle()
            core.songs["song"] = track.copy(isDiscovery = false, isSeasonal = false)
            core.synced()
            settle()
            assertTrue("removed=$removed", removed.isEmpty())
            assertFalse(vm.uiState.value.isDecisionOff(song))
            shows("Add to favorites", "1★ & Skip")
        }

    @Test
    fun aSeasonalSongRemovedElsewhereLosesItsActions() = playing(isDiscovery = true, signedIn = true, isSeasonal = true) {
        shows("Add to favorites and library", "1★ & Skip")
        waitFor("pending row before removal") { vm.uiState.value.currentDiscoveryInfo != null }
        // While audio is playing the bridge only cuts upcoming copies.
        val removed = mutableListOf<String>()
        vm.removeUpcomingTrackFromQueueAction = { removed += it }
        core.songs.remove("song")
        core.synced()
        waitFor("synced") { vm.uiState.value.currentDiscoveryInfo == null }
        settle()
        assertEquals(listOf("song"), removed)
        assertEquals("song", song.trackId)
        assertFalse(song.isSeasonal)
        assertTrue(vm.uiState.value.isDecisionOff(song))
        shows()
        decide(SongDecision.FAVORITE)
        settle()
        assertTrue("sent=${core.sent}", core.sent.isEmpty())
    }

    @Test
    fun aRemovedSeasonalSongThatWasPausedMakesWayForTheNextSong() = playing(isDiscovery = true, signedIn = true, isSeasonal = true) {
        shows("Add to favorites and library", "1★ & Skip")
        waitFor("pending row before removal") { vm.uiState.value.currentDiscoveryInfo != null }
        core.songs.remove("song")
        core.synced()
        waitFor("the next song") { vm.uiState.value.playback.currentTrackId == "next" }
        assertFalse(vm.uiState.value.isDecisionOff(song))
    }

    @Test
    fun aSeasonalSongAddedOnAnotherClientIsAnOrdinaryOneAfterTheSync() = playing(isDiscovery = true, signedIn = true, isSeasonal = true) {
        shows("Add to favorites and library", "1★ & Skip")
        waitFor("pending row before sync") { vm.uiState.value.currentDiscoveryInfo != null }
        core.songs.computeIfPresent("song") { _, it -> it.copy(isDiscovery = false, isSeasonal = false) }
        core.synced()
        shows("Add to favorites", "1★ & Skip")
        assertFalse(song.isSeasonal || song.isDiscovery)
    }

    @Test
    fun theHeartOfASeasonalSongInTheWidgetSaysWhatItDid() = playing(isDiscovery = true, isSeasonal = true) {
        shows("Add to favorites and library", "1★ & Skip")
        val app = ApplicationProvider.getApplicationContext<Application>()
        fun press(starred: Boolean) {
            val pressed = CoroutineScope(Dispatchers.Main).launch {
                WidgetContextAction().onAction(
                    app, object : GlanceId {},
                    actionParametersOf(
                        WidgetSong.TRACK_ID to "song", WidgetSong.STARRED to starred, WidgetSong.SEASONAL to song.isSeasonal,
                    ),
                )
            }
            waitFor("the press") { pressed.isCompleted }
        }
        press(starred = false)
        assertEquals("song", (core.sent.single() as FfiOutboxMutation.Star).songId)
        assertEquals("Added to favorites and your library", ShadowToast.getTextOfLatestToast())
        waitFor("the app follows") { song.isStarred && !song.isSeasonal }

        ShadowToast.reset()
        press(starred = true)
        waitFor("the app follows") { !song.isStarred }
        press(starred = false)
        assertEquals(3, core.sent.size)
        assertEquals("an ordinary heart says nothing", 0, ShadowToast.shownToastCount())
    }

    @Test
    fun theHeartOfASongKeptAsAFavoriteTakesItBack() = playing(isDiscovery = true) {
        shows("Keep", "Drop")
        decide(SongDecision.FAVORITE_AND_KEEP)
        shows("Remove from favorites", "1★ & Skip")

        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        shows("Add to favorites", "1★ & Skip")
        assertEquals(
            listOf(FfiOutboxMutation.Star("song", "pick-song"), FfiOutboxMutation.Unstar("song", null)),
            core.sent.map { if (it is FfiOutboxMutation.Unstar) it.copy(discoveryTrackId = null) else it },
        )
        waitFor("the app follows") { !song.isStarred && !song.isDiscovery }
    }

    @Test
    fun theHeartOfTheAppSendsWhatItShowed() = playing(isDiscovery = false) {
        shows("Add to favorites", "1★ & Skip")
        val shown = song
        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        shows("Remove from favorites", "1★ & Skip")

        vm.decisions.decide(shown, SongDecision.FAVORITE)
        settle()
        assertTrue("both presses ask for a favorite: ${core.sent}", core.sent.all { it is FfiOutboxMutation.Star })
        shows("Remove from favorites", "1★ & Skip")
    }

    @Test
    fun aKeepThatIsRefusedLaterCanBeDecidedAgainOnEverySurface() = playing(isDiscovery = true, signedIn = true) {
        shows("Keep", "Drop")
        decide(SongDecision.KEEP)
        core.answered()
        shows("Add to favorites", "1★ & Skip")
        assertNull("it is still on its way", vm.uiState.value.notice)
        vm.rateTrack("song", 4)
        settle()

        core.answered(refused = "song")
        waitFor("one message") { vm.uiState.value.notice?.isError == true }
        assertTrue(vm.uiState.value.notice?.message.orEmpty().contains("Paper Lanterns"))
        shows("Keep", "Drop")
        assertTrue(song.isDiscovery && song.discoveryTrackId == "pick-song")
        assertEquals("the stars came later", 4, vm.uiState.value.playback.userRating)
        core.synced()
        shows("Keep", "Drop")
        assertEquals(setOf("song", "next"), vm.uiState.value.triageDeck.map { it.discovery.songId }.toSet())

        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        shows("Add to favorites", "1★ & Skip")
        waitFor("the app follows") { !song.isDiscovery }
        assertEquals(2, core.sent.count { it is FfiOutboxMutation.Keep })
    }

    @Test
    fun aRefusalFromBeforeTheAppWasClosedIsToldAtTheNextStart() =
        playing(isDiscovery = true, signedIn = true, refusedBefore = true) {
            waitFor("the message") { vm.uiState.value.notice?.message.orEmpty().contains("Paper Lanterns") }
            shows("Keep", "Drop")
            assertEquals(setOf("song", "next"), vm.uiState.value.triageDeck.map { it.discovery.songId }.toSet())
        }

    @Test
    fun aSongKeptOnTheLockScreenCanBeSharedInTheApp() = playing(isDiscovery = true, signedIn = true) {
        shows("Keep", "Drop")
        waitFor("the details") { vm.uiState.value.currentTrackDetails?.isDiscovery == true }
        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        waitFor("the app follows") { !song.isDiscovery }
        vm.openShareTrack(checkNotNull(vm.uiState.value.currentTrackDetails))
        assertNotNull(vm.uiState.value.shareSheet)
        assertEquals(setOf("next"), vm.uiState.value.triageDeck.map { it.discovery.songId }.toSet())
    }

    @Test
    fun aRefreshThatBeganBeforeTheKeepDoesNotTakeItBack() = playing(isDiscovery = true, signedIn = true) {
        shows("Keep", "Drop")
        val slow = CompletableDeferred<Unit>()
        core.slowRefresh = slow
        core.synced()
        waitFor("the refresh") { core.refreshWaits }
        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        waitFor("the heart") { buttons.first() == "Add to favorites" }
        core.slowRefresh = null
        slow.complete(Unit)
        shows("Add to favorites", "1★ & Skip")
        assertFalse(song.isDiscovery)
    }

    @Test
    fun aSecondTapOnKeepIsNoHeart() = playing(isDiscovery = true) {
        shows("Keep", "Drop")
        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
        waitFor("the heart") { buttons.first() == "Add to favorites" }
        assertEquals(SessionError.ERROR_INVALID_STATE, press(lockScreen.customLayout[0]))
        settle()
        assertEquals(listOf<FfiOutboxMutation>(FfiOutboxMutation.Keep("song", "pick-song", null)), core.sent)
        assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[0]))
    }

    @Test
    fun aSecondTapOnSkipStartsNoRadio() =
        playing(isDiscovery = true, secondary = LibrarySecondaryAction.START_RADIO, nextIsDiscovery = false) {
            shows("Keep", "Skip")
            assertEquals(SessionResult.RESULT_SUCCESS, press(lockScreen.customLayout[1]))
            waitFor("Track Radio") { buttons.last() == "Track Radio" }
            assertEquals(SessionError.ERROR_INVALID_STATE, press(lockScreen.customLayout[1]))
        }

    @Test
    fun dropInTheWidgetWaitsUntilItHasStoodThereForAMoment() = playing(isDiscovery = true) {
        shows("Keep", "Drop")
        val own = WidgetPlaybackSnapshot(isSignedIn = true, trackId = "before", offersDrop = true)
        val pick = own.copy(trackId = "song", isPendingDiscovery = true)
        fun pressDrop() {
            val pressed = CoroutineScope(Dispatchers.Main).launch {
                WidgetDropAction().onAction(
                    ApplicationProvider.getApplicationContext(),
                    object : GlanceId {},
                    actionParametersOf(WidgetSong.TRACK_ID to "song"),
                )
            }
            waitFor("the press") { pressed.isCompleted }
        }
        SoulbeetWidgetUpdater.drawn(own)
        SoulbeetWidgetUpdater.drawn(pick)
        pressDrop()
        assertEquals("the heart stood there", emptyList<FfiOutboxMutation>(), core.sent)

        settle()
        SoulbeetWidgetUpdater.drawn(pick.copy(isPlaying = true))
        pressDrop()
        assertEquals(listOf<FfiOutboxMutation>(FfiOutboxMutation.Drop("song", "pick-song", false)), core.sent)
    }

    @Test
    fun anAnswerFromBeforeTheDecisionDoesNotTakeItBack() {
        val slow = CompletableDeferred<Unit>()
        playing(isDiscovery = true, slow = slow) {
            shows("Keep", "Drop")
            decide(SongDecision.KEEP)
            shows("Add to favorites", "1★ & Skip")
            core.slow = null
            slow.complete(Unit)
            shows("Add to favorites", "1★ & Skip")
            assertFalse(song.isDiscovery)
        }
    }
}
