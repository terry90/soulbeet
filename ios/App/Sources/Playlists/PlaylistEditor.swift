import Foundation
import Observation
import SoulbeetCore

/// Where the server has a song that can be in the playlist more than once.
func serverPlace(of songID: String, occurrence: Int, in order: [String]) -> Int? {
    let places = order.indices.filter { order[$0] == songID }
    return places.indices.contains(occurrence) ? places[occurrence] : nil
}

/// Changes playlists on the server, one change at a time. The library follows with the sync afterwards.
@MainActor
@Observable
final class PlaylistEditor {
    static let longestName = 255
    static let longestComment = 2000
    private static let mostSongs = 1000

    private(set) var isSending = false
    /// Why the last change did not work.
    var failure: String?
    /// The form on the screen, and the playlist that will be deleted if the user says so.
    var form: PlaylistForm?
    var doomed: FfiPlaylist?
    /// The server deleted this playlist.
    @ObservationIgnored var onDeleted: (String) -> Void = { _ in }
    /// The songs of a playlist in the server's order.
    @ObservationIgnored var order: (String) async -> [String] = { _ in [] }
    /// By playlist, whether other listeners see it. Empty until the server told.
    private var visibility: [String: Bool] = [:]
    /// Counts the changes, so that a late answer does not undo one.
    @ObservationIgnored private var changes = 0
    private let server: any PlaylistAsking
    private let username: () -> String?
    private let sync: () async -> Void

    init(server: any PlaylistAsking, username: @escaping () -> String?, sync: @escaping () async -> Void) {
        self.server = server
        self.username = username
        self.sync = sync
    }

    /// Mixes belong to Soulbeet, and public playlists may belong to somebody else.
    func canEdit(_ playlist: FfiPlaylist?) -> Bool {
        guard let playlist, let username = username(), playlist.kind == "user", !playlist.isSmart else { return false }
        guard let owner = playlist.owner?.unlessBlank else { return true }
        return owner.lowercased() == username.lowercased()
    }

    func isUsable(name: String) -> Bool {
        // The server counts what Unicode calls scalars.
        name.unlessBlank.map { $0.unicodeScalars.count <= Self.longestName } ?? false
    }
    func isUsable(comment: String) -> Bool { (comment.unlessBlank ?? "").unicodeScalars.count <= Self.longestComment }

    func create(name: String, comment: String, isPublic: Bool, songIDs: [String] = []) async -> SavedPlaylist? {
        guard isUsable(name: name), isUsable(comment: comment), let name = name.unlessBlank else { return nil }
        return await send { server in
            let made = try await server.create(
                name: name, comment: comment.unlessBlank ?? "", isPublic: isPublic, songIDs: Array(songIDs.prefix(Self.mostSongs)))
            self.remember(made.id, isPublic: isPublic)
            try await self.add(songIDs.dropFirst(Self.mostSongs), to: made.id, server)
            return made
        }
    }

    // MARK: Songs

    /// How many of the songs are in the playlist already.
    func alreadyThere(_ songIDs: [String], in id: String) async -> Int {
        let there = Set(await order(id))
        return songIDs.count { there.contains($0) }
    }

    func add(_ songIDs: [String], to id: String) async -> Bool {
        await send { try await self.add(songIDs[...], to: id, $0) } != nil
    }

    private func add(_ songIDs: ArraySlice<String>, to id: String, _ server: any PlaylistAsking) async throws {
        var rest = songIDs
        while !rest.isEmpty {
            try await server.add(songIDs: Array(rest.prefix(Self.mostSongs)), to: id)
            rest = rest.dropFirst(Self.mostSongs)
        }
    }

    /// `occurrence` counts from the start of the server's order, for a song that is there twice.
    func remove(_ songID: String, occurrence: Int, from id: String) async -> Bool {
        await send { (server) -> Void in
            let order = await self.order(id)
            guard let place = serverPlace(of: songID, occurrence: occurrence, in: order) else { throw Changed() }
            try await server.removeEntry(of: id, expected: order, at: place)
        } != nil
    }

    private struct Changed: Error {}

    // MARK: The playlist itself

    /// Nil as long as the server did not tell.
    func isPublic(_ playlist: FfiPlaylist) -> Bool? { visibility[playlist.id] }

    /// Pages with playlists ask early, so that the form does not have to wait. False without an answer.
    @discardableResult
    func lookUpVisibility() async -> Bool {
        let before = changes
        guard let new = try? await server.visibility() else { return false }
        if changes == before { visibility = new }
        return true
    }

    private func remember(_ id: String, isPublic: Bool) {
        changes += 1
        visibility[id] = isPublic
    }

    /// `isPublic` is nil when it stays as it is.
    func change(_ playlist: FfiPlaylist, name: String, comment: String, isPublic: Bool? = nil) async -> Bool {
        guard isUsable(name: name), isUsable(comment: comment), let name = name.unlessBlank else { return false }
        let comment = comment.unlessBlank ?? ""
        let newName = name == playlist.name ? nil : name
        let newComment = comment == (playlist.comment?.unlessBlank ?? "") ? nil : comment
        guard newName != nil || newComment != nil || isPublic != nil else { return true }
        // The library on this phone does not hold who sees a playlist, so that alone needs no sync.
        return await send(syncs: newName != nil || newComment != nil) { (server) -> Void in
            try await server.update(id: playlist.id, name: newName, comment: newComment, isPublic: isPublic)
            if let isPublic { self.remember(playlist.id, isPublic: isPublic) }
        } != nil
    }

    func delete(_ playlist: FfiPlaylist) async -> Bool {
        let done: Void? = await send { (server) -> Void in
            do { try await server.delete(id: playlist.id) } catch let refusal as ServerRefusal where refusal.code == "playlist_not_found" {}
            self.onDeleted(playlist.id)
        }
        return done != nil
    }

    private func send<T>(syncs: Bool = true, _ change: @MainActor (any PlaylistAsking) async throws -> T) async -> T? {
        guard !isSending else { return nil }
        isSending = true
        defer { isSending = false }
        failure = nil
        do {
            let answer = try await change(server)
            if syncs { await sync() }
            return answer
        } catch let error as URLError where [.timedOut, .networkConnectionLost].contains(error.code) {
            // The server may have done it, so this must not be sent again by itself.
            await sync()
            failure = "The server did not answer. Look in your playlists before you try again."
        } catch where error is Changed || (error as? ServerRefusal)?.code == "playlist_changed" {
            await sync()
            failure = "This playlist has changed. Try again."
        } catch {
            failure = plainText(error)
        }
        return nil
    }

    /// Call when the account changes.
    func close() {
        form = nil
        doomed = nil
        failure = nil
        changes += 1
        visibility = [:]
    }
}
