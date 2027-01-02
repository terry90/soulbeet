package org.soulbeet.app

import android.app.Application
import android.content.ComponentName
import android.content.Intent
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.ViewModelStore
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.media3.session.MediaLibraryService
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
import org.soulbeet.core.FfiConnectCommand
import org.soulbeet.core.FfiConnectDevice
import org.soulbeet.core.FfiConnectState
import org.soulbeet.core.FfiDevicePlatform
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiShareBatchTrack
import org.soulbeet.core.FfiShareBatchTrackStatus
import org.soulbeet.corebindings.CoreClient
import org.soulbeet.corebindings.SoulbeetCoreProvider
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

    /** Its songs never load, so the player stays where it is. */
    private val core = object : CoreClient by stub {
        override suspend fun loadPlaybackSession() = FfiPersistedPlaybackSession(queue, 1u, 32_000uL, false, "Late Night", 1L)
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

    private fun withPausedMix(api: SoulbeetApiClient = SoulbeetApiClient(), check: (MainViewModel) -> Unit) {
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
            waitFor("the saved queue") { !vm.uiState.value.isBooting && vm.uiState.value.playback.currentTrackId == "second" }
            vm.updateUiStateForTest { it.copy(playbackOrigin = PlaybackOrigin.Mix("late_night", "pl-late_night"), contextualMixes = listOf(mix)) }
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
