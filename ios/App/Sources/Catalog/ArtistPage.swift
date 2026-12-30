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
        let known = Set(page.detail.albums.map(\.id))
        page.late = stage.albums.filter { !known.contains($0.id) }
        page.detail.albumsPending = stage.albumsPending
        return page
    }

    mutating func showLate() {
        detail.albums = late + detail.albums
        late = []
    }
}
