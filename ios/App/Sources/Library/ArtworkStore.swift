import ImageIO
import SoulbeetCore
import UIKit

/// Covers in the size a view needs. The core keeps the files.
@MainActor
final class ArtworkStore {
    /// The core keeps one file per cover, in the size of the first request. So every request is for this one.
    private static let fileSize: UInt32 = 600
    private static let mostAtOnce = 4

    private let core: () -> (any SessionCore)?
    private weak var followed: (any SessionCore)?
    private let images = NSCache<NSString, UIImage>()
    private var fetches: [String: Task<String?, Never>] = [:]
    /// Covers that failed. Without this, every scroll would ask for them again.
    private var missing: Set<String> = []
    private var tints: [String: RGB] = [:]
    private var running = 0
    private var waiting: [CheckedContinuation<Void, Never>] = []

    init(core: @escaping () -> (any SessionCore)?) {
        self.core = core
        images.totalCostLimit = 100_000_000
    }

    func image(id: String?, points: CGFloat, scale: CGFloat) async -> UIImage? {
        guard let id, !id.isEmpty, let core = core() else { return nil }
        if followed !== core { reset(for: core) }
        let pixels = Int(points * scale)
        let key = "\(pixels) \(id)" as NSString
        if let image = images.object(forKey: key) { return image }
        guard !missing.contains(id), let file = await file(id, from: core) else { return nil }
        guard let image = await Self.shrink(file, to: pixels, scale: scale) else { return nil }
        // The account may have changed meanwhile.
        guard followed === core else { return nil }
        images.setObject(image, forKey: key, cost: pixels * pixels * 4)
        return image
    }

    /// The color of the cover, for what is around it.
    func tint(id: String?) async -> RGB? {
        guard let id else { return nil }
        if let tint = tints[id] { return tint }
        guard let image = await image(id: id, points: 48, scale: 1) else { return nil }
        let tint = mainColor(of: image.sample())
        tints[id] = tint
        return tint
    }

    /// For a song that was downloaded, so that its covers are there without a connection too.
    func keepCovers(of song: FfiTrack, from library: LibraryStore) async {
        let album = song.albumId == nil ? nil : try? await library.album(id: song.albumId ?? "")?.album
        guard let core = core() else { return }
        if followed !== core { reset(for: core) }
        for id in [song.coverArtId, album?.coverArtId].compactMap(\.self) where !id.isEmpty && !missing.contains(id) {
            _ = await file(id, from: core)
        }
    }

    func librarySynced() { missing = [] }

    private func reset(for core: any SessionCore) {
        followed = core
        images.removeAllObjects()
        tints = [:]
        fetches = [:]
        missing = []
    }

    private func file(_ id: String, from core: any SessionCore) async -> String? {
        if let fetch = fetches[id] { return await fetch.value }
        let fetch = Task { () -> String? in
            await takeTurn()
            defer { endTurn() }
            return try? await core.getOrFetchCoverArt(coverArtId: id, size: Self.fileSize)
        }
        fetches[id] = fetch
        let file = await fetch.value
        if followed === core {
            fetches[id] = nil
            if file == nil { missing.insert(id) }
        }
        return file
    }

    private func takeTurn() async {
        if running < Self.mostAtOnce { return running += 1 }
        // Whoever ends a turn hands it over, so `running` stays the same.
        await withCheckedContinuation { waiting.append($0) }
    }

    private func endTurn() {
        if waiting.isEmpty { running -= 1 } else { waiting.removeFirst().resume() }
    }

    private nonisolated static func shrink(_ file: String, to pixels: Int, scale: CGFloat) async -> UIImage? {
        await Task.detached(priority: .userInitiated) {
            let options: [CFString: Any] = [
                kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceShouldCacheImmediately: true, kCGImageSourceThumbnailMaxPixelSize: pixels,
            ]
            guard let source = CGImageSourceCreateWithURL(URL(filePath: file) as CFURL, nil),
                let image = CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
            else { return nil }
            return UIImage(cgImage: image, scale: scale, orientation: .up)
        }.value
    }
}
