package org.soulbeet.media

import android.os.Bundle
import android.provider.MediaStore
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.MediaItem
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.media3.session.SessionError
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.runTest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiArtist
import org.soulbeet.core.FfiAutoNodeKind
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiEndlessFeel
import org.soulbeet.core.FfiEndlessRequest
import org.soulbeet.core.FfiEndlessResponse
import org.soulbeet.core.FfiEndlessTrack
import org.soulbeet.core.FfiPersistedPlaybackSession
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiVoiceMatchKind
import org.soulbeet.core.FfiVoiceMatchResult
import org.soulbeet.corebindings.SoulbeetCoreProvider

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class AutoQueueTest {
    private val authority = "org.soulbeet.app.art"
    private val playlist = "playlist:evening"
    private val core = FakeCoreClient()
    @get:Rule val files = TemporaryFolder()

    @After
    fun clearProvider() = SoulbeetCoreProvider.clear()

    private fun seed(ids: List<String>) {
        core.childrenByParent[playlist] = ids.map { id ->
            core.tracksById[id] = FakeCoreClient.sampleTrack(id, coverArtId = null)
            FakeCoreClient.browseNode("track:$id", "Song $id", FfiAutoNodeKind.TRACK)
        }
    }

    private fun download(id: String) = files.newFile().apply {
        writeBytes(byteArrayOf(1, 2, 3))
        core.offlineTracks.add(FfiDownloadOutcome(id, absolutePath, "flac", null, 3uL, true, null, 0L, 0L))
    }

    private suspend fun select(id: String) = MediaLibraryResolver.resolveSetMediaItems(
        core, listOf(MediaItem.Builder().setMediaId(id).build()), C.INDEX_UNSET, C.TIME_UNSET, authority,
    )

    @Test
    fun laterPagesAndLegacyFoldersResolveTheExactDuplicateOrRejectAStalePosition() = runTest {
        val ids = List(500) { if (it == 498) "b" else "a" }
        seed(ids)
        val page = AutoBrowseTree.loadChildrenWithTotal(core, playlist, 19, 25, authority)
        assertEquals(500, page.totalCount)
        val last = page.items.last().mediaId
        assertFalse(last == page.items.first().mediaId)
        val folders = AutoBrowseTree.loadChildren(core, playlist, 0, Int.MAX_VALUE, authority)
        assertEquals(13, folders.size)
        val folder = folders.last()
        assertTrue(folder.mediaMetadata.isBrowsable == true)
        val legacyPage = AutoBrowseTree.loadChildren(core, folder.mediaId, 0, Int.MAX_VALUE, authority)
        assertEquals(last, legacyPage.last().mediaId)
        assertEquals(last, MediaLibraryResolver.resolveItemById(core, last, authority)?.mediaId)
        val queue = select(last)
        assertEquals(ids, queue.items.map { it.mediaId })
        assertEquals(499, queue.startIndex)
        assertEquals(ids, select(playlist).items.map { it.mediaId })
        seed(ids.dropLast(2) + listOf("a", "b"))
        assertTrue(select(last).items.isEmpty())
    }

    @Test
    fun nestedBrowseRangesKeepAllRowsReachableAndResolveTheirParent() = runTest {
        val parent = "az_album:e-h:0:30"
        val id = "$parent:0:15"
        core.childrenByParent[parent] = listOf(FakeCoreClient.browseNode(id, "E–F", FfiAutoNodeKind.FOLDER))
        val resolved = MediaLibraryResolver.resolveItemById(core, "offline:$id", authority)
        assertEquals("offline:$id", resolved?.mediaId)
        assertEquals(parent to true, core.autoChildrenWithOfflineCalls.single())

        val downloads = AutoBrowseTree.LIB_OFFLINE
        val topLevel = AutoTrackRange.folders(downloads, 0, 10_000)
        assertTrue(topLevel.size <= AutoTrackRange.PAGE_SIZE)
        val last = requireNotNull(AutoTrackRange.parse(topLevel.last().mediaId))
        assertEquals(10_000, last.endExclusive)
        assertEquals(downloads, last.parent)
    }

    @Test
    fun offlineBrowseVoiceAndQueueUseTheSameScopeWithEitherOrBothFlags() = runTest {
        seed(listOf("a", "b", "a"))
        val file = download("a")
        val rows = core.childrenByParent.getValue(playlist)
        core.autoChildrenWithOfflineHandler = { parent, offline ->
            when (parent) {
                AutoBrowseTree.TAB_PLAYLISTS -> listOf(
                    FakeCoreClient.browseNode(playlist, "Evening", FfiAutoNodeKind.PLAYLIST, playable = true),
                )
                playlist -> rows.filter { !offline || it.id == "track:a" }
                else -> emptyList()
            }
        }
        core.voiceSearchHandler = {
            FfiVoiceMatchResult(FfiVoiceMatchKind.PLAYLIST, "evening", "Evening", listOf("a", "b"), 0uL)
        }
        for (global in listOf(false, true)) {
            core.offlineOnlyFlag = global
            for (requested in listOf(false, true)) {
                val local = global || requested
                val expected = if (local) listOf("a", "a") else listOf("a", "b", "a")
                val tile = AutoBrowseTree.loadChildren(
                    core, AutoBrowseTree.TAB_PLAYLISTS, 0, 20, authority, requested,
                ).single()
                assertEquals(expected, select(tile.mediaId).items.map { it.mediaId })
                val children = AutoBrowseTree.loadChildren(core, tile.mediaId, 0, 20, authority)
                val queue = select(children.last().mediaId)
                assertEquals(expected, queue.items.map { it.mediaId })
                assertEquals(expected.lastIndex, queue.startIndex)
                val voice = MediaLibraryResolver.executeVoiceSearch(core, "evening", authority, requested)
                assertEquals("evening" to local, core.voiceSearchCalls.last())
                assertEquals(expected.distinct(), voice.map { AutoBrowseTree.resolveTrackId(it) })
                assertEquals(local, AutoBrowseTree.isOfflineId(voice.first().mediaId))
                assertEquals(
                    local,
                    select(voice.first().mediaId).items.single().mediaMetadata.extras!!
                        .getBoolean(AutoBrowseTree.EXTRA_OFFLINE_ONLY),
                )
            }
        }
        core.offlineOnlyFlag = false
        file.writeBytes(byteArrayOf(1))
        assertTrue(select("offline:a").items.isEmpty())
        assertTrue(select("offline:$playlist").items.isEmpty())
        assertTrue(MediaLibraryResolver.executeVoiceSearch(core, "evening", authority, true).isEmpty())
    }

    @Test
    fun missingTracksCannotShiftSavedTimeOntoAnotherSong() = runTest {
        val ids = listOf("evicted", "a", "b", "a", "c")
        seed(ids)
        listOf("a", "b", "c").forEach { download(it) }
        val items = ids.map { MediaItem.Builder().setMediaId(it).build() }
        suspend fun play(index: Int) = MediaLibraryResolver.resolveSetMediaItems(
            core, items, index, 42_000L, authority, offlineScope = true,
        )
        val selected = play(3)
        assertEquals(2, selected.startIndex)
        assertEquals("a", selected.items[selected.startIndex].mediaId)
        assertEquals(42_000L, selected.startPositionMs)
        assertTrue(play(0).items.isEmpty())
    }

    @Test
    fun offlinePlaybackNeverOpensAStreamAfterEviction() = runTest {
        seed(listOf("a"))
        val file = download("a")
        val uri = select("offline:a").items.single().localConfiguration!!.uri
        assertTrue(file.delete())
        core.playbackSourceHandler = { _, _ ->
            FfiPlaybackSource.StreamUrl("https://music.example.com/a", "opus", 160u, emptyList())
        }
        val source = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core }).createDataSource()
        assertThrows(OfflineTrackUnavailableException::class.java) { source.open(DataSpec(uri)) }
        assertEquals(listOf("a" to true), core.playbackSourceCalls)
    }

    @Test
    fun endlessKeepsTheCarScopeWhenThePhoneIsOnlineAndRejectsLateOnlinePicks() = runTest {
        seed(listOf("last", "next", "missing"))
        download("last")
        val next = download("next")
        val request = FfiEndlessRequest(listOf("last"), emptyList(), listOf("last"), null, 2u, false)
        val response = FfiEndlessResponse(
            listOf("last", "next", "missing").map { id ->
                FfiEndlessTrack(
                    songId = id, title = id, artist = "Artist", album = null, albumId = null,
                    coverArtId = null, duration = 180L, rating = 0u, starred = false, isDiscovery = false,
                    reasonLabel = "Similar vibe", rgTrackGain = null, rgAlbumGain = null,
                    rgTrackPeak = null, rgAlbumPeak = null, score = 0f,
                )
            },
            FfiEndlessFeel.BALANCED,
            false,
        )
        core.endlessNextHandler = { response }
        for (global in listOf(false, true)) {
            core.offlineOnlyFlag = global
            for (host in listOf(false, true)) {
                val items = requireNotNull(EndlessQueueHelper.loadRefillItems(core, request, authority) { host })
                val offline = host || global
                assertEquals(offline, core.endlessNextScopes.last())
                assertEquals(global, core.isOfflineOnly())
                assertEquals(if (offline) listOf("next") else listOf("next", "missing"), items.map { it.mediaId })
                val added = items.first()
                assertTrue(AutoBrowseTree.isEndlessFromExtras(added.mediaMetadata.extras))
                assertEquals(offline, added.mediaMetadata.extras!!.getBoolean(AutoBrowseTree.EXTRA_OFFLINE_ONLY))
                assertEquals(
                    if (offline) "1" else null,
                    added.localConfiguration!!.uri.getQueryParameter(SoulbeetDataSourceFactory.PARAM_OFFLINE),
                )
            }
        }

        core.offlineOnlyFlag = false
        core.endlessNextHandler = {
            core.offlineOnlyFlag = true
            response
        }
        assertNull(EndlessQueueHelper.loadRefillItems(core, request, authority) { false })
        var active: Boolean? = true
        core.endlessNextHandler = {
            active = null
            response
        }
        assertNull(EndlessQueueHelper.loadRefillItems(core, request, authority) { active })
        assertTrue(next.delete())
        assertTrue(requireNotNull(EndlessQueueHelper.loadRefillItems(core, request, authority) { true }).isEmpty())
    }

    @Test
    fun structuredSongAndSpokenRadioUseTheirOwnPlaybackPaths() = runTest {
        val extras = Bundle().apply {
            putString(MediaStore.EXTRA_MEDIA_FOCUS, MediaStore.Audio.Media.ENTRY_CONTENT_TYPE)
            putString(MediaStore.EXTRA_MEDIA_ARTIST, "Daft Punk")
            putString(MediaStore.EXTRA_MEDIA_TITLE, "Get Lucky")
        }
        fun request(text: String) = MediaItem.Builder().setRequestMetadata(
            MediaItem.RequestMetadata.Builder().setSearchQuery(text).setExtras(extras).build(),
        ).build()
        assertEquals("song Get Lucky by Daft Punk", MediaLibraryResolver.voiceQuery(request("play this")))
        extras.putString(MediaStore.EXTRA_MEDIA_FOCUS, MediaStore.Audio.Artists.ENTRY_CONTENT_TYPE)
        assertEquals("artist Daft Punk", MediaLibraryResolver.voiceQuery(request("play this")))
        val spoken = request("Play Daft Punk Radio")
        assertEquals("Play Daft Punk Radio", MediaLibraryResolver.voiceQuery(spoken))
        core.artistsById["dp"] = FfiArtist("dp", "Daft Punk", 4L, null, true, null, 1L)
        core.voiceSearchHandler = {
            FfiVoiceMatchResult(FfiVoiceMatchKind.ARTIST, "radio:artist:dp", "Daft Punk Radio", emptyList(), 0uL)
        }
        val seeds = mutableListOf<String?>()
        core.startRadioHandler = { _, artist, _ ->
            seeds.add(artist)
            listOf(
                FfiEndlessTrack(
                    songId = "one", title = "One", artist = "Daft Punk", album = null, albumId = null,
                    coverArtId = null, duration = 180L, rating = 0u, starred = false, isDiscovery = false,
                    reasonLabel = "", rgTrackGain = null, rgAlbumGain = null, rgTrackPeak = null,
                    rgAlbumPeak = null, score = 0f,
                ),
            )
        }
        val voice = MediaLibraryResolver.resolveSetMediaItems(core, listOf(spoken), 0, C.TIME_UNSET, authority)
        assertEquals(listOf("one"), voice.items.map { it.mediaId })
        assertEquals(listOf("one"), select("radio:artist:dp").items.map { it.mediaId })
        assertTrue(select("offline:radio:artist:dp").items.isEmpty())
        assertEquals(listOf("Daft Punk", "Daft Punk"), seeds)
    }

    @Test
    fun recentAndForYouRestoreTheSavedQueueButIgnoreAnOutdatedCard() = runTest {
        seed(listOf("a", "b"))
        core.persistedSession = FfiPersistedPlaybackSession(
            listOf("a", "b"), 1u, 42_000uL, false, "Evening", 100L,
        )
        val id = "for_you:resume:b"
        core.childrenByParent[AutoBrowseTree.TAB_FOR_YOU] = listOf(
            FakeCoreClient.browseNode(id, "Song b", FfiAutoNodeKind.TRACK),
        )
        for (parent in listOf(AutoBrowseTree.RECENT_ROOT_ID, AutoBrowseTree.TAB_FOR_YOU)) {
            val card = AutoBrowseTree.loadChildren(core, parent, 0, 1, authority).single()
            assertEquals(id, card.mediaId)
            val queue = select(card.mediaId)
            assertTrue(queue.isResumption)
            assertEquals(listOf("a", "b"), queue.items.map { it.mediaId })
            assertEquals(1, queue.startIndex)
            assertEquals(42_000L, queue.startPositionMs)
        }
        core.persistedSession = null
        assertTrue(select(id).items.isEmpty())
    }

    @Test
    fun startupAndSetupCompleteEverySearchExactlyOnceAndExposeDifferentGuidance() = runTest {
        SoulbeetCoreProvider.clear()
        val notifications = mutableListOf<Int>()
        suspend fun search(load: suspend () -> Int?) =
            AutoLibraryState.completeSearch(load) { count -> notifications.add(count) }
        assertEquals(SessionError.ERROR_INVALID_STATE, search { SoulbeetCoreProvider.awaitOrNull(1)?.let { 1 } }?.code)
        val opening = AutoLibraryState.unavailablePage(AutoBrowseTree.ROOT_ID, 0, 20).single()
        assertEquals("Opening Soulbeet", opening.mediaMetadata.title)
        assertTrue(AutoLibraryState.supportsSearch())
        SoulbeetCoreProvider.markUnconfigured()
        assertFalse(AutoLibraryState.supportsSearch())
        val signedOut = AutoLibraryState.unavailablePage(AutoBrowseTree.ROOT_ID, 0, 20).single()
        assertEquals("Set up Soulbeet", signedOut.mediaMetadata.title)
        assertEquals(signedOut.mediaMetadata.title, signedOut.mediaMetadata.displayTitle)
        assertEquals("When parked, sign in on your phone.", signedOut.mediaMetadata.subtitle)
        assertFalse(signedOut.mediaMetadata.isPlayable == true)
        assertTrue(AutoLibraryState.unavailablePage(AutoBrowseTree.RECENT_ROOT_ID, 0, 20).isEmpty())
        assertEquals(SessionError.ERROR_SESSION_SETUP_REQUIRED, search { null }?.code)
        assertEquals(SessionError.ERROR_IO, search { error("Unavailable") }?.code)
        SoulbeetCoreProvider.install(core)
        assertSame(core, SoulbeetCoreProvider.clients.value)
        assertTrue(AutoLibraryState.supportsSearch())
        assertNull(search { 2 })
        assertEquals(listOf(0, 0, 0, 2), notifications)
        val empty = AutoBrowseTree.loadChildren(core, AutoBrowseTree.TAB_FOR_YOU, 0, 25, authority).single()
        val downloads = AutoBrowseTree.loadChildren(core, AutoBrowseTree.LIB_OFFLINE, 0, 25, authority).single()
        assertEquals("Your library is empty", empty.mediaMetadata.title)
        assertEquals("No downloads yet", downloads.mediaMetadata.title)
        assertFalse(downloads.mediaMetadata.isPlayable == true)
    }

    @Test
    fun oneStalePrivateCacheFileDoesNotBreakOfflineDownloadsTapOrVoicePlayMusicFallback() = runTest {
        val ids = listOf("stale", "valid-1", "valid-2")
        val staleFile = download("stale")
        download("valid-1")
        download("valid-2")
        for (id in ids) {
            core.tracksById[id] = FakeCoreClient.sampleTrack(id, coverArtId = null)
        }
        core.childrenByParent[AutoBrowseTree.LIB_OFFLINE] = ids.map { id ->
            FakeCoreClient.browseNode("track:$id", "Song $id", FfiAutoNodeKind.TRACK, isOfflineReady = true)
        }
        core.childrenByParent[playlist] = ids.map { id ->
            FakeCoreClient.browseNode("track:$id", "Song $id", FfiAutoNodeKind.TRACK, isOfflineReady = true)
        }

        // Delete one private cached file while SQLite still lists it.
        assertTrue(staleFile.delete())

        // Tapping another valid track in lib:offline must still succeed and skip only the missing track.
        val offlineRows = AutoBrowseTree.loadChildren(core, AutoBrowseTree.LIB_OFFLINE, 0, 10, authority, offlineOnly = true)
        val validTwoRow = offlineRows.last()
        val offlineQueue = MediaLibraryResolver.resolveSetMediaItems(
            core, listOf(validTwoRow), C.INDEX_UNSET, C.TIME_UNSET, authority, offlineScope = true,
        )
        assertEquals(listOf("valid-1", "valid-2"), offlineQueue.items.map { it.mediaId })
        assertEquals(1, offlineQueue.startIndex)

        // Generic voice "play music" offline fallback must also succeed with the valid tracks.
        val genericOffline = MediaLibraryResolver.resolveSetMediaItems(
            core, listOf(MediaItem.Builder().setMediaId("").build()), C.INDEX_UNSET, C.TIME_UNSET, authority, offlineScope = true,
        )
        assertEquals(listOf("valid-1", "valid-2"), genericOffline.items.map { it.mediaId })
        assertEquals(0, genericOffline.startIndex)

        // Positioned playlist tap MUST still reject when an earlier track is missing so it never shifts occurrences.
        val playlistRows = AutoBrowseTree.loadChildren(core, playlist, 0, 10, authority, offlineOnly = true)
        val positionedTap = playlistRows[2]
        val rejected = MediaLibraryResolver.resolveSetMediaItems(
            core, listOf(positionedTap), C.INDEX_UNSET, C.TIME_UNSET, authority, offlineScope = true,
        )
        assertTrue(rejected.items.isEmpty())
    }

    @kotlin.OptIn(ExperimentalCoroutinesApi::class)
    @Test
    fun signOutClearMarksUnconfiguredBeforeClientsEmitsNull() = runTest {
        SoulbeetCoreProvider.install(core)
        val observedUnconfigured = mutableListOf<Boolean>()
        val observedSupportsSearch = mutableListOf<Boolean>()

        val job = launch(UnconfinedTestDispatcher(testScheduler)) {
            SoulbeetCoreProvider.clients.drop(1).collect { client ->
                if (client == null) {
                    observedUnconfigured.add(SoulbeetCoreProvider.isExplicitlyUnconfigured())
                    observedSupportsSearch.add(AutoLibraryState.supportsSearch())
                }
            }
        }
        try {
            SoulbeetCoreProvider.clear(closeExisting = true, markUnconfigured = true)
            assertEquals(listOf(true), observedUnconfigured)
            assertEquals(listOf(false), observedSupportsSearch)
        } finally {
            job.cancel()
        }
    }
}
