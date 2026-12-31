import Foundation
import Observation
import SoulbeetCore

enum FolderCheck {
    case unknown, checking, missing, ready
}

/// Downloads music of the catalog into the library of the server, each song and album once, and knows how far it is.
@MainActor
@Observable
final class MusicRequests {
    private struct Request {
        enum Stage: Equatable {
            /// The server has not said what becomes of it.
            case running
            /// Only its files tell more.
            case sent
            /// It may be in the library, and does not show.
            case attention
            case choose(FfiPickFound?)
            case failed(String)
            case arrived(songID: String)
        }

        var stage = Stage.running
        let artist: String
        let title: String
        /// The server has not answered yet, so news can come without a known number.
        var isAwaitingAnswer = true
        var id: String?
        var job: String?
        var batch: String?
        var transfers: Set<String> = []
        /// Files came, so without any it is over.
        var hasFiles = false
        /// Plays when it arrives, unless other music was chosen since. Nil: only downloads.
        var plays: Int?
        /// Asked for to play. Trying again does the same.
        var wantsToPlay = false
        /// The server could not say how it ended.
        var isUnconfirmed = false
        /// Since when an up to date list does not have it.
        var missingSince: ContinuousClock.Instant?

        var isRunning: Bool { stage == .running }
        /// The core tells its end, also after a break in the connection.
        var isFollowed: Bool { id != nil && job != nil }
    }

    private(set) var folder = FolderCheck.unknown
    private var songs: [String: Request] = [:]
    private var albums: [String: Request] = [:]
    private var list: FfiTransferSnapshot?
    /// What Transfers says of the songs on screen that are downloaded with something left to do.
    private var listed: [String: FfiStanding] = [:]

    @ObservationIgnored private var watched: [String: FfiOnlineTrackMatch] = [:]
    @ObservationIgnored private var looking: Task<Void, Never>?
    @ObservationIgnored private var looksAgain = false
    @ObservationIgnored private var overdue: Task<Void, Never>?
    /// News of albums whose number is not known yet.
    @ObservationIgnored private var early: [(batch: String, event: FfiAutoDownloadEvent)] = []
    @ObservationIgnored private var askingForSources = false
    /// Goes up when the account changes.
    @ObservationIgnored private var turn = 0

    @ObservationIgnored var play: (FfiTrack) -> Void = { _ in }
    @ObservationIgnored var tell: (String) -> Void = { _ in }
    @ObservationIgnored var offerSources: (FfiPickTarget, FfiPickFound?) -> Void = { _, _ in }
    @ObservationIgnored var openTransfers: () -> Void = {}
    /// Reads the library of the server again.
    @ObservationIgnored var sync: () async -> Void = {}

    private let server: any CatalogAsking
    private let connection: Connection
    private let owned: () -> OwnedMusic
    private let choices: () -> Int
    private let patience: Duration
    private let longest: Duration
    private let core: () -> (any SessionCore)?

    /// `choices` counts how often music was chosen. `patience` is the wait for files that are gone from the list,
    /// `longest` the one for an end that nobody tells.
    init(
        server: any CatalogAsking, connection: Connection, owned: @escaping () -> OwnedMusic, choices: @escaping () -> Int,
        patience: Duration = .seconds(20), longest: Duration = .seconds(900), core: @escaping () -> (any SessionCore)?
    ) {
        self.server = server
        self.connection = connection
        self.owned = owned
        self.choices = choices
        self.patience = patience
        self.longest = longest
        self.core = core
    }

    // MARK: Folder

    func checkFolder() async {
        guard !connection.settings.isOfflineOnly, folder != .checking else { return }
        let (before, turn) = (folder, turn)
        if before == .unknown { folder = .checking }
        let answer = try? await server.hasFolder()
        guard turn == self.turn else { return }
        folder = answer.map { $0 ? .ready : .missing } ?? before
    }

    // MARK: What a row shows

    func slot(of song: FfiOnlineTrackMatch) -> CatalogSlot {
        let key = Self.key(song)
        let request = songs[key]
        let own = request.flatMap(standing)
        let isRunning = request?.isRunning == true
        // While it runs, its files only say how far it is. Only the request says when it can play.
        func shows(_ files: FfiStanding) -> Bool { files.isGetting || files.left != nil && !(isRunning && files == .imported) }
        // Without the list, nobody can say that nothing is left of it.
        let isLeft = request?.stage == .attention && own == nil && (!isListKnown || request?.isUnconfirmed == true)
        var hasArrived = owned().song(song) != nil
        if case .arrived? = request?.stage { hasArrived = true }
        return asOfTheList(
            catalogSlot(
                asked: asked(request, waiting: waiting(key, isAlbum: false)),
                own: isLeft ? .notShown : request?.stage == .sent ? own : own.flatMap { shows($0) ? $0 : nil },
                named: (list?.onItsWay?.songs[key] ?? listed[key]).flatMap { shows($0) ? $0 : nil },
                inLibrary: hasArrived, reason: reason(request)))
    }

    func slot(of album: FfiOnlineAlbumMatch) -> CatalogSlot {
        let key = Self.key(album)
        let request = albums[key]
        return asOfTheList(
            catalogSlot(
                asked: asked(request, waiting: waiting(key, isAlbum: true)), own: request.flatMap(standing),
                named: list?.onItsWay?.albums[key], inLibrary: owned().hasWhole(album), reason: reason(request)))
    }

    private func asked(_ request: Request?, waiting: FfiWaiting?) -> Asked {
        switch request?.stage {
        case .running: .running
        case .sent, .attention: .sent
        case .choose: .choose
        case .failed: .failed
        case .arrived, nil: waiting == nil ? .no : .choose
        }
    }

    private func reason(_ request: Request?) -> String? {
        if case .failed(let reason)? = request?.stage { reason } else { nil }
    }

    private var isListKnown: Bool { list?.freshness == .live }

    private func asOfTheList(_ slot: CatalogSlot) -> CatalogSlot {
        if case .getting(let percent?, _) = slot, list?.freshness == .stale { return .getting(percent: percent, isOld: true) }
        return slot
    }

    /// What the files of a request say together. Nil when the list has none of them.
    private func standing(_ request: Request) -> FfiStanding? {
        guard let list, let known = list.onItsWay?.requests else { return nil }
        let sent = request.transfers.isEmpty
            ? nil : list.items.first { request.transfers.contains($0.item) || request.transfers.contains($0.id) }
        return [request.job, request.batch, sent?.batchId, sent?.item].lazy.compactMap { $0 }.compactMap { known[$0] }.first
    }

    private func waiting(_ key: String, isAlbum: Bool) -> FfiWaiting? {
        list?.groups.lazy.compactMap(\.waiting).first { $0.isAlbum == isAlbum && $0.nameKey == key }
    }

    /// The same song keeps its name in every catalog, so its row is the same on every page.
    private static func key(_ song: FfiOnlineTrackMatch) -> String { song.nameKey ?? song.id }
    private static func key(_ album: FfiOnlineAlbumMatch) -> String { album.nameKey ?? album.id }

    private static func key(artist: String, title: String) -> String? {
        keyedAlbum(
            album: FfiOnlineAlbumMatch(
                id: "", title: title, artist: artist, artistId: nil, releaseDate: nil, coverUrl: nil, mbid: nil,
                releaseTypes: [], trackCount: nil, provider: "deezer", nameKey: nil, libraryKey: nil)
        ).nameKey
    }

    // MARK: Asking

    /// The button of a song. A second try does what the first one would have done.
    func press(_ song: FfiOnlineTrackMatch) {
        let request = songs[Self.key(song)]
        if case .failed? = request?.stage { return get(song, plays: request?.wantsToPlay == true) }
        get(song, plays: true)
    }

    /// For something on the list that waits for a source, without those that were found.
    func askAgain(_ waiting: FfiWaiting) {
        switch waiting.target {
        case .song(let title, let artist, let album, let id, let seconds, let catalogKey, let disc, let position):
            let song = FfiOnlineTrackMatch(
                id: "", mbid: id ?? "", releaseMbid: nil, title: title, artist: artist, artistId: nil, album: album ?? "",
                albumId: nil, durationSecs: seconds ?? 0, year: nil, coverUrl: nil, variantLabel: nil, provider: "",
                nameKey: waiting.nameKey ?? Self.key(artist: artist, title: title), key: catalogKey, disc: disc,
                position: position)
            get(song, plays: false, again: true)
        case .album(let id, let title, let artist):
            let album = FfiOnlineAlbumMatch(
                id: id, title: title, artist: artist, artistId: nil, releaseDate: nil, coverUrl: nil, mbid: nil,
                releaseTypes: [], trackCount: nil, provider: "", nameKey: waiting.nameKey, libraryKey: nil)
            get(album, again: true)
        case .words: break
        }
    }

    /// `again` asks also for one that waits for a source.
    func get(_ song: FfiOnlineTrackMatch, plays: Bool, again: Bool = false) {
        let key = Self.key(song)
        switch slot(of: song) {
        case .getting: return
        case .ready: return plays ? playOwned(song, key) : tell("“\(song.title)” is already in your library.")
        case .choose: if !again { return chooseSource(for: song) }
        case .inTransfers: return openTransfers()
        case .failed, .get: break
        }
        guard mayAsk() else { return }
        var request = Request(artist: song.artist, title: song.title, plays: plays ? choices() : nil)
        request.wantsToPlay = plays
        songs[key] = request
        let fields = SongRequest(
            artist: song.artist, title: song.title, album: song.album, recordingID: song.mbid, releaseID: song.releaseMbid, seconds: song.durationSecs,
            catalogKey: song.key, disc: song.disc, position: song.position, plays: plays)
        let turn = turn
        Task {
            do {
                let answer = try await server.ask(for: fields)
                guard turn == self.turn else { return }
                started(key, answer, song: song, plays: plays)
            } catch {
                guard turn == self.turn, songs[key]?.isAwaitingAnswer == true else { return }
                songs[key]?.isAwaitingAnswer = false
                // News that came before say more.
                guard songs[key]?.isRunning == true else { return }
                fail(&songs[key], requestFailureText(error, isAlbum: false))
            }
        }
    }

    private func started(_ key: String, _ answer: SongAnswer, song: FfiOnlineTrackMatch, plays: Bool) {
        guard var request = songs[key], request.isAwaitingAnswer else { return }
        request.isAwaitingAnswer = false
        switch answer {
        case .owned(let id):
            songs[key] = request
            arrive(key, id, isNew: false)
        case .started(let id, let batch, let job):
            // Its end can come before this answer.
            guard request.isRunning else { return songs[key] = request }
            request.id = id.unlessBlank
            request.batch = batch
            request.job = job
            songs[key] = request
            if let id = request.id, let job, let core = core() {
                Task { try? await core.followRequest(requestId: id, jobId: job, artist: song.artist, title: song.title) }
            }
            if !plays { tell("Queued “\(song.title)” for download.") }
            lookThrough()
        }
    }

    func get(_ album: FfiOnlineAlbumMatch, again: Bool = false) {
        let key = Self.key(album)
        switch slot(of: album) {
        case .getting: return
        case .ready: return tell("“\(album.title)” is already in your library.")
        case .choose: if !again { return chooseSource(for: album) }
        case .inTransfers: return openTransfers()
        case .failed, .get: break
        }
        guard mayAsk(), let core = core() else { return }
        albums[key] = Request(artist: album.artist, title: album.title)
        let turn = turn
        Task {
            do {
                let batch = try await core.downloadRemoteAlbum(album: album)
                guard turn == self.turn, albums[key]?.isAwaitingAnswer == true else { return }
                albums[key]?.isAwaitingAnswer = false
                albums[key]?.batch = batch.unlessBlank
                let news = early.filter { $0.batch == batch }
                early.removeAll { $0.batch == batch }
                for item in news { received(item.event) }
                if albums[key]?.isRunning == true { tell("Queued “\(album.title)” for download.") }
                lookThrough()
            } catch {
                guard turn == self.turn, albums[key]?.isAwaitingAnswer == true else { return }
                albums[key]?.isAwaitingAnswer = false
                fail(&albums[key], requestFailureText(error, isAlbum: true))
            }
        }
    }

    /// The same album as it came out in other years and countries.
    func editions(of album: FfiOnlineAlbumMatch) async throws -> [Edition] {
        try await server.editions(group: album.releaseGroupMbid, artist: album.artist, title: album.title)
    }

    /// Why nothing can be sent now to one of the services.
    var whyHeld: String? {
        if connection.settings.isOfflineOnly { return "Offline Only is on. Turn it off first." }
        // What is asked for may be on its way already.
        return list?.holdsRequests == true ? "No connection to the server. You can download when it is back." : nil
    }

    /// Whether anything can be asked of the server now. Says why not.
    private func mayAsk() -> Bool {
        if connection.settings.isOfflineOnly, let whyHeld {
            tell(whyHeld)
        } else if folder == .missing {
            tell("Choose a music folder on the Soulbeet website before downloading.")
        } else if core() == nil || list == nil {
            tell("Still connecting to your library. Try again in a moment.")
        } else if let whyHeld {
            tell(whyHeld)
        } else {
            return true
        }
        return false
    }

    private func fail(_ request: inout Request?, _ reason: String) {
        request?.stage = .failed(reason)
        tell(reason)
    }

    // MARK: Choosing a source

    func chooseSource(for song: FfiOnlineTrackMatch) {
        let target = FfiPickTarget.song(
            title: song.title, artist: song.artist, album: song.album.unlessBlank, recordingMbid: song.mbid.unlessBlank,
            seconds: song.durationSecs > 0 ? song.durationSecs : nil, key: song.key, disc: song.disc,
            position: song.position)
        chooseSource(target, songs[Self.key(song)], waiting(Self.key(song), isAlbum: false))
    }

    func chooseSource(for album: FfiOnlineAlbumMatch) {
        let target = FfiPickTarget.album(id: album.id, title: album.title, artist: album.artist)
        chooseSource(target, albums[Self.key(album)], waiting(Self.key(album), isAlbum: true))
    }

    private func chooseSource(_ target: FfiPickTarget, _ request: Request?, _ waiting: FfiWaiting?) {
        if case .choose(let found?)? = request?.stage { return offerSources(target, found) }
        guard let waiting else { return offerSources(target, nil) }
        choose(waiting)
    }

    /// For something on the list that waits for a source.
    func choose(_ waiting: FfiWaiting) {
        guard !askingForSources, let core = core() else { return }
        askingForSources = true
        let turn = turn
        Task {
            let answer: Result<FfiPickFound?, any Error>
            do { answer = .success(try await core.waitingSources(jobId: waiting.jobId)) } catch { answer = .failure(error) }
            askingForSources = false
            guard turn == self.turn else { return }
            switch answer {
            case .success(let found?): offerSources(waiting.target, found)
            // It was answered on another device.
            case .success(nil): tell("It may be on its way. Check Transfers before you send it again.")
            case .failure(let error): tell(plainText(error))
            }
        }
    }

    /// The songs of a page of sources are on their way.
    func queued(_ target: FfiPickTarget, _ answer: FfiPickQueued) {
        func request(_ artist: String, _ title: String) -> Request {
            var request = Request(artist: artist, title: title)
            request.isAwaitingAnswer = false
            request.transfers = Set(answer.transfers)
            request.hasFiles = true
            return request
        }
        switch target {
        case .song(let title, let artist, _, _, _, _, _, _):
            if let key = Self.key(artist: artist, title: title) { songs[key] = request(artist, title) }
        case .album(_, let title, let artist):
            if let key = Self.key(artist: artist, title: title) { albums[key] = request(artist, title) }
        case .words: return
        }
        lookThrough()
    }

    // MARK: News

    func received(_ event: FfiAcquireAndPlayEvent) {
        let id = event.requestId.unlessBlank
        // Before the answer to the request, only the name tells which one it is.
        let key = songs.first { $0.value.id != nil && $0.value.id == id }?.key
            ?? Self.key(artist: event.artist, title: event.title).flatMap { songs[$0]?.isAwaitingAnswer == true ? $0 : nil }
        guard let key, var request = songs[key], request.isRunning || request.stage == .attention else { return }
        request.id = id ?? request.id
        switch event.stage {
        case .acquiring(_, _, let source, _):
            if source?.unlessBlank != nil { request.hasFiles = true }
            songs[key] = request
        case .importing, .indexing:
            request.hasFiles = true
            songs[key] = request
        case .ready(let song, _, _, let wasOwned, _):
            songs[key] = request
            arrive(key, song?.unlessBlank, isNew: !wasOwned)
        case .needsManualChoice(let search, let results, _, _):
            request.stage = .choose(FfiPickFound(searchId: search, candidates: results))
            songs[key] = request
            tell("No sure match for “\(request.title)”. Choose a source.")
        case .failed(_, _, missesInLibrary: true, _):
            request.stage = .attention
            songs[key] = request
        case .failed(let code, _, _, let problem):
            songs[key] = request
            fail(&songs[key], failureText(code: code, problem))
        case .unconfirmed:
            request.stage = .attention
            request.isUnconfirmed = true
            request.plays = nil
            songs[key] = request
            tell("“\(request.title)” may be on its way. Check Transfers before you send it again.")
        }
    }

    func received(_ event: FfiAutoDownloadEvent) {
        let batch =
            switch event {
            case .searching(let batch, _, _), .scoringResults(let batch, _, _), .pickedSource(let batch, _, _, _, _),
                .downloading(let batch), .fallbackToManual(let batch, _, _, _, _, _), .failed(let batch, _, _, _):
                batch
            }
        guard let key = albums.first(where: { $0.value.batch == batch })?.key else {
            // The answer that names it is on its way, or it is from another device.
            guard albums.values.contains(where: \.isAwaitingAnswer) else { return }
            early = early.suffix(50) + [(batch, event)]
            return
        }
        switch event {
        case .searching, .scoringResults: albums[key]?.stage = .running
        case .pickedSource, .downloading:
            albums[key]?.stage = .running
            albums[key]?.hasFiles = true
        case .fallbackToManual(_, let search, let results, _, _, _):
            albums[key]?.stage = .choose(FfiPickFound(searchId: search, candidates: results))
            tell("No sure match for “\(albums[key]?.title ?? "")”. Choose a source.")
        case .failed(_, let code, _, let problem): fail(&albums[key], albumFailureText(code: code, problem))
        }
    }

    func received(_ list: FfiTransferSnapshot) {
        let before = self.list
        self.list = list
        // Its source was chosen, or it was taken off the list, maybe on another device.
        let waiting = Set(list.groups.compactMap(\.waiting?.jobId))
        for gone in (before?.groups ?? []).compactMap(\.waiting) where !waiting.contains(gone.jobId) {
            guard let key = gone.nameKey else { continue }
            if gone.isAlbum, case .choose? = albums[key]?.stage { albums[key] = nil }
            if !gone.isAlbum, case .choose? = songs[key]?.stage { songs[key] = nil }
        }
        // What the server said while nobody listened is lost. The new list has what became of it.
        if let before, before.lists != list.lists, list.freshness == .live {
            for (key, request) in albums where request.isRunning && request.batch != nil && standing(request) == nil {
                albums[key]?.stage = .sent
            }
        }
        lookThrough()
        lookAtList()
    }

    /// Compares every request with the list.
    private func lookThrough() {
        var needsSync = false
        for (key, request) in songs {
            guard request.isRunning || request.stage == .attention else { continue }
            let files = standing(request)
            if request.isRunning, isOverdue(&songs[key], files) {
                songs[key]?.stage = .sent
                needsSync = true
                continue
            }
            switch files {
            case .failed(let problem): fail(&songs[key], problemText(problem))
            // Stopped, here or on another device.
            case .free: songs[key] = nil
            case .needsMatch, .notShown: songs[key]?.stage = .attention
            case .getting: songs[key]?.hasFiles = true
            case .ready where !request.isFollowed && !request.isAwaitingAnswer:
                songs[key]?.stage = .sent
                needsSync = true
            case .ready, .imported, nil: break
            }
        }
        for (key, request) in albums where request.isRunning {
            let files = standing(request)
            if isOverdue(&albums[key], files) {
                albums[key]?.stage = .sent
                needsSync = true
                continue
            }
            switch files {
            case .failed(let problem): fail(&albums[key], problemText(problem))
            case .free: albums[key] = nil
            case .getting: albums[key]?.hasFiles = true
            case .ready, .needsMatch, .notShown, .imported:
                albums[key]?.stage = .sent
                needsSync = true
            case nil: break
            }
        }
        if needsSync { Task { await sync() } }
        planNextLook()
    }

    /// Whether an up to date list does not have it for so long that its end must have been missed.
    private func isOverdue(_ request: inout Request?, _ files: FfiStanding?) -> Bool {
        guard let known = request, isListKnown, !known.isAwaitingAnswer, files == nil else {
            request?.missingSince = nil
            return false
        }
        guard let since = known.missingSince else {
            request?.missingSince = .now
            return false
        }
        return since.duration(to: .now) >= wait(for: known)
    }

    private func wait(for request: Request) -> Duration { request.hasFiles && !request.isFollowed ? patience : longest }

    /// A new list comes only when something changes.
    private func planNextLook() {
        overdue?.cancel()
        let waits = (Array(songs.values) + Array(albums.values)).filter(\.isRunning).compactMap { request in
            request.missingSince.map { wait(for: request) - $0.duration(to: .now) }
        }
        guard let next = waits.min() else { return }
        overdue = Task {
            do { try await Task.sleep(for: max(next, .zero) + .milliseconds(20)) } catch { return }
            lookThrough()
        }
    }

    /// Songs that a page shows. Transfers may have some of them with something left to do.
    func watch(_ songs: [FfiOnlineTrackMatch]) {
        let new = songs.filter { watched[Self.key($0)] == nil }
        guard !new.isEmpty else { return }
        for song in new { watched[Self.key(song)] = song }
        lookAtList()
    }

    /// One look at a time, because lists can come several times a second.
    private func lookAtList() {
        guard !watched.isEmpty, let core = core() else { return }
        guard looking == nil else { return looksAgain = true }
        let turn = turn
        looking = Task {
            repeat {
                looksAgain = false
                let songs = Array(watched)
                let states = (try? await core.listedSongs(songs: songs.map(\.value))) ?? []
                guard turn == self.turn else { return }
                var new: [String: FfiStanding] = [:]
                for (song, state) in zip(songs, states) {
                    switch state {
                    case .needsAttention: new[song.key] = .notShown
                    case .needsMatch: new[song.key] = .needsMatch
                    case .imported: new[song.key] = .imported
                    default: break
                    }
                }
                if new != listed { listed = new }
            } while looksAgain
            looking = nil
        }
    }

    // MARK: Arriving

    /// The song is in the library, where it may always have been.
    private func arrive(_ key: String, _ id: String?, isNew: Bool) {
        guard let request = songs[key], let core = core() else { return }
        // The end may be told twice.
        songs[key]?.stage = .sent
        let turn = turn
        Task {
            var song: FfiTrack?
            if let id { song = try? await core.syncSongById(songId: id) }
            if song == nil {
                await sync()
                if let id { song = try? await core.getTracksByIds(ids: [id]).first }
                song = song ?? owned().song(artist: request.artist, title: request.title)
            }
            guard turn == self.turn else { return }
            if let id = song?.id ?? id { songs[key]?.stage = .arrived(songID: id) }
            if let song, let plays = request.plays, plays == choices() {
                play(song)
            } else {
                tell("“\(request.title)” is \(isNew ? "in your library now" : "already in your library").")
            }
        }
    }

    private func playOwned(_ song: FfiOnlineTrackMatch, _ key: String) {
        if let mine = owned().song(song) { return play(mine) }
        guard let core = core() else { return }
        var id: String?
        if case .arrived(let known)? = songs[key]?.stage { id = known }
        let (before, turn) = (choices(), turn)
        Task {
            var mine: FfiTrack?
            if let id { mine = try? await core.getTracksByIds(ids: [id]).first }
            if mine == nil {
                await sync()
                mine = owned().song(song)
            }
            guard turn == self.turn, before == choices() else { return }
            if let mine { play(mine) } else { tell("“\(song.title)” is not in your library yet. Try again in a moment.") }
        }
    }

    /// Nothing of this account is left for the next one.
    func close() {
        turn += 1
        overdue?.cancel()
        looking?.cancel()
        looking = nil
        looksAgain = false
        folder = .unknown
        songs = [:]
        albums = [:]
        list = nil
        listed = [:]
        watched = [:]
        early = []
        askingForSources = false
    }
}

extension FfiOnlineAlbumMatch {
    func edition(_ edition: Edition) -> FfiOnlineAlbumMatch {
        keyedAlbum(
            album: FfiOnlineAlbumMatch(
                id: edition.id, title: edition.title, artist: artist, artistId: artistId,
                releaseDate: edition.date ?? edition.year,
                coverUrl: coverUrl, mbid: edition.id, releaseTypes: releaseTypes,
                trackCount: edition.trackCount > 0 ? UInt32(edition.trackCount) : nil, provider: CatalogStore.musicBrainz,
                nameKey: nil, libraryKey: nil, releaseGroupMbid: releaseGroupMbid, country: edition.country, format: edition.format, edition: edition.disambiguation))
    }
}

extension FfiWaiting {
    var isAlbum: Bool { if case .album = target { true } else { false } }
}
