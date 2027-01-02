package org.soulbeet.app

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.ResponseBody.Companion.toResponseBody
import okio.Buffer
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.app.data.AudioAnalysisTierUi
import org.soulbeet.app.data.CalendarWindowUi
import org.soulbeet.app.data.ContextualMixDefinitionUi
import org.soulbeet.app.data.DiscoverStudioMode
import org.soulbeet.app.data.HourWindowUi
import org.soulbeet.app.data.MixSelectionRulesUi
import org.soulbeet.app.data.MoodStage
import org.soulbeet.app.data.MoodStart
import org.soulbeet.app.data.NoAnswer
import org.soulbeet.app.data.NotSaved
import org.soulbeet.app.data.PersistedAppConfig
import org.soulbeet.app.data.SaveVibeMixRequestUi
import org.soulbeet.app.data.SimilarLibraryTrackUi
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.StartingMood
import org.soulbeet.app.data.StoredAuthKind
import org.soulbeet.app.data.TrackSoundProfileUi
import org.soulbeet.app.data.TrackSoundSeedUi
import org.soulbeet.app.data.UpsertContextualMixRequestUi
import org.soulbeet.app.data.VibeCapabilitiesUi
import org.soulbeet.app.data.VibeFeelUi
import org.soulbeet.app.data.VibeFilterUi
import org.soulbeet.app.data.VibePresetUi
import org.soulbeet.app.data.VibeRotationUi
import org.soulbeet.app.data.VibeStudioController
import org.soulbeet.app.data.VibeStudioUiState
import org.soulbeet.app.data.WeatherConditionUi
import org.soulbeet.app.data.defaultVibePresets
import org.soulbeet.app.data.sanitizeMatchReason
import java.io.File
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger

@OptIn(ExperimentalCoroutinesApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class VibeStudioControllerTest {

    private data class RecordedCall(
        val method: String,
        val path: String,
        val query: String?,
        val body: String,
    )

    private fun testConfig(offlineOnly: Boolean = false): PersistedAppConfig = PersistedAppConfig(
        serverUrl = "https://soulbeet.example.com",
        authKind = StoredAuthKind.BEARER,
        authToken = "test-token",
        offlineOnly = offlineOnly,
    )

    private fun fakeApiClient(
        recorded: MutableList<RecordedCall>,
        ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
        handler: (RecordedCall) -> Pair<Int, String>,
    ): SoulbeetApiClient {
        val okHttp = OkHttpClient.Builder()
            .addInterceptor { chain ->
                val req: Request = chain.request()
                val buf = Buffer()
                req.body?.writeTo(buf)
                val call = RecordedCall(
                    method = req.method,
                    path = req.url.encodedPath,
                    query = req.url.query,
                    body = buf.readUtf8(),
                )
                recorded.add(call)
                val (code, json) = handler(call)
                Response.Builder()
                    .request(req)
                    .protocol(Protocol.HTTP_1_1)
                    .code(code)
                    .message(if (code in 200..299) "OK" else "ERR")
                    .body(json.toResponseBody("application/json; charset=utf-8".toMediaType()))
                    .build()
            }
            .build()
        return SoulbeetApiClient(httpClient = okHttp, ioDispatcher = ioDispatcher)
    }

    @Test
    fun capabilitiesAndPreviewWireContractsMatchRustSerde() = runBlocking {
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val client = fakeApiClient(calls) { call ->
            when (call.path) {
                "/api/vibe/capabilities" -> 200 to """
                    {
                      "tier": "full_audio",
                      "analyzed_tracks": 120,
                      "full_profile_tracks": 95,
                      "total_tracks": 150,
                      "indexing_active": false,
                      "available_styles": [
                        {"label": "Dream Pop", "track_count": 32},
                        {"label": "Cool Jazz", "track_count": 18}
                      ],
                      "available_decades": [
                        {"decade": 1990, "label": "1990s", "start_year": 1990, "end_year": 1999, "track_count": 44}
                      ],
                      "presets": [
                        {
                          "id": "late_night_calm",
                          "title": "Late Night Calm",
                          "subtitle": "Soft tracks for quiet hours",
                          "filter": {
                            "energy_max": 45,
                            "bpm_max": 105,
                            "feels": ["chill", "late_night"],
                            "rotation": "all_library"
                          }
                        }
                      ]
                    }
                """.trimIndent()

                "/api/vibe/preview" -> 200 to """
                    {
                      "matching_count": 27,
                      "eligible_total": 150,
                      "tier": "full_audio",
                      "summary": "27 songs match",
                      "summary_tags": ["Calm energy (20-50%)", "80-110 BPM", "Chill", "1990s", "Favorites"],
                      "generated_title": "Chill Dream Pop 1990s Mix",
                      "tracks": [
                        {
                          "song_id": "s-1",
                          "artist": "Cocteau Twins",
                          "title": "Cherry-Coloured Funk",
                          "album": "Heaven or Las Vegas",
                          "duration_s": 192,
                          "owned": true,
                          "rating": 5,
                          "starred": true
                        }
                      ]
                    }
                """.trimIndent()

                else -> 404 to "{}"
            }
        }

        val caps = client.fetchVibeCapabilities(testConfig()).getOrThrow()
        assertEquals(AudioAnalysisTierUi.FULL_AUDIO, caps.tier)
        assertEquals(120L, caps.analyzedTracks)
        assertEquals(95L, caps.fullProfileTracks)
        assertEquals(2, caps.availableStyles.size)
        assertEquals("Dream Pop", caps.availableStyles[0].label)
        assertEquals(1990, caps.availableDecades[0].startYear)
        assertEquals(1999, caps.availableDecades[0].endYear)
        assertEquals(listOf(VibeFeelUi.CHILL, VibeFeelUi.LATE_NIGHT), caps.presets[0].filter.feels)

        val filter = VibeFilterUi(
            energyMin = 20,
            energyMax = 50,
            bpmMin = 80,
            bpmMax = 110,
            feels = listOf(VibeFeelUi.CHILL),
            styles = listOf("Dream Pop"),
            yearRange = 1990 to 1999,
            rotation = VibeRotationUi.FAVORITES_ONLY,
        )
        val preview = client.previewVibeMix(testConfig(), filter, limit = 50, shuffleSeed = 77L).getOrThrow()
        assertEquals(27, preview.matchingCount)
        assertEquals(150, preview.eligibleTotal)
        assertEquals("Chill Dream Pop 1990s Mix", preview.generatedTitle)
        assertEquals(1, preview.tracks.size)
        assertEquals("s-1", preview.tracks[0].songId)

        val previewCall = calls.last()
        assertEquals("POST", previewCall.method)
        assertEquals("/api/vibe/preview", previewCall.path)
        val env = JSONObject(previewCall.body)
        assertTrue("POST /api/vibe/preview must wrap body under 'req'", env.has("req"))
        val reqObj = env.getJSONObject("req")
        assertEquals(50, reqObj.getInt("limit"))
        assertEquals(77L, reqObj.getLong("shuffle_seed"))
        val filterObj = reqObj.getJSONObject("filter")
        assertEquals(20, filterObj.getInt("energy_min"))
        assertEquals(50, filterObj.getInt("energy_max"))
        assertEquals(80, filterObj.getInt("bpm_min"))
        assertEquals(110, filterObj.getInt("bpm_max"))
        assertEquals("favorites_only", filterObj.getString("rotation"))
        assertEquals(1990, filterObj.getJSONArray("year_range").getInt(0))
        assertEquals(1999, filterObj.getJSONArray("year_range").getInt(1))
    }

    @Test
    fun saveMixAndLivingMixesCrudWireContractsMatchDioxus07() = runBlocking {
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val sampleDefJson = """
            {
              "slug": "late_night_vinyl",
              "owner_user_id": "u-1",
              "kind": "moment",
              "i18n_key": "mix.custom.late_night_vinyl",
              "custom_name": "Late Night Vinyl",
              "custom_description": "Warm after-hours cuts",
              "built_in": false,
              "enabled": true,
              "theme_tags": [],
              "international_queries": [],
              "hour_window": {"start_hour": 22, "end_hour": 4},
              "days_of_week": [5, 6],
              "weather_conditions": ["rainy"],
              "always_surfaced": false,
              "countries": [],
              "owned_ratio": 1.0,
              "exclude_from_core_taste": false,
              "offline_priority": false,
              "target_tracks": 25,
              "sync_to_navidrome": false,
              "selection_rules": {
                "year_range": [1990, 1999],
                "strict_match": true,
                "sort_order": "rating_then_plays",
                "accent": "accent",
                "vibe": {
                  "energy_max": 45,
                  "feels": ["chill", "late_night"],
                  "rotation": "all_library"
                }
              }
            }
        """.trimIndent()

        val client = fakeApiClient(calls) { call ->
            when (call.path) {
                "/api/vibe/save-mix" -> 200 to sampleDefJson
                "/api/discovery/mix-definitions" -> if (call.method == "GET") 200 to "[$sampleDefJson]" else 200 to sampleDefJson
                "/api/discovery/mix-definitions/enabled" -> 200 to sampleDefJson.replace("\"enabled\": true", "\"enabled\": false")
                "/api/discovery/mix-definitions/delete" -> 200 to "null"
                else -> 404 to "{}"
            }
        }

        val saved = client.saveVibeAsLivingMix(
            testConfig(),
            SaveVibeMixRequestUi(
                title = "Late Night Vinyl",
                subtitle = "Warm after-hours cuts",
                filter = VibeFilterUi(energyMax = 45, feels = listOf(VibeFeelUi.CHILL, VibeFeelUi.LATE_NIGHT)),
                hourWindow = HourWindowUi(22, 4),
                daysOfWeek = listOf(5, 6),
                weatherConditions = listOf(WeatherConditionUi.RAINY),
                accent = "accent",
            ),
        ).getOrThrow()

        assertEquals("late_night_vinyl", saved.slug)
        assertEquals("Late Night Vinyl", saved.displayTitle)
        assertEquals(HourWindowUi(22, 4), saved.hourWindow)
        assertEquals(listOf(5, 6), saved.daysOfWeek)
        assertEquals(listOf(WeatherConditionUi.RAINY), saved.weatherConditions)
        assertEquals(45, saved.selectionRules?.vibe?.energyMax)

        val saveEnv = JSONObject(calls.first { it.path == "/api/vibe/save-mix" }.body)
        assertTrue(saveEnv.has("req"))
        assertEquals("Late Night Vinyl", saveEnv.getJSONObject("req").getString("title"))

        val listed = client.listContextualMixDefinitions(testConfig()).getOrThrow()
        assertEquals(1, listed.size)
        assertEquals("late_night_vinyl", listed[0].slug)

        val upserted = client.upsertContextualMixDefinition(
            testConfig(),
            UpsertContextualMixRequestUi(slug = "late_night_vinyl", customName = "Late Night Vinyl"),
        ).getOrThrow()
        assertEquals("late_night_vinyl", upserted.slug)
        val upsertEnv = JSONObject(calls.last { it.path == "/api/discovery/mix-definitions" && it.method == "POST" }.body)
        assertTrue(upsertEnv.has("req"))

        val toggled = client.setContextualMixEnabled(testConfig(), "late_night_vinyl", false).getOrThrow()
        assertFalse(toggled.enabled)
        val toggleEnv = JSONObject(calls.first { it.path == "/api/discovery/mix-definitions/enabled" }.body)
        assertTrue(toggleEnv.has("req"))
        assertFalse(toggleEnv.getJSONObject("req").getBoolean("enabled"))

        client.deleteContextualMixDefinition(testConfig(), "late_night_vinyl").getOrThrow()
        val deleteObj = JSONObject(calls.first { it.path == "/api/discovery/mix-definitions/delete" }.body)
        assertFalse("Delete endpoint takes flat slug without 'req' wrapper", deleteObj.has("req"))
        assertEquals("late_night_vinyl", deleteObj.getString("slug"))
    }

    @Test
    fun trackSoundProfileAndYourSoundPortraitParseCleanlyAndSanitizeLabels() = runBlocking {
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val client = fakeApiClient(calls) { call ->
            when {
                call.path.startsWith("/api/vibe/track-profile/") -> 200 to """
                    {
                      "song_id": "song-99",
                      "tier": "full_audio",
                      "has_audio_profile": true,
                      "energy_level": 3,
                      "energy_label": "Warm",
                      "pace_bpm": 104,
                      "pace_label": "Steady",
                      "musical_key": "A minor",
                      "character_tags": ["Warm", "Acoustic", "Late-night calm"],
                      "styles": ["Dream Pop", "Ambient"],
                      "similar_tracks": [
                        {
                          "song_id": "song-100",
                          "title": "Teardrop",
                          "artist": "Massive Attack",
                          "album": "Mezzanine",
                          "cover_art_id": "art-100",
                          "duration_s": 330,
                          "rating": 5,
                          "starred": true,
                          "match_reason": "Close match"
                        }
                      ]
                    }
                """.trimIndent()

                call.path == "/api/vibe/your-sound" -> 200 to """
                    {
                      "tier": "basic_audio",
                      "total_tracks": 842,
                      "total_plays": 4120,
                      "played_tracks": 612,
                      "favorites_count": 94,
                      "explored_pct": 73,
                      "listening_style": {
                        "exploration_balance": 38,
                        "comfort_pct": 62,
                        "label": "Thoughtful Explorer",
                        "editorial_summary": "You return to favorite albums while pulling in fresh picks."
                      },
                      "rhythm_stats": [
                        {"label": "Songs in Library", "value": "842"},
                        {"label": "Total Plays", "value": "4,120"}
                      ],
                      "rising_artists": [
                        {
                          "name": "Khruangbin",
                          "recent_plays": 19,
                          "total_plays": 34,
                          "badge": "Climbing fast",
                          "cover_art_id": "art-k"
                        }
                      ],
                      "favorite_eras": [
                        {"decade": 1990, "label": "1990s", "start_year": 1990, "end_year": 1999, "track_count": 210, "share_pct": 34}
                      ],
                      "signature_sounds": [
                        {"label": "Dream Pop", "track_count": 140, "share_pct": 22}
                      ],
                      "sound_feel_summary": "Mostly warm, steady sessions around 108 BPM."
                    }
                """.trimIndent()

                else -> 404 to "{}"
            }
        }

        val profile = client.fetchTrackSoundProfile(testConfig(), "song-99", limit = 8).getOrThrow()
        assertEquals("song-99", profile.songId)
        assertEquals(3, profile.energyLevel)
        assertEquals("Warm", profile.energyLabel)
        assertEquals(104, profile.paceBpm)
        assertEquals("A minor", profile.musicalKey)
        assertEquals(listOf("Warm", "Acoustic", "Late-night calm"), profile.characterTags)
        assertEquals(1, profile.similarTracks.size)
        assertEquals("Close match", profile.similarTracks[0].matchReason)
        assertEquals("limit=8", calls.first { it.path == "/api/vibe/track-profile/song-99" }.query)

        val portrait = client.fetchYourSoundPortrait(testConfig()).getOrThrow()
        assertEquals(AudioAnalysisTierUi.BASIC_AUDIO, portrait.tier)
        assertEquals(62, portrait.listeningStyle.comfortPct)
        assertEquals(38, portrait.listeningStyle.explorationBalance)
        assertEquals("Khruangbin", portrait.risingArtists[0].name)
        assertEquals("1990s", portrait.favoriteEras[0].label)
        assertEquals("Dream Pop", portrait.signatureSounds[0].label)

        // Verify jargon sanitizer protects against any legacy offline/server labels.
        assertEquals("Close match", sanitizeMatchReason("Sonic match"))
        assertEquals("Similar feel", sanitizeMatchReason("Similar sonic texture"))
        assertEquals("Shared mood & pace", sanitizeMatchReason("Shared mood & pace"))
    }

    @Test
    fun debouncedPreviewCancelsRapidTicksAndRejectsStaleResponses() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = TestScope(dispatcher)
        val requestCount = AtomicInteger(0)
        val firstStarted = CompletableDeferred<Unit>()
        val secondFinished = CompletableDeferred<Unit>()
        val firstGate = CompletableDeferred<Unit>()
        val calls = CopyOnWriteArrayList<RecordedCall>()

        val client = fakeApiClient(calls, ioDispatcher = Dispatchers.IO) { _ ->
            val n = requestCount.incrementAndGet()
            if (n == 1) {
                firstStarted.complete(Unit)
                runBlocking { firstGate.await() }
                200 to """{"matching_count": 999, "eligible_total": 1000, "tier": "full_audio", "summary": "999 match", "generated_title": "Stale", "tracks": []}"""
            } else {
                val res = 200 to """{"matching_count": 14, "eligible_total": 1000, "tier": "full_audio", "summary": "14 match", "generated_title": "Fresh", "tracks": []}"""
                secondFinished.complete(Unit)
                res
            }
        }

        val controller = VibeStudioController(
            apiClient = client,
            scope = controllerScope,
            previewDebounceMs = 140L,
        )

        val cfg = testConfig()
        // Trigger an immediate request #1 (which stalls on firstGate on Dispatchers.IO).
        controller.updateFilter(VibeFilterUi(energyMax = 80), cfg, immediate = true)
        controllerScope.runCurrent()
        firstStarted.await()

        // Rapid slider drags within 140ms debounce window should coalesce into only ONE second request.
        controller.updateFilter(VibeFilterUi(energyMax = 60), cfg)
        controllerScope.advanceTimeBy(50L)
        controller.updateFilter(VibeFilterUi(energyMax = 45), cfg)
        controllerScope.advanceTimeBy(50L)
        controller.updateFilter(VibeFilterUi(energyMax = 35), cfg)
        controllerScope.advanceTimeBy(150L)
        controllerScope.runCurrent()
        secondFinished.await()

        // Give controllerScope time to receive the Dispatchers.IO result.
        repeat(20) {
            controllerScope.advanceUntilIdle()
            if (controller.state.value.moodPreview.response?.matchingCount == 14) return@repeat
            Thread.sleep(10L)
        }

        // Release stale request #1 after request #2 already finished.
        firstGate.complete(Unit)
        repeat(10) {
            controllerScope.advanceUntilIdle()
            Thread.sleep(10L)
        }

        assertEquals(2, requestCount.get())
        assertEquals(14, controller.state.value.moodPreview.response?.matchingCount)
        assertEquals("Fresh", controller.state.value.moodPreview.response?.generatedTitle)
    }

    private val oneSong = """{"song_id": "s1", "title": "Moth Lantern", "artist": "Hollow Pines", "album": "Night Garden", "duration_s": 252, "owned": true}"""

    private fun moodReply(count: Int, title: String = "Mix"): Pair<Int, String> = 200 to
        """{"matching_count": $count, "eligible_total": 2384, "tier": "full_audio", "summary": "", "generated_title": "$title", "tracks": [${if (count > 0) oneSong else ""}]}"""

    private val fullCapabilities = 200 to
        """{"tier": "full_audio", "analyzed_tracks": 120, "full_profile_tracks": 95, "total_tracks": 150, "indexing_active": false, "available_styles": [{"label": "Dream Pop", "track_count": 18}], "available_decades": [], "presets": []}"""

    private val listsOfAnEmptyLibrary = 200 to
        """{"tier": "library_only", "analyzed_tracks": 0, "full_profile_tracks": 0, "total_tracks": 0, "indexing_active": false, "available_styles": [], "available_decades": [], "presets": []}"""

    /** Answers at once, by the filters it is asked for. */
    private fun TestScope.moodController(
        calls: MutableList<RecordedCall>,
        lists: () -> Pair<Int, String> = { fullCapabilities },
        preview: (JSONObject) -> Pair<Int, String>,
    ): VibeStudioController {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val client = fakeApiClient(calls, dispatcher) { call ->
            if (call.path == "/api/vibe/capabilities") lists()
            else preview(JSONObject(call.body).getJSONObject("req"))
        }
        return VibeStudioController(client, CoroutineScope(dispatcher), previewDebounceMs = 140L)
    }

    private fun VibeStudioController.stage(trouble: NoAnswer? = null) = state.value.moodStage(trouble)

    private fun List<RecordedCall>.starts() = count { it.body.contains("\"limit\":50") }

    @Test
    fun moodCountIsOnlyShownForTheFiltersOnScreen() = runTest {
        val controller = moodController(CopyOnWriteArrayList()) { req ->
            val feels = req.getJSONObject("filter").optJSONArray("feels")?.length() ?: 0
            moodReply(if (feels > 0) 37 else 142)
        }
        val cfg = testConfig()
        assertEquals(MoodStage.Checking, controller.stage())
        controller.selectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD, cfg)
        advanceUntilIdle()
        assertEquals(MoodStage.Match(142, 2384), controller.stage())

        controller.updateFilter(VibeFilterUi(feels = listOf(VibeFeelUi.WARM)), cfg)
        assertEquals(MoodStage.Updating(142), controller.stage())
        advanceTimeBy(100L)
        assertEquals(MoodStage.Updating(142), controller.stage())
        advanceUntilIdle()
        assertEquals(MoodStage.Match(37, 2384), controller.stage())
    }

    @Test
    fun failedMoodPreviewKeepsTheFiltersAndLeavesNothingToPlay() = runTest {
        var busy = true
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val controller = moodController(calls) { if (busy) 503 to "busy" else moodReply(142) }
        val cfg = testConfig()
        controller.selectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD, cfg)
        advanceUntilIdle()
        assertEquals(MoodStage.FirstFailed(NoAnswer.FAILED), controller.stage())

        busy = false
        controller.retryMood(cfg)
        assertEquals(MoodStage.Checking, controller.stage())
        advanceUntilIdle()
        assertEquals(MoodStage.Match(142, 2384), controller.stage())

        busy = true
        val warm = VibeFilterUi(feels = listOf(VibeFeelUi.WARM))
        controller.updateFilter(warm, cfg)
        advanceUntilIdle()
        assertEquals(MoodStage.Stale(142, NoAnswer.FAILED), controller.stage())
        assertEquals(warm, controller.state.value.filter)
        assertEquals(MoodStart.Ignored, controller.startMood(cfg))
        assertEquals(0, calls.starts())
    }

    @Test
    fun goingOfflineDropsTheReplyOnItsWayAndAnotherServerStartsAnew() = runTest {
        val controller = moodController(CopyOnWriteArrayList()) { req ->
            moodReply(if (req.getJSONObject("filter").has("energy_max")) 37 else 142)
        }
        val cfg = testConfig()
        controller.selectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD, cfg)
        advanceUntilIdle()
        controller.updateFilter(VibeFilterUi(energyMax = 45), cfg)
        controller.onConnectionChanged(testConfig(offlineOnly = true))
        advanceUntilIdle()
        assertEquals(MoodStage.Stale(142, NoAnswer.OFFLINE_ONLY), controller.stage(NoAnswer.OFFLINE_ONLY))
        assertEquals(MoodStart.Ignored, controller.startMood(testConfig(offlineOnly = true)))

        controller.onConnectionChanged(cfg)
        assertEquals(MoodStage.Updating(142), controller.stage())
        advanceUntilIdle()
        assertEquals(MoodStage.Match(37, 2384), controller.stage())

        controller.onConnectionChanged(cfg.copy(serverUrl = "https://other.example.com"))
        assertEquals(MoodStage.Checking, controller.stage())
    }

    @Test
    fun goingOnlineLoadsTheOpenPartOfDiscoverOnce() = runTest {
        for ((mode, path) in listOf(
            DiscoverStudioMode.YOUR_SOUND to "/api/vibe/your-sound",
            DiscoverStudioMode.LIVING_MIXES to "/api/discovery/mix-definitions",
        )) {
            val calls = CopyOnWriteArrayList<RecordedCall>()
            val dispatcher = StandardTestDispatcher(testScheduler)
            val client = fakeApiClient(calls, dispatcher) { 200 to "[]" }
            val controller = VibeStudioController(client, CoroutineScope(dispatcher))
            val offline = testConfig(offlineOnly = true)
            controller.onConnectionChanged(offline)
            controller.selectDiscoverMode(mode, offline)
            advanceUntilIdle()
            assertEquals(emptyList<String>(), calls.map { it.path })

            // The settings are written more than once while the connection stays the same.
            repeat(2) { controller.onConnectionChanged(testConfig()) }
            advanceUntilIdle()
            assertEquals(listOf(path), calls.map { it.path })
        }
    }

    @Test
    fun aMixStartsOnceAndOnlyWhileItIsStillWanted() = runTest {
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val controller = moodController(calls) { req ->
            moodReply(142, if (req.getJSONObject("filter").has("energy_max")) "Calm" else "Everything")
        }
        val cfg = testConfig()
        controller.selectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD, cfg)
        assertEquals(MoodStart.Ignored, controller.startMood(cfg))
        advanceUntilIdle()

        fun press(preset: VibePresetUi? = null, wanted: () -> Boolean = { true }) =
            async(start = CoroutineStart.UNDISPATCHED) { controller.startMood(cfg, preset, wanted) }
        val first = press()
        assertEquals(StartingMood(VibeFilterUi()), controller.state.value.startingMood)
        val second = press()
        advanceUntilIdle()
        assertTrue(first.await() is MoodStart.Play)
        assertEquals(MoodStart.Ignored, second.await())
        assertEquals(1, calls.starts())
        assertNull(controller.state.value.startingMood)

        val calm = VibePresetUi("late_night_calm", "Late Night Calm", "", VibeFilterUi(energyMax = 45))
        val sunny = VibePresetUi("upbeat_sunny", "Upbeat & Sunny", "", VibeFilterUi(energyMin = 60))
        val older = press(calm)
        assertEquals("late_night_calm", controller.state.value.startingMood?.card)
        val newer = press(sunny)
        advanceUntilIdle()
        assertEquals(MoodStart.Ignored, older.await())
        assertEquals("Upbeat & Sunny", (newer.await() as MoodStart.Play).title)

        val overtaken = press(wanted = { false })
        advanceUntilIdle()
        assertEquals(MoodStart.Ignored, overtaken.await())
    }

    @Test
    fun playMixTakesOverFromAMoodWithOtherFilters() = runTest {
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val controller = moodController(calls) { moodReply(142) }
        val cfg = testConfig()
        controller.selectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD, cfg)
        advanceUntilIdle()
        val calm = VibePresetUi("late_night_calm", "Late Night Calm", "", VibeFilterUi(energyMax = 45))
        val sunny = VibeFilterUi(energyMin = 60)
        fun press(preset: VibePresetUi? = null) =
            async(start = CoroutineStart.UNDISPATCHED) { controller.startMood(cfg, preset) }

        // Another mood was chosen and counted before the songs of the first one came.
        controller.updateFilter(sunny, cfg, immediate = true)
        advanceUntilIdle()
        val mood = press(calm)
        assertEquals(StartingMood(calm.filter, "late_night_calm"), controller.state.value.startingMood)
        val mix = press()
        assertEquals(StartingMood(sunny), controller.state.value.startingMood)
        // The same mix is on its way already.
        assertEquals(MoodStart.Ignored, press().await())
        advanceUntilIdle()
        assertEquals(MoodStart.Ignored, mood.await())
        assertTrue(mix.await() is MoodStart.Play)
        assertEquals(2, calls.starts())
    }

    @Test
    fun aMoodWithoutSongsOrConnectionNeverReachesThePlayer() = runTest {
        var reply = moodReply(142)
        val controller = moodController(CopyOnWriteArrayList()) { reply }
        val cfg = testConfig()
        controller.selectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD, cfg)
        advanceUntilIdle()

        reply = 503 to "busy"
        assertEquals(MoodStart.Failed, controller.startMood(cfg))
        reply = moodReply(0)
        assertEquals(MoodStart.Empty, controller.startMood(cfg))
        advanceUntilIdle()
        assertEquals(MoodStage.NoMatch, controller.stage())
    }

    @Test
    fun aMoodWithoutSongsLeavesTheCountOfThePageAlone() = runTest {
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val calm = VibePresetUi("late_night_calm", "Late Night Calm", "", VibeFilterUi(energyMax = 45))
        val controller = moodController(calls) { moodReply(if (it.getJSONObject("filter").has("energy_max")) 0 else 142) }
        val cfg = testConfig()
        controller.selectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD, cfg)
        advanceUntilIdle()
        val page = controller.state.value
        calls.clear()
        assertEquals(MoodStart.Empty, controller.startMood(cfg, calm))
        advanceUntilIdle()
        assertEquals(page, controller.state.value)
        assertEquals("only the songs of the mood are asked for", listOf(1, 1), listOf(calls.size, calls.starts()))
    }

    @Test
    fun aLibraryWithoutSongsIsNotTheFaultOfTheFilters() = runTest {
        var lists = listsOfAnEmptyLibrary
        // Older servers also answer this way when Navidrome cannot be read.
        var reply = 200 to """{"matching_count": 0, "eligible_total": 0, "tier": "library_only", "summary": "", "generated_title": "", "tracks": []}"""
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val controller = moodController(calls, { lists }) { reply }
        val cfg = testConfig()
        controller.selectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD, cfg)
        advanceUntilIdle()
        assertEquals(MoodStage.EmptyLibrary, controller.stage())
        assertFalse(controller.stage().moodsCanStart)
        assertEquals(AudioAnalysisTierUi.LIBRARY_ONLY, controller.state.value.capabilities?.tier)

        // The music has been added by now, and with it what can be chosen.
        reply = moodReply(142)
        lists = fullCapabilities
        controller.retryMood(cfg)
        advanceUntilIdle()
        assertEquals(MoodStage.Match(142, 2384), controller.stage())
        assertEquals(AudioAnalysisTierUi.FULL_AUDIO, controller.state.value.capabilities?.tier)
        assertEquals(listOf("Dream Pop"), controller.state.value.capabilities?.availableStyles?.map { it.label })

        controller.retryMood(cfg)
        advanceUntilIdle()
        assertEquals("once is enough", 2, calls.count { it.path == "/api/vibe/capabilities" })
    }

    @Test
    fun aRefusalIsToldApartFromALostConnection() = runTest {
        val refused = """{"message": "error running server function", "code": 409, "data": {"ServerError": {"message": "x", "code": 409, "details": {"code": "CODE", "stage": "request", "message": "x", "retry": "never"}}}}"""
        var reply = 401 to """{"message": "Unauthorized"}"""
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controller = VibeStudioController(
            fakeApiClient(CopyOnWriteArrayList(), dispatcher) { reply }, CoroutineScope(dispatcher),
        )
        val cfg = testConfig()
        controller.selectDiscoverMode(DiscoverStudioMode.PLAY_A_MOOD, cfg)
        advanceUntilIdle()
        assertEquals(MoodStage.FirstFailed(NoAnswer.SIGNED_OUT), controller.stage())

        // A server that cannot read the library answers with a failure of its own.
        reply = 409 to refused.replace("CODE", "navidrome_unreachable")
        controller.retryMood(cfg)
        advanceUntilIdle()
        assertEquals(MoodStage.FirstFailed(NoAnswer.FAILED), controller.stage())

        val mix = SaveVibeMixRequestUi(title = "Slow", filter = VibeFilterUi())
        controller.saveVibeAsLivingMix(cfg, mix)
        assertEquals(NotSaved.FAILED, controller.state.value.saveMixFailed)
        reply = 409 to refused.replace("CODE", "invalid_input")
        controller.saveVibeAsLivingMix(cfg, mix)
        assertEquals(NotSaved.REFUSED, controller.state.value.saveMixFailed)
        reply = 502 to "<html>bad gateway</html>"
        controller.saveVibeAsLivingMix(cfg, mix)
        assertEquals(NotSaved.FAILED, controller.state.value.saveMixFailed)
    }

    @Test
    fun theAppListsTheMoodsOfTheServer() {
        val listed = JSONArray(File("../../lib/shared/resources/quick_moods.json").readText())
        val moods = defaultVibePresets()
        assertEquals(List(listed.length()) { listed.getJSONObject(it).getString("id") }, moods.map { it.id })
        assertEquals(VibeFilterUi(energyMin = 15, energyMax = 65, feels = listOf(VibeFeelUi.INSTRUMENTAL)), moods[2].filter)
        assertEquals(VibeRotationUi.REDISCOVER, moods[3].filter.rotation)
    }

    @Test
    fun aNamedMoodStaysSelectedOnlyWhileItsSettingsAreOnScreen() = runTest {
        val calm = VibePresetUi("late_night_calm", "Late Night Calm", "", VibeFilterUi(energyMax = 45, feels = listOf(VibeFeelUi.CHILL, VibeFeelUi.LATE_NIGHT)))
        val state = VibeStudioUiState(capabilities = VibeCapabilitiesUi(presets = listOf(calm)))
        assertNull(state.selectedPreset)
        val turned = calm.filter.copy(feels = calm.filter.feels.reversed())
        assertEquals(calm, state.copy(filter = turned).selectedPreset)
        assertNull(state.copy(filter = calm.filter.copy(energyMax = 50)).selectedPreset)
    }

    @Test
    fun offlineAndUnreachableTrackSoundProfileUsesClientCoreFallback() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = TestScope(dispatcher)
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val client = fakeApiClient(calls, ioDispatcher = dispatcher) { 503 to """{"message": "Server unreachable"}""" }

        val offlineFallbackProfile = TrackSoundProfileUi(
            songId = "song-offline",
            tier = AudioAnalysisTierUi.LIBRARY_ONLY,
            hasAudioProfile = false,
            characterTags = listOf("1990s"),
            styles = listOf("Trip Hop"),
            similarTracks = listOf(
                SimilarLibraryTrackUi(
                    songId = "song-sim-1",
                    title = "Glory Box",
                    artist = "Portishead",
                    matchReason = "Close match",
                ),
            ),
        )

        val controller = VibeStudioController(
            apiClient = client,
            scope = controllerScope,
            offlineSoundProfileProvider = { songId, _ ->
                if (songId == "song-offline") offlineFallbackProfile else null
            },
        )

        val seed = TrackSoundSeedUi(songId = "song-offline", title = "Roads", artist = "Portishead")

        // 1. Offline-only mode skips HTTP completely and loads local fallback.
        controller.openTrackSoundProfile(seed, testConfig(offlineOnly = true))
        controllerScope.advanceUntilIdle()
        assertEquals(0, calls.size)
        assertTrue(controller.state.value.soundProfileOfflineFallback)
        assertEquals("song-sim-1", controller.state.value.soundProfile?.similarTracks?.firstOrNull()?.songId)

        // 2. Online mode with 503 server error automatically falls back to offline provider.
        controller.openTrackSoundProfile(seed, testConfig(offlineOnly = false))
        controllerScope.advanceUntilIdle()
        assertEquals(1, calls.size)
        assertTrue(controller.state.value.soundProfileOfflineFallback)
        assertNull(controller.state.value.soundProfileError)
        assertEquals("Glory Box", controller.state.value.soundProfile?.similarTracks?.firstOrNull()?.title)

        // 3. Offline mode for Your Sound is no error, and nobody is asked.
        controller.loadYourSoundPortrait(testConfig(offlineOnly = true))
        controllerScope.advanceUntilIdle()
        assertEquals(1, calls.size)
        assertFalse(controller.state.value.portraitLoading)
        assertNull(controller.state.value.portraitError)
    }

    @Test
    fun livingMixesToggleRollbackAndYourSoundJumpsWorkCleanly() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = TestScope(dispatcher)
        val calls = CopyOnWriteArrayList<RecordedCall>()
        val mutatedCount = AtomicInteger(0)
        var failToggle = false

        val client = fakeApiClient(calls, ioDispatcher = dispatcher) { call ->
            when (call.path) {
                "/api/discovery/mix-definitions/enabled" -> if (failToggle) {
                    500 to """{"message": "boom"}"""
                } else {
                    200 to """{"slug": "focus", "kind": "moment", "i18n_key": "mix.moment.focus", "built_in": true, "enabled": false}"""
                }
                "/api/vibe/capabilities" -> 200 to """{"tier": "library_only", "analyzed_tracks": 0, "full_profile_tracks": 0, "total_tracks": 40, "indexing_active": false, "available_styles": [], "available_decades": [], "presets": []}"""
                "/api/vibe/preview" -> 200 to """{"matching_count": 12, "eligible_total": 40, "tier": "library_only", "summary": "12 songs match", "generated_title": "1990s Mix", "tracks": []}"""
                "/api/discovery/mix-definitions" -> 200 to """[{"slug": "focus", "kind": "moment", "i18n_key": "mix.moment.focus", "built_in": true, "enabled": true}]"""
                else -> 200 to "{}"
            }
        }

        val controller = VibeStudioController(
            apiClient = client,
            scope = controllerScope,
            previewDebounceMs = 0L,
            onMixesMutated = { mutatedCount.incrementAndGet() },
        )

        val cfg = testConfig()
        controller.loadMixDefinitions(cfg, force = true)
        controllerScope.advanceUntilIdle()
        val mix = controller.state.value.mixDefinitions.first()
        assertTrue(mix.enabled)

        // Successful toggle updates state and fires onMixesMutated.
        controller.toggleMixEnabled(cfg, mix, false).getOrThrow()
        assertFalse(controller.state.value.mixDefinitions.first().enabled)
        assertEquals(1, mutatedCount.get())

        // Failed toggle rolls back cleanly.
        failToggle = true
        val failed = controller.toggleMixEnabled(cfg, controller.state.value.mixDefinitions.first(), true)
        assertTrue(failed.isFailure)
        assertFalse(controller.state.value.mixDefinitions.first().enabled)

        // Jump from Your Sound era opens Play a Mood pre-filtered to 1990-1999.
        controller.jumpToEra(1990, 1999, cfg)
        controllerScope.advanceUntilIdle()
        assertEquals(DiscoverStudioMode.PLAY_A_MOOD, controller.state.value.discoverMode)
        assertEquals(1990 to 1999, controller.state.value.filter.yearRange)
        assertEquals(12, controller.state.value.moodPreview.response?.matchingCount)
    }

    @Test
    fun plan1UiFilesContainZeroEmDashesAndZeroForbiddenJargon() {
        val candidateRoots = listOf(
            File("src/main/kotlin/org/soulbeet/app"),
            File("app/src/main/kotlin/org/soulbeet/app"),
            File("android/app/src/main/kotlin/org/soulbeet/app"),
        )
        val root = candidateRoots.firstOrNull { it.isDirectory }
            ?: error("Could not locate Android source root from ${File(".").absolutePath}")

        val uiFiles = listOf(
            File(root, "ui/screens/PlayAMoodView.kt"),
            File(root, "ui/screens/LivingMixesView.kt"),
            File(root, "ui/screens/YourSoundView.kt"),
            File(root, "ui/screens/TrackSoundSheet.kt"),
        )
        val allNewFiles = uiFiles + listOf(
            File(root, "data/VibeModels.kt"),
            File(root, "data/VibeStudioController.kt"),
        )

        val stringLiteralRegex = Regex("\"([^\"\\\\]|\\\\.)*\"")
        val bannedUiTerms = listOf(
            "sonic",
            "embedding",
            "centroid",
            "cosine",
            "quantile",
            "mmr",
            "mtg",
            "discogs-effnet",
            "pipeline",
            "vector",
            "cluster",
        )

        allNewFiles.forEach { file ->
            assertTrue("Expected file to exist: ${file.path}", file.isFile)
            val content = file.readText()
            assertFalse("Em dash found in ${file.name}", content.contains('\u2014'))
        }

        uiFiles.forEach { file ->
            val content = file.readText()
            stringLiteralRegex.findAll(content).forEach { match ->
                val literalLower = match.value.lowercase()
                bannedUiTerms.forEach { term ->
                    assertFalse(
                        "Forbidden jargon '$term' found in UI literal ${match.value} in ${file.name}",
                        literalLower.contains(term),
                    )
                }
            }
        }
    }

    @Test
    fun livingMixOwnershipGlobalClassificationAndPermissions() {
        val personal = ContextualMixDefinitionUi(
            slug = "my_night_vibe",
            ownerUserId = "u-1",
            builtIn = false,
        )
        val builtInGlobal = ContextualMixDefinitionUi(
            slug = "late_night",
            ownerUserId = null,
            builtIn = true,
        )
        val adminCustomGlobal = ContextualMixDefinitionUi(
            slug = "house_favorites",
            ownerUserId = null,
            builtIn = false,
        )

        // Personal classification is based on ownerUserId != null, NOT !builtIn.
        assertTrue(personal.isPersonalCustom)
        assertFalse(builtInGlobal.isPersonalCustom)
        assertFalse(adminCustomGlobal.isPersonalCustom)

        // Non-admin can only edit/delete personal mixes.
        assertTrue(personal.canEdit(isAdmin = false))
        assertTrue(personal.canDelete(isAdmin = false))
        assertFalse(builtInGlobal.canEdit(isAdmin = false))
        assertFalse(builtInGlobal.canDelete(isAdmin = false))
        assertFalse(adminCustomGlobal.canEdit(isAdmin = false))
        assertFalse(adminCustomGlobal.canDelete(isAdmin = false))

        // Admin can edit all mixes, and delete non-built-in mixes only.
        assertTrue(builtInGlobal.canEdit(isAdmin = true))
        assertFalse(builtInGlobal.canDelete(isAdmin = true))
        assertTrue(adminCustomGlobal.canEdit(isAdmin = true))
        assertTrue(adminCustomGlobal.canDelete(isAdmin = true))
    }

    @Test
    fun tuneMixUpdatesInPlacePreservingScheduleAccentAndTargetTracks() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = TestScope(dispatcher)
        val calls = CopyOnWriteArrayList<RecordedCall>()

        val client = fakeApiClient(calls, ioDispatcher = dispatcher) { call ->
            when (call.path) {
                "/api/vibe/capabilities" -> 200 to """{"tier": "full_audio", "analyzed_tracks": 100, "full_profile_tracks": 100, "total_tracks": 100, "indexing_active": false, "available_styles": [], "available_decades": [], "presets": []}"""
                "/api/vibe/preview" -> 200 to """{"matching_count": 18, "eligible_total": 100, "tier": "full_audio", "summary": "18 songs match", "generated_title": "Tuned Mix", "tracks": []}"""
                "/api/discovery/mix-definitions" -> 200 to """
                    {
                      "slug": "late_vinyl",
                      "owner_user_id": "u-1",
                      "kind": "moment",
                      "i18n_key": "mix.custom.late_vinyl",
                      "custom_name": "Late Vinyl",
                      "custom_description": "Quiet after-hours cuts",
                      "built_in": false,
                      "enabled": true,
                      "hour_window": {"start_hour": 21, "end_hour": 3},
                      "days_of_week": [5, 6],
                      "weather_conditions": ["rainy"],
                      "always_surfaced": false,
                      "target_tracks": 40,
                      "selection_rules": {
                        "accent": "coral",
                        "vibe": {"energy_max": 35, "feels": ["chill"], "rotation": "all_library"}
                      }
                    }
                """.trimIndent()
                else -> 200 to "{}"
            }
        }

        val controller = VibeStudioController(
            apiClient = client,
            scope = controllerScope,
            previewDebounceMs = 0L,
        )
        val cfg = testConfig()

        val existing = ContextualMixDefinitionUi(
            slug = "late_vinyl",
            ownerUserId = "u-1",
            kind = "moment",
            customName = "Late Vinyl",
            customDescription = "Quiet after-hours cuts",
            builtIn = false,
            hourWindow = HourWindowUi(21, 3),
            daysOfWeek = listOf(5, 6),
            weatherConditions = listOf(WeatherConditionUi.RAINY),
            alwaysSurfaced = false,
            targetTracks = 40,
            selectionRules = MixSelectionRulesUi(
                accent = "coral",
                vibe = VibeFilterUi(energyMax = 50, feels = listOf(VibeFeelUi.CHILL)),
            ),
        )

        controller.tuneMixInPlayAMood(existing, cfg)
        controllerScope.advanceUntilIdle()
        assertEquals(DiscoverStudioMode.PLAY_A_MOOD, controller.state.value.discoverMode)
        assertEquals("late_vinyl", controller.state.value.tuningMix?.slug)

        // Adjust filter while tuning keeps tuningMix attached.
        val tunedFilter = VibeFilterUi(energyMax = 35, feels = listOf(VibeFeelUi.CHILL))
        controller.updateFilter(tunedFilter, cfg, immediate = true)
        controllerScope.advanceUntilIdle()
        assertEquals("late_vinyl", controller.state.value.tuningMix?.slug)

        // Opening save sheet carries the tuning mix with updated filter and preserved metadata.
        controller.openSaveMixSheet()
        val editing = controller.state.value.editingMix
        assertNotNull(editing)
        assertEquals("late_vinyl", editing!!.slug)
        assertEquals("Quiet after-hours cuts", editing.customDescription)
        assertEquals("coral", editing.selectionRules?.accent)
        assertEquals(35, editing.selectionRules?.vibe?.energyMax)
        assertEquals(HourWindowUi(21, 3), editing.hourWindow)
        assertEquals(listOf(5, 6), editing.daysOfWeek)
        assertEquals(listOf(WeatherConditionUi.RAINY), editing.weatherConditions)
        assertEquals(40, editing.targetTracks)

        // Confirm update posts to /api/discovery/mix-definitions in place (same slug) and clears tuningMix.
        controller.updateExistingLivingMix(
            config = cfg,
            existing = editing,
            title = editing.displayTitle,
            subtitle = editing.customDescription,
            hourWindow = editing.hourWindow,
            daysOfWeek = editing.daysOfWeek,
            weatherConditions = editing.weatherConditions,
            accent = editing.selectionRules?.accent,
        ).getOrThrow()

        val upsertBody = JSONObject(calls.last { it.path == "/api/discovery/mix-definitions" }.body)
            .getJSONObject("req")
        assertEquals("late_vinyl", upsertBody.getString("slug"))
        assertFalse(upsertBody.getBoolean("global"))
        assertEquals(40, upsertBody.getInt("target_tracks"))
        assertEquals("coral", upsertBody.getJSONObject("selection_rules").getString("accent"))
        assertEquals(35, upsertBody.getJSONObject("selection_rules").getJSONObject("vibe").getInt("energy_max"))
        assertNull(controller.state.value.tuningMix)

        // A mood or a reset changes the filters of the mix that is edited, only Save as new lets go of it.
        controller.tuneMixInPlayAMood(existing, cfg)
        controllerScope.advanceUntilIdle()
        assertNotNull(controller.state.value.tuningMix)
        controller.applyPreset(
            VibePresetUi("deep_cuts", "Deep Cuts", "Sub", VibeFilterUi(rotation = VibeRotationUi.REDISCOVER)),
            cfg,
        )
        assertEquals("late_vinyl", controller.state.value.tuningMix?.slug)
        controller.resetFilter(cfg)
        assertEquals("late_vinyl", controller.state.value.tuningMix?.slug)
        controller.openSaveMixSheet()
        controller.dismissMixEditor()
        // One press ends the editing and asks for the name of the new mix.
        controller.saveAsNewMix()
        assertNull(controller.state.value.tuningMix)
        assertNull(controller.state.value.editingMix)
        assertTrue(controller.state.value.showSaveMixSheet)
        assertEquals(VibeFilterUi(), controller.state.value.filter)
    }

    @Test
    fun duplicateBuiltInMixOpensUnsavedDraftWithoutPrematurePost() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = TestScope(dispatcher)
        val calls = CopyOnWriteArrayList<RecordedCall>()

        val client = fakeApiClient(calls, ioDispatcher = dispatcher) { call ->
            if (call.path == "/api/discovery/mix-definitions") {
                200 to """
                    {
                      "slug": "winter_holiday_custom",
                      "owner_user_id": "u-1",
                      "kind": "seasonal",
                      "i18n_key": "mix.custom.winter_holiday_custom",
                      "custom_name": "Winter Holiday (Custom)",
                      "built_in": false,
                      "enabled": true,
                      "target_tracks": 35
                    }
                """.trimIndent()
            } else {
                404 to "{}"
            }
        }

        val controller = VibeStudioController(
            apiClient = client,
            scope = controllerScope,
            previewDebounceMs = 0L,
        )

        val seasonalSource = ContextualMixDefinitionUi(
            slug = "winter_holiday",
            ownerUserId = null,
            kind = "seasonal",
            customName = "Winter Holiday",
            customDescription = "Festive classics",
            builtIn = true,
            calendarWindow = CalendarWindowUi(12, 1, 12, 26, 7),
            hourWindow = HourWindowUi(17, 21),
            daysOfWeek = listOf(6, 7),
            weatherConditions = listOf(WeatherConditionUi.SNOWY),
            targetTracks = 35,
            selectionRules = MixSelectionRulesUi(minRating = 4, accent = "gold"),
        )

        // Opening Duplicate & Customize makes ZERO network requests.
        controller.duplicateBuiltInMix(seasonalSource)
        assertEquals(0, calls.size)
        val draft = controller.state.value.editingMix
        assertNotNull(draft)
        assertEquals("", draft!!.slug)
        assertEquals("Winter Holiday (Custom)", draft.displayTitle)
        assertEquals("seasonal", draft.kind)
        assertEquals(CalendarWindowUi(12, 1, 12, 26, 7), draft.calendarWindow)
        assertEquals(HourWindowUi(17, 21), draft.hourWindow)
        assertEquals(listOf(6, 7), draft.daysOfWeek)
        assertEquals(listOf(WeatherConditionUi.SNOWY), draft.weatherConditions)
        assertEquals(35, draft.targetTracks)
        assertEquals(4, draft.selectionRules?.minRating)
        assertEquals("gold", draft.selectionRules?.accent)

        // Dismissing before save leaves zero HTTP calls.
        controller.dismissMixEditor()
        assertEquals(0, calls.size)
        assertNull(controller.state.value.editingMix)

        // Re-open draft and confirm save: sends empty slug + global=false so server derives unique slug.
        controller.duplicateBuiltInMix(seasonalSource)
        val confirmed = controller.updateExistingLivingMix(
            config = testConfig(),
            existing = controller.state.value.editingMix!!,
            title = "Winter Holiday (Custom)",
            subtitle = "Festive classics",
            hourWindow = HourWindowUi(17, 21),
            daysOfWeek = listOf(6, 7),
            weatherConditions = listOf(WeatherConditionUi.SNOWY),
            accent = "gold",
        ).getOrThrow()

        assertEquals(1, calls.size)
        val reqObj = JSONObject(calls.single().body).getJSONObject("req")
        assertEquals("", reqObj.getString("slug"))
        assertFalse("Duplicate copy must never set global=true", reqObj.getBoolean("global"))
        assertEquals("seasonal", reqObj.getString("kind"))
        assertTrue(reqObj.has("calendar_window"))
        assertEquals(35, reqObj.getInt("target_tracks"))
        assertEquals("winter_holiday_custom", confirmed.slug)
        assertTrue(controller.state.value.mixDefinitions.any { it.slug == "winter_holiday_custom" })
    }

    @Test
    fun updateExistingLivingMixPreservesGlobalTrueAndCleanAccentRules() = runTest {
        val dispatcher = StandardTestDispatcher(testScheduler)
        val controllerScope = TestScope(dispatcher)
        val calls = CopyOnWriteArrayList<RecordedCall>()

        val client = fakeApiClient(calls, ioDispatcher = dispatcher) { _ ->
            200 to """
                {
                  "slug": "focus",
                  "owner_user_id": null,
                  "kind": "moment",
                  "i18n_key": "mix.moment.focus",
                  "custom_name": "Deep Focus",
                  "built_in": true,
                  "enabled": true,
                  "target_tracks": 150,
                  "selection_rules": {"accent": "sky"}
                }
            """.trimIndent()
        }

        val controller = VibeStudioController(
            apiClient = client,
            scope = controllerScope,
            previewDebounceMs = 0L,
        )

        val globalMix = ContextualMixDefinitionUi(
            slug = "focus",
            ownerUserId = null,
            kind = "moment",
            customName = "Focus",
            builtIn = true,
            targetTracks = 150,
            selectionRules = null,
        )

        controller.updateExistingLivingMix(
            config = testConfig(),
            existing = globalMix,
            title = "Deep Focus",
            subtitle = null,
            hourWindow = null,
            daysOfWeek = emptyList(),
            weatherConditions = emptyList(),
            accent = "sky",
        ).getOrThrow()

        val reqObj = JSONObject(calls.single().body).getJSONObject("req")
        assertTrue("Editing global mix must keep global=true", reqObj.getBoolean("global"))
        assertEquals(150, reqObj.getInt("target_tracks"))
        val rulesObj = reqObj.getJSONObject("selection_rules")
        assertEquals("sky", rulesObj.getString("accent"))
        assertFalse(rulesObj.getBoolean("strict_match"))
        assertFalse(rulesObj.has("vibe"))
        assertFalse(rulesObj.has("year_range"))
        assertFalse(rulesObj.has("min_rating"))

        // Verify fallback preset Deep Cuts uses REDISCOVER and target_tracks cap parity is 5..200.
        val deepCuts = defaultVibePresets().first { it.id == "deep_cuts" }
        assertEquals(VibeRotationUi.REDISCOVER, deepCuts.filter.rotation)
        val cappedUpsert = SoulbeetApiClient.encodeUpsertContextualMixEnvelope(
            UpsertContextualMixRequestUi(slug = "big_mix", targetTracks = 250),
        ).getJSONObject("req")
        assertEquals(200, cappedUpsert.getInt("target_tracks"))
    }
}
