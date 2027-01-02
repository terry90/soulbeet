import Foundation
import Observation
import SoulbeetCore

/// Finds the songs of a mood that the listener puts together.
@MainActor
@Observable
final class MoodStore {
    static let most = 50

    var filter = MoodFilter() { didSet { if filter != oldValue { count(after: pause) } } }
    private(set) var lists: MoodLists?
    /// How many songs match. Nil while it is not known.
    private(set) var count: Int?
    private(set) var problem: String?
    enum Start: Equatable { case page, mood(String) }
    /// The button whose songs are on their way.
    private(set) var starting: Start?
    /// The main button of the page, not one of a quick mood.
    var isStarting: Bool { starting == .page }
    /// An older server has no moods.
    private(set) var isOffered = true

    /// Only the answer to the latest question counts.
    @ObservationIgnored private var turn = 0
    @ObservationIgnored private var asking: Task<Void, Never>?
    /// Goes up when the account changes.
    @ObservationIgnored private var round = 0
    /// Only the latest one starts music.
    @ObservationIgnored private var presses = 0

    private let server: any MoodAsking
    private let library: LibraryStore
    private let connection: Connection
    /// So that several quick changes ask only once.
    private let pause: Duration
    /// Counts what the listener chose to play.
    private let choices: () -> Int
    private let tell: (String) -> Void
    /// With the quick mood that the songs are from.
    @ObservationIgnored var onPlay: ([FfiTrack], MoodLists.Quick?) -> Void

    init(
        server: any MoodAsking, library: LibraryStore, connection: Connection, pause: Duration = .milliseconds(300),
        choices: @escaping () -> Int, tell: @escaping (String) -> Void,
        play: @escaping ([FfiTrack], MoodLists.Quick?) -> Void = { _, _ in }
    ) {
        self.server = server
        self.library = library
        self.connection = connection
        self.pause = pause
        self.choices = choices
        self.tell = tell
        onPlay = play
    }

    var canPlay: Bool { (count ?? 0) > 0 && !isStarting && connection.isOnline }

    var countText: String {
        switch count {
        case nil: problem == nil ? "Counting…" : ""
        case 0: "No songs match."
        case 1: "1 song matches."
        case let count? where count > Self.most: "\(count) songs match. Plays \(Self.most)."
        case let count?: "\(count) songs match."
        }
    }

    func load() async {
        guard connection.isOnline else { return problem = "Moods need a connection to your server." }
        problem = nil
        let round = round
        do {
            let lists = try await server.lists()
            guard round == self.round else { return }
            self.lists = lists
            isOffered = true
            count(after: .zero)
        } catch {
            guard round == self.round, !Task.isCancelled else { return }
            if error as? SignInError == .notOffered { isOffered = false }
            problem = plainText(error)
        }
    }

    func choose(_ mood: MoodLists.Quick) { filter = filter == mood.filter ? MoodFilter() : mood.filter }
    func reset() { filter = MoodFilter() }

    private func count(after pause: Duration) {
        turn += 1
        let turn = turn
        asking?.cancel()
        count = nil
        problem = nil
        asking = Task {
            if pause > .zero { do { try await Task.sleep(for: pause) } catch { return } }
            guard connection.isOnline else { return problem = "Moods need a connection to your server." }
            do {
                let found = try await server.preview(filter, limit: 1, seed: 0).matchingCount
                if turn == self.turn { count = found }
            } catch {
                if turn == self.turn { problem = plainText(error) }
            }
        }
    }

    /// Other songs of the mood each time.
    func play() async {
        guard canPlay else { return }
        await start(.page, filter, of: lists?.quick.first { $0.filter == filter })
    }

    /// The filters on the page stay as they are.
    func play(_ mood: MoodLists.Quick) async {
        guard connection.isOnline, starting != .mood(mood.id) else { return }
        await start(.mood(mood.id), mood.filter, of: mood)
    }

    /// For a newer press that only stops the music or lets it go on.
    func dropStart() {
        presses += 1
        starting = nil
    }

    private func start(_ button: Start, _ filter: MoodFilter, of mood: MoodLists.Quick?) async {
        presses += 1
        let (press, chosen) = (presses, choices())
        starting = button
        defer { if press == presses { starting = nil } }
        do {
            // Larger numbers lose digits on their way through JSON.
            let found = try await server.preview(filter, limit: Self.most, seed: .random(in: 1...0xFFFF_FFFF))
            let songs = try await library.songs(ids: found.tracks.map(\.songId))
            // Another button was pressed, or other music plays by now.
            guard press == presses, chosen == choices() else { return }
            if found.tracks.isEmpty { return tell("No songs match.") }
            if songs.isEmpty { return tell("These songs are not on your iPhone yet.") }
            onPlay(songs, mood)
            // The player takes them a moment later. The button must not blink until then.
            await Task.yield()
        } catch {
            if press == presses { tell("The mood could not start. \(plainText(error))") }
        }
    }

    /// Call when the account changes.
    func close() {
        round += 1
        turn += 1
        asking?.cancel()
        lists = nil
        isOffered = true
        dropStart()
        filter = MoodFilter()
        turn += 1
        asking?.cancel()
        count = nil
        problem = nil
    }
}
