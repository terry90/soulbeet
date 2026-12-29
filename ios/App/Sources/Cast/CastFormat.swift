import Foundation
import SoulbeetCore

/// What a Cast speaker plays as it is. An m4a file with ALAC is not among it.
func castFormat(for song: FfiTrack) -> (profile: FfiAudioQualityProfile, contentType: String) {
    let type: String? =
        switch song.suffix?.lowercased() {
        case "mp3": "audio/mpeg"
        case "flac": "audio/flac"
        case "wav": "audio/wav"
        case "m4a", "aac": song.isLossless ? nil : "audio/mp4"
        default: nil
        }
    if let type { return (.losslessFlac, type) }
    return (.customTranscode(format: "mp3", maxBitRate: 320), "audio/mpeg")
}

/// The cover from the same server, with the same key as the song. A speaker with a screen shows it.
func castCover(from stream: URL, id: String?) -> URL? {
    guard let id, var parts = URLComponents(url: stream, resolvingAgainstBaseURL: false),
        parts.path.hasSuffix("/stream")
    else { return nil }
    parts.path = parts.path.dropLast("stream".count) + "getCoverArt"
    let kept = (parts.queryItems ?? []).filter { !["id", "format", "maxBitRate"].contains($0.name) }
    parts.queryItems = kept + [URLQueryItem(name: "id", value: id), URLQueryItem(name: "size", value: "600")]
    return parts.url
}

/// Some servers know the listener only by a cookie, which no speaker has.
func canLeaveTheIPhone(_ stream: URL) -> Bool {
    let items = URLComponents(url: stream, resolvingAgainstBaseURL: false)?.queryItems ?? []
    return items.contains { ["t", "p", "apiKey"].contains($0.name) && $0.value?.isEmpty == false }
}

/// A converted song is always MP3, whatever its file is.
func castContentType(_ song: FfiTrack, stream: URL) -> String {
    let format = URLComponents(url: stream, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "format" }?.value
    return format == "mp3" ? "audio/mpeg" : castFormat(for: song).contentType
}
