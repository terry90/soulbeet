import SoulbeetCore

/// Finds similar songs for a song or an artist, and plays them.
@MainActor
final class Radio {
    enum Seed: Equatable {
        case song(FfiTrack)
        case artist(String)
    }

    /// As many as on Soulbeet's website.
    private static let length: UInt32 = 25

    private var looking: Seed?
    /// Only the latest one starts.
    private var turn = 0

    private let library: LibraryStore
    /// Counts what the listener chose to play.
    private let choices: () -> Int
    private let tell: (String) -> Void
    private let play: (Seed, [FfiTrack]) -> Void
    private let core: () -> (any SessionCore)?

    init(
        library: LibraryStore, choices: @escaping () -> Int, tell: @escaping (String) -> Void,
        play: @escaping (Seed, [FfiTrack]) -> Void, core: @escaping () -> (any SessionCore)?
    ) {
        self.library = library
        self.choices = choices
        self.tell = tell
        self.play = play
        self.core = core
    }

    func start(from seed: Seed) {
        guard seed != looking, let core = core() else { return }
        looking = seed
        turn += 1
        let turn = turn
        let chosen = choices()
        tell("Starting radio…")
        Task {
            let found: Result<[FfiTrack], any Error>
            do { found = .success(try await songs(for: seed, from: core)) } catch { found = .failure(error) }
            guard turn == self.turn else { return }
            looking = nil
            // Other music plays by now.
            guard chosen == choices(), self.core() === core else { return }
            switch found {
            case .success(let songs):
                let isAlone = if case .song = seed { songs.count < 2 } else { songs.isEmpty }
                if isAlone { tell("No similar songs found.") } else { play(seed, songs) }
            case .failure(let error): tell("The radio could not start. \(plainText(error))")
            }
        }
    }

    /// Call when the account changes.
    func close() {
        turn += 1
        looking = nil
    }

    private func songs(for seed: Seed, from core: any SessionCore) async throws -> [FfiTrack] {
        switch seed {
        case .song(let song):
            let found = try await core.startRadio(seedSongId: song.id, seedArtist: nil, limit: Self.length)
            return [song] + (try await library.songs(ids: found.map(\.songId))).filter { $0.id != song.id }
        case .artist(let name):
            let found = try await core.startRadio(seedSongId: nil, seedArtist: name, limit: Self.length)
            return try await library.songs(ids: found.map(\.songId))
        }
    }
}
