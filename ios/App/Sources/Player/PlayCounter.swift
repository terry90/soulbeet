import Foundation
import SoulbeetCore

/// A song that was heard long enough to count.
enum Play: Equatable {
    case library(FfiOutboxMutation)
    case discovery(FfiDiscoveryPlay)
}

/// The same rules as Soulbeet's Android app. Measures the time that was really played.
struct PlayCounter {
    private(set) var songID: String?
    /// Nil until the core or the server knows.
    private(set) var isDiscovery: Bool?
    private var play: FfiActiveDiscoveryPlay?
    private var listened = 0.0
    private var since: Double?
    private var sessionID: String?

    private let now: () -> Date
    /// Seconds that never jump, unlike the time of day, and that go on while the iPhone sleeps.
    private let clock: () -> Double

    init(now: @escaping () -> Date = { .now }, clock: @escaping () -> Double = { Double(runningMilliseconds()) / 1000 }) {
        self.now = now
        self.clock = clock
    }

    /// For saving. The next start continues it.
    var snapshot: FfiActiveDiscoveryPlay? {
        guard var play else { return nil }
        play.listenedMs = UInt64(listened * 1000)
        play.isPreview = isDiscovery
        return play
    }

    mutating func start(songID: String, isDiscovery: Bool?, resuming saved: FfiActiveDiscoveryPlay? = nil) {
        stop()
        self.songID = songID
        self.isDiscovery = isDiscovery
        guard let saved, saved.songId == songID else { return }
        play = saved
        listened = Double(saved.listenedMs) / 1000
        setKind(isDiscovery: saved.isPreview)
    }

    static func isEnough(_ listened: Double, of duration: Double) -> Bool { duration >= 30 && listened >= min(duration / 2, 240) }

    /// Heard before anybody counted.
    mutating func credit(_ seconds: Double) { listened += max(0, seconds) }

    mutating func stop() {
        songID = nil
        isDiscovery = nil
        play = nil
        listened = 0
        since = nil
        sessionID = nil
    }

    /// A song that is kept while it plays stays a Discovery play.
    mutating func setKind(isDiscovery: Bool?) {
        if self.isDiscovery != true, let isDiscovery { self.isDiscovery = isDiscovery }
    }

    /// Call often, and whenever playing starts or stops.
    mutating func tick(isPlaying: Bool, duration: Double, history: FfiDiscoveryHistory?) -> Play? {
        guard let songID else { return nil }
        let time = clock()
        if let since { listened += max(0, time - since) }
        since = isPlaying ? time : nil
        if isPlaying, play == nil {
            play = FfiActiveDiscoveryPlay(
                playId: UUID().uuidString.lowercased(), songId: songID, discoveryTrackId: nil,
                startedAtMs: Int64(now().timeIntervalSince1970 * 1000), expectedServer: history?.server ?? "",
                expectedUserId: history?.userId ?? "", generation: history?.enabled == true ? history?.generation : nil,
                isPreview: isDiscovery, listenedMs: 0, submitted: false)
        }
        if sessionID == nil { sessionID = history?.sessionId }
        checkPermission(history)

        guard let play, !play.submitted, let isDiscovery else { return nil }
        guard Self.isEnough(listened, of: duration) else { return nil }
        guard isDiscovery else {
            self.play?.submitted = true
            return .library(.scrobble(songId: songID, submission: true, playedAtUnix: play.startedAtMs / 1000))
        }
        guard let generation = play.generation, let sessionID else { return nil }
        self.play?.submitted = true
        return .discovery(
            FfiDiscoveryPlay(
                playId: play.playId, songId: songID, discoveryTrackId: play.discoveryTrackId,
                startedAtMs: play.startedAtMs, generation: generation, expectedUserId: play.expectedUserId,
                expectedServer: play.expectedServer, expectedSessionId: sessionID))
    }

    /// Once permission was withdrawn, turning it on again does not cover this play.
    private mutating func checkPermission(_ history: FfiDiscoveryHistory?) {
        guard isDiscovery != false, let play, play.generation != nil, !play.submitted else { return }
        let isAllowed =
            history?.enabled == true && history?.generation == play.generation && history?.server == play.expectedServer
            && history?.userId == play.expectedUserId && history?.sessionId == sessionID
        if !isAllowed { self.play?.generation = nil }
    }
}

/// Watches the player and hands plays that count to the core, which sends them now or later.
@MainActor
final class PlayReporter {
    var counter = PlayCounter()
    /// The play that the next song continues, from before the app was closed.
    var resuming: FfiActiveDiscoveryPlay?
    /// The play that was saved is over.
    var onFresh: () -> Void = {}

    private var duration = 0.0
    /// Of the song that begins next.
    private var heard = 0.0
    private let player: PlayerService
    private let core: () -> (any SessionCore)?

    init(player: PlayerService, core: @escaping () -> (any SessionCore)?) {
        self.player = player
        self.core = core
        player.observe { [weak self] in self?.received($0) }
        player.onPassed = { [weak self] in self?.passed($0, heard: $1) }
    }

    /// The speaker played on while the app slept. Discovery songs need to be watched, so they never count this way.
    private func passed(_ songs: [PassedSong], heard: Double) {
        self.heard = heard
        var songs = songs
        if songs.first?.id == counter.songID {
            // The rest of it went by unseen. The start may have been skipped.
            let listened = Double(counter.snapshot?.listenedMs ?? 0) / 1000 + max(0, duration - player.position)
            if counter.snapshot?.submitted == true || !PlayCounter.isEnough(listened, of: duration) { songs.removeFirst() }
        }
        // Its time is counted here, or somebody skipped it.
        counter.stop()
        guard !songs.isEmpty, let core = core() else { return }
        let now = Date.now.timeIntervalSince1970
        let known = player.songs
        Task {
            for song in songs where known[song.id]?.isDiscovery == false {
                guard (try? await core.classifyDiscovery(trackId: song.id)) == false else { continue }
                _ = try? await core.enqueueMutation(
                    mutation: .scrobble(songId: song.id, submission: true, playedAtUnix: Int64(now - song.ago)))
            }
            _ = try? await core.drainOutbox()
        }
    }

    /// The song goes on elsewhere and counts there. Heard here again, it is a new play.
    func startFresh() {
        resuming = nil
        guard let id = counter.songID else { return }
        let isDiscovery = counter.isDiscovery
        counter.start(songID: id, isDiscovery: isDiscovery)
        onFresh()
    }

    private func received(_ change: PlayerService.Change) {
        switch change {
        case .song:
            // The end of the song before.
            tick(isPlaying: false)
            counter.stop()
            let resuming = resuming
            self.resuming = nil
            guard let song = player.currentSong else { return }
            duration = Double(song.durationSecs)
            counter.start(songID: song.id, isDiscovery: song.isDiscovery ? true : nil, resuming: resuming)
            counter.credit(heard)
            heard = 0
            askForKind()
        case .state:
            tick(isPlaying: player.state == .playing)
            if player.state == .playing { askForKind() }
        case .moved:
            tick(isPlaying: player.state == .playing)
        case .queue, .seeked:
            break
        }
    }

    private func askForKind() {
        guard counter.isDiscovery == nil, let id = counter.songID, let core = core() else { return }
        Task {
            guard let kind = try? await core.classifyDiscovery(trackId: id), counter.songID == id else { return }
            counter.setKind(isDiscovery: kind)
        }
    }

    private func tick(isPlaying: Bool) {
        guard counter.songID != nil, let core = core() else { return }
        // The library knows the length better than a stream that is still being converted.
        let duration = duration > 0 ? duration : player.duration
        guard let play = counter.tick(isPlaying: isPlaying, duration: duration, history: core.discoveryHistorySync())
        else { return }
        Task {
            switch play {
            case .library(let edit):
                _ = try? await core.enqueueMutation(mutation: edit)
                _ = try? await core.drainOutbox()
            case .discovery(let play):
                _ = try? await core.enqueueDiscoveryPlay(play: play)
                _ = try? await core.drainDiscoveryPlays()
            }
        }
    }
}
