import AVFoundation
import SoulbeetCore

enum PlaybackError: Error {
    case unusableAddress
}

/// iOS plays these as they are. An m4a file holds AAC or ALAC, and iOS plays both.
func playsDirectly(suffix: String?) -> Bool {
    ["mp3", "m4a", "aac", "flac", "wav", "aiff"].contains(suffix?.lowercased() ?? "")
}

func makeAsset(_ source: FfiPlaybackSource, storage: DownloadStorage) throws -> AVURLAsset {
    // Without this, skipping in a FLAC file that has no seek table plays the wrong place under the right time.
    let options: [String: Any] = [AVURLAssetPreferPreciseDurationAndTimingKey: true]
    switch source {
    case .localFile(let path, _, _):
        guard let file = storage.fileURL(for: path) else {
            throw PlaybackError.unusableAddress
        }
        return AVURLAsset(url: file, options: options)
    case .streamUrl(let address, _, _, let headers):
        guard let url = URL(string: address) else { throw PlaybackError.unusableAddress }
        let cookies = cookies(from: headers, for: url)
        return AVURLAsset(url: url, options: options.merging([AVURLAssetHTTPCookiesKey: cookies]) { $1 })
    }
}

/// AVFoundation has no public way to set headers, only cookies. Soulbeet needs just the session cookie.
func cookies(from headers: [FfiHttpHeader], for url: URL) -> [HTTPCookie] {
    headers.filter { $0.name.lowercased() == "cookie" }
        .flatMap { $0.value.split(separator: ";") }
        .compactMap { pair in
            let parts = pair.split(separator: "=", maxSplits: 1)
            guard parts.count == 2, let host = url.host else { return nil }
            var properties: [HTTPCookiePropertyKey: Any] = [
                .name: parts[0].trimmingCharacters(in: .whitespaces), .value: String(parts[1]),
                .domain: host, .path: "/",
            ]
            if url.scheme == "https" { properties[.secure] = "TRUE" }
            return HTTPCookie(properties: properties)
        }
}
