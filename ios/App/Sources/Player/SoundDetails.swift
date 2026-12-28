import Foundation
import Observation
import SoulbeetCore

/// From the start of a FLAC file.
func soundDetails(header: Data) -> SoundDetails? {
    let bytes = [UInt8](header.prefix(26))
    // The first block is always STREAMINFO, which has type 0.
    guard bytes.count == 26, bytes.starts(with: Array("fLaC".utf8)), bytes[4] & 0x7F == 0 else { return nil }
    // 20 bits for the rate, 3 for the channels and 5 for the depth.
    let rate = Int(bytes[18]) << 12 | Int(bytes[19]) << 4 | Int(bytes[20]) >> 4
    let bits = (Int(bytes[20] & 1) << 4 | Int(bytes[21]) >> 4) + 1
    return rate > 0 ? SoundDetails(bits: bits, rate: rate) : nil
}

/// Where the music server tells about a song that comes from `stream`: same server, same key.
func songAddress(from stream: URL) -> URL? {
    guard var parts = URLComponents(url: stream, resolvingAgainstBaseURL: false), parts.path.hasSuffix("/stream") else { return nil }
    parts.path = parts.path.dropLast("stream".count) + "getSong"
    parts.queryItems = parts.queryItems?.filter { !["format", "maxBitRate"].contains($0.name) }
    return parts.url
}

/// The library on this phone does not have the bit depth and the sample rate of a song. The music server does,
/// and so does the file. What cannot be found is just not shown.
@MainActor
@Observable
final class SoundDetailsFinder {
    private var found: [String: SoundDetails] = [:]
    /// Another account: answers from before no longer count.
    @ObservationIgnored private var account = 0
    private let configuration: URLSessionConfiguration
    private let file: (String) -> URL?

    init(configuration: URLSessionConfiguration = .ephemeral, file: @escaping (String) -> URL?) {
        self.configuration = configuration
        self.file = file
    }

    private func key(_ song: FfiTrack) -> String { "\(song.id) \(song.sizeBytes ?? 0)" }

    func details(of song: FfiTrack) -> SoundDetails? { found[key(song)] }

    func find(_ song: FfiTrack, _ source: FfiPlaybackSource) async {
        guard details(of: song) == nil, SoundQuality(of: song, from: source)?.isLossless == true else { return }
        let account = account
        let details =
            switch source {
            case .localFile(let path, _, _): file(path).flatMap(read)
            case .streamUrl(let address, _, _, let headers): await ask(address, headers)
            }
        if let details, account == self.account { found[key(song)] = details }
    }

    private func read(_ file: URL) -> SoundDetails? {
        guard let handle = try? FileHandle(forReadingFrom: file) else { return nil }
        defer { try? handle.close() }
        return (try? handle.read(upToCount: 26)).flatMap(soundDetails)
    }

    private func ask(_ stream: String, _ headers: [FfiHttpHeader]) async -> SoundDetails? {
        struct Answer: Decodable {
            struct Response: Decodable { let song: Song? }
            struct Song: Decodable { let bitDepth, samplingRate: Int? }
            let response: Response
            enum CodingKeys: String, CodingKey { case response = "subsonic-response" }
        }
        guard let address = URL(string: stream).flatMap(songAddress) else { return nil }
        var request = URLRequest(url: address, timeoutInterval: 15)
        for header in headers { request.setValue(header.value, forHTTPHeaderField: header.name) }
        let session = URLSession(configuration: configuration)
        defer { session.finishTasksAndInvalidate() }
        guard let (body, _) = try? await session.data(for: request),
            let song = try? JSONDecoder().decode(Answer.self, from: body).response.song,
            let bits = song.bitDepth, let rate = song.samplingRate, bits > 0, rate > 0
        else { return nil }
        return SoundDetails(bits: bits, rate: rate)
    }

    /// Call when the account changes.
    func close() {
        account += 1
        found = [:]
    }
}
