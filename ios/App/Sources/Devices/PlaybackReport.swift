import Foundation
import SoulbeetCore

/// What this iPhone tells the other devices about its music.
func playbackReport(
    queue: PlayQueue, songs: [String: FfiTrack], position: Double, duration: Double, isPlaying: Bool, volume: Float,
    isEndless: Bool = false,
    play: FfiActiveDiscoveryPlay?, receipt: FfiMoveReceipt?, now: Date
) -> FfiPlaybackSnapshot {
    let id = queue.current?.songID
    let song = id.flatMap { songs[$0] }
    let index = queue.currentIndex ?? 0
    let described = window(of: queue.entries.count, around: index, limit: 100)
    let sent = window(of: queue.entries.count, around: index, limit: 500)
    return FfiPlaybackSnapshot(
        songId: id, title: song?.title, artist: song?.artistName, album: song?.albumName, coverArtId: song?.coverArtId,
        isPlaying: isPlaying, positionMs: milliseconds(position), durationMs: milliseconds(duration),
        queueSongIds: queue.entries[sent].map(\.songID), queueEndless: queue.entries[sent].map { queue.isEndless($0.id) }, queueIndex: UInt32(index - sent.lowerBound),
        queueWindowStart: UInt32(sent.lowerBound), volume: volume.isFinite ? min(max(volume, 0), 1) : 1,
        isPendingDiscovery: song?.isDiscovery ?? false, updatedAtUnix: Int64(now.timeIntervalSince1970),
        updatedAtMs: Int64(now.timeIntervalSince1970 * 1000), shuffle: queue.isShuffled,
        repeatMode: queue.repeatMode.shared, muted: false,
        queueTracks: queue.entries[described].map { entry in
            let song = songs[entry.songID]
            return FfiConnectQueueItem(
                songId: entry.songID, title: song?.title ?? "", artist: song?.artistName ?? "",
                album: song?.albumName ?? "", coverArtId: song?.coverArtId,
                durationMs: UInt64(max(0, song?.durationSecs ?? 0)) * 1000)
        },
        queueTracksOffset: UInt32(described.lowerBound), endless: isEndless,
        activePlay: play.flatMap { $0.songId == id ? $0 : nil }, starred: song?.starred,
        rating: song.map { UInt8(min(max($0.userRating, 0), 5)) }, receipt: receipt)
}

/// Mostly what follows, because that is what others want to see.
private func window(of count: Int, around index: Int, limit: Int) -> Range<Int> {
    guard count > limit else { return 0..<count }
    let start = min(max(index - limit / 5, 0), count - limit)
    return start..<start + limit
}

func milliseconds(_ seconds: Double) -> UInt64 {
    seconds.isFinite && seconds > 0 ? UInt64(min(seconds, 1_000_000_000) * 1000) : 0
}

extension PlayQueue.RepeatMode {
    var shared: FfiConnectRepeatMode {
        switch self {
        case .off: .off
        case .all: .all
        case .one: .one
        }
    }

    init(_ mode: FfiConnectRepeatMode) {
        self =
            switch mode {
            case .off: .off
            case .all: .all
            case .one: .one
            }
    }
}
