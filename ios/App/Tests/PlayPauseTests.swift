import SoulbeetCore
import Testing

@testable import Soulbeet

/// The button that starts music also stops it, and lets it go on where it was.
@MainActor
@Suite(.timeLimit(.minutes(1)))
struct PlayPauseTests {
    private let stage: Stage
    private let tile: FfiResumeTile
    private let album = FfiOnlineAlbumMatch.fake("Long Way Down", artist: "Static Harbor", tracks: 4)
    private var services: AppServices { stage.services }
    private var player: PlayerService { stage.services.player }
    private var engine: FakeEngine { stage.engine }
    private var songs: [FfiTrack] { stage.core.answers.songs }

    init() async throws {
        let key = album.libraryKey
        stage = try await Stage {
            ($0.albums[3].libraryKey, $0.albums[3].songCount) = (key, 4)
            $0.members[.playlist(id: "drive")] = ["s3", "s4", "s5"]
        }
        // An album with the songs 3, 9, 15 and 21, left after 90 seconds of the first.
        tile = stage.core.answers.tiles[3]
        await stage.services.catalog.refreshOwned()
    }

    private func eventually(_ line: SourceLocation = #_sourceLocation, _ condition: () -> Bool) async throws {
        for _ in 0..<300 where !condition() { try await Task.sleep(for: .milliseconds(10)) }
        #expect(condition(), "\(player.currentSong?.id ?? "") \(player.state)", sourceLocation: line)
    }

    @Test func jumpBackInStopsAndGoesOnAtTheSamePlace() async throws {
        #expect(services.sign(of: tile) == .play)
        services.resume(tile)
        try await eventually { player.state == .playing }
        #expect(player.currentSong?.id == "s3" && engine.starts == [90] && services.sign(of: tile) == .pause)
        #expect(services.sign(of: stage.core.answers.tiles[2]) == .play)
        engine.move(to: 101)
        services.resume(tile)
        #expect(player.state == .paused && !engine.isPlaying && services.sign(of: tile) == .play)
        services.resume(tile)
        try await eventually { player.state == .playing }
        #expect(engine.loaded.count == 1 && engine.position == 101 && services.sign(of: tile) == .pause)
    }

    /// The first seconds of a song get no place, so the tile still names the one before.
    @Test func jumpBackInGoesOnWithASongThatJustBegan() async throws {
        services.resume(tile)
        try await eventually { player.state == .playing }
        engine.move(to: 100)
        player.next()
        try await eventually { player.currentSong?.id == "s9" && player.state == .playing }
        #expect(services.sign(of: tile) == .pause)
        services.resume(tile)
        #expect(player.state == .paused)
        await services.recorder.finishWriting()
        services.resume(tile)
        try await eventually { player.state == .playing }
        #expect(player.currentSong?.id == "s9")
    }

    @Test func jumpBackInGoesWhereAnotherDevicePlayedOn() async throws {
        services.resume(tile)
        try await eventually { player.state == .playing }
        engine.move(to: 100)
        services.resume(tile)
        await services.recorder.finishWriting()
        var newer = tile
        (newer.songId, newer.index, newer.positionMs) = ("s15", 2, 42_000)
        services.resume(newer)
        try await eventually { player.currentSong?.id == "s15" && player.state == .playing }
        #expect(engine.starts.last == 42)
    }

    @Test func aMixStopsAndGoesOnAtTheSamePlace() async throws {
        let mixes = stage.core.answers.playlists
        let mix = try #require(mixes.first { $0.id == "drive" }), other = try #require(mixes.first { $0.id == "late_night" })
        services.play(mix: mix)
        try await eventually { player.state == .playing }
        #expect(player.currentSong?.id == "s3" && services.sign(of: mix) == .pause && services.sign(of: other) == .play)
        engine.move(to: 70)
        services.play(mix: mix)
        #expect(player.state == .paused && services.sign(of: mix) == .play)
        services.play(mix: mix)
        try await eventually { player.state == .playing }
        #expect(engine.loaded.count == 1 && engine.position == 70 && services.sign(of: mix) == .pause)
    }

    @Test func aSongOfTheCatalogStopsAndGoesOn() async throws {
        let song = FfiOnlineTrackMatch.fake("Echo", artist: "Static Harbor")
        let mine = try #require(services.catalog.owned.song(song))
        #expect(services.requests.slot(of: song) == .ready && services.sign(of: song) == .play)
        services.press(song)
        try await eventually { player.state == .playing }
        #expect(player.currentSong?.id == mine.id && services.sign(of: song) == .pause && services.sign(of: mine) == .pause)
        engine.move(to: 50)
        services.press(song)
        #expect(player.state == .paused && services.sign(of: song) == .play)
        services.press(song)
        try await eventually { player.state == .playing }
        #expect(engine.loaded.count == 1 && engine.position == 50)
    }

    @Test func anAlbumOfTheCatalogStopsAndGoesOn() async throws {
        #expect(services.requests.slot(of: album) == .ready)
        // One of its songs alone is not the album.
        services.play([songs[3]])
        try await eventually { player.state == .playing }
        #expect(services.sign(of: album) == .play)
        services.press(album)
        try await eventually { engine.loaded.count == 2 && player.state == .playing }
        #expect(player.currentSong?.id == "s3" && services.sign(of: album) == .pause)
        engine.move(to: 20)
        services.press(album)
        #expect(player.state == .paused && services.sign(of: album) == .play)
        services.press(album)
        try await eventually { player.state == .playing }
        #expect(engine.loaded.count == 2 && engine.position == 20)
        // The button at the top of its page begins again, as in the library.
        services.play(album)
        try await eventually { engine.loaded.count == 3 }
        #expect(engine.starts.last == 0)
    }
}
