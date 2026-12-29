import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct SongDetailsTests {
    static let song = #"""
        {"song_id":"s1","title":"Tide","artist":"Ann","album":"Sea","album_id":"al1","album_artist":"Ann","year":1996,"track_number":3,"genre":"Rock","format":"mp3","bitrate_kbps":320,
        "duration_secs":200,"has_cover_art":true,"has_synced_lyrics":false,"has_musicbrainz_match":true,"is_own_folder":true,"is_pending_discovery":false,"can_relocate":true,"visible_to_other_users":true,"own_playlists":[]}
        """#
    static let saved = #"{"dry_run":false,"relocated":false,"entries":[{"song_id":"s1","status":"retagged","title":"Tide","artist":"Ann","album":"Sea","warnings":[]}]}"#
    static let found = #"""
        {"dry_run":true,"relocated":false,"entries":[{"song_id":"s1","status":"would_retag","title":"Tide","artist":"Ann","album":"Sea","warnings":[],"candidates":{"kind":"track","candidates":[
        {"data_source":"MusicBrainz","id":"m1","artist":"Ann","title":"Tide","album":"Sea","year":1997,"country":"XE","disambig":null,"per_mille":990,"differs":[],"length_secs":201,"tracks":null},
        {"data_source":"MusicBrainz","id":"m2","artist":"Ann","title":"Tide (Live)","album":"Sea Live","year":null,"country":null,"disambig":"live","per_mille":700,"differs":["length"],"length_secs":260,"tracks":null}]}}]}
        """#

    private func details(_ bench: ServerBench, saved: @escaping () -> Void = {}) -> SongDetails {
        SongDetails(
            songID: "s1", server: CareServer(reader: bench.reader, writer: ServerWriter(session: bench.session, connection: bench.connection)),
            onSaved: saved)
    }
    private func loaded(_ bench: ServerBench, _ song: String = song, saved: @escaping () -> Void = {}) async -> SongDetails {
        bench.replies["/api/library-care/inspect/s1"] = song
        let details = details(bench, saved: saved)
        await details.load()
        return details
    }
    private func sent(_ bench: ServerBench) -> [NSDictionary] {
        bench.server.requests.filter { $0.url.lastPathComponent == "retag" }.compactMap { $0.json["req"] as? NSDictionary }
    }

    @Test func readsTheSong() async throws {
        let details = await loaded(try await ServerBench())
        #expect(details.fields == [.title: "Tide", .artist: "Ann", .album: "Sea", .albumArtist: "Ann", .genre: "Rock", .year: "1996", .track: "3", .disc: ""])
        #expect(details.canEdit && !details.hasChanges && details.tab == .edit)
    }

    /// Without a match, that is what is wrong with it.
    @Test func anUnmatchedSongLooksForAMatch() async throws {
        let song = Self.song.replacing(#""has_musicbrainz_match":true"#, with: #""has_musicbrainz_match":false"#)
        #expect(await loaded(try await ServerBench(), song).tab == .match)
    }

    @Test func sendsOnlyChangedFields() async throws {
        let bench = try await ServerBench()
        var saves = 0
        let details = await loaded(bench) { saves += 1 }
        bench.replies["/api/library-care/retag"] = Self.saved
        details.fields[.year] = " 1997 "
        details.fields[.title] = "Tide "
        // The server cannot empty a field.
        details.fields[.genre] = ""
        #expect(details.hasChanges)
        await details.save()
        #expect(sent(bench) == [["song_id": "s1", "mode": ["kind": "direct", "year": 1997], "dry_run": false, "relocate": false]])
        #expect(saves == 1 && details.hasSaved && details.problem == nil)
    }

    @Test func nothingChangedCannotBeSaved() async throws {
        let bench = try await ServerBench()
        let details = await loaded(bench)
        details.fields[.title] = "  "
        #expect(!details.hasChanges)
        await details.save()
        #expect(sent(bench).isEmpty)
    }

    @Test(arguments: [
        (SongField.year, "Year must be a whole number, such as 1997."), (.track, "Track number must be a whole number."),
        (.disc, "Disc number must be a whole number."),
    ])
    func numbersMustBeNumbers(field: SongField, text: String) async throws {
        let bench = try await ServerBench()
        let details = await loaded(bench)
        for wrong in ["-1", "19x", "99999999999"] {
            details.fields[field] = wrong
            #expect(details.wrongNumber == text, "\(wrong)")
            await details.save()
        }
        #expect(sent(bench).isEmpty)
    }

    @Test func findingMatchesWritesNothing() async throws {
        let bench = try await ServerBench()
        let details = await loaded(bench)
        bench.replies["/api/library-care/retag"] = Self.found
        details.isWholeAlbum = true
        await details.findMatches()
        #expect(sent(bench) == [["song_id": "s1", "album_id": "al1", "mode": ["kind": "rematch", "album_mode": true], "dry_run": true, "relocate": false]])
        #expect(details.matches?.map(\.id) == ["m1", "m2"] && details.picked == nil && !details.hasSaved)
    }

    @Test func appliesThePickedMatch() async throws {
        let bench = try await ServerBench()
        let details = await loaded(bench)
        bench.replies["/api/library-care/retag"] = Self.found
        await details.findMatches()
        await details.apply()
        #expect(sent(bench).count == 1)
        details.picked = details.matches?.last
        details.organizesFiles = true
        bench.replies["/api/library-care/retag"] = Self.saved
        await details.apply()
        #expect(
            sent(bench).last == [
                "song_id": "s1", "mode": ["kind": "rematch", "album_mode": false, "candidate": ["data_source": "MusicBrainz", "id": "m2"]],
                "dry_run": false, "relocate": true,
            ])
        #expect(details.hasSaved)
    }

    /// The matches of a song do not fit its album.
    @Test func anotherKindOfMatchStartsAgain() async throws {
        let bench = try await ServerBench()
        let details = await loaded(bench)
        bench.replies["/api/library-care/retag"] = Self.found
        await details.findMatches()
        details.picked = details.matches?.first
        details.isWholeAlbum = true
        #expect(details.matches == nil && details.picked == nil)
    }

    @Test(arguments: [
        (#""is_own_folder":true"#, #""is_own_folder":false"#, "This song is in someone else’s folder, so its details can’t be changed here."),
        (#""is_pending_discovery":false"#, #""is_pending_discovery":true"#, "Keep this song in your library before changing its details."),
    ])
    func someSongsAreReadOnly(old: String, new: String, text: String) async throws {
        let bench = try await ServerBench()
        let details = await loaded(bench, Self.song.replacing(old, with: new))
        details.fields[.title] = "Another"
        #expect(!details.canEdit && details.whyReadOnly == text)
        await details.save()
        await details.findMatches()
        #expect(sent(bench).isEmpty)
    }

    @Test func anErrorInTheAnswerIsNotSaved() async throws {
        let bench = try await ServerBench()
        var saves = 0
        let details = await loaded(bench) { saves += 1 }
        bench.replies["/api/library-care/retag"] =
            #"{"dry_run":false,"relocated":false,"entries":[{"song_id":"s1","status":"error","title":"","artist":"","album":"","error":"/music/secret"}]}"#
        details.fields[.title] = "Another"
        await details.save()
        #expect(details.problem == "The song could not be changed. It may be in use by a download, or its file can’t be written." && !details.hasSaved && saves == 0)
    }

    @Test func someSongsOfAnAlbumCanFail() async throws {
        let bench = try await ServerBench()
        let details = await loaded(bench)
        bench.replies["/api/library-care/retag"] = Self.found
        details.isWholeAlbum = true
        await details.findMatches()
        details.picked = details.matches?.first
        let failed = #"{"song_id":"s2","status":"error","title":"","artist":"","album":"","error":"x"}"#
        bench.replies["/api/library-care/retag"] = Self.saved.replacing(#""warnings":[]}"#, with: #""warnings":[]},\#(failed)"#)
        await details.apply()
        #expect(details.hasSaved && details.savedText == "Details saved, but 1 song could not be changed.")
    }

    @Test func aLostAnswerLoadsTheSongAgain() async throws {
        let bench = try await ServerBench()
        let details = await loaded(bench)
        bench.replies.set("/api/library-care/retag", .init(status: 504, body: ""))
        bench.replies["/api/library-care/inspect/s1"] = Self.song.replacing("Tide", with: "Another")
        details.fields[.title] = "Another"
        await details.save()
        #expect(details.fields[.title] == "Another" && !details.hasChanges && !details.hasSaved)
        #expect(details.problem == "Could not tell whether it was saved. These are the details the server has now." && sent(bench).count == 1)
    }

    @Test func aFailedLoadCanBeTriedAgain() async throws {
        let bench = try await ServerBench()
        bench.replies.set("/api/library-care/inspect/s1", .init(status: 500, body: ""))
        let details = details(bench)
        await details.load()
        #expect(details.song == nil && details.problem != nil)
        bench.replies["/api/library-care/inspect/s1"] = Self.song
        await details.load()
        #expect(details.song != nil && details.problem == nil)
    }

    // MARK: From every song

    @Test func detailsAreOfferedForLibrarySongs() async throws {
        let stage = try await Stage()
        await stage.services.edits.refresh()
        let songs = stage.core.answers.songs
        let new = try #require(songs.first { stage.services.edits.pick(for: $0) != nil })
        let old = try #require(songs.first { !$0.isDiscovery })
        #expect(stage.services.offersDetails(of: old) && !stage.services.offersDetails(of: new))
        stage.services.openDetails(of: old)
        #expect(stage.services.openedSong?.id == old.id)
    }

    @Test func aSavedChangeReachesThePlayer() async throws {
        let stage = try await Stage()
        await stage.services.player.play([stage.core.answers.songs[1]], at: 0, shuffled: false)
        stage.core.answers.songs[1].title = "A New Title"
        await stage.services.sync.syncNow()
        await stage.services.libraryChanged()
        #expect(stage.services.player.currentSong?.title == "A New Title")
    }

    /// Care looks through the whole library, which takes long.
    @Test func onlyAnOpenedCareLooksAgain() async throws {
        let stage = try await Stage()
        #expect(!stage.services.care.hasLooked)
        await stage.services.care.scan()
        #expect(stage.services.care.hasLooked)
        stage.services.care.close()
        #expect(!stage.services.care.hasLooked)
    }
}
