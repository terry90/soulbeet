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
        let pages = ["/api/vibe/capabilities": MoodTests.lists("full_audio"), "/api/vibe/preview": MoodTests.preview(3, ["s1", "s2", "s3"])]
        stage = try await Stage(pages: pages) {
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

    @Test func jumpBackInGoesOnAfterASongThatEndedAlone() async throws {
        var ended = tile
        ended.finishing = true
        services.play([songs[3]])
        try await eventually { player.state == .playing }
        engine.move(to: 170)
        engine.finish()
        try await eventually { player.state == .paused }
        await services.recorder.finishWriting()
        services.resume(ended)
        try await eventually { player.currentSong?.id == "s9" && player.state == .playing }
        // The new song has no place yet, so the tile still names the one that ended.
        services.resume(ended)
        #expect(player.state == .paused)
        services.resume(ended)
        #expect(player.isActive && engine.loaded.count == 2)
    }

    /// The kitchen is paused, and this iPhone controls it.
    private func control(_ ids: [String], at index: Int, seconds: Double, shuffled: Bool = false) async throws {
        services.devices.screenChanged(isOnScreen: true)
        try await eventually { stage.core.journal.all.contains("link 30") }
        let music = FfiPlaybackSnapshot.fake(ids, at: index, seconds: seconds, shuffled: shuffled)
        stage.core.hear([.fake(CoreStore.deviceID(), name: "iPhone"), .fake("kitchen", music: music)], active: "kitchen")
        try await eventually { services.devices.devices.first?.snapshot != nil }
        services.remote.control("kitchen")
        try await eventually { services.remote.isInLibrary(ids[index]) }
    }

    private var commands: [String] { stage.core.answers.commands.map { "\($0)" } }

    /// The tile hears nothing of what plays there, so it can still name the end of a song.
    @Test(arguments: [0, 2]) func jumpBackInGoesOnWhereADeviceUnderControlStopped(index: Int) async throws {
        let ids = ["s3", "s9", "s15", "s21"]
        var ended = tile
        ended.finishing = true
        try await control(ids, at: index, seconds: 40)
        services.resume(ended)
        #expect(services.remote.isActive && services.remote.currentSong?.id == ids[index])
        try await eventually { commands == ["play"] }
        // It is still the album with a song that was added from here.
        services.add([songs[4]], asNext: false)
        #expect(services.sign(of: tile) == .pause && services.sign(of: album) == .pause)
    }

    /// The album has ended there, also shuffled, or one of its songs is in a mix that was started there.
    @Test(arguments: [
        (["s3", "s9", "s15", "s21"], 3, 200, false), (["s3", "s9", "s15", "s21"], 1, 200, true), (["s4", "s5", "s9"], 2, 40, false),
    ] as [([String], Int, Double, Bool)])
    func jumpBackInStartsTheAlbumOnADeviceUnderControl(ids: [String], index: Int, seconds: Double, shuffled: Bool) async throws {
        try await control(ids, at: index, seconds: seconds, shuffled: shuffled)
        services.resume(tile)
        try await eventually {
            commands == [
                "setShuffle(enabled: false)",
                "loadQueue(songIds: [\"s3\", \"s9\", \"s15\", \"s21\"], startIndex: 0, startPositionMs: 90000, autoplay: true)",
            ]
        }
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

    private func quickMood(_ id: String) async throws -> MoodLists.Quick {
        if services.moods.lists == nil { await services.moods.load() }
        return try #require(services.moods.lists?.quick.first { $0.id == id })
    }

    /// The songs can arrive sooner than `eventually` looks again.
    private func pressAndCatchTheStart(of mood: MoodLists.Quick) async {
        services.press(mood)
        while services.sign(of: mood) != .starting { await Task.yield() }
    }

    @Test func aMoodStopsAndGoesOnAndTheFiltersStay() async throws {
        let moods = services.moods
        let mood = try await quickMood("deep_cuts"), other = try await quickMood("steady")
        moods.filter.toggle(style: "Rock")
        let filter = moods.filter
        try await eventually { moods.count == 3 }
        #expect(services.sign(of: mood) == .play)
        await pressAndCatchTheStart(of: mood)
        #expect(!player.isActive)
        try await eventually { player.state == .playing }
        #expect(player.currentSong?.id == "s1" && services.sign(of: mood) == .pause && services.sign(of: other) == .play)
        engine.move(to: 70)
        services.press(mood)
        #expect(player.state == .paused && services.sign(of: mood) == .play)
        services.press(mood)
        try await eventually { player.state == .playing }
        #expect(engine.loaded.count == 1 && engine.position == 70 && services.sign(of: mood) == .pause)
        #expect(moods.filter == filter && moods.count == 3)
    }

    @Test func choosingAnotherMoodLeavesTheMusicAlone() async throws {
        let mood = try await quickMood("steady"), other = try await quickMood("deep_cuts")
        services.press(mood)
        try await eventually { player.state == .playing }
        services.moods.choose(other)
        try await eventually { services.moods.count == 3 }
        #expect(services.moods.filter == other.filter)
        #expect(player.state == .playing && player.currentSong?.id == "s1" && engine.loaded.count == 1)
        #expect(services.sign(of: mood) == .pause && services.sign(of: other) == .play)
    }

    /// The stage has a mix with the id of this mood.
    @Test func aMoodIsNotTheMixOfThatName() async throws {
        let mood = try await quickMood("deep_cuts")
        let mixes = stage.core.answers.playlists
        let mix = try #require(mixes.first { $0.id == mood.id }), drive = try #require(mixes.first { $0.id == "drive" })
        services.press(mood)
        try await eventually { player.state == .playing }
        #expect(services.sign(of: mood) == .pause && services.sign(of: mix) == .play)
        services.add([songs[9]], asNext: true)
        #expect(services.sign(of: mood) == .pause)
        services.play(mix: drive)
        try await eventually { services.sign(of: drive) == .pause }
        #expect(services.sign(of: mood) == .play)
    }

    @Test func aMoodInThePlayerNeedsNoConnection() async throws {
        let mood = try await quickMood("steady"), other = try await quickMood("deep_cuts")
        services.press(mood)
        try await eventually { player.state == .playing }
        services.connection.update(isOnline: false, isLimited: false)
        #expect(services.holds(mood) && !services.holds(other))
        services.press(mood)
        #expect(player.state == .paused && services.sign(of: mood) == .play)
        await services.moods.play(other)
        #expect(services.holds(mood) && services.moods.starting == nil)
    }

    /// The last press was for the mood in the player, so the other one must not start.
    @Test func stoppingAMoodDropsTheOneThatStarts() async throws {
        let mood = try await quickMood("steady"), other = try await quickMood("deep_cuts")
        services.press(mood)
        try await eventually { player.state == .playing }
        await pressAndCatchTheStart(of: other)
        services.press(mood)
        #expect(player.state == .paused && services.sign(of: other) == .play)
        try await Task.sleep(for: .milliseconds(300))
        #expect(player.state == .paused && services.holds(mood) && engine.loaded.count == 1)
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

    /// Favorites can have several songs of an album.
    @Test func aListWithSongsOfAnAlbumIsNotTheAlbum() async throws {
        services.play([songs[3], songs[9], songs[4]])
        try await eventually { player.state == .playing }
        #expect(services.sign(of: album) == .play)
        services.press(album)
        try await eventually { engine.loaded.count == 2 && player.state == .playing }
        #expect(player.queue.entries.count == 4 && services.sign(of: album) == .pause)
        // It stays the album in another order and with added songs.
        services.add([songs[4]], asNext: true)
        services.add([songs[5]], asNext: false)
        player.setShuffled(true)
        #expect(services.sign(of: album) == .pause)
    }
}
