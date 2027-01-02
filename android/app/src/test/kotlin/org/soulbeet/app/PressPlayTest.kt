package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import android.os.Bundle
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.media3.common.MediaItem
import androidx.media3.session.MediaController
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.SessionToken
import androidx.test.core.app.ApplicationProvider
import java.util.concurrent.CopyOnWriteArrayList
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.runBlocking
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.MixSelectionRulesUi
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.VibeFilterUi
import org.soulbeet.app.data.VibePresetUi
import org.soulbeet.app.data.defaultVibePresets
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiAutoBrowseNode
import org.soulbeet.core.FfiAutoNodeKind
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiEndlessTrack
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiShareBatchTrack
import org.soulbeet.core.FfiShareBatchTrackStatus
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
import org.soulbeet.media.AutoBrowseTree
import org.soulbeet.media.AutoCustomActions
import org.soulbeet.media.SoulbeetMediaLibraryService
import org.soulbeet.media.SoulbeetMediaRepository

/** A mix was paused in its second song. The Play buttons of what is in the player go on there. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class PressPlayTest {
    private val queue = listOf("first", "second", "third")
    private val stub = ConnectRemoteControlTest.StubCoreClient(
        (queue + "other" + defaultVibePresets().map { it.id }).associateWith { sampleTrack(it, it, "Artist") },
    )

    private var saved = FfiPersistedPlaybackSession(queue, 1u, 32_000uL, false, "Late Night", 1L)

    /** What the car shows: the name of each list and its songs. */
    private val car = mutableMapOf<String, Pair<String, List<String>>>()

    private fun node(id: String, title: String, kind: FfiAutoNodeKind) =
        FfiAutoBrowseNode(id, title, null, kind, true, false, null, null, false, false, null, null, null)

    /** Its songs never load, so the player stays where it is. */
    private val core = object : CoreClient by stub {
        override suspend fun loadPlaybackSession() = saved
        override suspend fun autoChildrenWithOffline(parentId: String, offlineOnly: Boolean) = when (parentId) {
            AutoBrowseTree.TAB_RADIO -> car.map { (id, list) -> node(id, list.first, FfiAutoNodeKind.RADIO_SEED) }
            else -> car[parentId]?.second.orEmpty().map { node("track:$it", it, FfiAutoNodeKind.TRACK) }
        }
        override suspend fun listPlaylists() = car.filterKeys { it.startsWith("playlist:") }.map { (id, list) ->
            FfiPlaylist(id.removePrefix("playlist:"), list.first, null, null, 2L, 360L, null, false, "rolling", null, null, false, 0L)
        }
        override suspend fun startRadio(seedSongId: String?, seedArtist: String?, limit: UInt) = listOf(
            FfiEndlessTrack("third", "third", "Artist", null, null, null, 180L, 0u, false, false, "", null, null, null, null, 1f),
        )
        override suspend fun resolvePlaybackSourceWithOffline(
            trackId: String,
            profile: FfiAudioQualityProfile,
            offlineOnly: Boolean,
        ): FfiPlaybackSource = awaitCancellation()
    }

    private val mix = SoulbeetApiClient().parseContextualMix(
        JSONObject("""{"slug": "late_night", "title": "Late Night", "track_count": 25, "navidrome_playlist_id": "pl-late_night"}"""),
    )
    private val shared = FfiShareBatchTrack(
        "share", "second", "Artist", "Album", 180u, "second", "al-1", "second", FfiShareBatchTrackStatus.READY,
    )

    private fun waitFor(what: String, done: () -> Boolean) = waitForPlayer(what, stepMs = 100L, mostMs = 60_000L, done = done)

    private fun withPausedMix(api: SoulbeetApiClient = SoulbeetApiClient(), check: (MainViewModel) -> Unit) = withPlayer(api) { vm ->
        vm.updateUiStateForTest { it.copy(playbackOrigin = PlaybackOrigin.Mix("late_night", "pl-late_night"), contextualMixes = listOf(mix)) }
        check(vm)
    }

    private fun withPlayer(api: SoulbeetApiClient, check: (MainViewModel) -> Unit) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val store = ViewModelStore()
        SoulbeetMediaRepository.shared.reset()
        SoulbeetCoreProvider.install(core)
        val service = Robolectric.buildService(SoulbeetMediaLibraryService::class.java).create()
        try {
            val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
            val binder = service.get().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE).setComponent(name))
            shadowOf(app).setComponentNameAndServiceForBindService(name, binder)
            val factory = viewModelFactory { initializer { MainViewModel(app, api) } }
            val vm = ViewModelProvider(store, factory)[MainViewModel::class.java]
            val song = saved.queueTrackIds.getOrNull(saved.currentIndex.toInt())
            waitFor("the saved queue") { !vm.uiState.value.isBooting && vm.uiState.value.playback.currentTrackId == song }
            check(vm)
        } finally {
            store.clear()
            service.destroy()
            SoulbeetCoreProvider.clear()
            SoulbeetMediaRepository.shared.reset()
        }
    }

    @Test
    fun aPausedMixAndItsSongGoOnWhereTheyWereAndPauseAgain() = withPausedMix { vm ->
        val song = sampleTrack("second", "second", "Artist")
        val buttons = linkedMapOf<String, () -> Unit>(
            "the card of the mix" to { vm.pressMix(mix) },
            "its card in Living Mixes" to { vm.playLivingMixDefinition(ContextualMixDefinitionUi("late_night")) },
            "that card when Discover does not have the mix" to {
                vm.updateUiStateForTest { it.copy(contextualMixes = emptyList()) }
                vm.playLivingMixDefinition(ContextualMixDefinitionUi("late_night"))
            },
            "the song in Search" to { vm.pressSearchTrack(song) },
            "the song somebody shared" to { vm.playSharedBatchTrack(shared) },
        )
        for ((what, press) in buttons) {
            for (plays in listOf(true, false)) {
                press()
                waitFor("$what: ${if (plays) "Play" else "Pause"}") { vm.uiState.value.playback.playWhenReady == plays }
                val now = vm.uiState.value
                assertEquals(what, plays, now.playsMix(mix))
                assertEquals(what, plays, now.playsSong("second"))
                assertEquals(what, queue, now.playback.queueTrackIds)
                assertEquals(what, 1, now.playback.currentIndex)
                assertEquals(what, 32_000L, vm.playbackPositionMs.value)
            }
        }
    }

    /** Each mood finds the song of its name, and [asked] keeps what the server was asked for. */
    private fun moodServer(moods: List<VibePresetUi>, asked: MutableList<JSONObject>) = SoulbeetApiClient(
        OkHttpClient.Builder().addInterceptor { chain ->
            val path = chain.request().url.encodedPath
            val answer = Response.Builder().request(chain.request()).protocol(Protocol.HTTP_1_1).message("-")
            val body = when (path) {
                "/api/vibe/capabilities" -> """{"tier": "full_audio", "total_tracks": 2384}"""
                "/api/vibe/preview" -> {
                    val sent = Buffer().also { chain.request().body!!.writeTo(it) }.readUtf8()
                    val request = JSONObject(sent).getJSONObject("req").also { asked += it }
                    val mood = moods.firstOrNull { it.isAskedBy(request) }?.id ?: "page"
                    """{"matching_count": 142, "eligible_total": 2384, "tier": "full_audio",
                        "tracks": [{"song_id": "$mood", "title": "Moth Lantern", "artist": "Hollow Pines", "owned": true}]}"""
                }
                else -> null
            }
            answer.code(if (body == null) 404 else 200).body((body ?: "{}").toResponseBody("application/json".toMediaType())).build()
        }.build(),
    )

    private fun VibePresetUi.isAskedBy(request: JSONObject) =
        SoulbeetApiClient.encodeVibePreviewEnvelope(filter).getJSONObject("req").getJSONObject("filter").toString() ==
            request.getJSONObject("filter").toString()

    @Test
    fun aMoodPlaysByItsOwnFiltersAndLeavesThoseOfThePage() {
        val moods = defaultVibePresets()
        val (calm, sunny) = moods
        val asked = CopyOnWriteArrayList<JSONObject>()
        val jazz = VibeFilterUi(styles = listOf("Jazz"))
        val tuned = ContextualMixDefinitionUi("sunday", customName = "Sunday Slow", selectionRules = MixSelectionRulesUi(vibe = jazz))
        withPausedMix(moodServer(moods, asked)) { vm ->
            try {
                runBlocking { testPreferences().saveSession("https://music.example", StoredAuthKind.BEARER, "token", "") }
                waitFor("signed in") { vm.uiState.value.config.isConfigured }
                fun page() = vm.vibeStudioState.value.run { listOf(filter, selectedPreset, tuningMix, moodPreview) }
                for ((mood, open) in listOf<Pair<VibePresetUi, () -> Unit>>(
                    calm to { vm.applyMoodPreset(sunny) },
                    sunny to { vm.tuneLivingMixInMood(tuned) },
                )) {
                    vm.selectDiscoverStudioMode(DiscoverStudioMode.PLAY_A_MOOD)
                    open()
                    waitFor("the count") {
                        vm.vibeStudioState.value.run { capabilities != null && !moodPreview.pending && moodPreview.asked == filter }
                    }
                    val before = page()
                    asked.clear()
                    vm.quickPlayMoodPreset(mood)
                    waitFor("its song") { vm.uiState.value.playback.queueTrackIds == listOf(mood.id) }
                    waitFor("it plays") { vm.uiState.value.playback.playsSong }
                    assertEquals("the page stays as it is", before, page())
                    assertEquals("only its songs are asked for", listOf(50), asked.map { it.getInt("limit") })
                    assertEquals("its card shows Pause", listOf(mood), moods.filter { vm.uiState.value.holdsMood(it.id) })

                    vm.quickPlayMoodPreset(mood)
                    waitFor("Pause") { !vm.uiState.value.playback.playsSong }
                    assertEquals(before, page())
                    assertEquals("nothing starts anew", 1, asked.size)
                }
            } finally {
                runBlocking { testPreferences().clearTestSession() }
            }
        }
    }

    /** The moods of a listener who is signed in. One of the mixes has the name of the last mood. */
    private fun withMoods(check: (MainViewModel, List<VibePresetUi>, asked: List<JSONObject>) -> Unit) {
        val moods = defaultVibePresets()
        val asked = CopyOnWriteArrayList<JSONObject>()
        try {
            runBlocking { testPreferences().saveSession("https://music.example", StoredAuthKind.BEARER, "token", "") }
            withPlayer(moodServer(moods, asked)) { vm ->
                vm.updateUiStateForTest { it.copy(contextualMixes = listOf(mix, deepCuts)) }
                check(vm, moods, asked)
            }
        } finally {
            runBlocking {
                testPreferences().clearTestSession()
                testPreferences().setLocalePreference(null)
            }
        }
    }

    private val deepCuts = mix.copy(slug = "adventurous", title = "Deep Cuts", navidromePlaylistId = "pl-deep")

    private fun MainViewModel.goTo(song: String, press: MainViewModel.() -> Unit = MainViewModel::skipNext) {
        press()
        waitFor(song) { uiState.value.playback.currentTrackId == song }
    }

    private fun MainViewModel.start(mood: VibePresetUi) {
        quickPlayMoodPreset(mood)
        waitFor(mood.title) { uiState.value.playback.run { queueTrackIds == listOf(mood.id) && currentTrackId == mood.id && playsSong } }
    }

    /** Something else than the app that plays music in it, like the car or the lock screen. */
    private fun outside(act: (MediaController) -> Unit) {
        val app = ApplicationProvider.getApplicationContext<Application>()
        val name = ComponentName(app, SoulbeetMediaLibraryService::class.java)
        val connecting = MediaController.Builder(app, SessionToken(app, name)).buildAsync()
        waitFor("the controller") { connecting.isDone }
        connecting.get().run {
            act(this)
            release()
        }
    }

    private fun MainViewModel.playInTheCar(list: String) {
        outside { controller ->
            controller.setMediaItem(MediaItem.Builder().setMediaId(list).build())
            val (name, songs) = car.getValue(list)
            waitFor(name) { uiState.value.playback.run { queueTrackIds == songs && currentTrackId == songs.first() && sourceLabel == name } }
        }
    }

    @Test
    fun songsThatWereAddedBelongToTheMusicAroundThem() = withMoods { vm, moods, asked ->
        val other = sampleTrack("other", "other", "Artist")
        vm.updateUiStateForTest { it.copy(playbackOrigin = PlaybackOrigin.Mix("late_night", "pl-late_night")) }
        vm.enqueueTrackNext(other)
        waitFor("the added song") { vm.uiState.value.playback.queueTrackIds == listOf("first", "second", "other", "third") }
        vm.goTo("other")
        assertTrue("the mix", vm.uiState.value.holdsMix(mix))
        val tile = QuickResumeItem("al:al-1", "Album", "other", null, false, "album:al-1", songId = "other", index = 0)
        assertTrue("Home still goes on with the added song itself", tile.isCurrent(vm.uiState.value))
        vm.goTo("third")
        assertTrue(vm.uiState.value.holdsMix(mix))

        val deep = moods.last()
        vm.start(deep)
        vm.enqueueTrackNext(other)
        vm.enqueueTrackLast(sampleTrack("second", "second", "Artist"))
        waitFor("the added songs") { vm.uiState.value.playback.queueTrackIds == listOf(deep.id, "other", "second") }
        for ((song, press) in listOf<Pair<String, MainViewModel.() -> Unit>>(
            "other" to MainViewModel::skipNext,
            "second" to MainViewModel::skipNext,
            "other" to MainViewModel::skipPrevious,
            deep.id to MainViewModel::skipPrevious,
        )) {
            vm.goTo(song, press)
            assertTrue("the mood at $song", vm.uiState.value.holdsMood(deep.id))
            assertFalse("the mix of that name at $song", vm.uiState.value.holdsMix(deepCuts))
        }
        vm.quickPlayMoodPreset(deep)
        waitFor("Pause") { !vm.uiState.value.playback.playsSong }
        assertEquals("nothing starts anew", 1, asked.size)
    }

    @Test
    fun otherMusicEndsTheMood() = withMoods { vm, moods, _ ->
        val calm = moods.first()
        vm.start(calm)
        outside { lockScreen ->
            val song = Bundle().apply { putString(AutoBrowseTree.EXTRA_TRACK_ID, calm.id) }
            lockScreen.sendCustomCommand(AutoCustomActions.COMMAND_START_RADIO, song)
            waitFor("the radio") { vm.uiState.value.playback.queueTrackIds == listOf(calm.id, "third") }
        }
        vm.goTo("third")
        assertFalse("a radio", vm.uiState.value.holdsMood(calm.id))

        vm.start(calm)
        vm.enqueueTrackNext(sampleTrack("other", "other", "Artist"))
        waitFor("the added song") { vm.uiState.value.playback.queueTrackIds.size == 2 }
        vm.goTo("other")
        // The song that plays is in the next queue too, which comes before its name.
        car["playlist:road"] = "Road" to listOf("first", "other")
        vm.playInTheCar("playlist:road")
        assertFalse("a playlist in the car", vm.uiState.value.holdsMood(calm.id))
    }

    @Test
    fun aMoodFromTheCarOrFromBeforeIsKnownByItsName() {
        val (_, sunny, focus, deep) = defaultVibePresets()
        saved = saved.copy(sourceLabel = "Инструментальный фокус")
        car["radio:mood:upbeat_sunny"] = "Бодро и солнечно" to listOf("first", "third")
        car["playlist:pl-deep"] = "Редкие находки" to listOf("second", "third")
        runBlocking { testPreferences().setLocalePreference("ru") }
        withMoods { vm, _, asked ->
            vm.updateUiStateForTest { it.copy(contextualMixes = listOf(mix, deepCuts.copy(title = "Редкие находки"))) }
            waitFor("the mood from before") { vm.uiState.value.holdsMood(focus.id) }
            for (plays in listOf(true, false)) {
                vm.quickPlayMoodPreset(focus)
                waitFor(if (plays) "Play" else "Pause") { vm.uiState.value.playback.playWhenReady == plays }
            }
            assertEquals(32_000L, vm.playbackPositionMs.value)
            assertEquals("nothing starts anew", 0, asked.size)

            vm.playInTheCar("radio:mood:upbeat_sunny")
            waitFor("the mood of the car") { vm.uiState.value.holdsMood(sunny.id) }
            vm.playInTheCar("playlist:pl-deep")
            assertTrue("a mix with the name of a mood", vm.uiState.value.holdsMix(deepCuts))
            assertFalse(vm.uiState.value.holdsMood(deep.id))
        }
    }

    private fun withEmptyPlayer(check: (MainViewModel, List<VibePresetUi>) -> Unit) {
        saved = saved.copy(queueTrackIds = emptyList(), currentIndex = 0u)
        car["playlist:pl-deep"] = "Deep Cuts" to listOf("second", "third")
        withMoods { vm, moods, _ -> check(vm, moods) }
    }

    @Test
    fun aMoodInAnEmptyPlayerIsTheOneThatWasPressed() = withEmptyPlayer { vm, moods ->
        val deep = moods.last()
        waitFor("the playlists") { vm.uiState.value.playlists.isNotEmpty() }
        vm.start(deep)
        assertTrue(vm.uiState.value.holdsMood(deep.id))
        assertFalse("the mix of that name", vm.uiState.value.holdsMix(deepCuts))
        // History knows only the name here, so it saves the song as one of that mix.
        val tile = QuickResumeItem("pl:pl-deep", "Deep Cuts", deep.id, null, false, "playlist:pl-deep", isPlaylist = true, songId = deep.id, index = 0)
        assertTrue("its tile on Home", tile.isCurrent(vm.uiState.value))
    }

    @Test
    fun aMixInAnEmptyPlayerIsNotAPlaylistOfItsName() = withEmptyPlayer { vm, _ ->
        val own = FfiPlaylist("pl-own", "Deep Cuts", null, null, 2L, 360L, null, false, "user", null, null, false, 0L)
        vm.updateUiStateForTest { it.copy(playlists = listOf(own)) }
        vm.goTo("second") { pressMix(deepCuts) }
        assertEquals(listOf(own), vm.uiState.value.playlists)
        assertTrue(vm.uiState.value.holdsMix(deepCuts))
    }

    @Test
    fun anAlbumInAnEmptyPlayerIsNotAMixOfItsName() = withEmptyPlayer { vm, _ ->
        vm.goTo("first") { playQueue(queue.map { sampleTrack(it, it, "Artist") }, sourceLabel = "Deep Cuts", isAlbumContext = true) }
        assertFalse("its first song", vm.uiState.value.holdsMix(deepCuts))
        vm.goTo("second")
        assertFalse("its second song", vm.uiState.value.holdsMix(deepCuts))
    }

    @Test
    fun anotherSongStartsItsOwnQueue() = withPausedMix { vm ->
        vm.pressSearchTrack(sampleTrack("other", "other", "Artist"))
        waitFor("the other song") { vm.uiState.value.playback.currentTrackId == "other" }
        assertEquals(listOf("other"), vm.uiState.value.playback.queueTrackIds)
        assertEquals(false, vm.uiState.value.holdsMix(mix))
    }

    @Test
    fun aSongThatPlaysOnAnotherDeviceIsPausedThere() = withPausedMix { vm ->
        val snapshot = remoteSnapshot(listOf("other", "second"), at = 0, pending = false)
        val kitchen = FfiConnectDevice("kitchen", "Kitchen", FfiDevicePlatform.WEB, true, 1L, snapshot)
        vm.onConnectStateUpdated(FfiConnectState(true, listOf(kitchen), "kitchen", mapOf("kitchen" to snapshot)))
        vm.selectRemoteDeviceToControl("kitchen")
        waitFor("the song there") { vm.uiState.value.playsSong("other") }
        assertEquals("nobody knows the mix there", false, vm.uiState.value.holdsMix(mix))
        vm.pressSearchTrack(sampleTrack("other", "other", "Artist"))
        waitFor("the press") { stub.sentCommands.isNotEmpty() }
        assertEquals(listOf("kitchen" to FfiConnectCommand.TogglePlay), stub.sentCommands.toList())
    }
}
