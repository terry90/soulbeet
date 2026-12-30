import SoulbeetCore

/// The page of an artist while its albums come in. Once the listener got to the albums, none of them moves by itself: those that
/// come later are offered, and shown over the others when asked for.
struct ArtistPage: Sendable {
    private(set) var detail: FfiRemoteArtistDetail
    private(set) var late: [FfiOnlineAlbumMatch] = []
    var hasSeenAlbums = false

    init(_ detail: FfiRemoteArtistDetail) { self.detail = detail }

    static func after(_ shown: ArtistPage?, _ stage: FfiRemoteArtistDetail) -> ArtistPage {
        guard var page = shown, page.hasSeenAlbums else { return ArtistPage(stage) }
        let known = Set(page.detail.albums.flatMap(ids))
        page.late = stage.albums.filter { known.isDisjoint(with: ids($0)) }
        page.detail.albumsPending = stage.albumsPending
        return page
    }

    /// Another catalog may show the same album by another edition.
    private static func ids(_ album: FfiOnlineAlbumMatch) -> [String] { [album.id, album.releaseGroupMbid].compactMap { $0 } }

    mutating func showLate() {
        detail.albums = late + detail.albums
        late = []
    }
}
