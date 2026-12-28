import Foundation
import Observation
import SoulbeetCore

/// Brings a playlist from another service: a link, a look at its songs, then the import.
@MainActor
@Observable
final class PlaylistImporter {
    var link = ""
    var name = ""
    /// By their index in the preview.
    var chosen: Set<Int> = []
    private(set) var preview: ImportPreview?
    private(set) var result: ImportResult?
    private(set) var isBusy = false
    /// The import may have started, but nobody said so.
    private(set) var isUnsure = false
    private(set) var problem: String?
    private var order: ImportOrder?
    private var sentTracks: [ImportTrack] = []
    /// Closing or another account: an answer from before no longer counts.
    @ObservationIgnored private var turn = 0
    private let server: PlaylistServer
    private let userID: () -> String?
    private let sync: () async -> Void

    init(server: PlaylistServer, userID: @escaping () -> String?, sync: @escaping () async -> Void) {
        self.server = server
        self.userID = userID
        self.sync = sync
    }

    // MARK: The link

    func look() async {
        guard let link = link.unlessBlank else { return }
        await work { server, isStill in
            let found = try await server.preview(url: link)
            guard isStill() else { return }
            self.preview = found
            self.name = found.title
            self.chosen = Set(found.tracks.map(\.index))
        }
    }

    func backToLink() {
        guard !isBusy else { return }
        preview = nil
        problem = nil
        isUnsure = false
        order = nil
    }

    // MARK: The songs

    var canStart: Bool { !isBusy && (isUnsure || !chosen.isEmpty && name.unlessBlank.map { $0.unicodeScalars.count <= PlaylistEditor.longestName } == true) }

    var summary: String {
        var counts = [0, 0, 0, 0]
        for track in preview?.tracks ?? [] where chosen.contains(track.index) {
            switch track.match {
            case .owned: counts[0] += 1
            case .similar: counts[1] += 1
            case .missing: counts[2] += 1
            case .unchecked: counts[3] += 1
            }
        }
        return zip(counts, ["in your library", "to check", "to download", "not checked"])
            .filter { $0.0 > 0 }.map { "\($0.0) \($0.1)" }.joined(separator: " · ")
    }

    func start() async {
        guard canStart, let preview, let name = name.unlessBlank else { return }
        if !isUnsure {
            sentTracks = preview.tracks.filter { chosen.contains($0.index) }
            order = ImportOrder(target: .init(name: name), tracks: sentTracks.map { .init($0) }, request_id: UUID().uuidString)
        }
        guard let order else { return }
        await work { server, isStill in
            do {
                let answer = try await server.commit(order, userID: self.userID())
                guard isStill() else { return }
                self.result = answer
                self.isUnsure = false
            } catch {
                guard isStill() else { return }
                switch fate(of: error) {
                case .refused: self.isUnsure = false
                // An earlier try may still have started it.
                case .notSent: break
                case .unknown:
                    self.isUnsure = true
                    return
                }
                throw error
            }
            await self.sync()
        }
    }

    // MARK: The result

    var refused: [(track: ImportTrack, reason: String)] {
        (result?.outcomes ?? []).filter { $0.status == "refused" && sentTracks.indices.contains($0.position) }.map {
            let reason =
                switch $0.reason {
                case "download_limit": "You have too many unfinished downloads."
                case "library_check": "Your library did not answer for this song."
                default: "Soulbeet could not start this song."
                }
            return (sentTracks[$0.position], reason)
        }
    }

    private var retriable: [ImportOutcome] {
        (result?.outcomes ?? []).filter { $0.status == "refused" && $0.canRetry == true && sentTracks.indices.contains($0.position) }
    }
    var canRetry: Bool { result?.batchId != nil && !retriable.isEmpty }

    /// Every song keeps its place in the playlist.
    func retry() async {
        guard canRetry, let batch = result?.batchId else { return }
        let songs = retriable.map { ImportOrder.Song(sentTracks[$0.position], position: $0.position) }
        await work { server, isStill in
            let answers = try await server.retryRefused(batch: batch, tracks: songs)
            guard isStill() else { return }
            for answer in answers {
                guard let index = self.result?.outcomes?.firstIndex(where: { $0.position == answer.position }) else { continue }
                self.result?.outcomes?[index] = answer
                guard answer.status != "refused" else { continue }
                self.result?.refused -= 1
                switch answer.status {
                case "in_library": self.result?.alreadyInLibrary += 1
                case "already_running": self.result?.alreadyRunning += 1
                default: self.result?.queuedForDownload += 1
                }
            }
            await self.sync()
        }
    }

    // MARK: Asking

    private func work(_ ask: @MainActor (PlaylistServer, @MainActor () -> Bool) async throws -> Void) async {
        guard !isBusy else { return }
        turn += 1
        let turn = turn
        isBusy = true
        problem = nil
        do { try await ask(server) { turn == self.turn } } catch { if turn == self.turn { problem = Self.text(error) } }
        if turn == self.turn { isBusy = false }
    }

    private static func text(_ error: any Error) -> String {
        switch (error as? ServerRefusal)?.code {
        case "invalid_input", "unknown_handle": "This link does not lead to a public playlist with songs."
        case "metadata_unavailable": "The music service does not answer. Try again in a moment."
        case "navidrome_not_linked": "Link your Navidrome account on the Soulbeet website first."
        case "folder_required": "Choose a music folder on the Soulbeet website first."
        default: plainText(error)
        }
    }

    /// Call when the page closes, and when the account changes.
    func close() {
        turn += 1
        (link, name, chosen) = ("", "", [])
        (preview, result, order, problem) = (nil, nil, nil, nil)
        (isBusy, isUnsure) = (false, false)
        sentTracks = []
    }
}
