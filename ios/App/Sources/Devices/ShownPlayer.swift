import Foundation
import SoulbeetCore

/// The player on the screen: the iPhone's own, or that of the device it controls.
@MainActor
protocol ShownPlayer: AnyObject {
    var queue: PlayQueue { get }
    var songs: [String: FfiTrack] { get }
    var state: PlayerService.State { get }
    var source: PlaylistSource? { get }
    var position: Double { get }
    var exactPosition: Double { get }
    var duration: Double { get }
    /// The last song ended.
    var isOver: Bool { get }
    var canReorder: Bool { get }
    /// False when only the other device knows which song is next.
    var isOrderKnown: Bool { get }
    /// Another device can play songs that this library does not have. Nobody can rate them here.
    func isInLibrary(_ songID: String) -> Bool

    func togglePlay()
    /// Nothing happens when it is so already.
    func setPlaying(_ on: Bool)
    func next()
    func previous()
    func jump(to id: UUID)
    func seek(to seconds: Double)
    func remove(_ id: UUID)
    func playNext(_ songs: [FfiTrack])
    func addToQueue(_ songs: [FfiTrack])
    /// With `claims`, songs of Endless go among the listener's own.
    func move(fromOffsets source: IndexSet, toOffset target: Int, claims: Bool)
    func setShuffled(_ on: Bool)
    func setRepeatMode(_ mode: PlayQueue.RepeatMode)
    /// Whether similar songs follow when the queue ends.
    var hasEndless: Bool { get }
    func setEndless(_ on: Bool)
}

extension ShownPlayer {
    var currentSong: FfiTrack? { queue.current.flatMap { songs[$0.songID] } }
    var isActive: Bool { state == .playing || state == .loading }
    /// What can still play.
    var upcoming: [PlayQueue.Entry] {
        guard isOrderKnown else { return queue.entries.filter { $0.id != queue.current?.id } }
        return Array(queue.entries.dropFirst((queue.currentIndex ?? -1) + 1))
    }
    var earlier: [PlayQueue.Entry] { isOrderKnown ? queue.earlier : [] }
}

extension PlayerService: ShownPlayer {
    var canReorder: Bool { true }
    var isOrderKnown: Bool { true }
    func isInLibrary(_ songID: String) -> Bool { true }
    func setPlaying(_ on: Bool) { if on { resume() } else { pause() } }
    var hasEndless: Bool { isEndlessOn() }
    func setEndless(_ on: Bool) { switchEndless(on) }
}

func notReachedText(_ name: String) -> String { "Couldn’t reach \(name). Nothing was changed." }
