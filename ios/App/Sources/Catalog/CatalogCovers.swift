import SoulbeetCore
import UIKit

/// The pictures of the catalog, in memory only.
@MainActor
final class CatalogCovers {
    enum Source: Hashable {
        /// Comes from Soulbeet's own server.
        case release(id: String, group: String?)
        case address(URL)

        /// A release has one cover, whatever else a row knows of it.
        fileprivate var key: String {
            switch self {
            case .release(let id, _): id
            case .address(let url): url.absoluteString
            }
        }
    }

    private enum Answer { case image(UIImage), missing, failed }

    @MainActor private final class Fetch {
        let key: String
        let task: Task<UIImage?, Never>
        /// How many rows still want it.
        var waiting = 0

        init(key: String, task: Task<UIImage?, Never>) {
            self.key = key
            self.task = task
        }
    }

    /// For the page of an album. A row shows the same picture smaller.
    private static let pixels = 600

    private let serves: () -> Bool?
    private let isOffline: () -> Bool
    private let session: URLSession
    private let core: () -> (any SessionCore)?
    private let images = NSCache<NSString, UIImage>()
    private var fetches: [String: Fetch] = [:]
    /// Those that have no picture. One that could not be reached is not among them.
    private var missing: Set<String> = []
    private let turns = Turns(most: 4)

    /// `serves` says whether the server has covers, and nil before it is known.
    init(
        serves: @escaping () -> Bool?, isOffline: @escaping () -> Bool, network: URLSessionConfiguration = .ephemeral,
        core: @escaping () -> (any SessionCore)?
    ) {
        self.serves = serves
        self.isOffline = isOffline
        self.core = core
        // Others may use the same one.
        let network = network.copy() as! URLSessionConfiguration
        network.httpShouldSetCookies = false
        network.httpCookieAcceptPolicy = .never
        network.timeoutIntervalForRequest = 20
        network.urlCache = nil
        session = URLSession(configuration: network)
        images.totalCostLimit = 60_000_000
    }

    func source(of song: FfiOnlineTrackMatch) -> Source? {
        source(release: song.releaseMbid, group: song.releaseGroupMbid, address: song.coverUrl)
    }

    func source(of album: FfiOnlineAlbumMatch) -> Source? {
        // The id of such an album is its release.
        let id = album.provider.lowercased() == CatalogStore.musicBrainz ? album.id : nil
        return source(release: album.mbid?.unlessBlank ?? id, group: album.releaseGroupMbid, address: album.coverUrl)
    }

    func source(of artist: FfiOnlineArtistMatch) -> Source? { source(release: nil, group: nil, address: artist.pictureUrl) }

    private func source(release: String?, group: String?, address: String?) -> Source? {
        guard let serves = serves() else { return nil }
        if serves, let release = release?.unlessBlank { return .release(id: release, group: group?.unlessBlank) }
        return pictureURL(address).map(Source.address)
    }

    /// What can be shown at once.
    func kept(_ source: Source) -> UIImage? { images.object(forKey: source.key as NSString) }

    /// Nil when there is none, or none for now. Cancel it when nobody looks any more.
    func image(_ source: Source) async -> UIImage? {
        if let kept = kept(source) { return kept }
        guard !isOffline(), !missing.contains(source.key) else { return nil }
        let fetch = fetches[source.key] ?? start(source)
        fetch.waiting += 1
        return await withTaskCancellationHandler {
            await fetch.task.value
        } onCancel: {
            Task { @MainActor in self.gaveUp(fetch) }
        }
    }

    func close() {
        for fetch in fetches.values { fetch.task.cancel() }
        fetches = [:]
        missing = []
        images.removeAllObjects()
    }

    private func gaveUp(_ fetch: Fetch) {
        fetch.waiting -= 1
        guard fetch.waiting == 0 else { return }
        fetch.task.cancel()
        if fetches[fetch.key] === fetch { fetches[fetch.key] = nil }
    }

    private func start(_ source: Source) -> Fetch {
        let key = source.key
        let task = Task { () -> UIImage? in
            await turns.take()
            defer { turns.end() }
            guard !Task.isCancelled else { return nil }
            let answer = await load(source)
            // Then another may be under way for it already.
            guard !Task.isCancelled else { return nil }
            fetches[key] = nil
            switch answer {
            case .image(let image):
                images.setObject(image, forKey: key as NSString, cost: Int(image.size.width * image.size.height) * 4)
                return image
            case .missing:
                missing.insert(key)
                return nil
            case .failed: return nil
            }
        }
        let fetch = Fetch(key: key, task: task)
        fetches[key] = fetch
        return fetch
    }

    private func load(_ source: Source) async -> Answer {
        do {
            let data: Data?
            switch source {
            case .release(let id, let group):
                guard let core = core() else { return .failed }
                data = try await core.catalogCover(releaseMbid: id, releaseGroupMbid: group)
            case .address(let url): data = try await download(url)
            }
            guard let data else { return .missing }
            let pixels = Self.pixels
            let image = await Task.detached(priority: .userInitiated) { thumbnail(of: data, pixels: pixels, scale: 1) }.value
            return image.map(Answer.image) ?? .missing
        } catch {
            return .failed
        }
    }

    /// Nil when nothing is at the address.
    private func download(_ url: URL) async throws -> Data? {
        let (data, answer) = try await session.data(from: url)
        switch (answer as? HTTPURLResponse)?.statusCode {
        case 200: return data
        case 404, 410: return nil
        default: throw URLError(.badServerResponse)
        }
    }
}

/// Only from an encrypted address.
func pictureURL(_ address: String?) -> URL? {
    guard let url = address.flatMap(URL.init), url.scheme?.lowercased() == "https", url.host() != nil else { return nil }
    return url
}
