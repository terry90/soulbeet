package org.soulbeet.app

import coil.ImageLoader
import coil.decode.DataSource
import coil.decode.ImageSource
import coil.fetch.FetchResult
import coil.fetch.Fetcher
import coil.fetch.SourceResult
import coil.key.Keyer
import coil.request.Options
import okio.Buffer
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiOnlineTrackMatch
import org.soulbeet.corebindings.CoreClient
import java.io.IOException
import java.util.Collections
import java.util.WeakHashMap

/** The front cover of a release, as the server keeps it. */
data class CatalogCover(val release: String, val group: String?)

/** Where a cover is: with a server that [keepsCovers] its copy, else the address the row came with. */
internal fun FfiOnlineTrackMatch.cover(keepsCovers: Boolean): Any? =
    coverOf(releaseMbid, releaseGroupMbid, coverUrl, keepsCovers)

/** The id of a MusicBrainz album is its release, also when nothing else is known of it. */
internal fun FfiOnlineAlbumMatch.cover(keepsCovers: Boolean): Any? =
    coverOf(mbid ?: id.takeIf { provider.equals(MUSICBRAINZ, ignoreCase = true) }, releaseGroupMbid, coverUrl, keepsCovers)

private fun coverOf(release: String?, group: String?, url: String?, keepsCovers: Boolean): Any? {
    val kept = release?.trim()?.lowercase()?.takeIf { keepsCovers && it.isNotEmpty() }
    return if (kept != null) CatalogCover(kept, group) else url?.trim()?.takeIf { it.isNotEmpty() }
}

/** Asks the server for covers. Which releases have none is remembered as long as the session. */
internal class CatalogCovers(private val core: () -> CoreClient?) : Fetcher.Factory<CatalogCover> {
    private val without = Collections.synchronizedMap(WeakHashMap<CoreClient, MutableSet<CatalogCover>>())

    override fun create(data: CatalogCover, options: Options, imageLoader: ImageLoader) = Fetcher { fetch(data, options) }

    private suspend fun fetch(cover: CatalogCover, options: Options): FetchResult {
        val asked = core()?.takeIf { options.networkCachePolicy.readEnabled } ?: throw IOException("nobody to ask")
        val none = without.getOrPut(asked) { Collections.synchronizedSet(HashSet()) }
        val bytes = if (cover in none) null else asked.catalogCover(cover.release, cover.group)
        if (bytes == null) {
            none += cover
            throw IOException("no cover")
        }
        return SourceResult(ImageSource(Buffer().write(bytes), options.context), mimeType = null, DataSource.NETWORK)
    }
}

private object CatalogCoverKey : Keyer<CatalogCover> {
    override fun key(data: CatalogCover, options: Options) = "catalog cover ${data.release}"
}

internal fun ImageLoader.Builder.withCatalogCovers(core: () -> CoreClient?): ImageLoader.Builder = components {
    add(CatalogCoverKey)
    add(CatalogCovers(core))
}
