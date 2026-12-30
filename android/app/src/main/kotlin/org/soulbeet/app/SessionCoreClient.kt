package org.soulbeet.app

import java.io.IOException
import org.soulbeet.core.CatalogArtistListener
import org.soulbeet.core.CatalogSearchListener
import org.soulbeet.core.FfiAudioQualityProfile
import org.soulbeet.core.FfiClipAsk
import org.soulbeet.core.FfiDiscoveryHistory
import org.soulbeet.core.FfiDiscoveryMixSettings
import org.soulbeet.core.FfiEndlessRequest
import org.soulbeet.core.FfiEndlessSettings
import org.soulbeet.core.FfiHttpHeader
import org.soulbeet.core.FfiImportChoice
import org.soulbeet.core.FfiImportControl
import org.soulbeet.core.FfiMemberAction
import org.soulbeet.core.FfiOnlineAlbumMatch
import org.soulbeet.core.FfiPlaybackSource
import org.soulbeet.core.FfiShareDirection
import org.soulbeet.core.FfiShareTracksRequest
import org.soulbeet.corebindings.CoreClient

/**
 * Check the session where Android asks the native core to use Soulbeet. Local library reads,
 * offline edits, authentication and sign-out still go straight to the underlying client.
 */
internal class SessionCoreClient(
    private val delegate: CoreClient,
    private val sessions: SessionRenewal,
) : CoreClient by delegate {
    private suspend fun <T> read(send: suspend () -> T) = sessions.withCore(this, retry = true) { send() }
    private suspend fun <T> write(send: suspend () -> T) = sessions.withCore(this) { send() }

    // Some calls also contact a separate music server or process a queue. Only prepare the
    // session here. The native client owns retries and the result of each individual operation.
    private suspend fun <T> prepare(send: suspend () -> T): T {
        if (!delegate.isOfflineOnly()) sessions.prepareCore(this)
        return send()
    }

    // These operations have a local answer even when a session cannot be renewed.
    private suspend fun <T> withFallback(local: suspend (IOException) -> T, send: suspend () -> T): T {
        if (!delegate.isOfflineOnly()) {
            try {
                sessions.prepareCore(this)
            } catch (failure: IOException) {
                return local(failure)
            }
        }
        return send()
    }

    override suspend fun fetchBootstrap() = read { delegate.fetchBootstrap() }

    override suspend fun syncNow(forceFull: Boolean) =
        sessions.withCore(this, retry = true, mixed = true) { delegate.syncNow(forceFull) }

    override suspend fun syncSongById(songId: String) = prepare { delegate.syncSongById(songId) }
    override suspend fun syncContextualMixesIfStale(force: Boolean) =
        prepare { delegate.syncContextualMixesIfStale(force) }
    override suspend fun drainOutbox() = prepare { delegate.drainOutbox() }
    override suspend fun drainDiscoveryPlays() = prepare { delegate.drainDiscoveryPlays() }
    override suspend fun syncResumePoints() = prepare { delegate.syncResumePoints() }

    // Existing Connect commands use the already authenticated socket.
    override suspend fun connectWs(heartbeatIntervalSecs: ULong) = read { delegate.connectWs(heartbeatIntervalSecs) }
    override suspend fun connectTransfersWs() = read { delegate.connectTransfersWs() }

    override suspend fun memberAccess() = read { delegate.memberAccess() }
    override suspend fun memberPlayers() = read { delegate.memberPlayers() }
    override suspend fun grantMember(revision: String, deviceId: String, username: String) =
        write { delegate.grantMember(revision, deviceId, username) }
    override suspend fun revokeMember(revision: String, grantId: String) =
        write { delegate.revokeMember(revision, grantId) }
    override suspend fun controlMember(grantId: String, session: String, action: FfiMemberAction) =
        write { delegate.controlMember(grantId, session, action) }

    override suspend fun classifyDiscovery(trackId: String) = prepare { delegate.classifyDiscovery(trackId) }
    override suspend fun refreshDiscoveryHistory() = read { delegate.refreshDiscoveryHistory() }
    override suspend fun setDiscoveryHistory(expected: FfiDiscoveryHistory, enabled: Boolean) =
        write { delegate.setDiscoveryHistory(expected, enabled) }

    override suspend fun discoveryMixSettings() = read { delegate.discoveryMixSettings() }
    override suspend fun setDiscoveryMixSettings(expected: FfiDiscoveryMixSettings, updated: FfiDiscoveryMixSettings) =
        write { delegate.setDiscoveryMixSettings(expected, updated) }

    override suspend fun refreshOneStarDeletion() = read { delegate.refreshOneStarDeletion() }
    override suspend fun setOneStarDeletion(on: Boolean) = write { delegate.setOneStarDeletion(on) }

    override suspend fun search(query: String, limit: UInt) =
        withFallback(local = { delegate.searchLocal(query, limit) }) { delegate.search(query, limit) }
    override suspend fun searchRemote(query: String, provider: String?, limit: UInt, more: CatalogSearchListener) =
        read { delegate.searchRemote(query, provider, limit, more) }
    override suspend fun catalogCover(releaseMbid: String, releaseGroupMbid: String?) =
        read { delegate.catalogCover(releaseMbid, releaseGroupMbid) }
    override suspend fun findClips(ask: FfiClipAsk) = read { delegate.findClips(ask) }

    override suspend fun directSearchServices() = read { delegate.directSearchServices() }
    override suspend fun getRemoteAlbum(albumId: String, title: String) =
        read { delegate.getRemoteAlbum(albumId, title) }
    override suspend fun getRemoteArtist(artistId: String, name: String?, more: CatalogArtistListener) =
        read { delegate.getRemoteArtist(artistId, name, more) }

    override suspend fun downloadRemoteAlbum(album: FfiOnlineAlbumMatch) = write { delegate.downloadRemoteAlbum(album) }
    override suspend fun downloadTrack(
        trackId: String,
        profile: FfiAudioQualityProfile,
        pinned: Boolean,
        pinSource: String?,
    ) = prepare { delegate.downloadTrack(trackId, profile, pinned, pinSource) }

    override suspend fun prefetchQueue(
        queueTrackIds: List<String>,
        currentIndex: UInt,
        profile: FfiAudioQualityProfile,
        isWifi: Boolean,
    ) = prepare { delegate.prefetchQueue(queueTrackIds, currentIndex, profile, isWifi) }

    override suspend fun runAutoCacheRules(profile: FfiAudioQualityProfile, isWifi: Boolean) =
        prepare { delegate.runAutoCacheRules(profile, isWifi) }

    override suspend fun getOrFetchCoverArt(coverArtId: String, size: UInt?) =
        withFallback(local = { failure -> delegate.coverArtLocalPath(coverArtId) ?: throw failure }) {
            delegate.getOrFetchCoverArt(coverArtId, size)
        }

    override suspend fun warmCoverArtCache(maxItems: UInt, size: UInt?) =
        prepare { delegate.warmCoverArtCache(maxItems, size) }

    override suspend fun fetchImportChoices(item: String) = read { delegate.fetchImportChoices(item) }
    override suspend fun resolveImportChoice(item: String, choice: FfiImportChoice, job: String?) =
        write { delegate.resolveImportChoice(item, choice, job) }

    override suspend fun controlLibraryImport(importId: String, control: FfiImportControl, heldMs: ULong) =
        write { delegate.controlLibraryImport(importId, control, heldMs) }

    override suspend fun importLibrarySong(importId: String, songId: String, choice: FfiImportChoice, heldMs: ULong) =
        write { delegate.importLibrarySong(importId, songId, choice, heldMs) }

    override suspend fun removeLibrarySong(importId: String, songId: String, heldMs: ULong) =
        write { delegate.removeLibrarySong(importId, songId, heldMs) }

    override suspend fun jobDiagnosis(jobId: String) = read { delegate.jobDiagnosis(jobId) }
    override suspend fun waitingSources(jobId: String) = read { delegate.waitingSources(jobId) }
    override suspend fun dismissWaiting(jobId: String) = write { delegate.dismissWaiting(jobId) }
    override suspend fun checkLibrary(items: List<String>) = write { delegate.checkLibrary(items) }
    override suspend fun stopDownloads(items: List<String>) = write { delegate.stopDownloads(items) }
    override suspend fun previewDiscard(item: String) = read { delegate.previewDiscard(item) }
    override suspend fun discardDownloads(item: String, scope: String) =
        write { delegate.discardDownloads(item, scope) }

    override suspend fun getAcceptShares() = read { delegate.getAcceptShares() }
    override suspend fun setAcceptShares(acceptShares: Boolean) = write { delegate.setAcceptShares(acceptShares) }
    override suspend fun checkShareTarget(songId: String?, albumId: String?) =
        read { delegate.checkShareTarget(songId, albumId) }

    override suspend fun listShareRecipients(songId: String?, albumId: String?) =
        read { delegate.listShareRecipients(songId, albumId) }

    override suspend fun getShareBatch(batchId: String, recipientUserId: String?) =
        read { delegate.getShareBatch(batchId, recipientUserId) }

    override suspend fun getShareHistory(direction: FfiShareDirection, limit: UInt?, offset: UInt?) =
        read { delegate.getShareHistory(direction, limit, offset) }

    override suspend fun shareTracks(request: FfiShareTracksRequest) = write { delegate.shareTracks(request) }

    override suspend fun listNotifications(limit: UInt?, offset: UInt?, unreadOnly: Boolean?) =
        read { delegate.listNotifications(limit, offset, unreadOnly) }

    override suspend fun getUnreadNotificationCount() = read { delegate.getUnreadNotificationCount() }
    override suspend fun markAllNotificationsRead(upTo: String?) = write { delegate.markAllNotificationsRead(upTo) }
    override suspend fun markNotificationsRead(ids: List<String>, all: Boolean) =
        write { delegate.markNotificationsRead(ids, all) }

    override suspend fun dismissNotifications(ids: List<String>, all: Boolean) =
        write { delegate.dismissNotifications(ids, all) }

    override suspend fun endlessNext(req: FfiEndlessRequest) = endlessNextWithOffline(req, false)

    override suspend fun endlessNextWithOffline(req: FfiEndlessRequest, offlineOnly: Boolean) =
        if (offlineOnly || delegate.isOfflineOnly()) delegate.endlessNextWithOffline(req, true)
        else withFallback(local = { delegate.endlessNextWithOffline(req, true) }) {
            delegate.endlessNextWithOffline(req, false)
        }

    override suspend fun startRadio(seedSongId: String?, seedArtist: String?, limit: UInt) =
        prepare { delegate.startRadio(seedSongId, seedArtist, limit) }

    override suspend fun syncEndlessSettings(
        previous: FfiEndlessSettings,
        edit: FfiEndlessSettings?,
        replay: Boolean,
        useLocal: Boolean?,
    ) = prepare { delegate.syncEndlessSettings(previous, edit, replay, useLocal) }

    // Rust decides which streams need a Soulbeet credential. Let it resolve a saved copy or a
    // direct Navidrome URL first, and ask for fresh headers only for an authenticated proxy URL.
    private suspend fun sessionSource(source: FfiPlaybackSource): FfiPlaybackSource {
        if (source !is FfiPlaybackSource.StreamUrl || source.headers.isEmpty()) return source
        val headers = prepare { delegate.playbackSessionHeaders(source.url) }
        if (headers.isEmpty()) throw IOException("Playback session unavailable")
        return source.copy(headers = headers)
    }

    override suspend fun resolvePlaybackSource(trackId: String, profile: FfiAudioQualityProfile) =
        sessionSource(delegate.resolvePlaybackSource(trackId, profile))

    override suspend fun resolvePlaybackSourceWithOffline(
        trackId: String,
        profile: FfiAudioQualityProfile,
        offlineOnly: Boolean,
    ): FfiPlaybackSource {
        val source = delegate.resolvePlaybackSourceWithOffline(trackId, profile, offlineOnly)
        return if (offlineOnly) source else sessionSource(source)
    }

    override suspend fun resolveStreamSource(trackId: String, profile: FfiAudioQualityProfile) =
        sessionSource(delegate.resolveStreamSource(trackId, profile))

    override suspend fun playbackSessionHeaders(url: String): List<FfiHttpHeader> {
        val headers = delegate.playbackSessionHeaders(url)
        if (headers.isEmpty()) return headers
        return prepare { delegate.playbackSessionHeaders(url) }
    }
}
