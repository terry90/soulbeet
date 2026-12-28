import Foundation
import SoulbeetCore

/// Finds the songs on this phone. iOS can move the app's folder with every update, so no address holds the full path.
///
/// The core calls this from its own threads. Nothing here may call the core.
final class DownloadStorage: SharedAudioStorage {
    private static let prefix = "content://soulbeet-ios/"
    private static let unfinished = "partial"
    /// Up to 0.6.5 songs came here, one after the other, under addresses that hold only the file's name.
    private let folder: URL
    /// The core itself writes here, several songs at once. Their addresses begin with the relative path.
    private let songs: URL

    init(folder: URL, songs: URL) {
        self.folder = folder
        self.songs = songs
        let files = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        for file in files where file.pathExtension == Self.unfinished {
            try? FileManager.default.removeItem(at: file)
        }
    }

    /// The song's place right now, or nil when the address is not one of ours.
    func fileURL(for address: String) -> URL? {
        guard address.hasPrefix(Self.prefix) else {
            let path = address as NSString
            let name = path.lastPathComponent
            guard !name.isEmpty, name != "..", path.deletingLastPathComponent == songs.relativePath else { return nil }
            return songs.absoluteURL.appending(path: name, directoryHint: .notDirectory).standardizedFileURL
        }
        let file = address.dropFirst(Self.prefix.count)
        let parts = file.split(separator: ".", omittingEmptySubsequences: false)
        guard parts.count == 2, UUID(uuidString: String(parts[0])) != nil, Self.isFormat(parts[1]) else { return nil }
        return folder.appending(path: String(file), directoryHint: .notDirectory)
    }

    /// How many bytes of each song are here while it loads, by its `partName`.
    func unfinishedSongs() -> [String: Int64] {
        let files = (try? FileManager.default.contentsOfDirectory(atPath: songs.path)) ?? []
        var sizes: [String: Int64] = [:]
        for file in files {
            let parts = file.split(separator: ".")
            guard parts.count == 3, parts[2] == "part" else { continue }
            let path = songs.appending(path: file, directoryHint: .notDirectory).path
            let size = try? FileManager.default.attributesOfItem(atPath: path)[.size] as? NSNumber
            sizes[String(parts[0])] = max(size?.int64Value ?? 0, sizes[String(parts[0])] ?? 0)
        }
        return sizes
    }

    /// The start of the name that the core gives the file of an unfinished song.
    static func partName(of id: String) -> String {
        id.utf8.map { byte in
            isLetterOrDigit(byte) || byte == 45 ? String(UnicodeScalar(byte)) : "_" + (byte < 16 ? "0" : "") + String(byte, radix: 16)
        }.joined()
    }

    /// None: only then does the core write songs itself, and more than one at a time.
    func destination() -> String? { nil }
    func publish(destination: String, sourcePath: String, artist: String, title: String, format: String) -> String? { nil }

    func sizes(uris: [String]) -> [Int64] {
        uris.map { address in
            guard let file = fileURL(for: address) else { return -2 }
            do {
                let size = try FileManager.default.attributesOfItem(atPath: file.path)[.size] as? NSNumber
                return size?.int64Value ?? -2
            } catch CocoaError.fileReadNoSuchFile, CocoaError.fileNoSuchFile {
                return -1
            } catch {
                return -2
            }
        }
    }

    func remove(uri: String) -> Bool {
        guard let file = fileURL(for: uri) else { return false }
        do {
            try FileManager.default.removeItem(at: file)
            return true
        } catch CocoaError.fileNoSuchFile, CocoaError.fileReadNoSuchFile {
            return true
        } catch {
            return false
        }
    }

    private static func isFormat(_ text: some StringProtocol) -> Bool {
        (1...5).contains(text.utf8.count) && text.utf8.allSatisfy(isLetterOrDigit)
    }

    private static func isLetterOrDigit(_ byte: UInt8) -> Bool {
        (48...57).contains(byte) || (65...90).contains(byte) || (97...122).contains(byte)
    }
}
