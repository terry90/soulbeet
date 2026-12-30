import SoulbeetCore

/// Rows of one kind that came together: their places among all of that kind.
struct CatalogBlock: Equatable {
    let kind: FfiCatalogSection
    var places: Range<Int>
}

/// The rows in the order of the page. What is new stands below `shown`, so that nothing there moves.
/// `count` says how many of a kind there are now.
func arranged(below shown: [CatalogBlock], count: (FfiCatalogSection) -> Int) -> [CatalogBlock] {
    var page = shown.map { CatalogBlock(kind: $0.kind, places: $0.places.clamped(to: 0..<count($0.kind))) }
    page.removeAll { $0.places.isEmpty }
    let last = page.last?.kind
    let fromTheTop: [FfiCatalogSection] = [.artists, .tracks, .albums]
    // The last kind goes on before another one comes below it.
    for kind in fromTheTop.filter({ $0 == last }) + fromTheTop.filter({ $0 != last }) {
        let new = (page.last { $0.kind == kind }?.places.upperBound ?? 0)..<count(kind)
        if new.isEmpty { continue }
        if kind == last, let end = page.indices.last {
            page[end].places = page[end].places.lowerBound..<new.upperBound
        } else {
            page.append(CatalogBlock(kind: kind, places: new))
        }
    }
    return page
}

extension FfiRemoteCatalogResults {
    func count(of kind: FfiCatalogSection) -> Int {
        switch kind {
        case .artists: artists.count
        case .tracks: tracks.count
        case .albums: albums.count
        }
    }
}
