package org.soulbeet.media

import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.datasource.HttpDataSource
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.test.currentTime
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiAlbum
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiAutoNodeKind
import org.soulbeet.core.FfiDiscoveryTrack
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiException
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiPlaylist
import org.soulbeet.core.FfiTrack
import org.soulbeet.core.FfiTrackSort
import org.soulbeet.core.FfiVoiceMatchKind
import org.soulbeet.core.FfiVoiceMatchResult
import org.soulbeet.corebindings.SoulbeetCoreProvider

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class MediaLibraryResolverAndHardeningTest {

    private val authority = "org.soulbeet.app.art"

    @After
    fun tearDown() {
        SoulbeetCoreProvider.clear()
    }

    @Test
    fun googleAssistantVoiceSearchQueryHydratesMatchedTracks() = runTest {
        val core = FakeCoreClient()
        core.tracksById["n1"] = FakeCoreClient.sampleTrack("n1", title = "Petit Papa Noël")
        core.tracksById["n2"] = FakeCoreClient.sampleTrack("n2", title = "Vive le Vent")
        core.voiceSearchHandler = { query ->
            if (query.contains("Noël", ignoreCase = true)) {
                FfiVoiceMatchResult(
                    kind = FfiVoiceMatchKind.PLAYLIST,
                    targetId = "pl-noel",
                    label = "Noël à la Française",
                    trackIds = listOf("n1", "n2"),
                    elapsedMs = 4uL,
                )
            } else {
                null
            }
        }

        val voiceRequestItem = MediaItem.Builder()
            .setRequestMetadata(
                MediaItem.RequestMetadata.Builder()
                    .setSearchQuery("Play Noël mix")
                    .build(),
            )
            .build()

        val result = MediaLibraryResolver.resolveSetMediaItems(
            core = core,
            requestedItems = listOf(voiceRequestItem),
            startIndex = C.INDEX_UNSET,
            startPositionMs = C.TIME_UNSET,
            artAuthority = authority,
        )

        assertEquals(listOf("n1", "n2"), result.items.map { it.mediaId })
        assertEquals(0, result.startIndex)
        assertEquals(
            "Noël à la Française",
            result.items[0].mediaMetadata.extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL),
        )
    }

    @Test
    fun genericPlayMusicRestoresPersistedSessionOrFallsBackToForYou() = runTest {
        val core = FakeCoreClient()
        core.tracksById["s1"] = FakeCoreClient.sampleTrack("s1")
        core.tracksById["s2"] = FakeCoreClient.sampleTrack("s2")
        core.persistedSession = FfiPersistedPlaybackSession(
            queueTrackIds = listOf("s1", "s2"),
            currentIndex = 1u,
            positionMs = 22_000uL,
            isPlaying = false,
            sourceLabel = "Drive Mix",
            updatedAt = 1_700_000_000L,
        )

        val emptyPlayRequest = MediaItem.Builder().build()
        val resumed = MediaLibraryResolver.resolveSetMediaItems(
            core = core,
            requestedItems = listOf(emptyPlayRequest),
            startIndex = C.INDEX_UNSET,
            startPositionMs = C.TIME_UNSET,
            artAuthority = authority,
        )

        assertEquals(listOf("s1", "s2"), resumed.items.map { it.mediaId })
        assertEquals(1, resumed.startIndex)
        assertEquals(22_000L, resumed.startPositionMs)

        // Without persisted session, falls back to first playable For You container
        core.persistedSession = null
        core.childrenByParent[AutoBrowseTree.TAB_FOR_YOU] = listOf(
            FakeCoreClient.browseNode("playlist:radar", "Weekly Radar", FfiAutoNodeKind.PLAYLIST, playable = true),
        )
        core.childrenByParent["playlist:radar"] = listOf(
            FakeCoreClient.browseNode("track:s1", "Track s1", FfiAutoNodeKind.TRACK),
            FakeCoreClient.browseNode("track:s2", "Track s2", FfiAutoNodeKind.TRACK),
        )

        val fallback = MediaLibraryResolver.resolveSetMediaItems(
            core = core,
            requestedItems = listOf(emptyPlayRequest),
            startIndex = C.INDEX_UNSET,
            startPositionMs = C.TIME_UNSET,
            artAuthority = authority,
        )
        assertEquals(listOf("s1", "s2"), fallback.items.map { it.mediaId })
        assertEquals(0, fallback.startIndex)
    }

    /** A queue can come from another device. Only a song with a row here can show a heart or a rating. */
    @Test
    fun aMovedSongWithoutARowHereNeverStandsInThePlayer() = runTest {
        val core = FakeCoreClient()
        core.tracksById["own"] = FakeCoreClient.sampleTrack("own", starred = true, userRating = 4L)
        val moved = listOf("unknown", "own").map { FakeCoreClient.sampleTrack(it) }
            .map { AutoBrowseTree.mapTrack(it, authority) }
        suspend fun play(startIndex: Int) =
            MediaLibraryResolver.resolveSetMediaItems(core, moved, startIndex, startPositionMs = 5_000, authority)

        val own = play(1)
        assertEquals(listOf("own") to 0, own.items.map { it.mediaId } to own.startIndex)
        val extras = checkNotNull(own.items.single().mediaMetadata.extras)
        assertTrue(extras.getBoolean(AutoBrowseTree.EXTRA_IS_STARRED))
        assertEquals(4, extras.getInt(AutoBrowseTree.EXTRA_RATING))

        assertEquals(emptyList<MediaItem>(), play(0).items)
    }

    /** A mix is read from the server and can name songs that came after the last sync. */
    @Test
    fun aTapOnASongThatIsNotSyncedYetPlaysIt() = runTest {
        val core = FakeCoreClient()
        core.tracksById["old"] = FakeCoreClient.sampleTrack("old")
        core.serverOnly["new"] = FakeCoreClient.sampleTrack("new", title = "Noel")
        core.serverOnly["lost"] = null
        fun items(vararg ids: String) =
            ids.map { AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack(it), authority) }
        suspend fun play(startIndex: Int, vararg ids: String) =
            MediaLibraryResolver.resolveSetMediaItems(core, items(*ids), startIndex, startPositionMs = 0, authority)

        core.offlineOnlyFlag = true
        assertEquals(emptyList<MediaItem>(), play(1, "old", "new").items)
        core.offlineOnlyFlag = false

        // The tapped song does not wait behind one that never arrives.
        val mix = play(2, "old", "lost", "new")
        assertEquals(listOf("old", "new") to 1, mix.items.map { it.mediaId } to mix.startIndex)
        assertEquals("Noel", mix.items[1].mediaMetadata.title.toString())
        assertTrue(currentTime <= 5_000)

        core.tracksById.remove("new")
        assertEquals(listOf("new"), play(0, "new").items.map { it.mediaId })
    }

    /** No more than some songs are fetched, so they are the ones that play next. */
    @Test
    fun aTapFarDownAnUnsyncedListIsFollowedByTheNextSongs() = runTest {
        val core = FakeCoreClient()
        val ids = (1..50).map { "s$it" }
        ids.forEach { core.serverOnly[it] = FakeCoreClient.sampleTrack(it) }
        val items = ids.map { AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack(it), authority) }
        val queue = MediaLibraryResolver.resolveSetMediaItems(core, items, 39, startPositionMs = 0, authority)
        val played = queue.items.drop(queue.startIndex).map { it.mediaId }
        assertEquals((40..50).map { "s$it" }, played)
        assertEquals((1..13).map { "s$it" }, queue.items.take(queue.startIndex).map { it.mediaId })
    }

    @Test
    fun aSongThatIsHereDoesNotWaitLongForTheOthers() = runTest {
        val core = FakeCoreClient()
        core.tracksById["here"] = FakeCoreClient.sampleTrack("here")
        core.serverOnly["lost"] = null
        val items = listOf("here", "lost").map { AutoBrowseTree.mapTrack(FakeCoreClient.sampleTrack(it), authority) }
        for (start in listOf(0, C.INDEX_UNSET)) {
            val before = currentTime
            val queue = MediaLibraryResolver.resolveSetMediaItems(core, items, start, startPositionMs = 0, authority)
            assertEquals(listOf("here"), queue.items.map { it.mediaId })
            assertTrue("$start: ${currentTime - before} ms", currentTime - before <= 1_000)
        }
    }

    @Test
    fun tappingContextualTrackExpandsSiblingQueueAtTappedIndexAndResolvesSourceLabel() = runTest {
        val core = FakeCoreClient()
        core.playlists.add(
            FfiPlaylist(
                id = "p1",
                name = "Night Drive",
                comment = null,
                owner = "doc",
                songCount = 3L,
                durationSecs = 600L,
                coverArtId = null,
                isSmart = false,
                kind = "user",
                slug = null,
                changedAt = null,
                offlinePriority = false,
                updatedAt = 1_700_000_000L,
            ),
        )
        core.tracksById["t1"] = FakeCoreClient.sampleTrack("t1")
        core.tracksById["t2"] = FakeCoreClient.sampleTrack("t2")
        core.tracksById["t3"] = FakeCoreClient.sampleTrack("t3")
        core.childrenByParent["playlist:p1"] = listOf(
            FakeCoreClient.browseNode("track:t1", "T1", FfiAutoNodeKind.TRACK),
            FakeCoreClient.browseNode("track:t2", "T2", FfiAutoNodeKind.TRACK),
            FakeCoreClient.browseNode("track:t3", "T3", FfiAutoNodeKind.TRACK),
        )

        // Simulate Android Auto sending ONLY mediaId (title metadata stripped over IPC)
        val tapped = MediaItem.Builder()
            .setMediaId(AutoBrowseTree.contextualTrackId("playlist:p1", "t2"))
            .build()

        val result = MediaLibraryResolver.resolveSetMediaItems(
            core = core,
            requestedItems = listOf(tapped),
            startIndex = C.INDEX_UNSET,
            startPositionMs = C.TIME_UNSET,
            artAuthority = authority,
        )

        assertEquals(listOf("t1", "t2", "t3"), result.items.map { it.mediaId })
        assertEquals(1, result.startIndex)
        assertEquals(
            "Night Drive",
            result.items[1].mediaMetadata.extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL),
        )
    }

    @Test
    fun resolveItemByIdSupportsContainersAndTracks() = runTest {
        val core = FakeCoreClient()
        core.playlists.add(
            FfiPlaylist("p1", "Starred Mix", null, "doc", 10L, 1800L, "art-pl", false, "user", null, null, false, 1L),
        )
        core.albumsById["al1"] = FfiAlbum(
            "al1", "Discovery", "ar1", "Daft Punk", 2001L, "Electronic", 14L, 3600L, "art-al", true, null, 1L,
        )
        core.artistsById["ar1"] = FfiArtist("ar1", "Daft Punk", 4L, "art-ar", true, null, 1L)
        core.tracksById["s1"] = FakeCoreClient.sampleTrack("s1", title = "One More Time")

        val plItem = MediaLibraryResolver.resolveItemById(core, "playlist:p1", authority)
        assertNotNull(plItem)
        assertEquals(MediaMetadata.MEDIA_TYPE_PLAYLIST, plItem!!.mediaMetadata.mediaType)
        assertEquals("Starred Mix", plItem.mediaMetadata.title?.toString())

        val alItem = MediaLibraryResolver.resolveItemById(core, "album:al1", authority)
        assertNotNull(alItem)
        assertEquals(MediaMetadata.MEDIA_TYPE_ALBUM, alItem!!.mediaMetadata.mediaType)
        assertEquals("Discovery", alItem.mediaMetadata.title?.toString())

        val radioItem = MediaLibraryResolver.resolveItemById(core, "radio:artist:ar1", authority)
        assertNotNull(radioItem)
        assertEquals(MediaMetadata.MEDIA_TYPE_RADIO_STATION, radioItem!!.mediaMetadata.mediaType)
        assertEquals("Daft Punk Radio", radioItem.mediaMetadata.title?.toString())

        val trackItem = MediaLibraryResolver.resolveItemById(core, "ctx:playlist:p1|track:s1", authority)
        assertNotNull(trackItem)
        assertEquals("One More Time", trackItem!!.mediaMetadata.title?.toString())
    }

    @Test
    fun coreProviderColdStartInitializerCoalescesAndUnconfiguredReturnsImmediately() = runTest {
        SoulbeetCoreProvider.clear()
        val fake = FakeCoreClient()
        var initCount = 0
        SoulbeetCoreProvider.registerInitializer {
            initCount++
            delay(20L)
            fake
        }

        val first = async { SoulbeetCoreProvider.awaitOrNull(1_000L) }
        val second = async { SoulbeetCoreProvider.awaitOrNull(1_000L) }
        assertSame(fake, first.await())
        assertSame(fake, second.await())
        assertEquals(1, initCount)

        SoulbeetCoreProvider.clear()
        SoulbeetCoreProvider.markUnconfigured()
        assertTrue(SoulbeetCoreProvider.isExplicitlyUnconfigured())
        assertNull(SoulbeetCoreProvider.awaitOrNull(1_000L))
    }

    @Test
    fun offlineSyncWorkerRetriesOnlyTransientHttpStatuses() {
        assertTrue(OfflineSyncWorker.isRetryableError(FfiException.Http("timeout")))
        assertTrue(OfflineSyncWorker.isRetryableError(FfiException.Io("reset")))
        assertTrue(OfflineSyncWorker.isRetryableError(FfiException.WebSocket("closed")))
        assertTrue(OfflineSyncWorker.isRetryableError(FfiException.ServerHttp(408u, "timeout")))
        assertTrue(OfflineSyncWorker.isRetryableError(FfiException.ServerHttp(429u, "rate limited")))
        assertTrue(OfflineSyncWorker.isRetryableError(FfiException.ServerHttp(500u, "internal")))
        assertTrue(OfflineSyncWorker.isRetryableError(FfiException.ServerHttp(503u, "unavailable")))

        assertFalse(OfflineSyncWorker.isRetryableError(FfiException.ServerHttp(400u, "bad request")))
        assertFalse(OfflineSyncWorker.isRetryableError(FfiException.ServerHttp(401u, "unauthorized")))
        assertFalse(OfflineSyncWorker.isRetryableError(FfiException.ServerHttp(403u, "forbidden")))
        assertFalse(OfflineSyncWorker.isRetryableError(FfiException.ServerHttp(404u, "not found")))
        assertFalse(OfflineSyncWorker.isRetryableError(FfiException.Offline("offline")))
        assertFalse(OfflineSyncWorker.isRetryableError(FfiException.InvalidInput("bad")))
    }

    @Test(expected = OfflineTrackUnavailableException::class)
    fun dataSourceThrowsDedicatedOfflineExceptionOnFfiOffline() {
        val core = FakeCoreClient().apply {
            playbackSourceHandler = { _, _ -> throw FfiException.Offline("track not cached") }
        }
        val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
        val ds = factory.createDataSource()
        ds.open(DataSpec(SoulbeetDataSourceFactory.trackUri("uncached-1")))
    }

    @Test
    fun enablingOfflineOnlyPreventsRangeSeeksFromReusingTheStream() {
        val core = FakeCoreClient().apply {
            playbackSourceHandler = { _, _ ->
                FfiPlaybackSource.StreamUrl("https://music.example.com/stream", "flac", null, emptyList())
            }
        }
        val factory = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })
        val ds = factory.createDataSource() as SoulbeetDataSource
        val initial = DataSpec(SoulbeetDataSourceFactory.trackUri("song"))
        val seek = initial.buildUpon().setPosition(256L).build()
        ds.resolveSoulbeetSource(initial)
        ds.resolveSoulbeetSource(seek)
        assertEquals(listOf("song" to false), core.playbackSourceCalls)
        core.setOfflineOnly(true)
        val error = runCatching { ds.resolveSoulbeetSource(seek) }.exceptionOrNull()
        assertTrue(error is OfflineTrackUnavailableException)
        assertEquals(listOf("song" to false, "song" to true), core.playbackSourceCalls)
    }

    @Test
    fun dataSourceUsesAuthenticatedHttpFactoryWhenHeadersPresent() {
        val core = FakeCoreClient().apply {
            playbackSourceHandler = { id, _ ->
                if (id == "with-auth") {
                    FfiPlaybackSource.StreamUrl(
                        url = "https://music.example.com/stream/1",
                        format = "opus",
                        bitRate = 160u,
                        headers = listOf(FfiHttpHeader("Authorization", "Bearer secret")),
                    )
                } else {
                    FfiPlaybackSource.StreamUrl(
                        url = "https://music.example.com/stream/2",
                        format = "opus",
                        bitRate = 160u,
                        headers = emptyList(),
                    )
                }
            }
        }
        var plainFactoryUsed = 0
        var authFactoryUsed = 0
        val plainDelegate = DefaultHttpDataSource.Factory().setAllowCrossProtocolRedirects(true)
        val authDelegate = DefaultHttpDataSource.Factory().setAllowCrossProtocolRedirects(false)
        val plainFactory = object : HttpDataSource.Factory {
            override fun createDataSource(): HttpDataSource {
                plainFactoryUsed++
                return plainDelegate.createDataSource()
            }
            override fun setDefaultRequestProperties(defaultRequestProperties: MutableMap<String, String>): HttpDataSource.Factory = this
        }
        val authFactory = object : HttpDataSource.Factory {
            override fun createDataSource(): HttpDataSource {
                authFactoryUsed++
                return authDelegate.createDataSource()
            }
            override fun setDefaultRequestProperties(defaultRequestProperties: MutableMap<String, String>): HttpDataSource.Factory = this
        }

        val ds = SoulbeetDataSource(
            context = ApplicationProvider.getApplicationContext(),
            coreProvider = { core },
            qualityProfileProvider = { FfiAudioQualityProfile.CellularOpus160 },
            httpDataSourceFactory = plainFactory,
            authenticatedHttpDataSourceFactory = authFactory,
        )

        ds.resolveSoulbeetSource(DataSpec(SoulbeetDataSourceFactory.trackUri("with-auth")))
        assertEquals(1, authFactoryUsed)
        assertEquals(0, plainFactoryUsed)

        ds.resolveSoulbeetSource(DataSpec(SoulbeetDataSourceFactory.trackUri("public")))
        assertEquals(1, authFactoryUsed)
        assertEquals(1, plainFactoryUsed)
    }

    @Test
    fun boundedSearchCacheEnforcesLruCapAndOfflineKeySeparation() {
        val cache = BoundedSearchCache(maxEntries = 3)
        val itemA = listOf(MediaItem.Builder().setMediaId("a").build())
        val itemB = listOf(MediaItem.Builder().setMediaId("b").build())
        val itemC = listOf(MediaItem.Builder().setMediaId("c").build())
        val itemD = listOf(MediaItem.Builder().setMediaId("d").build())

        cache.put("daft", offlineOnly = false, items = itemA)
        cache.put("daft", offlineOnly = true, items = itemB)
        cache.put("air", offlineOnly = false, items = itemC)
        // Touch ("daft", false) so ("daft", true) becomes least-recently-used
        assertEquals(itemA, cache.get("daft", offlineOnly = false))

        cache.put("justice", offlineOnly = false, items = itemD)
        assertEquals(3, cache.size())
        assertNull("LRU entry must be evicted", cache.get("daft", offlineOnly = true))
        assertEquals(itemA, cache.get("daft", offlineOnly = false))
        assertEquals(itemD, cache.get("justice", offlineOnly = false))

        cache.clear()
        assertEquals(0, cache.size())
    }

    @Test
    fun offsetStreamDurationStaysOnTheFullSongAfterReadingTheLastPacket() {
        val repo = SoulbeetMediaRepository()
        repo.updatePlaybackStatus(true, false, 10_000L, 180_000L)
        repo.setStreamBaseOffsetMs(114_000L)
        assertEquals(180_000L, repo.effectiveDurationMs(C.TIME_UNSET))
        assertEquals(180_000L, repo.effectiveDurationMs(66_008L))
        repo.setStreamBaseOffsetMs(31_000L)
        assertEquals(180_000L, repo.effectiveDurationMs(149_008L))
        repo.setStreamBaseOffsetMs(0L)
        assertEquals(181_000L, repo.effectiveDurationMs(181_000L))
    }

    @Test
    fun anOffsetStreamWithNoKnownSongLengthIncludesTheSkippedPart() {
        val repo = SoulbeetMediaRepository()
        repo.setStreamBaseOffsetMs(114_000L)
        assertEquals(0L, repo.effectiveDurationMs(C.TIME_UNSET))
        assertEquals(180_000L, repo.effectiveDurationMs(66_000L))
    }

    @Test
    fun repositoryClearActiveTrackPreservesUserPreferences() {
        val repo = SoulbeetMediaRepository()
        repo.setLibrarySecondaryAction(LibrarySecondaryAction.START_RADIO)
        repo.setOfflineOnly(true)
        repo.setAudioQualityProfile(FfiAudioQualityProfile.LosslessFlac)
        repo.updateActiveTrack(
            trackId = "t1",
            title = "Song",
            artist = "Artist",
            album = "Album",
            coverArtId = "cov1",
            durationMs = 200_000L,
            queueTrackIds = listOf("t1"),
            currentIndex = 0,
            isPendingDiscovery = true,
            isStarred = true,
            userRating = 5,
            isOfflineCached = true,
            sourceLabel = "Drive Mix",
        )

        repo.clearActiveTrack()

        val state = repo.playbackState.value
        assertNull(state.currentTrackId)
        assertEquals("", state.title)
        assertFalse(state.isPlaying)
        assertTrue(state.queueTrackIds.isEmpty())
        assertEquals(LibrarySecondaryAction.START_RADIO, state.librarySecondaryAction)
        assertTrue(state.offlineOnly)
        assertEquals(FfiAudioQualityProfile.LosslessFlac, state.audioQualityProfile)
    }

    @Test
    fun starredActionsPreserveQueuePositionsModesAndOfflineScope() = runTest {
        val ctx = ApplicationProvider.getApplicationContext<android.content.Context>()
        val core = FakeCoreClient()
        val parent = AutoBrowseTree.PLAYLIST_STARRED
        val ids = listOf("new", "mid", "old")
        core.childrenByParent[parent] = ids.map { id ->
            core.tracksById[id] = FakeCoreClient.sampleTrack(id, title = id, artist = "Band")
            FakeCoreClient.browseNode("track:$id", id, FfiAutoNodeKind.TRACK)
        }
        suspend fun page(number: Int) = AutoBrowseTree.loadChildrenWithTotal(
            core, parent, number, 3, authority, context = ctx,
        )
        val first = page(0)
        assertEquals(5, first.totalCount)
        assertEquals(listOf("Play All", "Shuffle", "new"), first.items.map { it.mediaMetadata.title.toString() })
        val second = page(1)
        assertEquals(2, second.items.size)
        assertTrue(page(2).items.isEmpty())
        suspend fun play(item: MediaItem) = MediaLibraryResolver.resolveSetMediaItems(
            core, listOf(item), 0, C.TIME_UNSET, authority, context = ctx,
        )
        val last = play(second.items.last())
        assertEquals(ids, last.items.map { it.mediaId })
        assertEquals(2, last.startIndex)
        assertNull(last.shuffleEnabled)
        for ((i, action) in StarredAction.entries.withIndex()) {
            val item = first.items[i]
            val resolved = MediaLibraryResolver.resolveItemById(core, item.mediaId, authority, context = ctx)
            assertEquals(action.id, resolved?.mediaId)
            val queue = play(item)
            assertEquals(action == StarredAction.SHUFFLE, queue.shuffleEnabled)
            assertEquals(ids, queue.items.map { it.mediaId })
            assertTrue(queue.startIndex in ids.indices)
            if (action == StarredAction.PLAY) assertEquals(0, queue.startIndex)
        }

        core.voiceSearchHandler = { FfiVoiceMatchResult(FfiVoiceMatchKind.PLAYLIST, parent, "Favorites", ids, 1uL) }
        val voice = play(MediaItem.Builder().setRequestMetadata(
            MediaItem.RequestMetadata.Builder().setSearchQuery("play my liked songs").build(),
        ).build())
        assertEquals(false, voice.shuffleEnabled)
        assertEquals(ids, voice.items.map { it.mediaId })

        val file = java.io.File(ctx.cacheDir, "mid.flac").apply { writeBytes(ByteArray(256)) }
        core.offlineTracks.add(FfiDownloadOutcome(
            trackId = "mid", localPath = file.absolutePath, format = "flac", bitRate = 900u,
            sizeBytes = file.length().toULong(), pinned = true, pinSource = "test",
            downloadedAt = 1L, lastAccessedAt = 1L,
        ))
        val offline = AutoBrowseTree.loadChildrenWithTotal(
            core, parent, 0, Int.MAX_VALUE, authority, offlineOnly = true, context = ctx,
        )
        for (item in offline.items.take(2)) {
            assertTrue(AutoBrowseTree.isOfflineId(item.mediaId))
            val queue = play(item)
            assertEquals(listOf("mid"), queue.items.map { it.mediaId })
            assertEquals(0, queue.startIndex)
            assertEquals(parent to true, core.autoChildrenWithOfflineCalls.last())
        }
    }

    @Test
    fun starredLegacyPagesStayBoundedWithoutRepeatingActionsInFolders() = runTest {
        val ctx = ApplicationProvider.getApplicationContext<android.content.Context>()
        val core = FakeCoreClient()
        val parent = AutoBrowseTree.PLAYLIST_STARRED
        val nodes = (0 until 1600).map { FakeCoreClient.browseNode("track:$it", "$it", FfiAutoNodeKind.TRACK) }
        suspend fun browse(id: String) = AutoBrowseTree.loadChildrenWithTotal(
            core, id, 0, Int.MAX_VALUE, authority, context = LocalizedContext.wrap(ctx, "de"),
        ).items
        for (size in listOf(38, 39, 40, 41, 1600)) {
            core.childrenByParent[parent] = nodes.take(size)
            val items = browse(parent)
            assertTrue(items.size <= AutoTrackRange.PAGE_SIZE)
            assertEquals(listOf("Alle abspielen", "Zufall"), items.take(2).map { it.mediaMetadata.title.toString() })
            if (size > 38) {
                val nested = browse(items[2].mediaId)
                assertTrue(nested.size <= AutoTrackRange.PAGE_SIZE)
                assertTrue(nested.none { item -> StarredAction.entries.any { it.id == item.mediaId } })
            }
        }
        core.childrenByParent[parent] = emptyList()
        assertTrue(browse(parent).none { item -> StarredAction.entries.any { it.id == item.mediaId } })
    }

    @Test
    fun resolvesDriveMixStarredShuffleMoodAndGenreRadioContainers() = runTest {
        val core = FakeCoreClient()
        core.tracksById["t1"] = FakeCoreClient.sampleTrack("t1", title = "Nightcall", artist = "Kavinsky")
        core.tracksById["t2"] = FakeCoreClient.sampleTrack("t2", title = "Instant Crush", artist = "Daft Punk")
        val nodes = listOf(
            FakeCoreClient.browseNode("track:t1", "Nightcall", FfiAutoNodeKind.TRACK),
            FakeCoreClient.browseNode("track:t2", "Instant Crush", FfiAutoNodeKind.TRACK),
        )
        core.childrenByParent[AutoBrowseTree.FOR_YOU_DRIVE_MIX] = nodes
        core.childrenByParent[AutoBrowseTree.PLAYLIST_STARRED] = nodes
        core.childrenByParent[AutoBrowseTree.RADIO_SHUFFLE] = nodes
        core.childrenByParent["radio:mood:late_night_calm"] = nodes
        core.childrenByParent[AutoBrowseTree.TAB_RADIO] = listOf(
            FakeCoreClient.browseNode("radio:mood:upbeat_sunny", "Animado y soleado", FfiAutoNodeKind.RADIO_SEED),
            FakeCoreClient.browseNode("radio:mood:late_night_calm", "Calma nocturna", FfiAutoNodeKind.RADIO_SEED),
        )
        core.childrenByParent["radio:genre:Synthwave"] = nodes

        for ((containerId, expectedLabel) in listOf(
            AutoBrowseTree.FOR_YOU_DRIVE_MIX to "Drive Mix",
            AutoBrowseTree.PLAYLIST_STARRED to "Favorites",
            AutoBrowseTree.RADIO_SHUFFLE to "Library Shuffle",
            "radio:mood:late_night_calm" to "Calma nocturna",
            "radio:genre:Synthwave" to "Synthwave Radio",
        )) {
            val res = MediaLibraryResolver.resolveSetMediaItems(
                core = core,
                requestedItems = listOf(MediaItem.Builder().setMediaId(containerId).build()),
                startIndex = 0,
                startPositionMs = 0L,
                artAuthority = "org.soulbeet.app.art",
            )
            assertEquals("Expected 2 tracks for $containerId", 2, res.items.size)
            assertEquals(
                expectedLabel,
                res.items[0].mediaMetadata.extras?.getString(AutoBrowseTree.EXTRA_SOURCE_LABEL),
            )
        }
    }

    @Test
    fun deletePlaylistLocalRemovesMatchingPlaylistFromFakeCoreClient() = runTest {
        val core = FakeCoreClient()
        core.playlists.add(
            FfiPlaylist(
                id = "pl-del",
                name = "Temp Mix",
                comment = null,
                owner = "alice",
                songCount = 2L,
                durationSecs = 400L,
                coverArtId = null,
                isSmart = false,
                kind = "user",
                slug = null,
                changedAt = null,
                offlinePriority = false,
                updatedAt = 0L,
            ),
        )
        core.playlists.add(
            FfiPlaylist(
                id = "pl-keep",
                name = "Keep Mix",
                comment = null,
                owner = "alice",
                songCount = 3L,
                durationSecs = 600L,
                coverArtId = null,
                isSmart = false,
                kind = "user",
                slug = null,
                changedAt = null,
                offlinePriority = false,
                updatedAt = 0L,
            ),
        )

        assertTrue(core.deletePlaylistLocal("pl-del"))
        assertFalse(core.deletePlaylistLocal("pl-del"))
        assertEquals(listOf("pl-keep"), core.listPlaylists().map { it.id })
    }

    @Test
    fun fakeCoreClientListTracksSupportsSortingFilteringFlagsAndPagination() = runTest {
        val core = FakeCoreClient()
        core.tracksById["t1"] = FakeCoreClient.sampleTrack(
            id = "t1",
            title = "Aerodynamic",
            artist = "Daft Punk",
            album = "Discovery",
            durationSecs = 212L,
            starred = true,
            userRating = 5L,
        ).copy(playCount = 40L, year = 2001L, updatedAt = 100L)
        core.tracksById["t2"] = FakeCoreClient.sampleTrack(
            id = "t2",
            title = "Café del Mar",
            artist = "Energy 52",
            album = "Ibiza",
            durationSecs = 450L,
            starred = false,
            userRating = 4L,
        ).copy(playCount = 15L, year = 1993L, updatedAt = 300L)
        core.tracksById["t3"] = FakeCoreClient.sampleTrack(
            id = "t3",
            title = "Zebra",
            artist = "Beach House",
            album = "Teen Dream",
            durationSecs = 289L,
            starred = true,
            userRating = 3L,
        ).copy(playCount = 5L, year = null, updatedAt = 200L)
        core.offlineTracks.add(
            FfiDownloadOutcome(
                trackId = "t2",
                localPath = "/tmp/t2.flac",
                format = "flac",
                bitRate = 900u,
                sizeBytes = 10_000uL,
                pinned = true,
                pinSource = "test",
                downloadedAt = 100L,
                lastAccessedAt = 100L,
            ),
        )

        val page1 = core.listTracks(
            query = null,
            sort = FfiTrackSort.TITLE,
            ascending = true,
            offlineOnly = false,
            starredOnly = false,
            limit = 2u,
            offset = 0u,
        )
        assertEquals(3uL, page1.totalCount)
        assertEquals(listOf("t1", "t2"), page1.tracks.map { it.id })

        val page2 = core.listTracks(
            query = null,
            sort = FfiTrackSort.TITLE,
            ascending = true,
            offlineOnly = false,
            starredOnly = false,
            limit = 2u,
            offset = 2u,
        )
        assertEquals(3uL, page2.totalCount)
        assertEquals(listOf("t3"), page2.tracks.map { it.id })

        val diacritic = core.listTracks(
            query = "cafe",
            sort = FfiTrackSort.TITLE,
            ascending = true,
            offlineOnly = false,
            starredOnly = false,
            limit = 50u,
            offset = 0u,
        )
        assertEquals(1uL, diacritic.totalCount)
        assertEquals(listOf("t2"), diacritic.tracks.map { it.id })

        val punctuationOnly = core.listTracks(
            query = "!!!",
            sort = FfiTrackSort.TITLE,
            ascending = true,
            offlineOnly = false,
            starredOnly = false,
            limit = 50u,
            offset = 0u,
        )
        assertEquals(0uL, punctuationOnly.totalCount)
        assertTrue(punctuationOnly.tracks.isEmpty())

        val offlineOnly = core.listTracks(
            query = null,
            sort = FfiTrackSort.PLAY_COUNT,
            ascending = false,
            offlineOnly = true,
            starredOnly = false,
            limit = 50u,
            offset = 0u,
        )
        assertEquals(1uL, offlineOnly.totalCount)
        assertEquals(listOf("t2"), offlineOnly.tracks.map { it.id })

        val starredByYearDesc = core.listTracks(
            query = null,
            sort = FfiTrackSort.YEAR,
            ascending = false,
            offlineOnly = false,
            starredOnly = true,
            limit = 50u,
            offset = 0u,
        )
        assertEquals(2uL, starredByYearDesc.totalCount)
        assertEquals(listOf("t1", "t3"), starredByYearDesc.tracks.map { it.id })
    }

    @Test
    fun refreshTrackActionContextPreservesPendingDiscoveryUnlessStarredOrResolved() = runTest {
        val core = FakeCoreClient()
        val unflaggedTrack = FakeCoreClient.sampleTrack(
            id = "mix-preview-1",
            title = "Preview Song",
            starred = false,
            userRating = 0L,
            isDiscovery = false,
        )
        val basePreviewContext = TrackActionContext(
            trackId = "mix-preview-1",
            isPendingDiscovery = true,
            isStarred = false,
            userRating = 0,
        )

        // 1. Contextual Mix / Connect transfer before local discovery_tracks synced (or ReportRealPath=false)
        val preserved = MediaLibraryResolver.refreshTrackActionContext(
            core = core,
            baseContext = basePreviewContext,
            freshTrack = unflaggedTrack,
        )
        assertTrue(preserved.isPendingDiscovery)
        assertFalse(preserved.isStarred)

        // 2. Pending row in SQLite discovery_tracks preserves preview and attaches discoveryTrackId
        core.discoveryTracks.add(sampleDiscoveryTrack(id = "dt-pending", songId = "mix-preview-1", status = "pending"))
        val withPendingRow = MediaLibraryResolver.refreshTrackActionContext(
            core = core,
            baseContext = basePreviewContext,
            freshTrack = unflaggedTrack,
        )
        assertTrue(withPendingRow.isPendingDiscovery)
        assertEquals("dt-pending", withPendingRow.discoveryTrackId)

        // 3. Explicit promoted status in SQLite clears stale pending-discovery flag
        core.discoveryTracks.clear()
        core.discoveryTracks.add(sampleDiscoveryTrack(id = "dt-promoted", songId = "mix-preview-1", status = "promoted"))
        val afterPromote = MediaLibraryResolver.refreshTrackActionContext(
            core = core,
            baseContext = basePreviewContext,
            freshTrack = unflaggedTrack,
        )
        assertFalse(afterPromote.isPendingDiscovery)
        assertNull(afterPromote.discoveryTrackId)

        // 4. Explicit removed status in SQLite clears stale pending-discovery flag
        core.discoveryTracks.clear()
        core.discoveryTracks.add(sampleDiscoveryTrack(id = "dt-removed", songId = "mix-preview-1", status = "removed"))
        val afterRemove = MediaLibraryResolver.refreshTrackActionContext(
            core = core,
            baseContext = basePreviewContext,
            freshTrack = unflaggedTrack,
        )
        assertFalse(afterRemove.isPendingDiscovery)

        // 5. Starred track in SQLite clears pending-discovery flag even without discovery_tracks rows
        core.discoveryTracks.clear()
        val afterStar = MediaLibraryResolver.refreshTrackActionContext(
            core = core,
            baseContext = basePreviewContext,
            freshTrack = unflaggedTrack.copy(starred = true, userRating = 5L),
        )
        assertFalse(afterStar.isPendingDiscovery)
        assertTrue(afterStar.isStarred)
        assertEquals(5, afterStar.userRating)

        // 6. Late SQLite confirmation upgrades non-discovery base context to pending discovery
        val lateConfirmed = MediaLibraryResolver.refreshTrackActionContext(
            core = core,
            baseContext = TrackActionContext(
                trackId = "late-disc",
                isPendingDiscovery = false,
                isStarred = false,
            ),
            freshTrack = FakeCoreClient.sampleTrack(
                id = "late-disc",
                isDiscovery = true,
            ),
        )
        assertTrue(lateConfirmed.isPendingDiscovery)
    }

    @Test
    fun aSongOfASeasonalMixIsSeasonalUntilItIsDecided() = runTest {
        val core = FakeCoreClient()
        val fromMix = TrackActionContext("a", isPendingDiscovery = false, isStarred = false, isSeasonal = true)
        val unsynced = FakeCoreClient.sampleTrack("a")
        suspend fun fresh(track: FfiTrack) = MediaLibraryResolver.refreshTrackActionContext(core, fromMix, track)

        assertEquals(fromMix, fresh(unsynced))
        assertFalse(fresh(unsynced.copy(starred = true)).isSeasonal)
        // Its row says better what it is.
        assertTrue(fresh(unsynced.copy(isDiscovery = true)).run { isPendingDiscovery && !isSeasonal })
        core.discoveryTracks += sampleDiscoveryTrack(id = "row", songId = "a", status = "promoted")
        assertFalse(fresh(unsynced).isSeasonal)
    }

    @Test
    fun phoneQueueUsesOneBatchAndPreservesOrderAndRepeatedTracks() = runTest {
        val ids = (1..1000).map { "song-$it" } + "song-7"
        val core = FakeCoreClient().apply {
            returnTracksOutOfOrder = true
            ids.forEach { tracksById[it] = FakeCoreClient.sampleTrack(it, starred = true) }
        }
        val result = MediaLibraryResolver.resolveSetMediaItems(
            core = core,
            requestedItems = ids.map { MediaItem.Builder().setMediaId(it).build() },
            startIndex = ids.lastIndex,
            startPositionMs = 0L,
            artAuthority = authority,
        )
        assertEquals(1, core.getTracksByIdsCalls)
        assertEquals(0, core.getTrackCalls)
        assertEquals(ids, result.items.map { it.mediaId })
        assertEquals(ids.lastIndex, result.startIndex)
    }

    @Test
    fun hydrateMediaItemsRespectsRequestedDiscoveryAndExplicitlyResolvedTriageStatus() = runTest {
        val core = FakeCoreClient()
        core.tracksById["preview-unsynced"] = FakeCoreClient.sampleTrack("preview-unsynced", isDiscovery = false, starred = false)
        core.tracksById["preview-promoted"] = FakeCoreClient.sampleTrack("preview-promoted", isDiscovery = false, starred = false)
        core.tracksById["preview-starred"] = FakeCoreClient.sampleTrack("preview-starred", isDiscovery = false, starred = true)
        core.discoveryTracks.add(
            sampleDiscoveryTrack(id = "dt-p", songId = "preview-promoted", status = "promoted"),
        )

        fun requestedPreviewItem(trackId: String): MediaItem =
            MediaItem.Builder()
                .setMediaId(trackId)
                .setMediaMetadata(
                    MediaMetadata.Builder()
                        .setExtras(Bundle().apply { putBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY, true) })
                        .build(),
                )
                .build()

        val hydrated = MediaLibraryResolver.hydrateMediaItems(
            core = core,
            requestedItems = listOf(
                requestedPreviewItem("preview-unsynced"),
                requestedPreviewItem("preview-promoted"),
                requestedPreviewItem("preview-starred"),
            ),
            artAuthority = authority,
        )

        assertEquals(3, hydrated.size)
        assertTrue(
            hydrated[0].mediaMetadata.extras?.getBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY, false) == true,
        )
        assertFalse(
            hydrated[1].mediaMetadata.extras?.getBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY, false) == true,
        )
        assertFalse(
            hydrated[2].mediaMetadata.extras?.getBoolean(AutoBrowseTree.EXTRA_IS_DISCOVERY, false) == true,
        )
    }

    @Test
    fun autoMixesRefreshCoordinatorRespectsOfflineAndNotifiesOnlyWhenRefreshed() = runTest {
        val core = FakeCoreClient().apply {
            childrenByParent[AutoBrowseTree.TAB_FOR_YOU] = listOf(
                FakeCoreClient.browseNode("for_you:drive_mix", "Drive Mix", FfiAutoNodeKind.PLAYLIST),
                FakeCoreClient.browseNode("playlist:dm1", "Daily Mix 1", FfiAutoNodeKind.PLAYLIST),
            )
            childrenByParent[AutoBrowseTree.TAB_PLAYLISTS] = listOf(
                FakeCoreClient.browseNode("playlist:starred", "Favorites", FfiAutoNodeKind.PLAYLIST),
            )
        }
        var nowMs = 10_000L
        var online = true
        val notifications = mutableListOf<Pair<String, Int>>()
        val coordinator = AutoMixesRefreshCoordinator(
            minIntervalMs = 60_000L,
            clockMs = { nowMs },
            isOnline = { online },
            onNotifyChildrenChanged = { parentId, count ->
                notifications.add(parentId to count)
            },
        )

        // 1. Offline-only param skips refresh
        core.syncContextualMixesIfStaleHandler = { true }
        assertFalse(coordinator.maybeRefresh(core, offlineOnly = true))
        assertEquals(0, core.syncContextualMixesIfStaleCalls)
        assertTrue(notifications.isEmpty())

        // 2. Core offlineOnly flag skips refresh
        core.offlineOnlyFlag = true
        assertFalse(coordinator.maybeRefresh(core, offlineOnly = false))
        assertEquals(0, core.syncContextualMixesIfStaleCalls)
        core.offlineOnlyFlag = false

        // 3. Device offline skips refresh
        online = false
        assertFalse(coordinator.maybeRefresh(core, offlineOnly = false))
        assertEquals(0, core.syncContextualMixesIfStaleCalls)
        online = true

        // 4. Online + stale -> returns true and notifies TAB_FOR_YOU & TAB_PLAYLISTS
        assertTrue(coordinator.maybeRefresh(core, offlineOnly = false))
        assertEquals(1, core.syncContextualMixesIfStaleCalls)
        assertEquals(
            listOf(AutoBrowseTree.TAB_FOR_YOU to 2, AutoBrowseTree.TAB_PLAYLISTS to 1),
            notifications,
        )

        // 5. Within 60s cooldown -> skipped
        nowMs += 30_000L
        assertFalse(coordinator.maybeRefresh(core, offlineOnly = false))
        assertEquals(1, core.syncContextualMixesIfStaleCalls)
        assertEquals(2, notifications.size)

        // 6. After cooldown, when syncContextualMixesIfStale returns false -> no notification
        nowMs += 35_000L
        core.syncContextualMixesIfStaleHandler = { false }
        assertFalse(coordinator.maybeRefresh(core, offlineOnly = false))
        assertEquals(2, core.syncContextualMixesIfStaleCalls)
        assertEquals(2, notifications.size)

        // 7. After cooldown, when syncContextualMixesIfStale throws -> swallowed cleanly, no notification
        nowMs += 65_000L
        core.syncContextualMixesIfStaleHandler = { throw FfiException.Http("timeout") }
        assertFalse(coordinator.maybeRefresh(core, offlineOnly = false))
        assertEquals(3, core.syncContextualMixesIfStaleCalls)
        assertEquals(2, notifications.size)
    }

    @Test
    fun autoMixesRefreshCoordinatorEnforcesSingleFlightUnderConcurrentCalls() = runTest {
        val core = FakeCoreClient().apply {
            childrenByParent[AutoBrowseTree.TAB_FOR_YOU] = listOf(
                FakeCoreClient.browseNode("playlist:dm1", "Daily Mix 1", FfiAutoNodeKind.PLAYLIST),
            )
            syncContextualMixesIfStaleHandler = {
                delay(50L)
                true
            }
        }
        val notifications = mutableListOf<Pair<String, Int>>()
        val coordinator = AutoMixesRefreshCoordinator(
            minIntervalMs = 60_000L,
            clockMs = { 100_000L },
            isOnline = { true },
            onNotifyChildrenChanged = { parentId, count ->
                notifications.add(parentId to count)
            },
        )

        val first = async { coordinator.maybeRefresh(core, offlineOnly = false) }
        val second = async { coordinator.maybeRefresh(core, offlineOnly = false) }
        val results = listOf(first.await(), second.await())

        assertEquals(1, results.count { it })
        assertEquals(1, core.syncContextualMixesIfStaleCalls)
        assertEquals(
            listOf(AutoBrowseTree.TAB_FOR_YOU to 1, AutoBrowseTree.TAB_PLAYLISTS to 0),
            notifications,
        )
    }

    @Test
    fun autoMixesRefreshCoordinatorPropagatesCancellationAndSkipsBogusZeroOnChildError() = runTest {
        val notifications = mutableListOf<Pair<String, Int>>()
        var nowMs = 10_000L
        val coordinator = AutoMixesRefreshCoordinator(
            minIntervalMs = 60_000L,
            clockMs = { nowMs },
            isOnline = { true },
            onNotifyChildrenChanged = { parentId, count ->
                notifications.add(parentId to count)
            },
        )

        // 1. Non-cancellation error reading child count aborts without emitting bogus 0-item notifications
        val failingCore = FakeCoreClient().apply {
            syncContextualMixesIfStaleHandler = { true }
            autoChildrenWithOfflineHandler = { _, _ -> throw FfiException.Io("db busy") }
        }
        assertFalse(coordinator.maybeRefresh(failingCore, offlineOnly = false))
        assertTrue(notifications.isEmpty())

        // 2. CancellationException propagates and resets inFlight cleanly
        nowMs += 65_000L
        val cancellingCore = FakeCoreClient().apply {
            syncContextualMixesIfStaleHandler = { true }
            autoChildrenWithOfflineHandler = { _, _ -> throw kotlinx.coroutines.CancellationException("service stopped") }
        }
        var caughtCancellation = false
        try {
            coordinator.maybeRefresh(cancellingCore, offlineOnly = false)
        } catch (_: kotlinx.coroutines.CancellationException) {
            caughtCancellation = true
        }
        assertTrue(caughtCancellation)
        assertTrue(notifications.isEmpty())

        // 3. Racing Offline Only flip during sync passes core.isOfflineOnly() to autoChildrenWithOffline
        nowMs += 65_000L
        val racingCore = FakeCoreClient().apply {
            childrenByParent[AutoBrowseTree.TAB_FOR_YOU] = listOf(
                FakeCoreClient.browseNode("playlist:dm1", "Daily Mix 1", FfiAutoNodeKind.PLAYLIST),
            )
            syncContextualMixesIfStaleHandler = {
                offlineOnlyFlag = true
                true
            }
        }
        assertTrue(coordinator.maybeRefresh(racingCore, offlineOnly = false))
        assertEquals(
            listOf(AutoBrowseTree.TAB_FOR_YOU to true, AutoBrowseTree.TAB_PLAYLISTS to true),
            racingCore.autoChildrenWithOfflineCalls,
        )
        assertEquals(
            listOf(AutoBrowseTree.TAB_FOR_YOU to 1, AutoBrowseTree.TAB_PLAYLISTS to 0),
            notifications,
        )
    }

    private fun sampleDiscoveryTrack(
        id: String,
        songId: String,
        status: String,
    ): FfiDiscoveryTrack = FfiDiscoveryTrack(
        id = id,
        songId = songId,
        artist = "Preview Artist",
        title = "Preview Song",
        album = "Preview Album",
        folderPath = "Discovery/Balanced",
        profileSlug = "balanced",
        mixSlug = null,
        status = status,
        createdAt = null,
        expiresAt = null,
        reasonJson = null,
        excludeFromCoreTaste = true,
        updatedAt = 1_700_000_000L,
    )
}
