import Foundation

/// Lyrics the user picked, by song. The server cannot take them, so they are only on this iPhone.
@MainActor
final class PickedLyrics {
    private let file: URL?
    /// Nil until it is needed: the file belongs to the library that is open.
    private var known: [String: String]?

    /// Without a file, they last as long as this object.
    init(file: URL? = nil) { self.file = file }

    subscript(songID: String) -> String? { all[songID] }

    /// Nil removes them.
    func set(_ text: String?, for songID: String) throws {
        var new = all
        new[songID] = text
        if let file {
            // As the library, readable while the phone is locked.
            try JSONEncoder().encode(new).write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
        }
        known = new
    }

    /// Another account has another file in the same place.
    func close() { known = nil }

    private var all: [String: String] {
        if let known { return known }
        let read = file.flatMap { try? Data(contentsOf: $0) }.flatMap { try? JSONDecoder().decode([String: String].self, from: $0) } ?? [:]
        known = read
        return read
    }
}
