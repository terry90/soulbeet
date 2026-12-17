package org.soulbeet.media

import android.content.ContentProvider
import android.content.ContentValues
import android.database.Cursor
import android.net.Uri
import android.os.ParcelFileDescriptor
import androidx.annotation.OptIn
import androidx.media3.common.C
import androidx.media3.common.util.UnstableApi
import androidx.media3.datasource.DataSpec
import androidx.test.core.app.ApplicationProvider
import kotlinx.coroutines.test.runTest
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.soulbeet.core.FfiAutoNodeKind
import org.soulbeet.core.FfiDownloadOutcome
import org.soulbeet.core.FfiPlaybackSource
import java.io.File
import java.io.FileNotFoundException

@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class SharedAudioPlaybackTest {
    @get:Rule val folder = TemporaryFolder()
    private val document = Uri.parse("content://org.soulbeet.documents/tree/sd%3AMusic/document/sd%3AMusic%2FA%20B.flac")
    private val payload = byteArrayOf(1, 2, 3, 4, 5, 6)
    private val core = FakeCoreClient()
    private val spec = DataSpec(SoulbeetDataSourceFactory.trackUri("song"))
    private val seek = spec.subrange(2L, 3L)

    class AudioProvider : ContentProvider() {
        lateinit var file: File
        lateinit var document: Uri
        var revoked = false
        var invalidUri = false

        override fun onCreate() = true
        override fun getType(uri: Uri) = "audio/flac"
        override fun openFile(uri: Uri, mode: String): ParcelFileDescriptor {
            if (invalidUri) throw IllegalArgumentException("Invalid document URI")
            if (revoked || mode != "r") throw SecurityException("No read permission")
            if (uri != document) throw FileNotFoundException()
            return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY)
        }

        override fun query(uri: Uri, projection: Array<out String>?, selection: String?,
            selectionArgs: Array<out String>?, sortOrder: String?): Cursor? = null
        override fun insert(uri: Uri, values: ContentValues?): Uri = error("Read only")
        override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?): Int = error("Read only")
        override fun update(uri: Uri, values: ContentValues?, selection: String?,
            selectionArgs: Array<out String>?): Int = error("Read only")
    }

    private fun registerDocument(): AudioProvider {
        val provider = Robolectric.setupContentProvider(AudioProvider::class.java, requireNotNull(document.authority))
        provider.document = document
        provider.file = folder.newFile().apply { writeBytes(payload) }
        core.playbackSourceHandler = { _, _ -> FfiPlaybackSource.LocalFile(document.toString(), "flac", null) }
        return provider
    }

    private fun factory() = SoulbeetDataSourceFactory(ApplicationProvider.getApplicationContext(), { core })

    @Test
    fun documentAndPrivateFileBothSupportPinnedByteRangeSeeks() {
        val provider = registerDocument()
        core.setOfflineOnly(true)
        for (path in listOf(document.toString(), provider.file.absolutePath)) {
            core.playbackSourceCalls.clear()
            core.playbackSourceHandler = { _, _ -> FfiPlaybackSource.LocalFile(path, "flac", null) }
            val factory = factory()
            val source = factory.createDataSource()
            try {
                assertEquals(payload.size.toLong(), source.open(spec))
                assertEquals(if (path == document.toString()) document else Uri.fromFile(provider.file), source.uri)
                assertEquals(true, factory.isPinnedLocalFile("song"))
                source.close()
                assertEquals(3L, source.open(seek))
                val bytes = ByteArray(3)
                assertEquals(3, source.read(bytes, 0, bytes.size))
                assertArrayEquals(byteArrayOf(3, 4, 5), bytes)
                assertEquals(C.RESULT_END_OF_INPUT, source.read(bytes, 0, bytes.size))
                assertEquals(listOf("song" to true), core.playbackSourceCalls)
            } finally {
                source.close()
            }
        }
    }

    @Test
    fun revokedDocumentCannotReuseItsPinOrStartAStreamOffline() {
        val provider = registerDocument()
        val factory = factory()
        val source = factory.createDataSource()
        source.open(spec)
        source.close()
        provider.revoked = true
        core.setOfflineOnly(true)
        core.playbackSourceHandler = { _, _ ->
            FfiPlaybackSource.StreamUrl("https://music.example.com/song", "flac", null, emptyList())
        }
        assertThrows(OfflineTrackUnavailableException::class.java) { source.open(seek) }
        assertNull(factory.isPinnedLocalFile("song"))
        assertEquals(listOf("song" to false, "song" to true), core.playbackSourceCalls)
    }

    @Test
    fun accessLostAfterResolutionIsReportedAsAnOfflineMiss() {
        registerDocument().revoked = true
        val factory = factory()
        val source = factory.createDataSource()
        assertThrows(OfflineTrackUnavailableException::class.java) { source.open(spec) }
        assertNull(factory.isPinnedLocalFile("song"))
        assertNull(source.uri)
    }

    @Test
    fun verifiedDocumentsAreAvailableInDownloadsAndOfflineResumption() = runTest {
        registerDocument()
        val download = FfiDownloadOutcome("song", document.toString(), "flac", null, 6uL, true, null, 0L, 0L)
        assertTrue(download.isPlayableOffline())
        assertFalse(download.copy(sizeBytes = 0uL).isPlayableOffline())
        assertFalse(download.copy(localPath = "content:///missing").isPlayableOffline())
        core.setOfflineOnly(true)
        core.offlineTracks.add(download)
        core.tracksById["song"] = FakeCoreClient.sampleTrack("song", coverArtId = null)
        core.childrenByParent[AutoBrowseTree.LIB_OFFLINE] = listOf(
            FakeCoreClient.browseNode("track:song", "Song", FfiAutoNodeKind.TRACK, isOfflineReady = true),
        )
        val art = "org.soulbeet.art"
        val rows = AutoBrowseTree.loadChildren(core, AutoBrowseTree.LIB_OFFLINE, 0, 10, art)
        val queue = MediaLibraryResolver.resolveSetMediaItems(core, rows, C.INDEX_UNSET, C.TIME_UNSET, art)
        assertEquals("song", queue.items.single().mediaId)
        PlaybackSessionStore.saveSession(core, listOf("song"), 0, 12_000L, false, "Downloads")
        val restored = requireNotNull(PlaybackSessionStore.restoreSession(core, art))
        assertEquals(12_000L, restored.startPositionMs)
        val item = restored.items.single()
        assertTrue(requireNotNull(item.mediaMetadata.extras).getBoolean(AutoBrowseTree.EXTRA_IS_OFFLINE_CACHED))
        val uri = requireNotNull(item.localConfiguration).uri
        assertEquals("1", uri.getQueryParameter(SoulbeetDataSourceFactory.PARAM_OFFLINE))
        val source = factory().createDataSource()
        try {
            source.open(DataSpec(uri))
            assertEquals(document, source.uri)
        } finally {
            source.close()
        }
        // The core removes inaccessible documents from the available list.
        core.offlineTracks.clear()
        assertNull(PlaybackSessionStore.restoreSession(core, art))
    }

    @Test
    fun illegalArgumentFromContentProviderIsHandledAsOfflineMissInOpenAndCanReopen() {
        // 1. open() catches IllegalArgumentException from ContentDataSource and invalidates pin.
        val provider = registerDocument()
        provider.invalidUri = true
        val openFactory = factory()
        val openSource = openFactory.createDataSource()
        assertThrows(OfflineTrackUnavailableException::class.java) { openSource.open(spec) }
        assertNull(openFactory.isPinnedLocalFile("song"))
        assertNull(openSource.uri)

        // 2. canReopen() catches IllegalArgumentException on nonzero seek and invalidates pin.
        provider.invalidUri = false
        val seekFactory = factory()
        val seekSource = seekFactory.createDataSource()
        seekSource.open(spec)
        seekSource.close()
        assertEquals(true, seekFactory.isPinnedLocalFile("song"))

        provider.invalidUri = true
        core.setOfflineOnly(true)
        core.playbackSourceHandler = { _, _ ->
            FfiPlaybackSource.StreamUrl("https://music.example.com/song", "flac", null, emptyList())
        }
        assertThrows(OfflineTrackUnavailableException::class.java) { seekSource.open(seek) }
        assertNull(seekFactory.isPinnedLocalFile("song"))
    }
}
