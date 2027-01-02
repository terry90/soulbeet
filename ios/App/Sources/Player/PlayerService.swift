import Foundation
import Observation
import SoulbeetCore

/// Plays the queue. Knows nothing about screens.
@MainActor
@Observable
final class PlayerService {
    enum State: Equatable {
        /// Nothing in the queue.
        case stopped
        case loading, playing, paused
    }

    enum Change {
        /// Another song, or the same one again.
        case song
        case state, moved, seeked
        /// The order, the songs in it, or the repeat mode.
        case queue
    }

    private(set) var queue = PlayQueue() {
        didSet {
            // Undo would take back the newer change as well.
            if beforeClearing != nil, queue.entries != oldValue.entries || queue.isShuffled != oldValue.isShuffled { beforeClearing = nil }
        }
    }
    private(set) var state = State.stopped {
        didSet {
            if sync.isPlaying != isActive { sync.isPlaying = isActive }
            if state != oldValue { notify(.state) }
        }
    }
    var isActive: Bool { state == .playing || state == .loading }
    /// Stopped by iOS, for example for a call. False as soon as the listener decides something.
    private(set) var wasStoppedBySystem = false
    /// Paused for a preview, which lets it go on. False as soon as anybody else decides something.
    @ObservationIgnored private(set) var isHeld = false
    /// Somebody decides something about the music here, even when that changes nothing.
    @ObservationIgnored var onTouched: () -> Void = {}
    /// Only a deliberate pause of this play lets another member resume it.
    private var pausedByChoice: UUID?
    private(set) var position = 0.0
    /// The queue ran out, and stands paused at its first song.
    private(set) var isOver = false
    /// Between two reports of the engine, too. Does not tell when it changes.
    var exactPosition: Double { state == .playing && current != nil ? engine.position : position }
    /// Something the listener should know. Goes away after a few seconds.
    private(set) var notice: String?
    /// It says what can be seen in the player anyway.
    private(set) var isNoticeForPages = false
    /// Whether a song is on this phone.
    @ObservationIgnored var isDownloaded: (String) -> Bool = { _ in false }
    var isOffline: Bool { !connection.isOnline || sync.isServerAway }
    /// A speaker has its own connection to the server.
    private var needsFiles: Bool { isOffline && !isElsewhere }
    /// The songs of the queue.
    private(set) var songs: [String: FfiTrack] = [:]
    /// Counts the queues. Songs that were looked up for an older one do not belong in this one.
    private(set) var generation = 0
    /// Looks for more songs when nothing follows. Nil when nobody can, or true when the queue goes on.
    @ObservationIgnored var askForMore: () -> Task<Bool, Never>? = { nil }
    @ObservationIgnored var isEndlessOn: () -> Bool = { false }
    @ObservationIgnored var switchEndless: (Bool) -> Void = { _ in }
    /// Nil for albums and other lists.
    private(set) var source: PlaylistSource?

    /// One try to play a song.
    private struct Attempt {
        var id = UUID()
        let entry: PlayQueue.Entry
        let isFallback: Bool
        /// Known once the core was asked.
        var song: EngineSong?
        var isFile: Bool { if case .localFile = song?.source { true } else { false } }
    }
    private var current: Attempt?
    /// What the engine holds after it, in order.
    private var upcoming: [Attempt] = []
    /// An answer that belongs to an older turn is ignored.
    private var turn = 0
    private var upcomingTurn = 0
    private var wantsToPlay = false
    private var failuresInARow = 0
    private var hidingNotice: Task<Void, Never>?
    private var beforeClearing: PlayQueue?
    private var undoTimer: Task<Void, Never>?
    private var stall: Task<Void, Never>?
    /// Songs that ended while the app slept, right before the next one begins.
    @ObservationIgnored var onPassed: ([PassedSong], Double) -> Void = { _, _ in }
    @ObservationIgnored private var observers: [(Change) -> Void] = []

    private let session: SessionService
    private let sync: SyncService
    private let library: LibraryStore
    private let connection: Connection
    /// This iPhone, or a speaker that loads the songs itself.
    @ObservationIgnored private var engine: any AudioEngine
    @ObservationIgnored private let home: any AudioEngine
    /// The music does not come out of this iPhone.
    private(set) var isElsewhere = false
    private let stallLimit: Duration
    private let undoTime: Duration
    private let noticeTime: Duration

    init(
        session: SessionService, sync: SyncService, library: LibraryStore, connection: Connection,
        engine: any AudioEngine = QueueEngine(), stallLimit: Duration = .seconds(8), undoTime: Duration = .seconds(5),
        noticeTime: Duration = .seconds(4)
    ) {
        self.session = session
        self.sync = sync
        self.library = library
        self.connection = connection
        self.engine = engine
        home = engine
        self.stallLimit = stallLimit
        self.undoTime = undoTime
        self.noticeTime = noticeTime
        engine.onEvent = { [weak self] in self?.received($0) }
        follow({ [weak self] in self?.isOffline }) { [weak self] _ in self?.prepareNext() }
        follow({ connection.settings.balance }) { [weak self] _ in self?.balanceVolume() }
        follow({ connection.settings.volumeAdjustment }) { [weak self] _ in self?.balanceVolume() }
        follow({ connection.settings.isOfflineOnly }) { [weak self] isOn in if isOn { self?.leaveStream() } }
        follow({ [weak self] in self?.library.hidden }) { [weak self] _ in self?.passOverHidden() }
        follow({ [weak self] in self?.library.version }) { [weak self] _ in Task { await self?.refreshSongs() } }
    }

    var currentSong: FfiTrack? { queue.current.flatMap { songs[$0.songID] } }
    /// What the song that plays comes from. Nil while it is looked for.
    var heard: EngineSong? { current?.song }
    /// Excludes a restored queue, a failed load and a switch to another copy of the same song.
    var canShareSong: Bool {
        guard let current, current.song != nil, current.entry.id == queue.current?.id else { return false }
        return state == .playing || (state == .paused && pausedByChoice == current.id)
    }
    var duration: Double { engineDuration ?? Double(currentSong?.durationSecs ?? 0) }
    private var engineDuration: Double? { current == nil ? nil : engine.duration }

    /// What plays, or what would play now.
    var quality: SoundQuality? {
        guard let song = currentSong else { return nil }
        // Without an address, a speaker played it already when the app was opened.
        if let source = heard?.source, !source.isUnknown { return SoundQuality(of: song, from: source) }
        if isElsewhere { return SoundQuality(of: song, as: castFormat(for: song).profile) }
        // Downloads are always in the best quality.
        return SoundQuality(of: song, as: songFormat(for: song, quality: isDownloaded(song.id) ? .original : connection.quality))
    }

    /// For looking up more about the song that plays.
    func heardSource() async -> (song: FfiTrack, source: FfiPlaybackSource)? {
        guard let heard else { return nil }
        guard heard.source.isUnknown else { return (heard.song, heard.source) }
        guard let source = try? await session.core?.resolveStreamSource(trackId: heard.song.id, profile: castFormat(for: heard.song).profile)
        else { return nil }
        return (heard.song, source)
    }

    func canPlay(_ id: String) -> Bool { !library.hidden.contains(id) && (!needsFiles || isDownloaded(id)) }
    private func isHere(_ id: String) -> Bool { !library.hidden.contains(id) && isDownloaded(id) }

    func observe(_ action: @escaping (Change) -> Void) { observers.append(action) }
    private func notify(_ change: Change) { for observer in observers { observer(change) } }

    /// The next song, or the same one again. A second try to play a song is not a new play.
    private func newPlay() {
        isOver = false
        position = 0
        notify(.song)
    }

    private func queueChanged() {
        notify(.queue)
        prepareNext()
    }

    // MARK: Controls

    /// Begins at `seconds`, unless that song cannot play and another one takes its place.
    func play(
        _ new: [FfiTrack], at index: Int, shuffled: Bool, source: PlaylistSource? = nil, from seconds: Double = 0
    ) async {
        guard !new.isEmpty else { return }
        touched()
        generation += 1
        songs = Dictionary(new.map { ($0.id, $0) }) { first, _ in first }
        let repeatMode = queue.repeatMode
        queue.start(new.map(\.id), at: index, shuffled: shuffled, where: canPlay)
        queue.repeatMode = repeatMode
        failuresInARow = 0
        wantsToPlay = true
        self.source = source
        newPlay()
        await start(at: queue.current?.songID == new[index].id ? seconds : 0)
    }

    /// Brings back a saved queue, unless something plays already.
    func restore(_ saved: PlayQueue, songs: [FfiTrack], position: Double, source: PlaylistSource? = nil) {
        guard queue.current == nil else { return }
        generation += 1
        let repeatMode = queue.repeatMode
        queue = saved
        queue.repeatMode = repeatMode
        self.songs = Dictionary(songs.map { ($0.id, $0) }) { first, _ in first }
        self.source = source
        newPlay()
        self.position = position
        state = .paused
    }

    /// Music from another device. It takes the place of whatever is in the queue.
    func load(_ new: PlayQueue, songs: [FfiTrack], position: Double, isPlaying: Bool) {
        guard new.current != nil else { return }
        touched()
        generation += 1
        stopPlaying()
        wasStoppedBySystem = false
        queue = new
        self.songs = Dictionary(songs.map { ($0.id, $0) }) { first, _ in first }
        source = nil
        failuresInARow = 0
        tell(nil)
        newPlay()
        self.position = position
        notify(.queue)
        guard isPlaying else { return }
        wantsToPlay = true
        state = .loading
        Task { await start(at: position) }
    }

    func togglePlay() {
        if isActive { pause() } else { resume() }
    }

    private func touched() {
        isHeld = false
        onTouched()
    }

    func pause() {
        let wasHeld = isHeld
        touched()
        wasStoppedBySystem = false
        guard isActive || wasHeld else { return }
        pausedByChoice = wasHeld || state == .playing ? current?.id : nil
        if isActive { fallSilent() } else { notify(.state) }
    }

    private func fallSilent() {
        wantsToPlay = false
        engine.pause()
        state = .paused
    }

    /// Pauses for a preview.
    func hold() {
        guard isActive, !isElsewhere else { return }
        isHeld = true
        pausedByChoice = nil
        fallSilent()
    }

    /// The preview is over.
    func letGo() {
        guard isHeld else { return }
        goOn()
        isHeld = false
    }

    /// iOS ended the preview, for example for a call. Without it, that would have paused the music.
    func holdInterrupted() {
        guard isHeld else { return }
        isHeld = false
        wasStoppedBySystem = true
        notify(.state)
    }

    func pauseForSystem() {
        pause()
        pausedByChoice = nil
    }

    func resume() {
        touched()
        goOn()
    }

    private func goOn() {
        guard state == .paused, let song = queue.current?.songID, !library.hidden.contains(song) else { return }
        isOver = false
        wasStoppedBySystem = false
        wantsToPlay = true
        tell(nil)
        guard current != nil else {
            failuresInARow = 0
            state = .loading
            Task { await start(at: position) }
            return
        }
        state = .loading
        engine.play()
    }

    func next() {
        guard queue.current != nil else { return }
        touched()
        guard let entry = queue.advance(isAutomatic: false, where: canPlay) else { return runOut(isAutomatic: false) }
        play(entry)
    }

    /// Restarts the song first, as most players do.
    func previous() {
        guard queue.current != nil else { return }
        touched()
        if position <= 3, let entry = queue.goBack(where: canPlay) { return play(entry) }
        seek(to: 0)
        resume()
    }

    /// Whoever asks for another song wants to hear it, also after a pause.
    private func play(_ entry: PlayQueue.Entry) {
        wasStoppedBySystem = false
        wantsToPlay = true
        moved(to: entry)
    }

    func jump(to id: UUID) {
        guard id != queue.current?.id, let entry = queue.entries.first(where: { $0.id == id }) else { return }
        guard !library.hidden.contains(entry.songID) else { return }
        guard canPlay(entry.songID) else { return tell("This song is not on your iPhone.") }
        touched()
        queue.jump(to: id)
        wantsToPlay = true
        startSoon()
    }

    func seek(to seconds: Double) {
        guard queue.current != nil else { return }
        touched()
        isOver = false
        position = max(0, duration > 0 ? min(seconds, duration) : seconds)
        if current != nil { engine.seek(to: position) }
        notify(.seeked)
    }

    // MARK: Queue

    func playNext(_ new: [FfiTrack]) {
        add(new) { $0.playNext($1) }
    }

    func addToQueue(_ new: [FfiTrack]) {
        add(new) { $0.addToQueue($1) }
    }

    func addAtTheEnd(_ new: [FfiTrack]) {
        add(new) { $0.append($1) }
    }

    /// Keeps the song that plays.
    func replaceUpcoming(_ new: [FfiTrack]) {
        guard new.isEmpty else { return add(new) { $0.replaceUpcoming($1) } }
        queue.replaceUpcoming([])
        queueChanged()
    }

    /// How many songs Undo brings back after `clearNext`.
    var cleared: Int? { beforeClearing.map { $0.entries.count - queue.entries.count } }

    /// Keeps the song that plays and the ones before it.
    func clearNext() {
        let before = queue
        guard let index = before.currentIndex, index + 1 < before.entries.count else { return }
        queue.replaceUpcoming([])
        beforeClearing = before
        queueChanged()
        undoTimer?.cancel()
        undoTimer = Task {
            do { try await Task.sleep(for: undoTime) } catch { return }
            beforeClearing = nil
        }
    }

    /// The song that plays now goes on.
    func undoClear() {
        guard var before = beforeClearing, let playing = queue.current else { return }
        undoTimer?.cancel()
        before.jump(to: playing.id)
        before.repeatMode = queue.repeatMode
        beforeClearing = nil
        queue = before
        queueChanged()
    }

    /// In playing order.
    var queuedSongs: [FfiTrack] { queue.entries.compactMap { songs[$0.songID] } }

    /// Whether more songs follow by themselves than so many.
    func hasMoreLeft(than most: Int) -> Bool {
        guard let index = queue.currentIndex else { return false }
        var count = 0
        for entry in queue.entries[(index + 1)...] where canPlay(entry.songID) {
            count += 1
            if count > most { return true }
        }
        return false
    }

    func addEndless(_ new: [(song: FfiTrack, reason: String)]) {
        guard !new.isEmpty, queue.current != nil else { return }
        songs.merge(new.map { ($0.song.id, $0.song) }) { $1 }
        queue.appendEndless(new.map { ($0.song.id, $0.reason) })
        queueChanged()
    }

    func removeEndless() {
        guard queue.endlessStart < queue.entries.count else { return }
        queue.removeEndless()
        queueChanged()
    }

    func move(fromOffsets source: IndexSet, toOffset target: Int, claims: Bool) {
        queue.move(fromOffsets: source, toOffset: target, claims: claims)
        queueChanged()
    }

    func remove(_ id: UUID) {
        let isCurrent = id == queue.current?.id
        if isCurrent { touched() }
        queue.remove(id)
        if queue.current == nil {
            close()
        } else if isCurrent {
            startSoon()
        } else {
            queueChanged()
        }
    }

    func setShuffled(_ on: Bool) {
        queue.setShuffled(on)
        queueChanged()
    }

    func setRepeatMode(_ mode: PlayQueue.RepeatMode) {
        queue.repeatMode = mode
        queueChanged()
    }

    private func add(_ new: [FfiTrack], _ change: (inout PlayQueue, [String]) -> Void) {
        guard !new.isEmpty else { return }
        let wasEmpty = queue.current == nil
        songs.merge(new.map { ($0.id, $0) }) { $1 }
        change(&queue, new.map(\.id))
        guard wasEmpty else { return queueChanged() }
        newPlay()
        state = .paused
    }

    /// A song that was dropped. The queue moved on already, unless nothing else could play.
    func forget(_ songID: String) {
        let gone = queue.entries.filter { $0.songID == songID }
        guard !gone.isEmpty else { return }
        let isCurrent = queue.current?.songID == songID
        for entry in gone { queue.remove(entry.id) }
        guard queue.current != nil else { return close() }
        guard isCurrent else { return queueChanged() }
        stopPlaying()
        newPlay()
        notify(.queue)
    }

    /// The song that plays may have just been hidden, or the prepared one.
    private func passOverHidden() {
        guard let current = queue.current else { return }
        guard library.hidden.contains(current.songID) else { return prepareNext() }
        guard let entry = queue.advance(isAutomatic: false, where: canPlay) else { return end(isAutomatic: false) }
        moved(to: entry)
    }

    /// Reads hearts and ratings again. The music does not notice.
    private func refreshSongs() async {
        guard queue.current != nil,
            let found = try? await library.songs(ids: Array(Set(queue.entries.map(\.songID))))
        else { return }
        for song in found where songs[song.id] != nil { songs[song.id] = song }
    }

    /// Call after every sync.
    func libraryChanged() async {
        guard session.core != nil, queue.current != nil else { return }
        let ids = Array(Set(queue.entries.map(\.songID)))
        guard let found = try? await library.songs(ids: ids), session.core != nil else { return }
        songs.merge(found.map { ($0.id, $0) }) { $1 }
        // Songs added while the library answered are not in this answer.
        queue.keepOnly(Set(found.map(\.id)).union(Set(queue.entries.map(\.songID)).subtracting(ids)))
        queueChanged()
    }

    /// Stops and forgets everything.
    func close() {
        touched()
        generation += 1
        turn += 1
        upcomingTurn += 1
        current = nil
        upcoming = []
        wantsToPlay = false
        engine.stop()
        let repeatMode = queue.repeatMode
        queue = PlayQueue()
        queue.repeatMode = repeatMode
        songs = [:]
        source = nil
        tell(nil)
        newPlay()
        state = .stopped
    }

    func tell(_ text: String?, onPagesOnly: Bool = false) {
        hidingNotice?.cancel()
        isNoticeForPages = onPagesOnly
        if notice != text { notice = text }
        guard text != nil else { return }
        hidingNotice = Task {
            do { try await Task.sleep(for: noticeTime) } catch { return }
            notice = nil
        }
    }

    // MARK: Speakers

    /// The music goes on there at the same place, or stays paused. It is still the same play.
    func setEngine(_ new: any AudioEngine, isElsewhere: Bool) {
        guard new !== engine else { return }
        touched()
        let place = exactPosition
        turn += 1
        upcomingTurn += 1
        current = nil
        upcoming = []
        engine.onEvent = nil
        engine.stop()
        engine = new
        engine.onEvent = { [weak self] in self?.received($0) }
        self.isElsewhere = isElsewhere
        wasStoppedBySystem = false
        failuresInARow = 0
        position = place
        guard queue.current != nil else { return }
        guard wantsToPlay else { return state = .paused }
        state = .loading
        Task { await start(at: place) }
    }

    func playHere() { setEngine(home, isElsewhere: false) }

    /// Goes on with what a speaker plays since before the app was closed. Nil when that is not in the queue.
    func adopt(_ new: any AudioEngine, _ found: CastEngine.Found) -> EngineSong? {
        guard !isActive, let playing = queue.current, let now = queue.currentIndex else { return nil }
        let entries = queue.entries
        let isIt = { (index: Int) in entries[index].songID == found.song }
        let place =
            entries.indices.contains(found.place) && isIt(found.place)
            ? found.place : entries.indices[now...].first(where: isIt) ?? entries.indices.first(where: isIt)
        guard let place, let track = songs[found.song] else { return nil }
        touched()
        turn += 1
        upcomingTurn += 1
        engine.onEvent = nil
        engine.stop()
        engine = new
        engine.onEvent = { [weak self] in self?.received($0) }
        isElsewhere = true
        // Its address is already there.
        let song = EngineSong(
            id: found.attempt, source: .streamUrl(url: "", format: "", bitRate: nil, headers: []), song: track, place: place)
        current = Attempt(id: found.attempt, entry: entries[place], isFallback: false, song: song)
        upcoming = []
        if entries[place].id != playing.id {
            queue.jump(to: entries[place].id)
            newPlay()
        }
        position = found.position
        wantsToPlay = found.isPlaying
        state = found.isPlaying ? .loading : .paused
        prepareNext()
        return song
    }

    /// Whether a speaker could load the song that plays. Without a song, or when unsure, it may try.
    func canLeave() async -> Bool {
        guard let core = session.core, let song = currentSong,
            case .streamUrl(let address, _, _, _) = try? await core.resolveStreamSource(
                trackId: song.id, profile: castFormat(for: song).profile),
            let url = URL(string: address)
        else { return true }
        return canLeaveTheIPhone(url)
    }

    // MARK: Loading

    private func moved(to entry: PlayQueue.Entry) {
        guard let next = upcoming.first, next.entry == entry, current != nil, wantsToPlay else { return startSoon() }
        turn += 1
        upcomingTurn += 1
        current = next
        upcoming.removeFirst()
        newPlay()
        state = .loading
        engine.skipToNext()
        engine.play()
    }

    /// The old song stops at once, and the new one follows when it is ready.
    private func startSoon() {
        newPlay()
        failuresInARow = 0
        // What the engine still tells about the old song must not reach the new one.
        turn += 1
        upcomingTurn += 1
        current = nil
        upcoming = []
        Task { await start() }
    }

    private func start(at seconds: Double = 0, isFallback: Bool = false) async {
        guard let entry = queue.current else { return }
        turn += 1
        upcomingTurn += 1
        let turn = turn
        current = nil
        upcoming = []
        engine.pause()
        position = seconds
        state = wantsToPlay ? .loading : .paused
        var attempt = Attempt(entry: entry, isFallback: isFallback)
        do {
            let source = try await source(for: entry, isFallback: isFallback)
            guard turn == self.turn, let song = engineSong(attempt, source, at: queue.currentIndex) else { return }
            attempt.song = song
            try engine.load(song, at: seconds)
            current = attempt
            if wantsToPlay { engine.play() }
        } catch {
            guard turn == self.turn else { return }
            await failed(attempt)
        }
    }

    private func engineSong(_ attempt: Attempt, _ source: FfiPlaybackSource, at place: Int?) -> EngineSong? {
        songs[attempt.entry.songID].map {
            EngineSong(id: attempt.id, source: source, song: $0, place: place ?? 0, volume: volume(of: $0, attempt.entry))
        }
    }

    private func volume(of song: FfiTrack, _ entry: PlayQueue.Entry) -> Float {
        let settings = connection.settings
        return Soulbeet.volume(
            of: song, settings.balance, adjustment: settings.volumeAdjustment, isAlbum: queue.isAlbum(entry) { songs[$0]?.albumId })
    }

    /// The setting has changed.
    private func balanceVolume() {
        func balanced(_ attempt: Attempt) -> Attempt {
            guard var song = attempt.song else { return attempt }
            song.volume = volume(of: song.song, attempt.entry)
            var new = attempt
            new.song = song
            return new
        }
        current = current.map(balanced)
        upcoming = upcoming.map(balanced)
        for song in ([current] + upcoming).compactMap({ $0?.song }) { engine.setVolume(song.volume, of: song.id) }
    }

    private func source(for entry: PlayQueue.Entry, isFallback: Bool) async throws -> FfiPlaybackSource {
        do {
            return try await find(entry, isFallback: isFallback)
        } catch FfiError.NotConfigured {
            // The app started without a connection. A sync brings the music server's details.
            await sync.syncNow()
            return try await find(entry, isFallback: isFallback)
        }
    }

    private func find(_ entry: PlayQueue.Entry, isFallback: Bool) async throws -> FfiPlaybackSource {
        guard let core = session.core, let song = songs[entry.songID] else { throw PlaybackError.unusableAddress }
        if isElsewhere {
            let profile = isFallback ? mp3Fallback(.original) : castFormat(for: song).profile
            return try await core.resolveStreamSource(trackId: song.id, profile: profile)
        }
        let quality = connection.quality
        return isFallback
            ? try await core.resolveStreamSource(trackId: song.id, profile: mp3Fallback(quality))
            : try await core.resolvePlaybackSourceWithOffline(
                trackId: song.id, profile: songFormat(for: song, quality: quality),
                offlineOnly: isOffline && isDownloaded(song.id))
    }

    /// Early, because the server can need ten seconds to convert a song. A song that failed comes in another way.
    private func prepareNext(insteadOf failed: UUID? = nil) {
        guard current != nil else { return }
        var old = upcoming
        let wanted = queue.following(engine.ahead, where: canPlay).map { entry, index in
            // Without a connection, a prepared stream is of no use.
            let place = old.firstIndex { $0.entry == entry && ($0.isFile || !needsFiles) }
            guard let known = place.map({ old.remove(at: $0) }) else {
                return (attempt: Attempt(entry: entry, isFallback: false), index: index)
            }
            return (known.id == failed ? Attempt(entry: entry, isFallback: true) : known, index)
        }
        // A song that must not come any more goes at once.
        let kept = zip(upcoming, wanted).prefix { $0.id == $1.attempt.id }.count
        if kept == upcoming.count, kept == wanted.count { return }
        upcomingTurn += 1
        if kept < upcoming.count { hold(Array(upcoming.prefix(kept))) }
        guard kept < wanted.count else { return }
        let turn = upcomingTurn
        Task {
            var ready = upcoming
            for (attempt, index) in wanted.dropFirst(kept) {
                var attempt = attempt
                if attempt.song == nil {
                    // When this fails, the song gets its real chance once it is due.
                    let source = try? await source(for: attempt.entry, isFallback: attempt.isFallback)
                    guard turn == upcomingTurn else { return }
                    attempt.song = source.flatMap { engineSong(attempt, $0, at: index) }
                }
                guard attempt.song != nil else { break }
                ready.append(attempt)
            }
            if ready.count > upcoming.count { hold(ready) }
        }
    }

    private func hold(_ attempts: [Attempt]) {
        upcoming = attempts
        do { try engine.setUpcoming(attempts.compactMap(\.song)) } catch { upcoming = [] }
    }

    // MARK: What happened

    private func received(_ event: EngineEvent) {
        switch event {
        case .playing:
            guard wantsToPlay, current != nil else { return }
            state = .playing
            failuresInARow = 0
            prepareNext()
        case .waiting:
            guard wantsToPlay, current != nil else { return }
            state = .loading
            watchStall()
        case .paused:
            guard isActive else { return }
            pauseForSystem()
            wasStoppedBySystem = !isElsewhere
        case .resumed:
            guard current != nil else { return }
            wantsToPlay = true
        case .moved:
            guard current != nil else { return }
            position = engine.position
            notify(.moved)
        case .passed(let songs, let heard):
            onPassed(songs, heard)
        case .started(let id):
            guard let index = upcoming.firstIndex(where: { $0.id == id }) else { return }
            queue.jump(to: upcoming[index].entry.id)
            current = upcoming[index]
            upcoming.removeFirst(index + 1)
            // The sync after an error of the song before may still run.
            turn += 1
            upcomingTurn += 1
            newPlay()
        case .finished(let id):
            // With a prepared song, `started` follows.
            guard id == current?.id, upcoming.isEmpty else { return }
            guard queue.advance(isAutomatic: true, where: canPlay) != nil else { return runOut(isAutomatic: true) }
            newPlay()
            state = .loading
            Task { await start() }
        case .failed(let id):
            if let index = upcoming.firstIndex(where: { $0.id == id }) {
                if upcoming[index].isFallback {
                    upcomingTurn += 1
                    hold(Array(upcoming.prefix(index)))
                } else {
                    prepareNext(insteadOf: id)
                }
            } else if let current, current.id == id {
                self.current = nil
                state = wantsToPlay ? .loading : .paused
                // The song can be left before the task runs.
                let turn = turn
                Task { if turn == self.turn { await failed(current) } }
            }
        case .reset:
            current = nil
            upcoming = []
            if wantsToPlay { Task { await start(at: position) } }
        }
    }

    private func failed(_ attempt: Attempt) async {
        let place = position
        let turn = turn
        if isElsewhere, attempt.isFallback { return await skip(attempt) }
        guard connection.isOnline || isElsewhere else { return await continueOffline(after: attempt) }
        if !attempt.isFallback { return await start(at: place, isFallback: true) }
        // The sync tells whether it is this song, the server or the session.
        await sync.syncNow()
        guard turn == self.turn else { return }
        if case .ended = session.state { return giveUp("Sign in again to keep listening.") }
        if isOffline { return await continueOffline(after: attempt) }
        await skip(attempt)
    }

    /// The network works, so a stream would go on using it. With a stop, it loads nothing more.
    private func leaveStream() {
        guard !isElsewhere, let attempt = current, !attempt.isFile else { return }
        let place = position
        engine.stop()
        current = nil
        upcoming = []
        position = place
        guard wantsToPlay else { return stopPlaying() }
        Task { await continueOffline(after: attempt) }
    }

    /// With the songs that are on this phone, if there are any.
    private func continueOffline(after attempt: Attempt) async {
        guard wantsToPlay else { return giveUp("Your server cannot be reached.") }
        let failed = attempt.entry.songID
        if attempt.isFile { return await skip(attempt) }
        // Downloaded while it played from the server.
        if isDownloaded(failed) { return await start(at: position) }
        guard queue.advance(isAutomatic: false, where: isHere) != nil else {
            return giveUp(
                connection.settings.isOfflineOnly
                    ? "Offline Only is on, and this music is not on your iPhone." : "Your server cannot be reached.")
        }
        tell("Offline. Playing what is on your iPhone.")
        newPlay()
        await start()
    }

    /// iOS can wait for a lost connection for minutes. This does not, if another song can play.
    private func watchStall() {
        guard !isElsewhere, stall == nil, let attempt = current, !attempt.isFile else { return }
        stall = Task {
            defer { stall = nil }
            while true {
                do { try await Task.sleep(for: stallLimit) } catch { return }
                guard current?.id == attempt.id, state == .loading else { return }
                guard !connection.isOnline, isDownloaded(attempt.entry.songID)
                    || queue.next(isAutomatic: false, where: isHere) != nil else { continue }
                current = nil
                return await continueOffline(after: attempt)
            }
        }
    }

    private func skip(_ attempt: Attempt) async {
        failuresInARow += 1
        if failuresInARow >= 3 {
            return giveUp("Playback stopped. Three songs in a row could not be played.")
        }
        tell("Skipped “\(songs[attempt.entry.songID]?.title ?? "")”. It could not be played.")
        let isElsewhere = { [canPlay] (id: String) in id != attempt.entry.songID && canPlay(id) }
        guard queue.advance(isAutomatic: false, where: isElsewhere) != nil else { return end(isAutomatic: false) }
        newPlay()
        await start()
    }

    /// Stays at this song and place, for another try.
    private func giveUp(_ text: String) {
        stopPlaying()
        tell(text)
    }

    private func stopPlaying() {
        turn += 1
        upcomingTurn += 1
        current = nil
        upcoming = []
        wantsToPlay = false
        engine.pause()
        state = .paused
    }

    /// Nothing follows, but more songs may be on their way.
    private func runOut(isAutomatic: Bool) {
        guard let more = askForMore() else { return end(isAutomatic: isAutomatic) }
        // What is found plays at once.
        if isHeld { touched() }
        turn += 1
        upcomingTurn += 1
        let turn = turn
        current = nil
        upcoming = []
        engine.pause()
        wasStoppedBySystem = false
        wantsToPlay = true
        state = .loading
        Task {
            let isMore = await more.value
            guard turn == self.turn else { return }
            guard isMore, queue.advance(isAutomatic: isAutomatic, where: canPlay) != nil else { return end(isAutomatic: isAutomatic) }
            newPlay()
            await start()
        }
    }

    /// Back to the first song, paused. When only the connection is missing, it waits at the next one.
    private func end(isAutomatic: Bool) {
        isHeld = false
        let isShown = { [library] (id: String) in !library.hidden.contains(id) }
        if needsFiles, queue.advance(isAutomatic: isAutomatic, where: isShown) != nil {
            newPlay()
            return giveUp("The rest of the queue is not on your iPhone.")
        }
        turn += 1
        upcomingTurn += 1
        current = nil
        upcoming = []
        wantsToPlay = false
        engine.stop()
        if let first = queue.entries.first(where: { isShown($0.songID) }) { queue.jump(to: first.id) }
        newPlay()
        isOver = true
        state = .paused
    }
}
