import AVFoundation
import SoulbeetCore

@testable import Soulbeet

/// Plays nothing. Tests say what happens.
@MainActor
final class FakeEngine: AudioEngine {
    var onEvent: ((EngineEvent) -> Void)?
    var position = 0.0
    var duration: Double?
    private(set) var isPlaying = false
    /// What was loaded, in order, such as "a/original".
    private(set) var loaded: [String] = []
    private(set) var starts: [Double] = []
    private(set) var seeks: [Double] = []
    private(set) var currentID: UUID?
    private(set) var upcoming: [(name: String, id: UUID)] = []
    var next: (name: String, id: UUID)? { upcoming.first }
    var ahead = 1
    private(set) var places: [Int] = []
    private var volumes: [UUID: Float] = [:]
    var volume: Float? { currentID.flatMap { volumes[$0] } }
    func setVolume(_ volume: Float, of id: UUID) { volumes[id] = volume }
    /// Whether a song plays as soon as it is loaded.
    var playsAtOnce = true

    private func name(_ song: EngineSong) throws -> String {
        try makeAsset(song.source, storage: CoreStore().storage).url.pathComponents.suffix(2).joined(separator: "/")
    }

    func load(_ song: EngineSong, at seconds: Double) throws {
        loaded.append(try name(song))
        starts.append(seconds)
        currentID = song.id
        volumes[song.id] = song.volume
        position = seconds
        upcoming = []
    }

    func setUpcoming(_ songs: [EngineSong]) throws {
        upcoming = try songs.map { (try name($0), $0.id) }
        places = songs.map(\.place)
        for song in songs { volumes[song.id] = song.volume }
    }

    func skipToNext() {
        currentID = next?.id
        if !upcoming.isEmpty { upcoming.removeFirst() }
        position = 0
    }

    func play() {
        isPlaying = true
        if playsAtOnce { onEvent?(.playing) }
    }

    func pause() { isPlaying = false }
    func seek(to seconds: Double) {
        seeks.append(seconds)
        position = seconds
    }
    func stop() {
        isPlaying = false
        currentID = nil
        upcoming = []
    }

    // MARK: What happens

    func fail() { if let currentID { onEvent?(.failed(currentID)) } }

    func move(to seconds: Double) {
        position = seconds
        onEvent?(.moved)
    }

    /// Several songs went by while nobody looked.
    func pass(_ count: Int) {
        for _ in 0..<count { skipToNext() }
        if let currentID { onEvent?(.started(currentID)) }
        onEvent?(.playing)
    }

    /// The song ends by itself.
    func finish() {
        guard let ended = currentID else { return }
        onEvent?(.finished(ended))
        guard let next else { return }
        skipToNext()
        onEvent?(.started(next.id))
        onEvent?(.playing)
    }
}
