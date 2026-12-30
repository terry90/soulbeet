import SoulbeetCore
import SwiftUI
import Testing

@testable import Soulbeet

/// The buttons for previews on an album page, and what stops a preview.
@MainActor
@Suite(.timeLimit(.minutes(2)))
struct ClipPictures {
    private static let keys = ["mb:track:r1:one", "mb:track:r1:none", "mb:track:r1:three", "mb:track:r1:later", nil]

    private func stage(look: Look = .glass, answers: ClipServer?) async throws -> Stage {
        let tracks = Self.keys.enumerated().map { index, key in
            var song = FfiOnlineTrackMatch.fake(index == 2 ? "A Song with a Very Long Name That Needs Two Lines" : "Song \(index)")
            (song.key, song.disc, song.position) = (key, 1, UInt32(index + 1))
            return song
        }
        let stage = try await Stage(look: look) {
            $0.bootstrap = .success(.with(navidrome: .fake, clips: true))
            $0.remoteAlbums["r1"] = FfiRemoteAlbumDetail(album: .fake("Morning Light", id: "r1"), tracks: tracks)
            $0.clips = answers
        }
        try await eventually { stage.services.clips.isOffered }
        return stage
    }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<500 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), sourceLocation: line)
    }

    private func asked(_ stage: Stage) -> [String] { stage.core.journal.all.filter { $0.hasPrefix("clips ") } }

    private func hear(_ stage: Stage) throws {
        let clips = stage.services.clips
        clips.press("mb:track:r1:one", FakeClip())
        let attempt = try #require(stage.clipOutput.told.last { $0.hasPrefix("load ") }.flatMap { UInt64($0.dropFirst(5)) })
        stage.clipOutput.onReport(attempt, .ready)
        stage.clipOutput.onReport(attempt, .sounding)
        #expect(clips.phase(of: "mb:track:r1:one") == .playing)
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func everyState(look: Look, size: DynamicTypeSize) async throws {
        let album = OnlineAlbumScreen(album: .fake("Morning Light", id: "r1"))
        let nobody = try await stage(look: look, answers: nil)
        try await nobody.show(album, size: size, most: 8)
        try nobody.save("clips-waiting-\(look)-\(size)")

        let stage = try await stage(look: look, answers: ClipServer())
        let clips = stage.services.clips
        try await stage.show(album, size: size, most: 8)
        try await eventually { !asked(stage).isEmpty }
        // The answer comes a moment later.
        try await Task.sleep(for: .milliseconds(500))
        try await stage.settle(most: 8)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("clips-found-\(look)-\(size)")

        clips.press("mb:track:r1:one", FakeClip())
        try await eventually { clips.phase(of: "mb:track:r1:one") == .busy }
        try stage.save("clips-busy-\(look)-\(size)")
        clips.leave()

        try hear(stage)
        try await Task.sleep(for: .seconds(2))
        try stage.save("clips-playing-\(look)-\(size)")
        #expect(try stage.overflow().width <= 0.5 && clips.part > 0.05)

        stage.services.connection.update(isOnline: false, isLimited: false)
        try await eventually { clips.live == nil }
        try await stage.settle(most: 8)
        try stage.save("clips-offline-\(look)-\(size)")
    }

    @Test func thereIsNoButtonAndNoQuestionWithoutTheServer() async throws {
        var song = FfiOnlineTrackMatch.fake("Song")
        song.key = Self.keys[0]
        let stage = try await Stage {
            $0.remoteAlbums["r1"] = FfiRemoteAlbumDetail(album: .fake("Morning Light", id: "r1"), tracks: [song])
        }
        try await stage.show(OnlineAlbumScreen(album: .fake("Morning Light", id: "r1")), most: 8)
        try await Task.sleep(for: .milliseconds(600))
        #expect(!stage.services.clips.isOffered && asked(stage).isEmpty)
        try stage.save("clips-off")
    }

    @Test func leavingThePageStopsIt() async throws {
        let stage = try await stage(answers: ClipServer())
        let (services, navigator) = (stage.services, Navigator())
        navigator.select(.search)
        navigator.open(.onlineAlbum(.fake("Morning Light", id: "r1")))
        try await stage.show(MainScreen(account: stage.account, navigator: navigator), most: 8)
        for (name, act) in [
            ("another page", { navigator.open(.album(id: "album1")) }), ("another tab", { navigator.select(.home) }),
            ("the app is put away", { services.screenChanged(isOnScreen: false) }),
        ] as [(String, () -> Void)] {
            try hear(stage)
            act()
            try await eventually { services.clips.live == nil }
            #expect(services.clips.live == nil, "\(name)")
        }
        services.screenChanged(isOnScreen: true)
        try hear(stage)
        try await services.session.signOut()
        #expect(services.clips.live == nil)
    }
}
