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

    @Test func thePageStopsAndGoesOnWithADeviceUnderControl() async throws {
        let (mine, list) = page(ofAlbum: 3)
        try await control(["s3", "s9", "s15", "s21"], at: 1, seconds: 40)
        #expect(services.sign(ofPage: list, album: mine) == .play)
        services.press(page: list, album: mine)
        #expect(services.sign(ofPage: list, album: mine) == .pause)
        try await eventually { commands == ["play"] }
        services.press(page: list, album: mine)
        #expect(services.sign(ofPage: list, album: mine) == .play)
        try await eventually { commands == ["play", "pause"] }
    }

    @Test func thePageStartsAnAlbumThatEndedOnADeviceUnderControl() async throws {
        let (mine, list) = page(ofAlbum: 3)
        try await control(["s3", "s9", "s15", "s21"], at: 3, seconds: 200)
        services.press(page: list, album: mine)
        try await eventually {
            commands == [
                "setShuffle(enabled: false)",
                "loadQueue(songIds: [\"s3\", \"s9\", \"s15\", \"s21\"], startIndex: 0, startPositionMs: 0, autoplay: true)",
            ]
        }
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
        // After its last song it begins with its first one, as on its page.
        try await endQueue(shuffled: true)
        let loads = engine.loaded.count
        services.play(mix: mix)
        try await eventually { engine.loaded.count > loads && player.state == .playing }
        #expect(player.currentSong?.id == "s3" && !player.queue.isShuffled)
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
        // After its last song it begins with its first one, whatever order the queue had.
        try await endQueue(shuffled: true)
        #expect(services.sign(of: album) == .play)
        let loads = engine.loaded.count
        services.press(album)
        try await eventually { engine.loaded.count > loads && player.state == .playing }
        #expect(player.currentSong?.id == "s3" && !player.queue.isShuffled)
    }

    /// The last song of the queue plays to its end.
    private func endQueue(shuffled: Bool) async throws {
        player.setShuffled(shuffled)
        let last = try #require(player.queue.entries.last)
        let loads = engine.loaded.count
        player.jump(to: last.id)
        try await eventually { engine.loaded.count > loads && player.state == .playing }
        engine.finish()
        try await eventually { player.state == .paused }
    }

    /// An album of the library and its songs, as its page has them.
    private func page(ofAlbum index: Int) -> (album: FfiAlbum, songs: [FfiTrack]) {
        let album = stage.core.answers.albums[index]
        return (album, songs.filter { $0.albumId == album.id })
    }

    @Test func thePageOfAnAlbumStopsAndGoesOn() async throws {
        let (mine, list) = page(ofAlbum: 3)
        let other = page(ofAlbum: 0)
        #expect(services.sign(ofPage: list, album: mine) == .play)
        // A row of the page started it.
        services.play(list, at: 2)
        try await eventually { player.state == .playing }
        #expect(services.sign(ofPage: list, album: mine) == .pause)
        #expect(services.sign(ofPage: other.songs, album: other.album) == .play)
        engine.move(to: 70)
        services.press(page: list, album: mine)
        #expect(player.state == .paused && services.sign(ofPage: list, album: mine) == .play)
        services.press(page: list, album: mine)
        try await eventually { player.state == .playing }
        #expect(player.currentSong?.id == "s15" && engine.loaded.count == 1 && engine.position == 70)
    }

    @Test(arguments: [false, true]) func thePageStartsAgainAfterTheLastSong(shuffled: Bool) async throws {
        let (mine, list) = page(ofAlbum: 3)
        services.play(list, shuffled: shuffled)
        try await eventually { player.state == .playing }
        try await endQueue(shuffled: shuffled)
        #expect(services.sign(ofPage: list, album: mine) == .play)
        let loads = engine.loaded.count
        services.press(page: list, album: mine)
        try await eventually { engine.loaded.count > loads && player.state == .playing }
        #expect(player.currentSong?.id == "s3" && !player.queue.isShuffled && engine.starts.last == 0)
    }

    /// Somebody pressed Play in the player after the last song.
    @Test func thePageGoesOnWithAQueueThatBeganAgain() async throws {
        let (mine, list) = page(ofAlbum: 3)
        services.play(list)
        try await eventually { player.state == .playing }
        try await endQueue(shuffled: false)
        player.resume()
        try await eventually { player.state == .playing }
        engine.move(to: 30)
        let loads = engine.loaded.count
        services.press(page: list, album: mine)
        #expect(player.state == .paused)
        services.press(page: list, album: mine)
        try await eventually { player.state == .playing }
        #expect(engine.loaded.count == loads && engine.position == 30)
    }

    @Test func thePageStopsWhileItsSongLoads() async throws {
        let (mine, list) = page(ofAlbum: 3)
        engine.playsAtOnce = false
        services.press(page: list, album: mine)
        try await eventually { engine.loaded.count == 1 }
        #expect(services.sign(ofPage: list, album: mine) == .loading)
        services.press(page: list, album: mine)
        #expect(player.state == .paused && !engine.isPlaying && services.sign(ofPage: list, album: mine) == .play)
    }

    /// The album still counts the songs that are about to be deleted.
    @Test func thePageOfAnAlbumWithOneSongLeftStops() async throws {
        let (mine, list) = page(ofAlbum: 3)
        services.play([list[0]])
        try await eventually { player.state == .playing }
        #expect(services.sign(ofPage: list, album: mine) == .play)
        #expect(services.sign(ofPage: [list[0]], album: mine) == .pause)
    }

    @Test func thePageOfAMixStartsItsNewSongs() async throws {
        let mix = try #require(stage.core.answers.playlists.first { $0.id == "drive" })
        let old = [songs[3], songs[4], songs[5]]
        services.play(mix: mix)
        try await eventually { player.state == .playing }
        #expect(services.sign(ofPage: old, playlist: mix.id) == .pause)
        services.press(page: old, playlist: mix.id)
        #expect(player.state == .paused && services.sign(ofPage: old, playlist: mix.id) == .play)
        services.press(page: old, playlist: mix.id)
        try await eventually { player.state == .playing }
        #expect(engine.loaded.count == 1)
        // Only one song of the queue is still on the page. While it plays, that does not matter.
        let new = [songs[10], songs[11], songs[3]]
        #expect(services.sign(ofPage: new, playlist: mix.id) == .pause)
        services.press(page: new, playlist: mix.id)
        #expect(player.state == .paused && services.sign(ofPage: new, playlist: mix.id) == .play)
        services.press(page: new, playlist: mix.id)
        try await eventually { engine.loaded.count == 2 && player.state == .playing }
        #expect(player.currentSong?.id == "s10" && services.sign(ofPage: new, playlist: mix.id) == .pause)
    }

    /// Its songs are gone, and there is nothing else to start.
    @Test func thePageWithoutSongsStopsAndGoesOn() async throws {
        services.play([songs[3], songs[4]], playlist: "drive")
        try await eventually { player.state == .playing }
        #expect(services.sign(ofPage: [], playlist: "drive") == .pause && !services.holds(page: [], playlist: "late_night"))
        services.press(page: [], playlist: "drive")
        #expect(player.state == .paused && services.holds(page: [], playlist: "drive"))
        services.press(page: [], playlist: "drive")
        try await eventually { player.state == .playing }
        #expect(engine.loaded.count == 1)
    }

    @Test func aListWithoutANameAlwaysStarts() async throws {
        let list = [songs[3], songs[4]]
        services.play(list)
        try await eventually { player.state == .playing }
        #expect(services.sign(ofPage: list) == .play)
        services.press(page: list)
        try await eventually { engine.loaded.count == 2 }
    }

    @Test func aPausedPlaylistIsStillItsPageWithHalfOfItsSongs() {
        var queue = PlayQueue()
        queue.start(["a", "b", "c", "d"], at: 0, shuffled: false)
        #expect(isStillListed(queue, on: ["a", "b"]) && !isStillListed(queue, on: ["a", "x"]))
        // What was added does not count.
        queue.addToQueue(["e", "f", "g"])
        queue.appendEndless([("h", "")])
        #expect(isStillListed(queue, on: ["a", "b"]) && !isStillListed(queue, on: ["e", "f", "g", "h"]))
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
