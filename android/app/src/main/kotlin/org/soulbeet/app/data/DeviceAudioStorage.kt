package org.soulbeet.app.data

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import java.io.File
import java.util.UUID
import org.soulbeet.core.SharedAudioStorage

/** The system picker grants access to a folder, never the device's whole music library. */
internal class DeviceAudioStorage(
    private val context: Context,
    private val selectedFolder: () -> String?,
) : SharedAudioStorage {
    private val resolver get() = context.contentResolver
    private val owned by lazy { context.getSharedPreferences("published_audio", Context.MODE_PRIVATE) }

    fun retainFolder(tree: Uri) {
        require(canWrite(resolver, tree))
        resolver.takePersistableUriPermission(
            tree, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
        )
    }

    /** Sign-out clears the private library. Leave the music, but forget its paths and grants. */
    fun forgetFolders() {
        owned.edit().clear().apply()
        // Releasing a grant can mutate the resolver's permission list.
        for (permission in resolver.persistedUriPermissions.toList()) {
            val tree = permission.uri
            if (tree.authority != AUTHORITY || !DocumentsContract.isTreeUri(tree)) continue
            try {
                resolver.releasePersistableUriPermission(
                    tree, Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION,
                )
            } catch (_: SecurityException) {
                // The user may already have revoked this grant in Android settings.
            }
        }
    }

    // Null means the listener chose private storage. A failed preference read or lost
    // grant must stop the transfer before any audio is downloaded.
    override fun destination(): String? = try {
        selectedFolder()?.let { if (canWrite(resolver, Uri.parse(it))) it else "" }
    } catch (_: Exception) {
        ""
    }

    override fun publish(
        destination: String,
        sourcePath: String,
        artist: String,
        title: String,
        format: String,
    ): String? {
        var created: Uri? = null
        try {
            val tree = Uri.parse(destination)
            if (!canWrite(resolver, tree)) return null
            val id = UUID.randomUUID().toString()
            val name = audioName(artist, title, format, id)
            // Expose an audio extension to the system scanner only after the copy completes.
            val temp = DocumentsContract.createDocument(
                resolver, folderDocument(tree), "application/octet-stream", "$id.part",
            ) ?: return null
            created = temp
            val source = File(sourcePath)
            source.inputStream().use { input ->
                checkNotNull(resolver.openOutputStream(temp, "w")).use { output ->
                    check(input.copyTo(output, 128 * 1024) == source.length())
                }
            }
            val finished = checkNotNull(DocumentsContract.renameDocument(resolver, temp, name))
            created = finished
            val stamp = checkNotNull(fileStamp(finished))
            check(stamp.size == source.length())
            check(owned.edit().putString(finished.toString(), stamp.key).commit())
            return finished.toString()
        } catch (_: Exception) {
            created?.let { runCatching { DocumentsContract.deleteDocument(resolver, it) } }
            return null
        }
    }

    override fun sizes(uris: List<String>): List<Long> {
        val result = MutableList(uris.size) { INACCESSIBLE }
        // A single lookup is frequent during playback. During a library refresh, query each
        // directory once, including folders selected before the current one.
        val groups = uris.indices.groupBy { index ->
            runCatching { folderDocument(Uri.parse(uris[index])) }.getOrNull()
        }
        for ((folder, indices) in groups) {
            if (folder == null) continue
            try {
                if (indices.size == 1) {
                    val index = indices.first()
                    val file = Uri.parse(uris[index])
                    val stamp = runCatching { fileStamp(file) }.getOrNull()
                    if (stamp != null) {
                        result[index] = stamp.size
                        continue
                    }
                }
                val ids = indices.groupBy { DocumentsContract.getDocumentId(Uri.parse(uris[it])) }
                val sizes = queryFolderSizes(folder, ids.keys) ?: continue
                ids.forEach { (id, matches) ->
                    matches.forEach { index -> result[index] = sizes[id] ?: MISSING }
                }
            } catch (_: Exception) {
                // A disconnected volume or a revoked grant must not cause a mass eviction.
            }
        }
        return result
    }

    override fun remove(uri: String): Boolean {
        // Never delete arbitrary files in the chosen folder, including replacements at an old path.
        return try {
            val expected = owned.getString(uri, null) ?: return false
            val document = Uri.parse(uri)
            val actual = runCatching { fileStamp(document) }.getOrNull()
            if (actual == null) {
                val folder = folderDocument(document)
                val targetId = DocumentsContract.getDocumentId(document)
                val sizes = queryFolderSizes(folder, setOf(targetId)) ?: return false
                if (targetId in sizes) return false
                owned.edit().remove(uri).apply()
                return true
            }
            if (actual.key != expected) return false
            if (!DocumentsContract.deleteDocument(resolver, document)) return false
            owned.edit().remove(uri).apply()
            true
        } catch (_: Exception) {
            false
        }
    }

    private fun queryFolderSizes(folder: Uri, targetIds: Set<String>): Map<String, Long>? {
        if (!canRead(resolver, folder)) return null
        val children = DocumentsContract.buildChildDocumentsUriUsingTree(
            folder, DocumentsContract.getTreeDocumentId(folder),
        )
        val sizes = mutableMapOf<String, Long>()
        return resolver.query(children, arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_SIZE), null, null, null)
            ?.use { cursor ->
                check(!cursor.extras.getBoolean(DocumentsContract.EXTRA_LOADING))
                check(!cursor.extras.containsKey(DocumentsContract.EXTRA_ERROR))
                while (cursor.moveToNext()) {
                    val id = cursor.getString(0)
                    if (id in targetIds) sizes[id] = if (cursor.isNull(1)) INACCESSIBLE else cursor.getLong(1)
                }
                sizes
            }
    }

    private data class Stamp(val size: Long, val modified: Long) {
        val key get() = "$size:$modified"
    }

    private fun fileStamp(document: Uri): Stamp? =
        resolver.query(document, arrayOf(Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED), null, null, null)
            ?.use { cursor ->
                if (!cursor.moveToFirst()) return null
                check(!cursor.isNull(0) && !cursor.isNull(1))
                Stamp(cursor.getLong(0), cursor.getLong(1))
            }

    companion object {
        private const val AUTHORITY = "com.android.externalstorage.documents"
        private const val MISSING = -1L
        private const val INACCESSIBLE = -2L
        val musicFolder: Uri get() = DocumentsContract.buildDocumentUri(AUTHORITY, "primary:Music")

        fun folderName(tree: Uri): String = DocumentsContract.getTreeDocumentId(tree).substringAfter(':')

        private fun folderDocument(tree: Uri): Uri {
            require(tree.scheme == ContentResolver.SCHEME_CONTENT && tree.authority == AUTHORITY)
            val path = folderName(tree)
            require(path.isNotBlank() && path.split('/').none { it.startsWith('.') })
            require(path.substringBefore('/') != "Android")
            return DocumentsContract.buildDocumentUriUsingTree(tree, DocumentsContract.getTreeDocumentId(tree))
        }

        private fun folderFlags(resolver: ContentResolver, tree: Uri): Int? = try {
            resolver.query(
                folderDocument(tree), arrayOf(Document.COLUMN_MIME_TYPE, Document.COLUMN_FLAGS), null, null, null,
            )?.use { cursor ->
                if (cursor.moveToFirst() && cursor.getString(0) == Document.MIME_TYPE_DIR) {
                    cursor.getInt(1)
                } else {
                    null
                }
            }
        } catch (_: Exception) {
            null
        }

        fun canRead(resolver: ContentResolver, tree: Uri): Boolean =
            folderFlags(resolver, tree) != null

        fun canWrite(resolver: ContentResolver, tree: Uri): Boolean =
            folderFlags(resolver, tree)?.let { it and Document.FLAG_DIR_SUPPORTS_CREATE != 0 } == true

        fun audioName(artist: String, title: String, format: String, id: String): String {
            require(format.matches(Regex("[a-zA-Z0-9]{1,10}")))
            val label = listOf(artist, title).filter { it.isNotBlank() }.joinToString(" – ")
                .replace(Regex("""[\p{Cntrl}/\\:*?"<>|]+"""), " ")
                .trim(' ', '.').ifBlank { "Track" }
            val end = label.offsetByCodePoints(0, minOf(56, label.codePointCount(0, label.length)))
            return "${label.take(end).trimEnd()} [${id.take(8)}].${format.lowercase()}"
        }
    }
}
