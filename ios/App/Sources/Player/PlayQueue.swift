import Foundation

/// The order in which songs play. Knows nothing about sound.
struct PlayQueue: Equatable {
    /// A song can be in the queue more than once, so every place has its own identity.
    struct Entry: Identifiable, Hashable {
        let id = UUID()
        let songID: String
    }

    enum RepeatMode: String { case off, all, one }

    init() {}

    /// In playing order.
    private(set) var entries: [Entry] = []
    private(set) var currentIndex: Int?
    var repeatMode = RepeatMode.off
    /// The order to return to, only while shuffled.
    private var original: [UUID]?
    /// Why Endless added a song. Those that did not play yet stand behind all others.
    private(set) var reasons: [UUID: String] = [:]
    /// What the listener asked to hear next.
    private var added: Set<UUID> = []

    var isShuffled: Bool { original != nil }
    var current: Entry? { currentIndex.map { entries[$0] } }
    /// What stands before the current song, the latest first.
    var earlier: [Entry] { entries.prefix(currentIndex ?? 0).reversed() }

    /// The added songs that play next, in front of the rest of an album or playlist.
    private var waiting: ArraySlice<Entry> {
        entries.dropFirst((currentIndex ?? -1) + 1).prefix { added.contains($0.id) }
    }

    // MARK: Saving

    /// How many songs behind the current one were added. The core does not keep that.
    var addedCount: Int { waiting.count }

    /// As the core keeps it: the original order, and the playing order as places in it.
    var saved: (songIDs: [String], currentIndex: Int, shuffleOrder: [Int], endless: [Int]) {
        let marked = { [reasons] (ids: [UUID]) in ids.indices.filter { reasons[ids[$0]] != nil } }
        guard let original else { return (entries.map(\.songID), currentIndex ?? 0, [], marked(entries.map(\.id))) }
        let songs = Dictionary(uniqueKeysWithValues: entries.map { ($0.id, $0.songID) })
        let places = Dictionary(uniqueKeysWithValues: original.enumerated().map { ($1, $0) })
        let order = entries.map { places[$0.id] ?? 0 }
        return (original.compactMap { songs[$0] }, currentIndex.map { order[$0] } ?? 0, order, marked(original))
    }

    /// Nil without any song that is left. When the current song is gone, the next one takes its place.
    static func restored(
        songIDs: [String], currentIndex: Int, shuffleOrder: [Int], endless: [Int] = [], added: Int = 0,
        keeping: Set<String>
    ) -> (queue: PlayQueue, isSameSong: Bool)? {
        guard !songIDs.isEmpty else { return nil }
        let isOrder = shuffleOrder.count == songIDs.count && Set(shuffleOrder) == Set(songIDs.indices)
        let order = isOrder ? shuffleOrder : Array(songIDs.indices)
        let current = min(max(currentIndex, 0), songIDs.count - 1)
        let start = order.firstIndex(of: current) ?? 0
        let isLeft = { (place: Int) in keeping.contains(songIDs[place]) }
        guard let playing = order[start...].first(where: isLeft) ?? order[..<start].last(where: isLeft) else { return nil }

        let all = songIDs.map(Entry.init)
        var queue = PlayQueue()
        queue.entries = order.filter(isLeft).map { all[$0] }
        if isOrder { queue.original = songIDs.indices.filter(isLeft).map { all[$0].id } }
        for place in endless where all.indices.contains(place) && isLeft(place) { queue.reasons[all[place].id] = "" }
        queue.added = Set(order[start...].dropFirst().prefix(max(added, 0)).filter(isLeft).map { all[$0].id })
        queue.currentIndex = queue.entries.firstIndex { $0.id == all[playing].id }
        return (queue, playing == current)
    }

    // MARK: Other devices

    /// A queue from another device. Devices send it as it was before shuffling, so it is shuffled again here.
    /// `endless` tells for each song whether Endless added it.
    init(arriving songIDs: [String], at index: Int, shuffled: Bool, repeatMode: RepeatMode, endless: [Bool] = []) {
        start(songIDs, at: index, shuffled: false)
        mark(endless)
        ownFirst()
        setShuffled(shuffled)
        self.repeatMode = repeatMode
    }

    /// Shows the queue of another device. Songs that stay keep their identity, so that no row jumps.
    mutating func follow(
        _ songIDs: [String], at index: Int, shuffled: Bool, repeatMode: RepeatMode, endless: [Bool] = []
    ) {
        let isSame = { (one: Entry, other: Entry) in one.songID == other.songID }
        let new = songIDs.map(Entry.init)
        entries = entries.applying(new.difference(from: entries, by: isSame)) ?? new
        currentIndex = entries.isEmpty ? nil : min(max(index, 0), entries.count - 1)
        original = shuffled ? entries.map(\.id) : nil
        self.repeatMode = repeatMode
        mark(endless)
        forgetGone()
    }

    /// Devices do not send why a song was added.
    private mutating func mark(_ endless: [Bool]) {
        reasons = Dictionary(uniqueKeysWithValues: zip(entries, endless).filter(\.1).map { ($0.0.id, reasons[$0.0.id] ?? "") })
    }

    /// Keeps the song that plays and the ones before it.
    mutating func replaceUpcoming(_ songIDs: [String]) {
        guard let currentIndex else { return append(songIDs) }
        entries.removeSubrange((currentIndex + 1)...)
        forgetGone()
        append(songIDs)
    }

    // MARK: Changes

    /// Shuffled, it begins with any song that can play.
    mutating func start(
        _ songIDs: [String], at index: Int, shuffled: Bool, where canPlay: (String) -> Bool = { _ in true }
    ) {
        entries = songIDs.map(Entry.init)
        original = nil
        reasons = [:]
        added = []
        currentIndex = entries.isEmpty ? nil : min(max(index, 0), entries.count - 1)
        guard shuffled, !entries.isEmpty else { return }
        currentIndex = entries.indices.filter { canPlay(entries[$0].songID) }.randomElement() ?? 0
        setShuffled(true)
    }

    /// Added songs stay next, whatever becomes of the order.
    mutating func setShuffled(_ on: Bool) {
        guard on != isShuffled else { return }
        let playing = current
        let next = Array(waiting)
        if on {
            original = entries.map(\.id)
            let rest = entries.filter { $0.id != playing?.id && !isEndless($0.id) && !next.contains($0) }.shuffled()
            entries = earlier.reversed().filter { isEndless($0.id) } + (playing.map { [$0] } ?? []) + next + rest
                + entries.dropFirst((currentIndex ?? -1) + 1).filter { isEndless($0.id) }
        } else {
            let places = Dictionary(uniqueKeysWithValues: (original ?? []).enumerated().map { ($1, $0) })
            entries.sort { places[$0.id, default: .max] < places[$1.id, default: .max] }
            original = nil
            entries.removeAll { next.contains($0) }
            entries.insert(contentsOf: next, at: entries.firstIndex { $0.id == playing?.id }.map { $0 + 1 } ?? 0)
        }
        currentIndex = entries.firstIndex { $0.id == playing?.id }
    }

    /// In front of the songs that were added before.
    mutating func playNext(_ songIDs: [String]) {
        guard let currentIndex else { return begin(songIDs) }
        add(songIDs, behind: currentIndex)
    }

    /// Behind the songs that were added before, and in front of all others.
    mutating func addToQueue(_ songIDs: [String]) {
        guard let currentIndex else { return begin(songIDs) }
        add(songIDs, behind: currentIndex + waiting.count)
    }

    private mutating func add(_ songIDs: [String], behind index: Int) {
        let new = songIDs.map(Entry.init)
        if let place = original?.firstIndex(of: entries[index].id) {
            original?.insert(contentsOf: new.map(\.id), at: place + 1)
        }
        entries.insert(contentsOf: new, at: index + 1)
        added.formUnion(new.map(\.id))
    }

    private mutating func begin(_ songIDs: [String]) {
        append(songIDs)
        added = Set(entries.map(\.id))
    }

    /// In front of what Endless added.
    mutating func append(_ songIDs: [String]) {
        let new = songIDs.map(Entry.init)
        let place = endlessStart
        if let first = original?.firstIndex(where: { id in entries[place...].contains { $0.id == id } }) {
            original?.insert(contentsOf: new.map(\.id), at: first)
        } else {
            original?.append(contentsOf: new.map(\.id))
        }
        entries.insert(contentsOf: new, at: place)
        if currentIndex == nil, !entries.isEmpty { currentIndex = 0 }
    }

    // MARK: Endless

    func isEndless(_ id: UUID) -> Bool { reasons[id] != nil }

    /// Whether an entry is part of an album that plays in its order.
    func isAlbum(_ entry: Entry, albumOf: (String) -> String?) -> Bool {
        guard !isShuffled, !isEndless(entry.id), let album = albumOf(entry.songID) else { return false }
        return entries.allSatisfy { isEndless($0.id) || albumOf($0.songID) == album }
    }

    /// Where the songs of Endless that did not play yet begin.
    var endlessStart: Int { entries.indices.dropFirst((currentIndex ?? -1) + 1).first { isEndless(entries[$0].id) } ?? entries.count }

    mutating func appendEndless(_ songs: [(id: String, reason: String)]) {
        let new = songs.map { Entry(songID: $0.id) }
        entries += new
        original?.append(contentsOf: new.map(\.id))
        for (entry, song) in zip(new, songs) { reasons[entry.id] = song.reason }
        if currentIndex == nil, !entries.isEmpty { currentIndex = 0 }
    }

    /// What played already stays.
    mutating func removeEndless() {
        entries.removeSubrange(endlessStart...)
        forgetGone()
    }

    /// Makes songs of Endless the listener's own.
    private mutating func claim(_ ids: [UUID]) {
        for id in ids where isEndless(id) {
            reasons[id] = nil
            guard let old = original?.firstIndex(of: id) else { continue }
            original?.remove(at: old)
            let place = original?.firstIndex { isEndless($0) } ?? original?.count ?? 0
            original?.insert(id, at: place)
        }
    }

    private mutating func forgetGone() {
        let left = Set(entries.map(\.id))
        original?.removeAll { !left.contains($0) }
        reasons = reasons.filter { left.contains($0.key) }
        added.formIntersection(left)
    }

    /// With `claims`, songs of Endless go among the listener's own.
    mutating func move(fromOffsets source: IndexSet, toOffset target: Int, claims: Bool = false) {
        let playing = current
        let moved = source.map { entries[$0] }
        let before = source.count { $0 < target }
        entries = entries.enumerated().filter { !source.contains($0.offset) }.map(\.element)
        entries.insert(contentsOf: moved, at: target - before)
        currentIndex = entries.firstIndex { $0.id == playing?.id }
        for entry in moved.reversed() { settle(entry.id) }
        if claims { claim(moved.map(\.id)) }
        ownFirst()
    }

    /// A song that was moved among the added ones is one of them, and one that was moved away is not.
    private mutating func settle(_ id: UUID) {
        guard let index = entries.firstIndex(where: { $0.id == id }) else { return }
        let isInFront = entries.indices.contains(index + 1) && added.contains(entries[index + 1].id)
        let isBehind = index > 0 && (index - 1 == currentIndex || added.contains(entries[index - 1].id))
        if isInFront || (added.contains(id) && isBehind) { added.insert(id) } else { added.remove(id) }
    }

    /// Behind the current song, the listener's own songs come before those of Endless.
    private mutating func ownFirst() {
        let first = (currentIndex ?? -1) + 1
        let following = entries[first...]
        entries.replaceSubrange(first..., with: following.filter { !isEndless($0.id) } + following.filter { isEndless($0.id) })
    }

    /// Without the current song, the next one takes its place.
    mutating func remove(_ id: UUID) {
        guard let index = entries.firstIndex(where: { $0.id == id }), let currentIndex else { return }
        entries.remove(at: index)
        original?.removeAll { $0 == id }
        reasons[id] = nil
        added.remove(id)
        let new = index < currentIndex ? currentIndex - 1 : min(currentIndex, entries.count - 1)
        self.currentIndex = new >= 0 ? new : nil
    }

    /// Drops songs that left the library. The one that plays may finish.
    mutating func keepOnly(_ songIDs: Set<String>) {
        let playing = current
        entries.removeAll { !songIDs.contains($0.songID) && $0.id != playing?.id }
        forgetGone()
        currentIndex = entries.firstIndex { $0.id == playing?.id }
    }

    mutating func jump(to id: UUID) {
        if let index = entries.firstIndex(where: { $0.id == id }) { currentIndex = index }
    }

    /// What follows by itself, or with the Next button.
    func next(isAutomatic: Bool, where canPlay: (String) -> Bool = { _ in true }) -> Entry? {
        nextIndex(isAutomatic: isAutomatic, where: canPlay).map { entries[$0] }
    }

    /// What plays by itself after the current song, in order and at most so many.
    func following(_ most: Int, where canPlay: (String) -> Bool = { _ in true }) -> [(entry: Entry, index: Int)] {
        guard let currentIndex, most > 0 else { return [] }
        if repeatMode == .one { return Array(repeating: (entries[currentIndex], currentIndex), count: most) }
        var places = entries.indices.dropFirst(currentIndex + 1).filter { canPlay(entries[$0].songID) }
        if repeatMode == .all {
            let round = entries.indices.filter { canPlay(entries[$0].songID) }
            while !round.isEmpty, places.count < most { places += round }
        }
        return places.prefix(most).map { (entries[$0], $0) }
    }

    mutating func advance(isAutomatic: Bool, where canPlay: (String) -> Bool = { _ in true }) -> Entry? {
        guard let index = nextIndex(isAutomatic: isAutomatic, where: canPlay) else { return nil }
        currentIndex = index
        return current
    }

    mutating func goBack(where canPlay: (String) -> Bool = { _ in true }) -> Entry? {
        guard let currentIndex else { return nil }
        var places = Array((0..<currentIndex).reversed())
        if repeatMode != .off { places += (currentIndex..<entries.count).reversed() }
        guard let index = places.first(where: { canPlay(entries[$0].songID) }) else { return nil }
        self.currentIndex = index
        return current
    }

    private func nextIndex(isAutomatic: Bool, where canPlay: (String) -> Bool) -> Int? {
        guard let currentIndex else { return nil }
        if isAutomatic, repeatMode == .one { return currentIndex }
        var places = Array(entries.indices.dropFirst(currentIndex + 1))
        if repeatMode != .off { places += 0...currentIndex }
        return places.first { canPlay(entries[$0].songID) }
    }
}
