import Foundation

/// A song that was heard to its end while nobody looked.
struct PassedSong: Equatable {
    let id: String
    /// How many seconds ago it began.
    let ago: Double
}

/// The songs that were surely heard between two looks at the speaker: all but the last one, which plays now.
/// Nil when the time is too short for them, so somebody skipped.
func passedSongs(
    _ songs: [(id: String, seconds: Double)], from start: Double, to position: Double, elapsed: Double
) -> [PassedSong]? {
    guard let first = songs.first else { return nil }
    let ended = songs.dropLast()
    let needed = songs.count == 1 ? position - start : max(0, first.seconds - start) + ended.dropFirst().map(\.seconds).reduce(0, +) + position
    // Loading takes a moment, and the length of a song is rounded.
    guard elapsed >= needed - 10 else { return nil }
    var ago = position
    var passed: [PassedSong] = []
    for song in ended.reversed() {
        ago += song.seconds
        if song.seconds >= 30 { passed.append(PassedSong(id: song.id, ago: ago)) }
    }
    return passed.reversed()
}
