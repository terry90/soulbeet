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

    private func hear(_ stage: Stage, _ key: String = "mb:track:r1:one", _ clip: FakeClip = FakeClip()) throws {
        let clips = stage.services.clips
        clips.press(key, clip)
        let attempt = try #require(stage.clipOutput.told.last { $0.hasPrefix("load ") }.flatMap { UInt64($0.dropFirst(5)) })
        stage.clipOutput.onReport(attempt, .ready)
        stage.clipOutput.onReport(attempt, .sounding)
        #expect(clips.phase(of: key) == .playing)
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

    /// The numbers on the left with the dots on the right of every row, and the text between them.
    private func parts(_ stage: Stage) throws -> (sides: [UInt8], middle: [UInt8]) {
        let (bytes, width, height) = try stage.pixels()
        var (sides, middle): ([UInt8], [UInt8]) = ([], [])
        for y in 0..<height {
            let row = bytes[y * width * 4..<(y + 1) * width * 4]
            sides += row.prefix(40 * 4) + row.suffix(60 * 4)
            middle += row.dropFirst(60 * 4).dropLast(160 * 4)
        }
        return (sides, middle)
    }

    /// With the longest names and names in other letters, in one line of a row and in several.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .xxxLarge, .accessibility5])
    func theNoticeForAnotherEditionMovesNothing(look: Look, size: DynamicTypeSize) async throws {
        let artists = ["Artist", "An Artist with a Very Long Name and the Whole Orchestra of a Very Large City", "Artist"]
        let tracks = artists.enumerated().map { index, artist in
            var song = FfiOnlineTrackMatch.fake("Song \(index)")
            (song.key, song.disc, song.position, song.artist) = ("mb:track:r1:other\(index)", 1, UInt32(index + 1), artist)
            return song
        }
        let server = try await ClipServer()
        let stage = try await Stage(look: look) {
            $0.bootstrap = .success(.with(navidrome: .fake, clips: true))
            $0.remoteAlbums["r1"] = FfiRemoteAlbumDetail(album: .fake("Morning Light", id: "r1"), tracks: tracks)
            $0.clips = server
        }
        let clips = stage.services.clips
        try await eventually { clips.isOffered }
        try await stage.show(OnlineAlbumScreen(album: .fake("Morning Light", id: "r1")), size: size, most: 8)
        if try stage.scrolls() { _ = try stage.coveredAtTheEnd() }
        try await eventually { !asked(stage).isEmpty }
        try await Task.sleep(for: .milliseconds(500))
        try await stage.settle(most: 8)
        let (before, height) = (try parts(stage), try stage.overflow().height)
        try stage.save("clips-exact-\(look)-\(size)")
        for index in 1...2 {
            for name in ["Live", "Morning Light (Deluxe Anniversary Edition with Everything That Was Ever Recorded)", "朝の光 デラックス"] {
                try hear(stage, "mb:track:r1:other\(index)", FakeClip(from: name))
                try await Task.sleep(for: .milliseconds(300))
                let now = try parts(stage)
                #expect(now.sides == before.sides && now.middle != before.middle, "\(index) \(name)")
                #expect(try stage.overflow().height == height && stage.overflow().width <= 0.5, "\(index) \(name)")
                try stage.save("clips-other-\(look)-\(size)-\(index)-\(name.count)")
                clips.leave()
            }
        }
        try await stage.settle(most: 8)
        let after = try parts(stage)
        #expect(after.sides == before.sides && after.middle == before.middle)
    }

    @Test(arguments: Look.allCases)
    func aSongOfTheLibraryPlaysWhereTheOthersDownload(look: Look) async throws {
        let tracks = (1...3).map { index in
            var song = FfiOnlineTrackMatch.fake("Song \(index)")
            (song.key, song.disc, song.position) = ("mb:track:r1:song\(index)", 1, UInt32(index))
            return song
        }
        let server = try await ClipServer()
        let stage = try await Stage(look: look) {
            $0.bootstrap = .success(.with(navidrome: .fake, clips: true))
            $0.remoteAlbums["r1"] = FfiRemoteAlbumDetail(album: .fake("Morning Light", id: "r1"), tracks: tracks)
            ($0.songs, $0.listsSongs, $0.clips) = ([.fake("2")], true, server)
        }
        await stage.services.catalog.refreshOwned()
        #expect(tracks.map { stage.services.requests.slot(of: $0) } == [.get, .ready, .get])
        try await eventually { stage.services.clips.isOffered }
        try await stage.show(OnlineAlbumScreen(album: .fake("Morning Light", id: "r1")), most: 8)
        func requested() -> [String] {
            asked(stage).flatMap { $0.split(separator: " ").dropFirst().map(String.init) }
        }
        try await eventually { requested().count >= 2 }
        try await stage.settle(most: 8)
        #expect(try stage.overflow().width <= 0.5)
        let expected = [tracks[0].key, tracks[2].key].compactMap { $0 }
        #expect(requested().sorted() == expected.sorted())
        try stage.save("clips-owned-\(look)")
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
            #expect(services.devices.isPreviewHeard())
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
