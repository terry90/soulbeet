import Foundation
import SoulbeetCore

/// Plays the queue on a Google Cast speaker. The speaker loads the songs itself and goes on without the iPhone.
@MainActor
final class CastEngine: AudioEngine {
    enum Loss: Equatable {
        /// The speaker does not answer any more. It may still play.
        case connection
        /// Somebody else plays something on it.
        case takenOver
        /// It was stopped, for example by voice.
        case closed
    }

    var onEvent: ((EngineEvent) -> Void)?
    var onReady: () -> Void = {}
    var onLost: (Loss) -> Void = { _ in }
    var onVolume: (Double) -> Void = { _ in }
    /// What plays on a speaker that was found again. Gives the song in the queue, if there is one.
    var onFound: ((Found) -> EngineSong?)?
    struct Found {
        let attempt: UUID
        let song: String
        let place: Int
        let position: Double
        let isPlaying: Bool
    }
    let ahead = 50
    /// A speaker plays every song as it is. Its own volume belongs to the listener.
    func setVolume(_ volume: Float, of id: UUID) {}
    private(set) var volume: Double?
    /// The speaker's own name for what this app opened on it.
    private(set) var session: String?

    /// Google's player for sound, which every speaker has.
    private static let app = "CC1AD845"
    /// More would not fit into one message.
    private static let most = 20

    private struct Item {
        let song: EngineSong
        /// The speaker's number for it, once known.
        var number: Int?
    }

    private var channel: (any CastChannel)?
    private var listening: Task<Void, Never>?
    private var ticking: Task<Void, Never>?
    private var transport: String?
    private var isJoining = false
    private var media: Int?
    private var lastRequest = 0

    private var current: EngineSong?
    private var currentNumber: Int?
    private var wanted: [EngineSong] = []
    /// After the current song, as the speaker has it.
    private var held: [Item] = []
    /// The answer that a change of the list waits for.
    private var listRequest: Int?
    private var numbersRequest: Int?
    private var isListRefused = false

    private var needsLoad = false
    private var isFlushing = false
    private var wantsToPlay = false
    private var state = ""
    private var anchor = (seconds: 0.0, time: 0.0)
    private var length: Double?
    /// Until the speaker answers the last press, its reports are about before.
    private var hold: (request: Int, until: Double, isNewSong: Bool)?
    /// Sent with the song that loads. What was pressed meanwhile follows when it is there.
    private var loading: (autoplay: Bool, seconds: Double)?
    private var idleSince: Double?
    private var lookRequest: Int?
    /// The list on the speaker is from before the app was closed.
    private var isListOld = false
    /// The last time the app was awake.
    private var seen = (time: 0.0, position: 0.0)
    /// From when to look back, after the app slept.
    private var nap: (time: Double, position: Double)?

    private var volumeHold: (request: Int, until: Double)?
    private var isVolumeWaiting = false
    private var isVolumeUnsent = false
    private var isMuted = false

    private let clock: () -> Double

    init(clock: @escaping () -> Double = { Double(runningMilliseconds()) / 1000 }) { self.clock = clock }

    // MARK: Line

    /// Opens Google's player on the speaker, or finds the one again that this app had opened.
    func connect(_ channel: any CastChannel, joining session: String? = nil) {
        disconnect()
        self.channel = channel
        self.session = session
        if seen.time == 0 { seen = (clock(), 0) }
        isJoining = session != nil
        let messages = channel.messages()
        listening = Task { [weak self] in
            do {
                for try await message in messages { self?.received(message) }
            } catch {
                self?.lost(.connection)
            }
        }
        channel.send(CastMessage(.connection, #"{"type":"CONNECT","origin":{}}"#))
        if session == nil {
            request(.receiver, "LAUNCH", ["appId": Self.app])
        } else {
            request(.receiver, "GET_STATUS")
        }
        startTicking()
    }

    /// Leaves the speaker as it is.
    func disconnect() {
        listening?.cancel()
        listening = nil
        ticking?.cancel()
        ticking = nil
        channel?.close()
        channel = nil
        transport = nil
        // Whether these arrived is not known.
        if listRequest != nil { held.removeAll { $0.number == nil } }
        listRequest = nil
        numbersRequest = nil
        hold = nil
    }

    /// Silence, and the speaker is free again.
    func quit() {
        if let session, channel != nil { request(.receiver, "STOP", ["sessionId": session]) }
        disconnect()
        session = nil
        media = nil
    }

    /// Asks what happened while the app slept.
    func look() {
        guard channel != nil else { return }
        request(.receiver, "GET_STATUS")
        if let transport { lookRequest = request(.media, "GET_STATUS", to: transport) }
    }

    private func lost(_ loss: Loss) {
        guard channel != nil else { return }
        disconnect()
        if loss != .connection {
            session = nil
            media = nil
        }
        onLost(loss)
    }

    @discardableResult
    private func request(
        _ namespace: CastMessage.Namespace, _ type: String, _ values: [String: Any] = [:], to target: String = CastMessage.speaker
    ) -> Int {
        lastRequest += 1
        var values = values
        values["type"] = type
        values["requestId"] = lastRequest
        if let data = try? JSONSerialization.data(withJSONObject: values) {
            channel?.send(CastMessage(destination: target, namespace, String(decoding: data, as: UTF8.self)))
        }
        return lastRequest
    }

    /// Something about the song that plays. What is reported before the answer is old.
    private func press(_ type: String, _ values: [String: Any] = [:], isHeld: Bool = true, isNewSong: Bool = false) {
        guard let transport, let media else { return }
        var values = values
        values["mediaSessionId"] = media
        let request = request(.media, type, values, to: transport)
        if isHeld { hold = (request, clock() + 5, isNewSong) }
    }

    // MARK: Controls

    var position: Double {
        let end = duration ?? .infinity
        return min(end, anchor.seconds + (state == "PLAYING" ? max(0, clock() - anchor.time) : 0))
    }
    var duration: Double? { length ?? current.map { Double($0.song.durationSecs) }.flatMap { $0 > 0 ? $0 : nil } }

    private func setAnchor(_ seconds: Double) { anchor = (max(0, seconds), clock()) }

    func load(_ song: EngineSong, at seconds: Double) throws {
        guard address(song) != nil else { throw PlaybackError.unusableAddress }
        begin(song, at: seconds)
        wanted = []
        reload()
    }

    /// The song is the current one from now on, whatever the speaker still says.
    private func begin(_ song: EngineSong, at seconds: Double) {
        current = song
        currentNumber = nil
        length = nil
        idleSince = nil
        state = ""
        setAnchor(seconds)
    }

    private func reload() {
        held = []
        listRequest = nil
        numbersRequest = nil
        isListOld = false
        nap = nil
        loading = nil
        needsLoad = true
        flushSoon()
    }

    func setUpcoming(_ songs: [EngineSong]) throws {
        wanted = songs.filter { address($0) != nil }
        isListRefused = false
        followList()
    }

    func skipToNext() {
        guard !wanted.isEmpty else { return }
        let song = wanted.removeFirst()
        begin(song, at: 0)
        guard !needsLoad, media != nil, held.first?.song.id == song.id else { return reload() }
        let item = held.removeFirst()
        currentNumber = item.number
        press("QUEUE_UPDATE", item.number.map { ["currentItemId": $0] } ?? ["jump": 1], isNewSong: true)
    }

    func play() {
        wantsToPlay = true
        if loading != nil { return }
        if media == nil, let current {
            // It was found on the speaker, so the player has to ask for its address first.
            guard address(current) != nil else { return onEvent?(.reset) ?? () }
            needsLoad = true
        }
        if needsLoad { return flushSoon() }
        // After a jump it plays by itself.
        if hold?.isNewSong != true { press("PLAY") }
    }

    func pause() {
        wantsToPlay = false
        setAnchor(position)
        if state != "" { state = "PAUSED" }
        if !needsLoad { press("PAUSE") }
    }

    func seek(to seconds: Double) {
        setAnchor(seconds)
        if !needsLoad { press("SEEK", ["currentTime": seconds]) }
    }

    func stop() {
        press("STOP", isHeld: false)
        current = nil
        currentNumber = nil
        wanted = []
        held = []
        media = nil
        loading = nil
        needsLoad = false
        wantsToPlay = false
        state = ""
        setAnchor(0)
    }

    // MARK: Songs

    private func address(_ song: EngineSong) -> URL? {
        guard case .streamUrl(let address, _, _, _) = song.source else { return nil }
        return URL(string: address)
    }

    private func item(_ song: EngineSong, autoplay: Bool = true) -> [String: Any] {
        let track = song.song
        guard let url = address(song) else { return [:] }
        var about: [String: Any] = [
            "metadataType": 3, "title": track.title, "artist": track.artistName, "albumName": track.albumName,
        ]
        if let cover = castCover(from: url, id: track.coverArtId) { about["images"] = [["url": cover.absoluteString]] }
        let own: [String: Any] = ["id": song.id.uuidString, "song": track.id, "place": song.place]
        var media: [String: Any] = [
            "contentId": url.absoluteString, "contentType": castContentType(track, stream: url), "streamType": "BUFFERED",
            "metadata": about, "customData": own,
        ]
        if track.durationSecs > 0 { media["duration"] = Int(track.durationSecs) }
        return ["media": media, "autoplay": autoplay, "preloadTime": 20, "customData": own]
    }

    /// `play` and a quick second press usually follow at once, and belong into the same message.
    private func flushSoon() {
        guard !isFlushing else { return }
        isFlushing = true
        Task {
            isFlushing = false
            flush()
        }
    }

    private func flush() {
        guard needsLoad, let transport, let current else { return }
        needsLoad = false
        media = nil
        loading = (wantsToPlay, anchor.seconds)
        let request = request(
            .media, "QUEUE_LOAD",
            [
                "items": [item(current, autoplay: wantsToPlay)], "startIndex": 0, "currentTime": anchor.seconds,
                "repeatMode": "REPEAT_OFF",
            ], to: transport)
        hold = (request, clock() + 20, true)
    }

    /// Brings the speaker's list to what is wanted, one message after the other. The current song never notices.
    private func followList() {
        guard listRequest == nil, numbersRequest == nil, !isListRefused, !needsLoad, let media, let transport else { return }
        if isListOld {
            numbersRequest = request(.media, "QUEUE_GET_ITEM_IDS", ["mediaSessionId": media], to: transport)
            return
        }
        let same = zip(held, wanted).prefix { $0.song.id == $1.id }.count
        if same < held.count {
            let numbers = held[same...].compactMap(\.number)
            guard numbers.count == held.count - same else {
                numbersRequest = request(.media, "QUEUE_GET_ITEM_IDS", ["mediaSessionId": media], to: transport)
                return
            }
            held.removeSubrange(same...)
            listRequest = request(.media, "QUEUE_REMOVE", ["mediaSessionId": media, "itemIds": numbers], to: transport)
        } else if same < wanted.count {
            let new = wanted[same...].prefix(Self.most)
            held += new.map { Item(song: $0) }
            listRequest = request(.media, "QUEUE_INSERT", ["mediaSessionId": media, "items": new.map { item($0) }], to: transport)
        }
    }

    // MARK: Answers

    private func received(_ message: CastMessage) {
        guard let values = try? JSONSerialization.jsonObject(with: Data(message.json.utf8)) as? [String: Any],
            let type = values["type"] as? String ?? values["responseType"] as? String
        else { return }
        let request = values["requestId"] as? Int ?? 0
        wake()
        switch type {
        case "RECEIVER_STATUS":
            if let status = values["status"] as? [String: Any] { heard(speaker: status, request) }
        case "LAUNCH_ERROR": lost(.closed)
        case "MEDIA_STATUS":
            let statuses = values["status"] as? [[String: Any]] ?? []
            for status in statuses { heard(media: status, request) }
            if statuses.isEmpty, request > 0, request == lookRequest { nothingThere() }
            answered(request)
        case "QUEUE_ITEM_IDS":
            learn(values["itemIds"] as? [Int] ?? [], request)
        case "LOAD_FAILED":
            // Without a number, it can also be about a song further down.
            if let current, request == hold?.request || request == 0 && loading != nil { failed(current) }
        case "INVALID_REQUEST", "INVALID_PLAYER_STATE", "ERROR":
            refused(request)
        case "CLOSE":
            if message.source == CastMessage.speaker { lost(.connection) } else if message.source == transport { look() }
        default: break
        }
    }

    private func heard(speaker status: [String: Any], _ request: Int) {
        if let sound = status["volume"] as? [String: Any],
            volumeHold.map({ request >= $0.request || clock() > $0.until }) ?? true
        {
            volumeHold = nil
            isMuted = sound["muted"] as? Bool ?? false
            if let level = sound["level"] as? Double, !isVolumeUnsent, level != volume {
                volume = level
                onVolume(level)
            }
        }
        let apps = status["applications"] as? [[String: Any]] ?? []
        let app = apps.first { $0["appId"] as? String == Self.app }
        let id = app?["sessionId"] as? String
        if let known = session {
            guard known != id else { return join(app, id) }
            if current != nil { _ = finishUnseen() }
            let isOther = apps.contains { $0["isIdleScreen"] as? Bool != true }
            return lost(isOther ? .takenOver : .closed)
        }
        // Before the answer to the launch, this can be somebody else's.
        if let id, request > 0 { join(app, id) }
    }

    private func join(_ app: [String: Any]?, _ id: String?) {
        guard transport == nil, let target = app?["transportId"] as? String, let id else { return }
        transport = target
        session = id
        channel?.send(CastMessage(destination: target, .connection, #"{"type":"CONNECT","origin":{}}"#))
        if isJoining { lookRequest = request(.media, "GET_STATUS", to: target) } else { flushSoon() }
        isJoining = false
        onReady()
    }

    private func heard(media status: [String: Any], _ request: Int) {
        guard let number = status["mediaSessionId"] as? Int, !needsLoad else { return }
        let about = status["media"] as? [String: Any]
        if current == nil, onFound != nil { guard find(status, about) else { return } }
        guard let current else { return }
        // After a jump, the answer is still about the song that it leaves.
        if status["loadingItemId"] is Int, let id = attempt(about), id != current.id, !wanted.contains(where: { $0.id == id }) { return }
        if let hold {
            let isNews = hold.isNewSong && attempt(about) == current.id
            guard request >= hold.request || isNews || clock() > hold.until else { return }
            self.hold = nil
        }
        for item in status["items"] as? [[String: Any]] ?? [] { learn(item) }
        let playing = status["currentItemId"] as? Int
        let id = attempt(about) ?? held.first { $0.number != nil && $0.number == playing }?.song.id
        if media == nil {
            // The answer to the song that was loaded.
            media = number
        } else if number != media {
            // Another app uses Google's player as well.
            if id == nil, about != nil { return lost(.takenOver) }
            media = number
        } else if id == nil, about != nil, playing != currentNumber {
            return lost(.takenOver)
        }
        if let id, id != current.id {
            guard let place = wanted.firstIndex(where: { $0.id == id }) else {
                // It was taken off the list in this moment.
                return listRequest == nil ? ended(current) : ()
            }
            if let nap {
                let position = status["currentTime"] as? Double ?? 0
                let songs = ([current] + wanted[...place]).map { (id: $0.song.id, seconds: Double($0.song.durationSecs)) }
                let passed = passedSongs(songs, from: nap.position, to: position, elapsed: clock() - nap.time)
                onEvent?(.passed(passed ?? [], heard: position))
            }
            begin(wanted[place], at: 0)
            wanted.removeFirst(place + 1)
            if let index = held.firstIndex(where: { $0.song.id == id }) { held.removeFirst(index + 1) }
            onEvent?(.started(id))
        }
        currentNumber = playing ?? currentNumber
        if status["playerState"] as? String != "IDLE" { nap = nil }
        if let seconds = about?["duration"] as? Double, seconds > 0 { length = seconds }
        if !catchUp(status) { show(status) }
        followList()
    }

    /// What was pressed while the song loaded.
    private func catchUp(_ status: [String: Any]) -> Bool {
        guard let sent = loading, status["playerState"] as? String != "IDLE" else { return false }
        loading = nil
        let isMoved = anchor.seconds != sent.seconds
        if isMoved { press("SEEK", ["currentTime": anchor.seconds]) }
        if wantsToPlay != sent.autoplay { press(wantsToPlay ? "PLAY" : "PAUSE") }
        return hold != nil
    }

    private func show(_ status: [String: Any]) {
        guard let current, let new = status["playerState"] as? String else { return }
        if let seconds = status["currentTime"] as? Double, new != "IDLE" { setAnchor(seconds) }
        let isLoading = status["loadingItemId"] as? Int != nil
        if new != "IDLE" || isLoading { idleSince = nil }
        switch new {
        case "PLAYING":
            state = new
            if !wantsToPlay {
                wantsToPlay = true
                onEvent?(.resumed)
            }
            onEvent?(.playing)
        case "PAUSED":
            state = new
            guard wantsToPlay else { return }
            wantsToPlay = false
            onEvent?(.paused)
        case "BUFFERING", "LOADING":
            state = new
            if wantsToPlay { onEvent?(.waiting) }
        case "IDLE" where !isLoading:
            idle(status["idleReason"] as? String, current)
        default: break
        }
    }

    private func idle(_ reason: String?, _ song: EngineSong) {
        switch reason {
        case "FINISHED":
            if finishUnseen() { return }
            state = "IDLE"
            // The next one follows by itself, if the speaker has it.
            if held.isEmpty { ended(song) } else if idleSince == nil { idleSince = clock() }
        case "ERROR": failed(song)
        case "CANCELLED":
            // Stopped by voice. A press on Play loads the song again.
            let place = position
            state = "IDLE"
            setAnchor(place)
            media = nil
            held = []
            guard wantsToPlay else { return }
            wantsToPlay = false
            onEvent?(.paused)
        default: break
        }
    }

    /// The whole queue ended while the app slept. False when the time was too short for that.
    private func finishUnseen() -> Bool {
        guard let nap, let current else { return false }
        self.nap = nil
        let songs = ([current] + wanted).map { (id: $0.song.id, seconds: Double($0.song.durationSecs)) } + [("", 0)]
        guard let passed = passedSongs(songs, from: nap.position, to: 0, elapsed: clock() - nap.time) else { return false }
        onEvent?(.passed(passed, heard: 0))
        media = nil
        held = []
        let last = wanted.last ?? current
        if last.id != current.id {
            begin(last, at: 0)
            wanted = []
            onEvent?(.started(last.id))
        }
        onEvent?(.finished(last.id))
        return true
    }

    /// The player is open there and holds nothing.
    private func nothingThere() {
        if current == nil, onFound != nil { return lost(.closed) }
        guard let current, !needsLoad, loading == nil, media != nil, !finishUnseen() else { return }
        idle("CANCELLED", current)
    }

    /// Goes on with the music that the app had started before it was closed.
    private func find(_ status: [String: Any], _ about: [String: Any]?) -> Bool {
        let own = about?["customData"] as? [String: Any]
        let state = status["playerState"] as? String ?? "IDLE"
        guard let id = attempt(about), let track = own?["song"] as? String, state != "IDLE" else {
            if about != nil || state == "IDLE" { lost(.takenOver) }
            return false
        }
        let found = Found(
            attempt: id, song: track, place: own?["place"] as? Int ?? 0, position: status["currentTime"] as? Double ?? 0,
            isPlaying: state != "PAUSED")
        guard let song = onFound?(found) else {
            lost(.takenOver)
            return false
        }
        onFound = nil
        current = song
        media = status["mediaSessionId"] as? Int
        wantsToPlay = found.isPlaying
        isListOld = true
        return true
    }

    private func ended(_ song: EngineSong) {
        idleSince = nil
        guard !wanted.isEmpty else {
            media = nil
            onEvent?(.finished(song.id))
            return
        }
        // It ended before the speaker had the next one.
        let next = wanted.removeFirst()
        begin(next, at: 0)
        reload()
        onEvent?(.started(next.id))
    }

    private func failed(_ song: EngineSong) {
        setAnchor(position)
        state = "IDLE"
        media = nil
        loading = nil
        hold = nil
        held = []
        onEvent?(.failed(song.id))
    }

    private func answered(_ request: Int) {
        guard request > 0, request == listRequest else { return }
        listRequest = nil
        followList()
    }

    /// The speaker lists everything, also what was played. The end of it is what is held here.
    private func learn(_ numbers: [Int], _ request: Int) {
        guard request == numbersRequest else { return }
        numbersRequest = nil
        if isListOld {
            isListOld = false
            let old = currentNumber.flatMap(numbers.firstIndex).map { Array(numbers[($0 + 1)...]) } ?? []
            guard !old.isEmpty, let media, let transport else { return followList() }
            listRequest = self.request(.media, "QUEUE_REMOVE", ["mediaSessionId": media, "itemIds": old], to: transport)
            return
        }
        guard numbers.count >= held.count else { return refuseList() }
        for (index, number) in zip(held.indices, numbers.suffix(held.count)) { held[index].number = number }
        followList()
    }

    private func learn(_ item: [String: Any]) {
        guard let number = item["itemId"] as? Int,
            let id = attempt(item) ?? attempt(item["media"] as? [String: Any]),
            let index = held.firstIndex(where: { $0.song.id == id })
        else { return }
        held[index].number = number
    }

    private func attempt(_ values: [String: Any]?) -> UUID? {
        ((values?["customData"] as? [String: Any])?["id"] as? String).flatMap(UUID.init)
    }

    private func refused(_ request: Int) {
        if request == listRequest || request == numbersRequest { return refuseList() }
        guard request == hold?.request else { return }
        hold = nil
        // The speaker knows best what it does.
        look()
    }

    /// The song that plays goes on. When it ends, the next one is loaded on its own.
    private func refuseList() {
        listRequest = nil
        numbersRequest = nil
        isListRefused = true
        held = []
    }

    // MARK: Time

    private func startTicking() {
        ticking = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .milliseconds(500))
                self?.tick()
            }
        }
    }

    /// Notices that the app slept. What the clock says then is not what was heard.
    private func wake() {
        let now = clock()
        if now - seen.time > 5, nap == nil, current != nil, media != nil { nap = seen }
        seen = (now, position)
    }

    func tick() {
        guard let current, channel != nil else { return }
        let wasAwake = nap == nil
        wake()
        if wasAwake, nap != nil { return look() }
        if state == "PLAYING", hold == nil, nap == nil { onEvent?(.moved) }
        if let idleSince, clock() - idleSince > 3 { return ended(current) }
        // The answer got lost.
        if let until = hold?.until, clock() > until {
            hold = nil
            look()
        }
    }

    // MARK: Volume

    func setVolume(_ level: Double) {
        volume = min(max(level, 0), 1)
        isVolumeUnsent = isVolumeWaiting
        guard !isVolumeWaiting else { return }
        sendVolume()
        isVolumeWaiting = true
        Task {
            try? await Task.sleep(for: .milliseconds(200))
            isVolumeWaiting = false
            if isVolumeUnsent, let volume { setVolume(volume) }
        }
    }

    private func sendVolume() {
        guard let volume else { return }
        if isMuted { request(.receiver, "SET_VOLUME", ["volume": ["muted": false]]) }
        isMuted = false
        volumeHold = (request(.receiver, "SET_VOLUME", ["volume": ["level": volume]]), clock() + 2)
    }
}
