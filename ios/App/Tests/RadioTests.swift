import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct RadioTests {
    private let stage: Stage
    private var services: AppServices { stage.services }
    private var player: PlayerService { stage.services.player }
    private var core: FakeCore { stage.core }
    private let songs: [FfiTrack]

    init() async throws {
        stage = try await Stage()
        songs = stage.core.answers.songs
        // The core begins with the song itself.
        core.answers.radio = .success([songs[1], songs[2], songs[3]].map(\.id))
    }

    private var asked: [String] { core.journal.all.filter { $0.hasPrefix("radio") } }
    private var queue: [String] { player.queue.entries.map(\.songID) }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), sourceLocation: line)
    }
    private func pause() async throws { try await Task.sleep(for: .milliseconds(80)) }

    @Test func radioBeginsWithItsSong() async throws {
        services.startRadio(from: songs[1])
        #expect(player.notice == "Starting radio…")
        try await eventually { player.state == .playing }
        #expect(queue == [songs[1], songs[2], songs[3]].map(\.id) && player.currentSong?.id == songs[1].id)
        #expect(asked == ["radio song \(songs[1].id) 25"])
    }

    @Test func artistRadioUsesTheName() async throws {
        services.startRadio(from: core.answers.artists[0])
        try await eventually { player.state == .playing }
        #expect(asked == ["radio artist Static Harbor 25"] && queue.count == 3)
    }

    @Test func fromThePlayingSongTheMusicGoesOn() async throws {
        await player.play(Array(songs[0..<6]), at: 1, shuffled: false)
        try await eventually { player.state == .playing }
        let starts = stage.engine.loaded.count
        player.pause()
        services.startRadio(from: songs[1])
        try await eventually { queue.count == 4 }
        #expect(queue == songs[0..<4].map(\.id) && player.isActive && stage.engine.loaded.count == starts)
    }

    @Test func noSimilarSongsSaysSo() async throws {
        await player.play([songs[5]], at: 0, shuffled: false)
        core.answers.radio = .success([songs[1].id])
        services.startRadio(from: songs[1])
        try await eventually { player.notice == "No similar songs found." }
        #expect(queue == [songs[5].id])
        core.answers.radio = .success([])
        services.startRadio(from: core.answers.artists[0])
        try await eventually { asked.count == 2 && player.notice == "No similar songs found." }
        #expect(queue == [songs[5].id])
    }

    @Test func aFailureSaysWhy() async throws {
        core.answers.radio = .failure(.Http(detail: ""))
        services.startRadio(from: songs[1])
        try await eventually { player.notice?.hasPrefix("The radio could not start.") == true }
        #expect(queue.isEmpty)
    }

    @Test func otherMusicMeanwhileWins() async throws {
        core.answers.holdsRadio = true
        services.startRadio(from: songs[1])
        try await eventually { asked.count == 1 }
        services.play([songs[5]])
        try await eventually { player.currentSong?.id == songs[5].id }
        core.answers.holdsRadio = false
        try await pause()
        #expect(queue == [songs[5].id])
    }

    @Test func aSecondTapStartsOnce() async throws {
        core.answers.holdsRadio = true
        services.startRadio(from: songs[1])
        services.startRadio(from: songs[1])
        try await eventually { asked.count == 1 }
        try await pause()
        core.answers.holdsRadio = false
        try await eventually { player.state == .playing }
        #expect(asked.count == 1)
        services.startRadio(from: songs[2])
        try await eventually { player.currentSong?.id == songs[2].id }
    }

    @Test func onAnotherDeviceItPlaysThere() async throws {
        services.devices.screenChanged(isOnScreen: true)
        try await eventually { core.journal.all.contains("link 30") }
        core.hear([.fake(CoreStore.deviceID(), name: "iPhone"), .fake("kitchen", music: .fake([songs[5].id], isPlaying: true))], active: "kitchen")
        try await eventually { services.devices.devices.first?.snapshot != nil }
        services.remote.control("kitchen")
        services.startRadio(from: songs[1])
        try await eventually { core.answers.commands.contains { if case .loadQueue(let ids, _, _, _) = $0 { ids.count == 3 } else { false } } }
        #expect(queue.isEmpty && services.shown.currentSong?.id == songs[1].id)
    }
}
