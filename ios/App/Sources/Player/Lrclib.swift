import Foundation

/// Lyrics that LRCLIB has for some song.
struct FoundLyrics: Identifiable, Equatable, Sendable {
    let id: Int
    let title: String
    let artist: String
    let album: String?
    let seconds: Double?
    /// With the times inside, where LRCLIB has them.
    let text: String
    let lyrics: Lyrics
}

enum LrclibError: Error, Equatable {
    case busy(seconds: Int?)
    case unusable
}

/// lrclib.net, a free collection of lyrics. It gets the words of the search, and nothing about the listener or the server.
struct Lrclib: Sendable {
    var server = URL(string: "https://lrclib.net")!
    var configuration = URLSessionConfiguration.ephemeral

    /// At most 20, without those that have no lyrics.
    func search(title: String, artist: String) async throws -> [FoundLyrics] {
        struct Entry: Decodable {
            let id: Int
            let trackName: String?
            let artistName: String?
            let albumName: String?
            let duration: Double?
            let instrumental: Bool?
            let plainLyrics: String?
            let syncedLyrics: String?
        }
        let entries: [Entry]
        do {
            entries = try JSONDecoder().decode([Entry].self, from: try await answer(title: title, artist: artist))
        } catch is DecodingError {
            throw LrclibError.unusable
        }
        return entries.compactMap { entry in
            guard entry.instrumental != true else { return nil }
            for text in [entry.syncedLyrics, entry.plainLyrics] {
                guard let text, let lyrics = Lyrics(text: text) else { continue }
                return FoundLyrics(
                    id: entry.id, title: entry.trackName ?? title, artist: entry.artistName ?? artist, album: entry.albumName,
                    seconds: entry.duration, text: text, lyrics: lyrics)
            }
            return nil
        }
    }

    private func answer(title: String, artist: String) async throws -> Data {
        guard var parts = URLComponents(url: server.appending(path: "api/search"), resolvingAgainstBaseURL: false) else {
            throw LrclibError.unusable
        }
        parts.queryItems = [("artist_name", artist), ("track_name", title)].filter { !$1.isEmpty }.map { URLQueryItem(name: $0, value: $1) }
        // The system leaves a plus as it is, and a server reads a space.
        parts.percentEncodedQuery = parts.percentEncodedQuery?.replacing("+", with: "%2B")
        guard let address = parts.url else { throw LrclibError.unusable }
        var request = URLRequest(url: address, timeoutInterval: 20)
        let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
        request.setValue("Soulbeet-iOS/\(version)", forHTTPHeaderField: "User-Agent")
        let session = URLSession(configuration: configuration)
        defer { session.finishTasksAndInvalidate() }
        let (body, response): (Data, URLResponse)
        do { (body, response) = try await session.data(for: request) } catch is URLError { throw LrclibError.unusable }
        guard let response = response as? HTTPURLResponse else { throw LrclibError.unusable }
        switch response.statusCode {
        case 200: return body
        case 429, 503: throw LrclibError.busy(seconds: response.value(forHTTPHeaderField: "Retry-After").flatMap(Int.init))
        default: throw LrclibError.unusable
        }
    }
}
