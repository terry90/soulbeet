import Foundation
import Observation
import SoulbeetCore

/// Deletes songs and albums from the server for good. It checks first, then asks, then waits a moment for Undo.
@MainActor
@Observable
final class Deleting {
    enum Target: Equatable {
        case song(FfiTrack)
        case album(FfiAlbum)

        var name: String {
            switch self {
            case .song(let song): song.title
            case .album(let album): album.name
            }
        }
    }

    struct Question: Equatable {
        enum Kind: Equatable {
            case deleteSong
            /// Of all songs of the album. `bytes` is what becomes free.
            case deleteAlbum(count: Int, of: Int, bytes: Int64)
            /// Someone else uses it, so the file stays. A star can delete the song when the server has that rule.
            case hide(warns: Bool)
        }

        let target: Target
        let kind: Kind
        /// Of the listener, by name.
        var playlists: [String] = []
        /// How many songs of the album others use. They stay, but the server hides them from the listener's mixes.
        var shared = 0
        /// A star can delete a song when the server has that rule.
        var warnsOfStars = false
        fileprivate var songIDs: [String] = []
    }

    /// Hidden, but not deleted yet: Undo is still possible.
    struct Leaving: Equatable {
        let target: Target
        fileprivate let songIDs: [String]
        fileprivate let isWholeAlbum: Bool
    }

    private(set) var question: Question?
    private(set) var leaving: Leaving?
    /// The files are gone.
    @ObservationIgnored var onDeleted: (Target, [String]) -> Void = { _, _ in }

    /// Only the latest check may ask.
    @ObservationIgnored private var turn = 0
    @ObservationIgnored private var undoTimer: Task<Void, Never>?
    @ObservationIgnored private var sending: Task<Void, Never>?

    private let server: any DeleteAsking
    private let library: LibraryStore
    private let edits: EditService
    private let connection: Connection
    private let undoTime: Duration
    private let tell: (String) -> Void
    private let sync: () async -> Void

    init(
        server: any DeleteAsking, library: LibraryStore, edits: EditService, connection: Connection,
        undoTime: Duration = .seconds(5), tell: @escaping (String) -> Void, sync: @escaping () async -> Void
    ) {
        self.server = server
        self.library = library
        self.edits = edits
        self.connection = connection
        self.undoTime = undoTime
        self.tell = tell
        self.sync = sync
    }

    // MARK: Asking

    /// Deleting never waits for a connection.
    var isPossible: Bool { connection.isOnline && !connection.settings.isOfflineOnly }
    /// A new song has Drop instead.
    func isOffered(for song: FfiTrack) -> Bool { edits.pick(for: song) == nil }

    func ask(_ song: FfiTrack) {
        guard isOffered(for: song) else { return }
        check(.song(song)) { [server, edits] in
            let check = try await server.check(song: song.id)
            if check.canDelete, !check.isPendingDiscovery {
                return Question(target: .song(song), kind: .deleteSong, playlists: check.ownPlaylists, songIDs: [song.id])
            }
            guard check.isShared else { return nil }
            return Question(target: .song(song), kind: .hide(warns: await edits.oneStarRule() != false))
        }
    }

    func ask(_ album: FfiAlbum) {
        check(.album(album)) { [server, edits] in
            let check = try await server.check(album: album.id)
            let songs = check.deletable
            if !songs.isEmpty {
                let shared = check.tracks.count(where: \.protectedByOtherListener)
                let warns = shared > 0 ? await edits.oneStarRule() != false : false
                return Question(
                    target: .album(album), kind: .deleteAlbum(count: songs.count, of: check.tracks.count, bytes: check.deletableBytes),
                    playlists: check.ownPlaylists,
                    shared: shared, warnsOfStars: warns, songIDs: songs)
            }
            guard check.isShared else { return nil }
            return Question(target: .album(album), kind: .hide(warns: await edits.oneStarRule() != false))
        }
    }

    private func check(_ target: Target, _ work: @escaping () async throws -> Question?) {
        guard isPossible else { return tell("Deleting needs a connection to your server.") }
        turn += 1
        let turn = turn
        question = nil
        tell("Checking the files…")
        Task {
            do {
                let found = try await work()
                guard turn == self.turn else { return }
                question = found
                if found == nil { tell("Your server does not let you delete “\(target.name)” from here.") }
            } catch {
                if turn == self.turn { tell("Couldn’t check the files. Nothing was deleted.") }
            }
        }
    }

    func answer(_ isYes: Bool) {
        guard let asked = question else { return }
        question = nil
        guard isYes else { return }
        switch asked.kind {
        case .hide: hide(asked.target)
        case .deleteSong: leave(Leaving(target: asked.target, songIDs: asked.songIDs, isWholeAlbum: false))
        case .deleteAlbum(let count, let all, _):
            leave(Leaving(target: asked.target, songIDs: asked.songIDs, isWholeAlbum: count == all))
        }
    }

    // MARK: Hiding

    private func hide(_ target: Target) {
        Task {
            switch target {
            // The server would also do this when asked to delete, but it could delete the file if nobody else uses it by then.
            case .song(let song): await edits.hide(song)
            case .album(let album):
                do {
                    _ = try await server.delete(album: album.id, onlyHide: true)
                    tell("“\(album.name)” is hidden from your mixes.")
                } catch {
                    tell(fate(of: error) == .unknown ? "Your server has not said whether it was hidden." : "Not hidden. \(deleteText(error))")
                }
                await sync()
            }
        }
    }

    // MARK: Deleting

    private func leave(_ new: Leaving) {
        start()
        show(new, isHidden: true)
        leaving = new
        undoTimer = Task {
            do { try await Task.sleep(for: undoTime) } catch { return }
            start()
        }
    }

    func undo() {
        guard let gone = leaving else { return }
        undoTimer?.cancel()
        leaving = nil
        show(gone, isHidden: false)
    }

    private func show(_ music: Leaving, isHidden: Bool, except kept: Set<String> = []) {
        let songs = Set(music.songIDs).subtracting(kept)
        if isHidden { library.hidden.formUnion(songs) } else { library.hidden.subtract(songs) }
        guard music.isWholeAlbum, case .album(let album) = music.target else { return }
        if isHidden { library.hiddenAlbums.insert(album.id) } else { library.hiddenAlbums.remove(album.id) }
    }

    /// Call when Undo is no longer possible, because the app leaves the screen.
    func send() async {
        start()
        await sending?.value
    }

    /// Call before the library closes.
    func close() async {
        turn += 1
        question = nil
        await send()
        // They were kept only for syncs of this account.
        library.hidden = []
        library.hiddenAlbums = []
    }

    private func start() {
        guard let music = leaving else { return }
        undoTimer?.cancel()
        leaving = nil
        let previous = sending
        // The app may be leaving the screen.
        let time = BackgroundTime("delete")
        sending = Task {
            await previous?.value
            await delete(music)
            time.end()
        }
    }

    /// Sent once, whatever becomes of it. The songs stay hidden once they are gone, because the next sync may still list them.
    private func delete(_ music: Leaving) async {
        do {
            let gone: Set<String>
            switch music.target {
            case .song(let song):
                let action = try await server.delete(song: song.id).action
                gone = ["deleted_from_library", "dropped_discovery"].contains(action) ? [song.id] : []
                if action == "protected_and_unstarred" {
                    tell("Kept, because someone else uses it. It is hidden from your mixes.")
                } else if gone.isEmpty {
                    tell("“\(song.title)” was not deleted.")
                }
            case .album(let album):
                gone = Set(try await server.delete(album: album.id, onlyHide: false).deletedSongIds)
                let kept = music.songIDs.count { !gone.contains($0) }
                if kept > 0 { tell(kept == 1 ? "1 song was not deleted." : "\(kept) songs were not deleted.") }
            }
            if !gone.isSuperset(of: music.songIDs) { show(music, isHidden: false, except: gone) }
            if !gone.isEmpty { onDeleted(music.target, Array(gone)) }
        } catch {
            show(music, isHidden: false)
            switch fate(of: error) {
            case .refused, .notSent: tell("“\(music.target.name)” was not deleted. \(deleteText(error))")
            case .unknown: tell("Your server has not said whether it was deleted.")
            }
        }
        await sync()
    }
}

/// Never the server's own text, because it can hold paths.
func deleteText(_ error: any Error) -> String {
    switch (error as? ServerRefusal)?.code {
    case "delete_in_use": "It is being changed right now. Try again later."
    case "delete_daily_limit": "Your server’s limit for today is reached."
    case "delete_failed": "Your server could not remove the file."
    case "delete_blocked_by_other_user": "Someone else uses it."
    case "delete_changed_since_preview": "The file has changed meanwhile."
    case let code? where code.hasPrefix("delete_"): "Your server protects this file."
    default: plainText(error)
    }
}

func leavingText(_ leaving: Deleting.Leaving) -> String {
    let isPart = if case .album = leaving.target { !leaving.isWholeAlbum } else { false }
    return isPart ? "Deleted \(songCount(leaving.songIDs.count)) of “\(leaving.target.name)”." : "Deleted “\(leaving.target.name)”."
}

private let oneStarRisk = " Your server may delete songs you rate one star."

func deleteTexts(_ question: Deleting.Question) -> (title: String, message: String, button: String) {
    let name = "“\(question.target.name)”"
    let playlists = question.playlists.isEmpty ? "" : " Also in: \(question.playlists.joined(separator: ", "))."
    switch question.kind {
    case .deleteSong:
        return ("Delete \(name) for Good?", "The file is deleted from your server.\(playlists)", "Delete File")
    case .deleteAlbum(let count, let all, let bytes):
        let size = bytes > 0 ? " (\(sizeText(bytes)))" : ""
        let stay = all - count
        guard stay > 0 else {
            return ("Delete \(name) for Good?", "Deletes \(songCount(count))\(size) from your server.\(playlists)", "Delete Album")
        }
        var text = "Deletes \(count) of \(all) songs\(size) from your server."
        if question.shared == 1 {
            text += " Others use 1 song, so it stays, but hidden from your mixes: no heart, and one star."
        } else if question.shared > 1 {
            text += " Others use \(question.shared) songs, so they stay, but hidden from your mixes: no hearts, and one star."
        }
        if question.warnsOfStars { text += oneStarRisk }
        if stay > question.shared { text += " Your server protects \(songCount(stay - question.shared))." }
        return ("Delete Songs of \(name) for Good?", text + playlists, "Delete Files")
    case .hide(let warns):
        let risk = warns ? oneStarRisk : ""
        if case .album = question.target {
            return (
                "Hide \(name)?",
                "Others use these songs, so they stay on the server. Hiding keeps them out of your mixes: no hearts, and one star.\(risk)", "Hide"
            )
        }
        return (
            "Hide \(name)?",
            "Others use this song, so it stays on the server. Hiding keeps it out of your mixes: no heart, and one star.\(risk)", "Hide"
        )
    }
}
