import AVFoundation
import Foundation
import Observation
import SoulbeetCore

/// Everything that lives as long as the app. Screens find it in the environment.
@MainActor
@Observable
final class AppServices {
    let session: SessionService
    let sync: SyncService
    let signIn: SignInModel
    let connection: Connection
    let choices: ListChoices
    let library: LibraryStore
    let artwork: ArtworkStore
    let downloads: DownloadService
    let player: PlayerService
    let endlessSettings: EndlessSettings
    let endless: Endless
    private var radio: Radio?
    let moods: MoodStore
    /// Whose details the page in front shows.
    var openedSong: OpenedSong?
    private let soundDetails: SoundDetailsFinder
    let edits: EditService
    let deleting: Deleting
    let playlists: PlaylistEditor
    let importer: PlaylistImporter
    let imports: ImportActions
    let care: CareStore
    let discoveryPlays: DiscoveryPlays
    let taste: TasteSettings
    let deviceLink: DeviceLink
    let weather: WeatherPlace
    let libraryPreferences: LibraryPreferences
    let mixSettings: MixSettings
    let recorder: ListenRecorder
    let transfers: TransferStore
    let inbox: Inbox
    let alerts: ShareAlerts
    let activity: ServerActivity
    let lyrics: LyricsStore
    let devices: DeviceService
    let mover: MusicMover
    let catalog: CatalogStore
    let covers: CatalogCovers
    let requests: MusicRequests
    /// Previews of songs that are not in the library.
    let clips: Clips
    /// Where the source of a download is chosen.
    let picks: SourcePicks
    let direct: DirectSearch
    let remote: RemotePlayer
    private let follower: DeviceFollower
    let route: AudioRoute
    let cast: CastService
    private let arriving: ArrivingMusic
    private let keeper: QueueKeeper
    private let controls: SystemControls
    private let silent: SilentTrack
    private let outside: OutsidePress
    private let buttons: VolumeButtons
    private let volumeNote = VolumeNote()

    private var hasSongs = false

    init(
        session: SessionService = SessionService(), settings: AppSettings = AppSettings(defaults: .standard),
        choices defaults: UserDefaults? = .standard, engine: any AudioEngine = QueueEngine(),
        finder: CastFinder = CastFinder(), speaker: @escaping (CastSpeaker) -> any CastChannel = { $0.open() },
        route: AudioRoute = AudioRoute(),
        picked: PickedLyrics = PickedLyrics(file: CoreStore().lyrics),
        past: TransferMemory = TransferMemory(file: CoreStore().transfers), phone: any PhoneVolume = SystemVolume(),
        silence: any Silence = SystemSilence(), clipOutput: any ClipOutput = ClipPlayer(), network: URLSessionConfiguration = .ephemeral,
        storage: DownloadStorage = CoreStore().storage, alerts center: any AlertCenter = SystemAlerts(),
        places: any PlaceFinder = SystemPlaces(),
        noticeTime: Duration = .seconds(4), deleteUndoTime: Duration = .seconds(5)
    ) {
        self.session = session
        self.route = route
        let connection = Connection(settings: settings)
        self.connection = connection
        let sync = SyncService(session: session, connection: connection)
        self.sync = sync
        signIn = SignInModel(session: session)
        let choices = ListChoices(defaults: defaults) {
            switch session.state {
            case .signedIn(let account), .ended(let account): account
            case .opening, .signedOut, .failed: nil
            }
        }
        self.choices = choices
        library = LibraryStore(choices: choices) { session.core }
        artwork = ArtworkStore { session.core }
        discoveryPlays = DiscoveryPlays { session.core }
        let libraryPreferences = LibraryPreferences { session.core }
        self.libraryPreferences = libraryPreferences
        mixSettings = MixSettings(connection: connection) { session.core }
        let records = TransferRecords(writer: ServerWriter(session: session, connection: connection))
        let transfers = TransferStore(memory: past, end: { try await records.end(of: $0) }) { session.core }
        self.transfers = transfers
        let inbox = Inbox(connection: connection) { session.core }
        self.inbox = inbox
        let alerts = ShareAlerts(settings: settings, center: center, defaults: defaults)
        self.alerts = alerts
        inbox.onRefresh = { await alerts.received($0) }
        let catalog = CatalogStore(library: library, connection: connection) { session.core }
        self.catalog = catalog
        let covers = CatalogCovers(
            serves: { session.servesCovers }, isOffline: { connection.settings.isOfflineOnly }, network: network
        ) { session.core }
        self.covers = covers
        let reader = ServerReader(session: session, connection: connection)
        let activity = ServerActivity(reader: reader)
        self.activity = activity
        let lyrics = LyricsStore(reader: reader, picked: picked)
        self.lyrics = lyrics
        sync.onInboxChanged = { Task { await inbox.refresh() } }
        let downloads = DownloadService(session: session, connection: connection, library: library)
        self.downloads = downloads
        player = PlayerService(
            session: session, sync: sync, library: library, connection: connection, engine: engine, noticeTime: noticeTime)
        let endlessSettings = EndlessSettings { session.core }
        self.endlessSettings = endlessSettings
        endless = Endless(player: player, library: library, choices: { endlessSettings.now }) { session.core }
        player.isEndlessOn = { endlessSettings.now.enabled }
        player.switchEndless = { on in endlessSettings.change { $0.enabled = on } }
        let soundDetails = SoundDetailsFinder(configuration: network, file: { storage.fileURL(for: $0) })
        self.soundDetails = soundDetails
        // Only once it plays, so that the song never waits for this.
        follow({ [player] in player.state == .playing ? player.heard?.id : nil }) { [player] _ in
            Task { if let heard = await player.heardSource() { await soundDetails.find(heard.song, heard.source) } }
        }
        edits = EditService(library: library, tell: { [player] in player.tell($0) }) { session.core }
        let writer = ServerWriter(session: session, connection: connection)
        deleting = Deleting(
            server: DeleteServer(reader: reader, writer: writer), library: library, edits: edits, connection: connection,
            undoTime: deleteUndoTime, tell: { [player] in player.tell($0) }, sync: { await sync.syncNow() })
        imports = ImportActions(server: ImportServer(reader: reader, writer: writer), activity: activity)
        care = CareStore(server: CareServer(reader: reader, writer: writer))
        let playlistServer = PlaylistServer(writer: writer)
        importer = PlaylistImporter(
            server: playlistServer, userID: { if case .signedIn(let account) = session.state { account.userID } else { nil } },
            sync: { await sync.syncNow() })
        playlists = PlaylistEditor(
            server: playlistServer,
            username: { if case .signedIn(let account) = session.state { account.username } else { nil } }, sync: { await sync.syncNow() })
        playlists.order = { [library] in await library.order(ofPlaylist: $0) }
        catalog.tell = { [player] in player.tell($0) }
        downloads.onSaved = { [artwork, library] song in Task { await artwork.keepCovers(of: song, from: library) } }
        recorder = ListenRecorder(player: player, library: library) { session.core }
        sync.onSent = { [weak edits, weak recorder] in
            await edits?.tellRefused()
            await recorder?.send()
        }
        let reporter = PlayReporter(player: player) { session.core }
        keeper = QueueKeeper(player: player, reporter: reporter, library: library) { session.core }
        let silent = SilentTrack(silence: silence) { [player] in !player.isElsewhere && player.isActive }
        self.silent = silent
        phone.isSessionTaken = { silent.ownsSession }
        let cast = CastService(player: player, connection: connection, memory: CastMemory(defaults: defaults), finder: finder, open: speaker)
        self.cast = cast
        let buttons = VolumeButtons(phone: phone)
        self.buttons = buttons
        buttons.onPress = { cast.pressed($0) }
        follow({ cast.takesButtons }) { buttons.set(isOn: $0) }
        follow({ cast.presses }) { [volumeNote] _ in
            if let speaker = cast.speaker, let volume = cast.volume { volumeNote.show(shortName(speaker.name), volume) }
        }
        let devices = DeviceService(
            session: session, sync: sync, player: player, reporter: reporter, connection: connection)
        self.devices = devices
        let arriving = ArrivingMusic(devices: devices, player: player, reporter: reporter) { session.core }
        self.arriving = arriving
        let mover = MusicMover(devices: devices, arriving: arriving, player: player, reporter: reporter)
        self.mover = mover
        let remote = RemotePlayer(devices: devices, arriving: arriving, mover: mover, player: player, library: library)
        self.remote = remote
        devices.blockMembers { [weak remote, weak mover, weak cast, weak route] in
            remote?.device != nil || mover?.open != nil || mover?.question != nil
                || cast?.state != CastService.State.none || route?.speaker?.kind == .car
        }
        follow({ remote.device != nil }) { isThere in if isThere { cast.release() } }
        clips = Clips(
            player: player, connection: connection, output: clipOutput,
            offers: { session.offersClips }, isElsewhere: { [player] in remote.device != nil || player.isElsewhere },
            isOutputTaken: { silent.ownsSession }
        ) { session.core }
        follower = DeviceFollower(devices: devices, remote: remote, mover: mover, player: player, settings: connection.settings) { [weak clips] in
            cast.state != .none || clips?.isHeard == true || AVAudioSession.sharedInstance().isOtherAudioPlaying
        }
        devices.isPreviewHeard = { [weak clips] in clips?.isHeard ?? false }
        let outside = OutsidePress(player: player, cast: cast, devices: devices, remote: remote, silent: silent)
        self.outside = outside
        controls = SystemControls(
            player: player, artwork: artwork,
            shown: { [player] () -> any ShownPlayer in if remote.device == nil { player } else { remote } },
            silent: silent, run: { outside.run($0) })
        follow({ [player] () -> SilentTrack.Need in
            if remote.device != nil { return remote.isActive && !remote.isLost ? .playing : .paused }
            guard player.isElsewhere else { return .none }
            return player.isActive && !cast.isGivenUp ? .playing : .paused
        }) { silent.set($0) }
        follow({ silent.isPlaying }) { cast.staysAwake = $0 }
        follow({ remote.device != nil && remote.isActive && !remote.isLost }) { devices.isControlling = $0 }
        let requests = MusicRequests(
            server: CatalogServer(session: session, connection: connection), connection: connection, owned: { catalog.owned },
            choices: { arriving.turn + remote.starts }
        ) { session.core }
        self.requests = requests
        taste = TasteSettings(reader: reader, writer: writer, connection: connection, sync: { await sync.syncNow() })
        deviceLink = DeviceLink(reader: reader, writer: writer)
        let weather = WeatherPlace(settings: settings, finder: places, sync: { await sync.syncNow() }) { session.core }
        self.weather = weather
        sync.beforeSync = { weather.prepare() }
        moods = MoodStore(
            server: MoodServer(reader: reader, writer: writer), library: library, connection: connection,
            choices: { arriving.turn + remote.starts }, tell: { [player] in player.tell($0) })
        let picks = SourcePicks { session.core }
        self.picks = picks
        let direct = DirectSearch { session.core }
        self.direct = direct
        sync.onTransfers = {
            transfers.received($0)
            requests.received($0)
        }
        sync.onSongNews = { requests.received($0) }
        sync.onAlbumNews = { requests.received($0) }
        requests.tell = { [player] in player.tell($0) }
        playlists.onDeleted = { [weak self] in self?.playlistDeleted($0) }
        moods.onPlay = { [weak self] in self?.play($0, playlist: $1?.sourceID) }
        radio = Radio(
            library: library, choices: { arriving.turn + remote.starts }, tell: { [player] in player.tell($0) },
            play: { [weak self] in self?.play(radio: $1, from: $0) }
        ) { session.core }
        requests.play = { [weak self] song in
            self?.library.changed()
            self?.play([song])
        }
        for page in [picks, direct.picks] {
            page.tell = { [player] in player.tell($0) }
            page.whyHeld = { requests.whyHeld }
            page.openTransfers = { requests.openTransfers() }
        }
        picks.onQueued = { requests.queued($0, $1) }
        requests.offerSources = { picks.open($0, found: $1) }
        requests.sync = {
            await sync.syncNow()
            await catalog.refreshOwned()
        }
        deleting.onDeleted = { [weak self] in self?.deleted($0, $1) }
        edits.onDropped = { [player] id in
            player.forget(id)
            remote.forget(id)
            Task { await downloads.refresh() }
        }
        player.isDownloaded = { downloads.songIDs.contains($0) }
        follow({ connection.isOnline }) { isOnline in if isOnline { sync.syncSoon() } }
        session.beforeClosing = { [weak self, radio, keeper, edits, deleting, recorder, playlists, importer, imports, care, library, endless, moods, mixSettings, discoveryPlays, taste, weather, clips, alerts] in
            clips.close()
            cast.close()
            remote.close()
            await devices.close()
            arriving.close()
            mover.close()
            transfers.close()
            inbox.close()
            await alerts.close()
            activity.close()
            lyrics.close()
            playlists.close()
            importer.close()
            imports.close()
            care.close()
            library.deletedPlaylists = []
            soundDetails.close()
            catalog.close()
            covers.close()
            requests.close()
            picks.close()
            direct.close()
            radio?.close()
            moods.close()
            mixSettings.close()
            discoveryPlays.close()
            taste.close()
            weather.close()
            self?.openedSong = nil
            // The last changes can still go out, and the next account must be able to sign in.
            if connection.settings.isOfflineOnly { sync.setOfflineOnly(false) }
            await edits.close()
            await deleting.close()
            downloads.stop()
            await keeper.close()
            // Only now, so that the saved queue keeps its songs.
            endless.close()
            endlessSettings.close()
            libraryPreferences.close()
            // Closing stopped the music, which records and sends the last place.
            await recorder.finishWriting()
        }
    }

    /// Whether the library was here before, so that an empty list means there is nothing to show.
    var hasSynced: Bool { hasSongs || sync.lastSync != nil }
    var isOffline: Bool { player.isOffline }
    /// What the screen shows: the device that is controlled, or this iPhone.
    var shown: any ShownPlayer { remote.device == nil ? player : remote }
    /// What the player on the screen plays.
    var quality: SoundQuality? {
        guard remote.device == nil else { return remote.currentSong.flatMap { SoundQuality(typeOf: $0) } }
        guard let song = player.currentSong, var quality = player.quality else { return nil }
        quality.details = soundDetails.details(of: song)
        return quality
    }
    /// The server wants a new sign-in.
    var hasEnded: Bool { if case .ended = session.state { true } else { false } }

    /// Lists load again when this changes.
    struct Moment: Equatable {
        let sync: Date?
        let version: Int
    }
    var moment: Moment { Moment(sync: sync.lastSync, version: library.version) }

    func isOutOfReach(_ song: FfiTrack) -> Bool { isOffline && !downloads.songIDs.contains(song.id) }

    /// Without an index, it begins with the first song that can play. Name the playlist or mood if these are its songs.
    func play(
        _ songs: [FfiTrack], at index: Int? = nil, shuffled: Bool = false, playlist: String? = nil, from seconds: Double = 0
    ) {
        guard !songs.isEmpty else { return }
        let source = playlist.map { PlaylistSource(id: $0, songIDs: songs.map(\.id)) }
        // The other device does not need the songs that are on this iPhone.
        if remote.device != nil {
            return remote.play(songs, at: index ?? 0, shuffled: shuffled, source: source, from: seconds)
        }
        if let index, isOutOfReach(songs[index]) { return player.tell("This song is not on your iPhone.") }
        guard let index = index ?? songs.firstIndex(where: { !isOutOfReach($0) }) else {
            return player.tell("These songs are not on your iPhone.")
        }
        arriving.musicChosen()
        mover.forget()
        Task { await player.play(songs, at: index, shuffled: shuffled, source: source, from: seconds) }
    }

    /// The server only knows the files of its own library, and a new song is still outside of it.
    func offersDetails(of song: FfiTrack) -> Bool { edits.pick(for: song) == nil && !remote.isUnknown(song.id) }
    func offersDelete(of song: FfiTrack) -> Bool { deleting.isPossible && deleting.isOffered(for: song) && !remote.isUnknown(song.id) }
    func openDetails(of song: FfiTrack) { openedSong = OpenedSong(id: song.id) }

    private func deleted(_ target: Deleting.Target, _ songIDs: [String]) {
        for id in songIDs {
            player.forget(id)
            remote.forget(id)
        }
        var pins = songIDs.map { FfiPinTarget.track(id: $0) }
        if case .album(let album) = target, library.hiddenAlbums.contains(album.id) { pins.append(.album(id: album.id)) }
        for pin in pins where downloads.collections[pin] != nil { removeDownload(pin) }
    }

    /// Without songs, there is nothing to choose from.
    var offersMoods: Bool { hasSongs && moods.isOffered }

    func startRadio(from song: FfiTrack) { radio?.start(from: .song(song)) }
    func startRadio(from artist: FfiArtist) { radio?.start(from: .artist(artist.name)) }

    private func play(radio songs: [FfiTrack], from seed: Radio.Seed) {
        guard remote.device == nil, case .song(let song) = seed, player.currentSong?.id == song.id else { return play(songs) }
        // The song goes on, and only what follows is new.
        let following = songs.dropFirst().filter { !isOutOfReach($0) }
        guard !following.isEmpty else { return player.tell("These songs are not on your iPhone.") }
        player.replaceUpcoming(following)
        player.resume()
    }

    func add(_ songs: [FfiTrack], asNext: Bool) {
        if asNext { shown.playNext(songs) } else { shown.addToQueue(songs) }
        // Then it said already that nothing was changed.
        if remote.isAway { return }
        player.tell(asNext ? "Plays next." : "Added to the queue.", onPagesOnly: true)
    }

    /// `inPlayer` also for what opens from the player.
    func notice(inPlayer: Bool) -> String? { inPlayer && player.isNoticeForPages ? nil : player.notice }

    // MARK: One button for play and pause

    /// What the button of a song shows, wherever the song was started.
    func sign(of song: FfiTrack) -> PlayDisc.Sign { shown.currentSong?.id == song.id ? shown.sign : .play }

    /// Stops a song and goes on when it is in the player already.
    func press(_ song: FfiTrack, otherwise start: () -> Void) {
        if shown.currentSong?.id == song.id { shown.togglePlay() } else { start() }
    }

    /// For a song of the catalog that is in the library.
    func sign(of song: FfiOnlineTrackMatch) -> PlayDisc.Sign {
        guard let mine = catalog.owned.song(song) else { return .play }
        return sign(of: mine)
    }

    /// The one button of a song in the catalog.
    func press(_ song: FfiOnlineTrackMatch) {
        guard requests.slot(of: song) == .ready, let mine = catalog.owned.song(song) else { return requests.press(song) }
        press(mine) { requests.press(song) }
    }

    /// For an album of the catalog that is in the library.
    func sign(of album: FfiOnlineAlbumMatch) -> PlayDisc.Sign {
        guard let mine = catalog.owned.album(album), holds(mine) else { return .play }
        return shown.sign
    }

    /// The one button of an album in the catalog, in its row and on its page.
    func press(_ album: FfiOnlineAlbumMatch) {
        if requests.slot(of: album) == .ready, let mine = catalog.owned.album(album), holds(mine), !hasRunOut {
            return shown.togglePlay()
        }
        play(album)
    }

    /// An album of the catalog from its beginning. One that is not in the library is downloaded.
    func play(_ album: FfiOnlineAlbumMatch) {
        guard requests.slot(of: album) == .ready, let mine = catalog.owned.album(album) else { return requests.get(album) }
        Task { play((try? await library.album(id: mine.id)?.songs) ?? []) }
    }

    /// Whether the player has this album. One of its songs alone is not the album, nor is a list with other music.
    private func holds(_ album: FfiAlbum) -> Bool {
        guard shown.source == nil, shown.currentSong?.albumId == album.id, hasOnlySongs(of: album.id) else { return false }
        let queue = shown.queue
        return album.songCount == 1
            || queue.entries.count { !queue.isEndless($0.id) && shown.songs[$0.songID]?.albumId == album.id } > 1
    }

    /// Apart from what Endless or the listener added.
    private func hasOnlySongs(of albumID: String) -> Bool {
        let (queue, songs) = (shown.queue, shown.songs)
        return queue.entries.allSatisfy {
            queue.isEndless($0.id) || queue.added.contains($0.id) || songs[$0.songID]?.albumId == albumID
        }
    }

    private func holds(playlist id: String) -> Bool { shown.source?.id == id && shown.queue.current != nil }

    func sign(of mix: FfiPlaylist) -> PlayDisc.Sign { holds(playlist: mix.id) ? shown.sign : .play }

    /// Starts a mix, or stops and goes on when it is in the player already.
    func play(mix: FfiPlaylist) {
        if holds(playlist: mix.id), !hasRunOut { return shown.togglePlay() }
        Task {
            let songs = (try? await library.songs(ofPlaylist: mix.id)) ?? []
            guard !songs.isEmpty else { return player.tell("This playlist is empty.") }
            play(songs, playlist: mix.id)
        }
    }

    func holds(_ mood: MoodLists.Quick) -> Bool { shown.source?.id == mood.sourceID && shown.queue.current != nil }

    func sign(of mood: MoodLists.Quick) -> PlayDisc.Sign {
        if holds(mood) { return shown.sign }
        return moods.starting == .mood(mood.id) ? .starting : .play
    }

    /// Starts a mood, or stops and goes on when it is in the player already.
    func press(_ mood: MoodLists.Quick) {
        if holds(mood) {
            moods.dropStart()
            shown.togglePlay()
        } else {
            Task { await moods.play(mood) }
        }
    }

    func sign(of tile: FfiResumeTile) -> PlayDisc.Sign { holds(tile) ? shown.sign : .play }

    /// Goes on where an album or playlist was left, or stops it.
    func resume(_ tile: FfiResumeTile) {
        if holds(tile), shown.isActive || canGoOn(with: tile) { return shown.togglePlay() }
        Task {
            let songs = (try? await library.songs(of: tile)) ?? []
            guard !songs.isEmpty else {
                return player.tell(tile.playlist ? "This playlist is empty." : "This album is empty.")
            }
            let place = start(of: tile, in: songs.map(\.id))
            play(songs, at: place.index, playlist: tile.playlist ? tile.collectionId : nil, from: place.seconds)
        }
    }

    /// Whether a press goes on with the paused music, and not at the place of the tile.
    private func canGoOn(with tile: FfiResumeTile) -> Bool {
        let isAtItsSong = shown.currentSong?.id == tile.songId
        // The tile learns nothing from a device under control.
        if remote.device != nil {
            return !remote.isOver && (isAtItsSong || tile.playlist || hasOnlySongs(of: tile.collectionId))
        }
        // When its song has ended, the next one follows. Another device can have played on since it was stopped here.
        return isAtItsSong ? !tile.finishing : recorder.isFromHere(tile)
    }

    private func holds(_ tile: FfiResumeTile) -> Bool {
        guard let song = shown.currentSong else { return false }
        if tile.playlist { return shown.source?.id == tile.collectionId }
        return shown.source == nil && song.albumId == tile.collectionId
    }

    /// The last song ended, and nothing was started or moved since.
    private var hasRunOut: Bool { !shown.isActive && shown.isOver }

    /// Whether the player has the songs of a page. A list without an album or playlist has no name to know it by.
    func holds(page songs: [FfiTrack], album: FfiAlbum? = nil, playlist: String? = nil) -> Bool {
        if hasRunOut { return false }
        if var album {
            // It still counts the songs that are about to be deleted.
            album.songCount = Int64(songs.count)
            return holds(album)
        }
        guard let playlist, holds(playlist: playlist) else { return false }
        return shown.isActive || isStillListed(shown.queue, on: songs.map(\.id))
    }

    /// What the large button of a page shows.
    func sign(ofPage songs: [FfiTrack], album: FfiAlbum? = nil, playlist: String? = nil) -> PlayDisc.Sign {
        holds(page: songs, album: album, playlist: playlist) ? shown.sign : .play
    }

    /// Starts the songs of a page, or stops and goes on when they are in the player already.
    func press(page songs: [FfiTrack], album: FfiAlbum? = nil, playlist: String? = nil) {
        if holds(page: songs, album: album, playlist: playlist) { return shown.togglePlay() }
        play(songs, playlist: playlist)
    }

    func download(_ target: FfiPinTarget) {
        Task {
            do {
                try await downloads.download(target)
                if !connection.isOnline {
                    player.tell("Downloads when there is a connection.")
                } else if connection.isLimited, !downloads.usesMobileData {
                    player.tell("Downloads wait for Wi-Fi. Library > Downloaded can change that.")
                }
            } catch {
                player.tell(plainText(error))
            }
        }
    }

    func delete(_ playlist: FfiPlaylist) {
        Task { if await !playlists.delete(playlist), let failure = playlists.failure { player.tell(failure) } }
    }

    func remove(_ song: FfiTrack, occurrence: Int, from playlist: String) {
        Task {
            if await playlists.remove(song.id, occurrence: occurrence, from: playlist) { return player.tell("Removed from the playlist.") }
            if let failure = playlists.failure { player.tell(failure) }
        }
    }

    private func playlistDeleted(_ id: String) {
        library.deletedPlaylists.insert(id)
        choices.setPinned(false, playlist: id)
        if downloads.collections[.playlist(id: id)] != nil { removeDownload(.playlist(id: id)) }
    }

    func removeDownload(_ target: FfiPinTarget) {
        Task { do { try await downloads.remove(target) } catch { player.tell(plainText(error)) } }
    }

    /// Changes made here that the server does not have yet.
    func waitingChanges() async -> [WaitingChange] {
        guard let core = session.core, let pending = try? await core.pendingOutbox(),
            let failed = try? await core.deadLetterOutbox()
        else { return [] }
        return Soulbeet.waitingChanges(pending: pending, failed: failed)
    }

    func retryChanges() async {
        do { _ = try await session.core?.retryDeadLetters() } catch { player.tell(plainText(error)) }
        await sync.syncNow()
    }

    func screenChanged(isOnScreen: Bool) {
        sync.screenChanged(isOnScreen: isOnScreen)
        downloads.screenChanged(isOnScreen: isOnScreen)
        cast.screenChanged(isOnScreen: isOnScreen)
        devices.screenChanged(isOnScreen: isOnScreen)
        follower.isOnScreen = isOnScreen
        edits.isOnScreen = isOnScreen
        outside.isOnScreen = isOnScreen
        alerts.isOnScreen = isOnScreen
        weather.isOnScreen = isOnScreen
        if isOnScreen, !AVAudioSession.sharedInstance().isOtherAudioPlaying { silent.cameToFront() }
        guard !isOnScreen else { return }
        alerts.planCheck()
        clips.leave()
        keeper.save()
        Task { await recorder.flush() }
        Task { await edits.sendDrop() }
        Task { await deleting.send() }
    }

    /// Call when iOS grants a moment in the background. It may have started the app only for this.
    func checkShares() async {
        alerts.planCheck()
        guard connection.settings.showsShareAlerts else { return }
        await session.start()
        // The page may be opening the library at the same time.
        for _ in 0..<50 where session.state == .opening { try? await Task.sleep(for: .milliseconds(200)) }
        guard case .signedIn = session.state else { return }
        await inbox.refresh()
    }

    /// Call when a library was opened.
    func libraryOpened() async {
        await keeper.restore()
        cast.resume()
        await transfers.refresh()
        await inbox.refresh()
    }

    /// Call at the start and after every sync.
    func libraryChanged() async {
        artwork.librarySynced()
        await edits.refresh()
        await downloads.refresh(afterSync: sync.lastSync != nil)
        hasSongs = await library.hasSongs()
        await catalog.refreshOwned()
        await player.libraryChanged()
        remote.libraryChanged()
        // Another device may have changed it, and changes from here may still wait.
        Task { await endlessSettings.load(replay: true) }
    }
}

/// A paused playlist can get other songs. With fewer than half of the queue's own songs left on its page, it is another list.
/// A page without songs has nothing else to start.
func isStillListed(_ queue: PlayQueue, on page: [String]) -> Bool {
    let own = queue.entries.filter { !queue.isEndless($0.id) && !queue.added.contains($0.id) }
    let listed = Set(page)
    return page.isEmpty || own.count { listed.contains($0.songID) } * 2 >= own.count
}
