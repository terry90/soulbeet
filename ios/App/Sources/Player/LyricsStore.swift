import Foundation
import Observation
import SoulbeetCore

/// Lyrics that the user picked, or else those from the server, which are kept while the app is open.
@MainActor
@Observable
final class LyricsStore {
    enum State: Equatable {
        case loading
        case found(Lyrics)
        case missing
        case failed(String)
    }

    private(set) var state = State.loading
    /// Whether the user picked what is shown.
    private(set) var isPicked = false
    /// Nil for a song without lyrics.
    @ObservationIgnored private var known: [String: Lyrics?] = [:]
    private var song: FfiTrack?
    @ObservationIgnored private var account = 0
    private let reader: ServerReader
    private let picked: PickedLyrics

    init(reader: ServerReader, picked: PickedLyrics = PickedLyrics()) {
        self.reader = reader
        self.picked = picked
    }

    /// Another song can play before this store hears of it.
    func state(of songID: String?) -> State { song?.id == songID ? state : .loading }

    /// Nil without times, which nothing can follow.
    func timed(for songID: String?) -> Lyrics? {
        guard songID != nil, case .found(let lyrics) = state(of: songID), lyrics.isTimed else { return nil }
        return lyrics
    }

    func show(_ song: FfiTrack?) async {
        self.song = song
        isPicked = false
        guard let song else { return state = .missing }
        if let lyrics = picked[song.id].flatMap(Lyrics.init(text:)) {
            isPicked = true
            return show(lyrics)
        }
        if let lyrics = known[song.id] { return show(lyrics) }
        state = .loading
        let account = account
        do {
            let answers = try await reader.read(
                [LyricsAnswer].self, "api/client/lyrics", ["song_id": song.id, "artist": song.artistName, "title": song.title])
            guard account == self.account else { return }
            let lyrics = Lyrics(answers)
            known[song.id] = .some(lyrics)
            if self.song?.id == song.id, !isPicked { show(lyrics) }
        } catch {
            // Another song came, or the page was closed.
            guard account == self.account, self.song?.id == song.id, !isPicked, !Task.isCancelled else { return }
            state = .failed(reader.connection.isOnline ? plainText(error) : "Go online to see lyrics.")
        }
    }

    /// "None" can also mean that the server did not reach LRCLIB.
    func retry() async {
        if let song { known.removeValue(forKey: song.id) }
        await show(song)
    }

    /// The song need not be the one that is shown.
    func use(_ text: String, for song: FfiTrack) throws {
        try picked.set(text, for: song.id)
        guard self.song?.id == song.id, let lyrics = Lyrics(text: text) else { return }
        isPicked = true
        show(lyrics)
    }

    func removePicked() async {
        guard let song else { return }
        try? picked.set(nil, for: song.id)
        await retry()
    }

    func close() {
        account += 1
        known = [:]
        picked.close()
        isPicked = false
        song = nil
        state = .loading
    }

    private func show(_ lyrics: Lyrics?) { state = lyrics.map(State.found) ?? .missing }
}
