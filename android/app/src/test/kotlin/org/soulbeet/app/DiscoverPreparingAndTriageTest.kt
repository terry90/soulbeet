package org.soulbeet.app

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
import org.soulbeet.app.data.ContextualMixUi
import org.soulbeet.app.data.CultureSteeringOption
import org.soulbeet.app.data.DiscoveryProgressUi
import org.soulbeet.app.data.ProfileProgressUi
import org.soulbeet.app.data.SoulbeetApiClient
import org.soulbeet.app.data.rollingMixFor
import org.soulbeet.app.ui.components.formatMixSleeveMeta
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], manifest = Config.NONE)
class DiscoverPreparingAndTriageTest {

    private val apiClient = SoulbeetApiClient()

    private fun baseMix(
        slug: String = "balanced",
        kind: String = "rolling",
        title: String = "Fresh Picks",
        trackCount: Int = 0,
        targetTracks: Int = 15,
        navidromePlaylistId: String? = null,
        preparationState: String? = null,
        preparationPhase: String? = null,
        preparationCurrent: Int? = null,
        preparationTotal: Int? = null,
    ): ContextualMixUi = ContextualMixUi(
        slug = slug,
        kind = kind,
        i18nKey = "mix.$kind.$slug",
        title = title,
        subtitle = "Curated for your listening momentum.",
        countryCode = if (kind == "seasonal") "FR" else null,
        localPct = if (kind == "seasonal") 45 else null,
        ownedPct = 0,
        offlinePriority = false,
        excludeFromCoreTaste = kind == "seasonal",
        steering = CultureSteeringOption.BALANCED,
        activeFrom = null,
        activeUntil = null,
        expiresAt = null,
        navidromePlaylistId = navidromePlaylistId,
        trackCount = trackCount,
        targetTracks = targetTracks,
        preparationState = preparationState,
        preparationPhase = preparationPhase,
        preparationCurrent = preparationCurrent,
        preparationTotal = preparationTotal,
    )

    private fun sampleDiscoveryTrack(
        id: String,
        songId: String,
        profileSlug: String?,
        mixSlug: String? = null,
        excludeFromCoreTaste: Boolean = false,
    ): FfiDiscoveryTrack = FfiDiscoveryTrack(
        id = id,
        songId = songId,
        artist = "Artist $id",
        title = "Track $id",
        album = "Album $id",
        folderPath = null,
        profileSlug = profileSlug,
        mixSlug = mixSlug,
        status = "pending",
        createdAt = "2026-12-01T12:00:00Z",
        expiresAt = null,
        reasonJson = null,
        excludeFromCoreTaste = excludeFromCoreTaste,
        updatedAt = 1_700_000_000L,
    )

    private fun sampleTrack(id: String): FfiTrack = FfiTrack(
        id = id,
        title = "Track $id",
        artistId = "ar-$id",
        artistName = "Artist $id",
        albumId = "al-$id",
        albumName = "Album $id",
        trackNumber = 1,
        discNumber = 1,
        durationSecs = 210L,
        year = 2025,
        genre = "Electronic",
        bitRate = 320,
        suffix = "flac",
        contentType = "audio/flac",
        sizeBytes = 24_000_000L,
        coverArtId = id,
        path = null,
        starred = false,
        userRating = 0L,
        playCount = 0L,
        lastPlayedAt = null,
        musicbrainzId = null,
        isDiscovery = true,
        rgTrackGain = null,
        rgAlbumGain = null,
        rgTrackPeak = null,
        rgAlbumPeak = null,
        updatedAt = 1_700_000_000L,
    )

    @Test
    fun parseContextualMixReadsOptionalPreparationFields() {
        val preparingJson = JSONObject(
            """
            {
              "slug": "balanced",
              "kind": "rolling",
              "i18n_key": "mix.rolling.balanced",
              "custom_name": "Travel songs",
              "custom_description": "Rolling discovery mix",
              "owned_pct": 0,
              "offline_priority": false,
              "exclude_from_core_taste": false,
              "track_count": 0,
              "target_tracks": 15,
              "preparation_state": "preparing",
              "preparation_phase": "Downloading",
              "preparation_current": 4,
              "preparation_total": 15
            }
            """.trimIndent(),
        )
        val parsed = apiClient.parseContextualMix(preparingJson)
        assertEquals("Travel songs", parsed.title)
        assertEquals("Travel songs", listOf(parsed).rollingMixFor("Balanced", null)?.title)
        assertNull(listOf(parsed).rollingMixFor("Conservative", null))
        assertTrue(parsed.isPreparing)
        assertEquals("preparing", parsed.preparationState)
        assertEquals("Downloading", parsed.preparationPhase)
        assertEquals(4, parsed.preparationCurrent)
        assertEquals(15, parsed.preparationTotal)
        assertEquals("Downloading 4/15", parsed.preparationStatusLabel())
        assertEquals("4/15", parsed.compactPreparationLabel())

        val readyJson = JSONObject(
            """
            {
              "slug": "balanced",
              "kind": "rolling",
              "i18n_key": "mix.rolling.balanced",
              "track_count": 15,
              "target_tracks": 15
            }
            """.trimIndent(),
        )
        val ready = apiClient.parseContextualMix(readyJson)
        assertFalse(ready.isPreparing)
        assertNull(ready.preparationState)
        assertNull(ready.preparationPhase)
        assertNull(ready.preparationCurrent)
        assertNull(ready.preparationTotal)
        assertNull(ready.preparationStatusLabel())
        assertNull(ready.compactPreparationLabel())
    }

    @Test
    fun sameDisplayContentDetectsAllPreparationFieldChanges() {
        val a = baseMix(
            preparationState = "preparing",
            preparationPhase = "SearchingSoulseek",
            preparationCurrent = 2,
            preparationTotal = 15,
        )
        assertTrue(a.sameDisplayContent(a.copy(validUntilUnixMs = 9_999_999L)))
        assertFalse(a.sameDisplayContent(a.copy(preparationState = "pending")))
        assertFalse(a.sameDisplayContent(a.copy(preparationState = null)))
        assertFalse(a.sameDisplayContent(a.copy(preparationPhase = "Downloading")))
        assertFalse(a.sameDisplayContent(a.copy(preparationCurrent = 3)))
        assertFalse(a.sameDisplayContent(a.copy(preparationTotal = 20)))
    }

    @Test
    fun preparationStatusLabelsCoverAllPhasesAndEdgeCases() {
        assertEquals(
            "Queued",
            baseMix(
                preparationState = "pending",
                preparationPhase = "Waiting",
                preparationCurrent = 1,
                preparationTotal = 10,
            ).preparationStatusLabel(),
        )
        assertEquals(
            "Scanning",
            baseMix(
                preparationState = "preparing",
                preparationPhase = "PullingCandidates",
                preparationCurrent = 0,
                preparationTotal = 0,
            ).preparationStatusLabel(),
        )
        assertEquals(
            "Curating",
            baseMix(
                preparationState = "preparing",
                preparationPhase = "GeneratingRecommendations",
            ).preparationStatusLabel(),
        )
        assertEquals(
            "Searching 3/15",
            baseMix(
                preparationState = "preparing",
                preparationPhase = "SearchingSoulseek",
                preparationCurrent = 3,
                preparationTotal = 15,
            ).preparationStatusLabel(),
        )
        assertEquals(
            "Downloading 7/15",
            baseMix(
                preparationState = "preparing",
                preparationPhase = "Downloading",
                preparationCurrent = 7,
                preparationTotal = 15,
            ).preparationStatusLabel(),
        )
        assertEquals(
            "Importing 10/15",
            baseMix(
                preparationState = "preparing",
                preparationPhase = "Importing",
                preparationCurrent = 10,
                preparationTotal = 15,
            ).preparationStatusLabel(),
        )
        assertEquals(
            "Preparing",
            baseMix(
                preparationState = "preparing",
                preparationPhase = null,
            ).preparationStatusLabel(),
        )
        assertEquals(
            "Pending",
            baseMix(
                preparationState = "pending",
                preparationPhase = null,
            ).preparationStatusLabel(),
        )
        assertEquals(
            "Preparing · 0/15",
            formatMixSleeveMeta(
                baseMix(
                    trackCount = 0,
                    targetTracks = 15,
                    preparationState = "preparing",
                    preparationPhase = "SearchingSoulseek",
                ),
                compact = true,
            ),
        )
    }

    @Test
    fun threeStateClassificationAndCompactPillLabelsWorkCorrectly() {
        val activeDownloading = baseMix(
            trackCount = 0,
            targetTracks = 15,
            preparationState = "preparing",
            preparationPhase = "Downloading",
            preparationCurrent = 12,
            preparationTotal = 15,
        )
        assertTrue(activeDownloading.isPreparing)
        assertTrue(activeDownloading.isActivelyPreparing)
        assertFalse(activeDownloading.isQueued)
        assertEquals("Downloading", activeDownloading.compactPreparationPillLabel())
        assertEquals("Downloading 12/15", activeDownloading.preparationStatusLabel())
        assertEquals("Preparing · 12/15", formatMixSleeveMeta(activeDownloading, compact = true))

        val queued = baseMix(
            trackCount = 0,
            targetTracks = 15,
            preparationState = "pending",
            preparationPhase = "Waiting",
        )
        assertTrue(queued.isPreparing)
        assertFalse(queued.isActivelyPreparing)
        assertTrue(queued.isQueued)
        assertEquals("Queued", queued.compactPreparationPillLabel())
        assertEquals("Queued · 0/15", formatMixSleeveMeta(queued, compact = true))

        val idlePending = baseMix(
            trackCount = 0,
            targetTracks = 15,
            preparationState = "pending",
            preparationPhase = null,
        )
        assertTrue(idlePending.isPreparing)
        assertFalse(idlePending.isActivelyPreparing)
        assertFalse(idlePending.isQueued)
        assertEquals("Pending", idlePending.compactPreparationPillLabel())
        assertEquals("Waiting for picks", formatMixSleeveMeta(idlePending, compact = true))

        val doneState = baseMix(
            preparationState = "preparing",
            preparationPhase = "Done",
        )
        assertFalse(doneState.isActivelyPreparing)
        assertFalse(doneState.isQueued)

        val skippedState = baseMix(
            preparationState = "preparing",
            preparationPhase = "Skipped",
        )
        assertFalse(skippedState.isActivelyPreparing)
        assertFalse(skippedState.isQueued)

        val ready = baseMix(trackCount = 15, preparationState = null)
        assertFalse(ready.isPreparing)
        assertFalse(ready.isActivelyPreparing)
        assertFalse(ready.isQueued)
        assertNull(ready.compactPreparationPillLabel())
    }

    @Test
    fun parseDiscoveryProgressHandlesNullAndRunningPayloads() {
        val idle = apiClient.parseDiscoveryProgress("null")
        assertEquals("Idle", idle.status)
        assertTrue(idle.profiles.isEmpty())
        assertNull(idle.startedAt)
        assertNull(idle.completedAt)

        val running = apiClient.parseDiscoveryProgress(
            """
            {
              "status": "Running",
              "started_at": "2026-12-07T20:00:00Z",
              "completed_at": null,
              "profiles": [
                { "profile": "Balanced", "phase": "SearchingSoulseek", "current": 3, "total": 15 },
                { "profile": "Seasonal: Christmas Mix", "phase": "Waiting", "current": 0, "total": 0 }
              ]
            }
            """.trimIndent(),
        )
        assertEquals("Running", running.status)
        assertEquals("2026-12-07T20:00:00Z", running.startedAt)
        assertNull(running.completedAt)
        assertEquals(2, running.profiles.size)
        assertEquals("Balanced", running.profiles[0].profile)
        assertEquals("SearchingSoulseek", running.profiles[0].phase)
        assertEquals(3, running.profiles[0].current)
        assertEquals(15, running.profiles[0].total)
        assertEquals("Seasonal: Christmas Mix", running.profiles[1].profile)
        assertEquals("Waiting", running.profiles[1].phase)

        val complete = apiClient.parseDiscoveryProgress(
            """
            {
              "status": "Complete",
              "started_at": "2026-12-07T20:00:00Z",
              "completed_at": "2026-12-07T20:04:12Z",
              "profiles": []
            }
            """.trimIndent(),
        )
        assertEquals("Complete", complete.status)
        assertEquals("2026-12-07T20:00:00Z", complete.startedAt)
        assertEquals("2026-12-07T20:04:12Z", complete.completedAt)
    }

    @Test
    fun overlayDiscoveryProgressMatchesRollingAndSeasonalMixesAndClearsDone() {
        val mixes = listOf(
            baseMix(
                slug = "balanced",
                kind = "rolling",
                title = "Fresh Picks",
                preparationState = "pending",
                preparationPhase = "Waiting",
            ),
            baseMix(
                slug = "adventurous",
                kind = "rolling",
                title = "Deep Cuts",
                preparationState = "preparing",
                preparationPhase = "Importing",
                preparationCurrent = 9,
                preparationTotal = 10,
            ),
            baseMix(
                slug = "winter_holiday",
                kind = "seasonal",
                title = "Christmas Mix",
                preparationState = "pending",
                preparationPhase = "Waiting",
            ),
            baseMix(
                slug = "autumn",
                kind = "seasonal",
                title = "Autumn Haze",
                preparationState = "pending",
                preparationPhase = "Waiting",
            ),
        )

        val progress = DiscoveryProgressUi(
            status = "Running",
            profiles = listOf(
                ProfileProgressUi("Balanced", "Downloading", 5, 15),
                ProfileProgressUi("Adventurous", "Done", 10, 10),
                ProfileProgressUi("Seasonal: Christmas Mix", "SearchingSoulseek", 2, 20),
                ProfileProgressUi("Seasonal:autumn", "Waiting", 0, 0),
            ),
        )

        val updated = overlayDiscoveryProgress(mixes, progress)
        assertEquals("preparing", updated[0].preparationState)
        assertEquals("Downloading", updated[0].preparationPhase)
        assertEquals(5, updated[0].preparationCurrent)
        assertEquals(15, updated[0].preparationTotal)

        assertFalse(updated[1].isPreparing)
        assertNull(updated[1].preparationState)
        assertNull(updated[1].preparationPhase)

        assertEquals("preparing", updated[2].preparationState)
        assertEquals("SearchingSoulseek", updated[2].preparationPhase)
        assertEquals(2, updated[2].preparationCurrent)
        assertEquals(20, updated[2].preparationTotal)

        assertEquals("pending", updated[3].preparationState)
        assertEquals("Waiting", updated[3].preparationPhase)
        assertNull(updated[3].preparationCurrent)
        assertNull(updated[3].preparationTotal)

        // Non-running Idle progress leaves mixes unchanged.
        val idleOverlay = overlayDiscoveryProgress(
            mixes,
            DiscoveryProgressUi(status = "Idle", profiles = progress.profiles),
        )
        assertEquals(mixes, idleOverlay)
    }

    @Test
    fun overlayDiscoveryProgressHandlesCompleteAndErrorTerminalStatuses() {
        val emptyRolling = baseMix(
            slug = "balanced",
            kind = "rolling",
            trackCount = 0,
            preparationState = "preparing",
            preparationPhase = "Downloading",
            preparationCurrent = 4,
            preparationTotal = 15,
        )
        val populatedRolling = baseMix(
            slug = "adventurous",
            kind = "rolling",
            trackCount = 10,
            preparationState = "preparing",
            preparationPhase = "Importing",
            preparationCurrent = 10,
            preparationTotal = 15,
        )
        val emptySeasonal = baseMix(
            slug = "winter_holiday",
            kind = "seasonal",
            title = "Christmas Mix",
            trackCount = 0,
            preparationState = "pending",
            preparationPhase = "Waiting",
        )
        val populatedSeasonal = baseMix(
            slug = "autumn",
            kind = "seasonal",
            title = "Autumn Sessions",
            trackCount = 8,
            preparationState = "preparing",
            preparationPhase = "Downloading",
            preparationCurrent = 2,
            preparationTotal = 12,
        )
        val mixes = listOf(emptyRolling, populatedRolling, emptySeasonal, populatedSeasonal)

        for (terminalStatus in listOf("Complete", "Error")) {
            val result = overlayDiscoveryProgress(
                mixes,
                DiscoveryProgressUi(
                    status = terminalStatus,
                    profiles = emptyList(),
                    startedAt = "2026-12-07T20:00:00Z",
                    completedAt = "2026-12-07T20:05:00Z",
                ),
            )
            // 0-track rolling mix falls back to idle "pending" with no phase or counts.
            assertEquals("pending", result[0].preparationState)
            assertNull(result[0].preparationPhase)
            assertNull(result[0].preparationCurrent)
            assertNull(result[0].preparationTotal)

            // Populated rolling mix and all seasonal mixes clear all preparation fields.
            for (idx in 1..3) {
                assertFalse(result[idx].isPreparing)
                assertNull(result[idx].preparationState)
                assertNull(result[idx].preparationPhase)
                assertNull(result[idx].preparationCurrent)
                assertNull(result[idx].preparationTotal)
            }
        }
    }

    @Test
    fun sanitizeCachedMixesForBootAndSyncSelectedMixDetailWorkAsExpected() {
        val mixes = listOf(
            baseMix(
                slug = "balanced",
                kind = "rolling",
                trackCount = 0,
                preparationState = "preparing",
                preparationPhase = "Downloading",
                preparationCurrent = 5,
                preparationTotal = 15,
            ),
            baseMix(
                slug = "adventurous",
                kind = "rolling",
                trackCount = 12,
                preparationState = "preparing",
                preparationPhase = "Importing",
                preparationCurrent = 12,
                preparationTotal = 15,
            ),
            baseMix(
                slug = "winter_holiday",
                kind = "seasonal",
                trackCount = 0,
                preparationState = "preparing",
                preparationPhase = "SearchingSoulseek",
            ),
        )

        val onlineBoot = sanitizeCachedMixesForBoot(mixes, offlineOnly = false)
        assertEquals(listOf("balanced", "adventurous"), onlineBoot.map { it.slug })
        assertEquals("pending", onlineBoot[0].preparationState)
        assertNull(onlineBoot[0].preparationPhase)
        assertNull(onlineBoot[0].preparationCurrent)
        assertNull(onlineBoot[0].preparationTotal)
        assertNull(onlineBoot[1].preparationState)

        val offlineBoot = sanitizeCachedMixesForBoot(mixes, offlineOnly = true)
        assertEquals(listOf("balanced", "adventurous"), offlineBoot.map { it.slug })
        assertNull(offlineBoot[0].preparationState)
        assertNull(offlineBoot[0].preparationPhase)
        assertNull(offlineBoot[1].preparationState)

        // syncSelectedMixDetail keeps open detail mix updated when live progress changes.
        val initialDetail = MixDetailUi(mix = mixes[0])
        val unchanged = syncSelectedMixDetail(initialDetail, mixes)
        assertTrue(unchanged === initialDetail)

        val updatedMix = mixes[0].copy(preparationCurrent = 9)
        val synced = syncSelectedMixDetail(initialDetail, listOf(updatedMix, mixes[1]))
        assertEquals(9, synced?.mix?.preparationCurrent)
    }

    @Test
    fun seasonalVisibilityAndPreparingPlaylistDeduplicationWorkTogether() {
        val preparingSeasonal = baseMix(
            slug = "winter_holiday",
            kind = "seasonal",
            title = "Christmas Mix",
            trackCount = 0,
            preparationState = "preparing",
            preparationPhase = "Downloading",
            preparationCurrent = 3,
            preparationTotal = 20,
        )
        val idleEmptySeasonal = baseMix(
            slug = "halloween",
            kind = "seasonal",
            title = "Halloween",
            trackCount = 0,
            preparationState = null,
        )
        val preparingRollingNoPlaylist = baseMix(
            slug = "conservative",
            kind = "rolling",
            title = "Comfort Zone",
            trackCount = 0,
            navidromePlaylistId = null,
            preparationState = "pending",
            preparationPhase = "Waiting",
        )
        val preparingRollingWithEmptyPlaylist = baseMix(
            slug = "balanced",
            kind = "rolling",
            title = "Fresh Picks",
            trackCount = 0,
            navidromePlaylistId = "pl-bal",
            preparationState = "preparing",
            preparationPhase = "SearchingSoulseek",
            preparationCurrent = 2,
            preparationTotal = 15,
        )
        val emptyRollingPlaylist = FfiPlaylist(
            id = "pl-bal",
            name = "Fresh Picks",
            comment = null,
            owner = "alice",
            songCount = 0L,
            durationSecs = 0L,
            coverArtId = null,
            isSmart = true,
            kind = "discovery",
            slug = "balanced",
            changedAt = null,
            offlinePriority = false,
            updatedAt = 0L,
        )
        val idleEmptySeasonalPlaylist = emptyRollingPlaylist.copy(
            id = "pl-halloween",
            name = "Halloween",
            kind = "seasonal",
            slug = "halloween",
            songCount = 0L,
        )

        val state = AppUiState(
            playlists = listOf(emptyRollingPlaylist, idleEmptySeasonalPlaylist),
            contextualMixes = listOf(
                preparingSeasonal,
                idleEmptySeasonal,
                preparingRollingNoPlaylist,
                preparingRollingWithEmptyPlaylist,
            ),
        )

        // Hero picks preparing seasonal mix, while idle empty seasonal mix stays hidden from shelves.
        assertEquals("winter_holiday", state.seasonalHeroMix?.slug)
        assertFalse(state.rollingAndMomentMixes.any { it.slug == "halloween" })

        // 0-track rolling playlist matches its preparing mix; idle empty seasonal playlist stays hidden.
        assertEquals(listOf("pl-bal"), state.discoveryAndMixPlaylists.map { it.id })
        assertNotNull(state.preparingMixForPlaylist(emptyRollingPlaylist))
        assertEquals("balanced", state.preparingMixForPlaylist(emptyRollingPlaylist)?.slug)
        assertNull(state.preparingMixForPlaylist(idleEmptySeasonalPlaylist))

        // preparingMixesForPlaylistList includes mixes not already represented in discoveryAndMixPlaylists.
        assertEquals(
            listOf("winter_holiday", "conservative"),
            state.preparingMixesForPlaylistList.map { it.slug },
        )
    }

    @Test
    fun seasonalDiscoveryTracksAreExcludedFromTriageDeckAndPendingCount() {
        val rollingBalanced = sampleDiscoveryTrack(
            id = "d-1",
            songId = "song-1",
            profileSlug = "Balanced",
            mixSlug = null,
        )
        val rollingConservative = sampleDiscoveryTrack(
            id = "d-2",
            songId = "song-2",
            profileSlug = "Conservative",
            mixSlug = "",
        )
        val rollingAdventurous = sampleDiscoveryTrack(
            id = "d-3",
            songId = "song-3",
            profileSlug = "Adventurous",
            mixSlug = "   ",
        )
        val seasonalByMixSlug = sampleDiscoveryTrack(
            id = "d-4",
            songId = "song-4",
            profileSlug = "Balanced",
            mixSlug = "winter_holiday",
            excludeFromCoreTaste = true,
        )
        val seasonalByProfilePrefix = sampleDiscoveryTrack(
            id = "d-5",
            songId = "song-5",
            profileSlug = "Seasonal: Christmas Mix",
            mixSlug = null,
            excludeFromCoreTaste = true,
        )
        val seasonalLowercasePrefix = sampleDiscoveryTrack(
            id = "d-6",
            songId = "song-6",
            profileSlug = "seasonal:halloween",
            mixSlug = null,
            excludeFromCoreTaste = true,
        )

        assertFalse(rollingBalanced.isSeasonalDiscoveryTrack())
        assertFalse(rollingConservative.isSeasonalDiscoveryTrack())
        assertFalse(rollingAdventurous.isSeasonalDiscoveryTrack())
        assertTrue(seasonalByMixSlug.isSeasonalDiscoveryTrack())
        assertTrue(seasonalByProfilePrefix.isSeasonalDiscoveryTrack())
        assertTrue(seasonalLowercasePrefix.isSeasonalDiscoveryTrack())

        val allDiscovery = listOf(
            rollingBalanced,
            rollingConservative,
            rollingAdventurous,
            seasonalByMixSlug,
            seasonalByProfilePrefix,
            seasonalLowercasePrefix,
        )
        val trackMap = allDiscovery.associate { it.songId!! to sampleTrack(it.songId!!) }

        val deck = buildDiscoveryTriageDeck(
            discovery = allDiscovery,
            hidden = emptySet(),
            triageTrackMap = trackMap,
            offlineIds = setOf("song-1"),
        )
        val state = AppUiState(
            discoveryTracks = allDiscovery,
            triageDeck = deck,
        )

        // All 6 remain in unfiltered discoveryTracks (for Now Playing / Seasonal Keep & Drop),
        // while triageDeck and pendingDiscoveryCount only include the 3 rolling tracks.
        assertEquals(6, state.discoveryTracks.size)
        assertEquals(listOf("d-1", "d-2", "d-3"), state.triageDeck.map { it.discovery.id })
        assertEquals(3, state.pendingDiscoveryCount)
        assertTrue(state.triageDeck.first().isOfflineCached)
    }
}
