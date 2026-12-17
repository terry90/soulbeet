package org.soulbeet.app.data

import android.app.Application
import android.content.ContentProvider
import android.content.ContentValues
import android.database.MatrixCursor
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import androidx.test.core.app.ApplicationProvider
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], application = Application::class)
class DeviceAudioStorageTest {
    private val context = ApplicationProvider.getApplicationContext<Application>()
    private val authority = "com.android.externalstorage.documents"
    private val folder = "primary:Music/Soulbeet"
    private val tree = DocumentsContract.buildTreeDocumentUri(authority, folder)
    private fun document(name: String) = DocumentsContract.buildDocumentUriUsingTree(tree, "$folder/$name").toString()

    class TestProvider : ContentProvider() {
        var revoked = false
        var listings = 0

        override fun onCreate() = true
        override fun getType(uri: Uri) = "audio/flac"
        override fun insert(uri: Uri, values: ContentValues?) = error("No inserts expected")
        override fun update(uri: Uri, values: ContentValues?, selection: String?, selectionArgs: Array<out String>?) =
            error("No updates expected")
        override fun delete(uri: Uri, selection: String?, selectionArgs: Array<out String>?) =
            error("No deletes expected")

        override fun query(
            uri: Uri, projection: Array<out String>?, selection: String?,
            selectionArgs: Array<out String>?, sortOrder: String?,
        ): MatrixCursor {
            if (revoked) throw SecurityException()
            val folder = DocumentsContract.getTreeDocumentId(uri)
            val columns = requireNotNull(projection)
            return MatrixCursor(columns).apply {
                when (columns.first()) {
                    Document.COLUMN_MIME_TYPE -> addRow(arrayOf(Document.MIME_TYPE_DIR, Document.FLAG_DIR_SUPPORTS_CREATE))
                    Document.COLUMN_DOCUMENT_ID -> {
                        listings++
                        addRow(arrayOf("$folder/One.flac", 321L))
                        addRow(arrayOf("$folder/Two.flac", 432L))
                        addRow(arrayOf("$folder/Other.flac", 999L))
                    }
                    Document.COLUMN_SIZE -> if (uri.lastPathSegment == "$folder/One.flac") addRow(arrayOf(321L, 123L))
                }
            }
        }
    }

    @Test
    fun previouslyChosenFolderStillPlaysAfterSwitchingToPrivateStorage() {
        val provider = Robolectric.setupContentProvider(TestProvider::class.java, authority)
        val storage = DeviceAudioStorage(context) { null }
        val shared = DeviceAudioStorage(context) { tree.toString() }
        assertEquals(null, storage.destination())
        assertEquals(tree.toString(), shared.destination())
        val one = document("One.flac")
        val batch = listOf(document("Two.flac"), document("gone.flac"), one, one)
        assertEquals(listOf(321L), storage.sizes(listOf(one)))
        assertEquals(0, provider.listings)
        assertEquals(listOf(432L, -1L, 321L, 321L), storage.sizes(batch))
        assertEquals(1, provider.listings)
        assertFalse(storage.remove(document("Other.flac")))
        provider.revoked = true
        assertEquals("", shared.destination())
        assertEquals("", DeviceAudioStorage(context) { error("Unavailable") }.destination())
        assertEquals(List(batch.size) { -2L }, storage.sizes(batch))
        assertEquals(listOf(-2L), storage.sizes(listOf(one)))
        assertFalse(DeviceAudioStorage.canWrite(context.contentResolver, tree))
    }

    @Test
    fun signOutReleasesSharedFolderAccess() {
        Robolectric.setupContentProvider(TestProvider::class.java, authority)
        val storage = DeviceAudioStorage(context) { null }
        storage.retainFolder(tree)
        val previous = DocumentsContract.buildTreeDocumentUri(authority, "primary:Music/Saved")
        storage.retainFolder(previous)
        val grants = setOf(tree, previous)
        assertEquals(grants, context.contentResolver.persistedUriPermissions.map { it.uri }.toSet())
        storage.forgetFolders()
        assertFalse(context.contentResolver.persistedUriPermissions.any { it.uri in grants })
    }

    @Test
    fun pickerAcceptsOnlyVisibleFoldersOnDevice() {
        Robolectric.setupContentProvider(TestProvider::class.java, authority)
        assertTrue(DeviceAudioStorage.canWrite(context.contentResolver, tree))
        assertEquals("Music/Soulbeet", DeviceAudioStorage.folderName(tree))
        for (invalid in listOf("primary:", "primary:Android/data", "primary:Music/.hidden", "primary:Music/../Pictures")) {
            assertFalse(DeviceAudioStorage.canWrite(context.contentResolver, DocumentsContract.buildTreeDocumentUri(authority, invalid)))
        }
        assertFalse(DeviceAudioStorage.canWrite(context.contentResolver, DocumentsContract.buildTreeDocumentUri("cloud", folder)))
    }

    @Test
    fun audioNamesAreReadableBoundedAndSafeForStorage() {
        val name = DeviceAudioStorage.audioName("../A/B", "🎵".repeat(100), "FLAC", "12345678-9")
        assertTrue(name.startsWith("A B – 🎵"))
        assertTrue(name.endsWith(" [12345678].flac"))
        assertTrue(name.toByteArray().size <= 255)
        assertEquals(name, String(name.toByteArray()))
        assertThrows(IllegalArgumentException::class.java) {
            DeviceAudioStorage.audioName("Artist", "Title", "../flac", "12345678")
        }
    }
}
