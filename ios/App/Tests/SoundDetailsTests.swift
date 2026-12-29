import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

/// A FLAC file up to the end of its STREAMINFO block.
private func header(bits: Int, rate: Int) -> Data {
    var file = Data("fLaC".utf8) + Data([0x80, 0, 0, 34]) + Data(count: 10)
    // 20 bits for the rate, 3 for the channels, 5 for the depth and 36 for the length.
    let packed = UInt64(rate) << 44 | UInt64(1) << 41 | UInt64(bits - 1) << 36 | 9_000_000
    withUnsafeBytes(of: packed.bigEndian) { file += Data($0) }
    return file + Data(count: 16)
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct SoundDetailsTests {
    private let flac = FfiTrack.fake("big", suffix: "flac", bitRate: 912, isLossless: true)

    private nonisolated static func answer(_ fields: String) -> StubServer.Reply {
        .init(body: #"{"subsonic-response":{"status":"ok","version":"1.16.1","song":{"id":"big","suffix":"flac"\#(fields)}}}"#)
    }

    private func stream(_ server: StubServer, format: String = "flac") -> FfiPlaybackSource {
        .streamUrl(
            url: "\(server.url)/navidrome/rest/stream?u=alice&t=key&s=salt&v=1.16.1&c=app&f=json&id=big&format=raw&maxBitRate=9",
            format: format, bitRate: 912, headers: [FfiHttpHeader(name: "Cookie", value: "auth_token=abc")])
    }

    private func finder(file: @escaping (String) -> URL? = { _ in nil }) -> SoundDetailsFinder {
        SoundDetailsFinder(configuration: StubServer.configuration, file: file)
    }

    @Test(arguments: [(24, 96000), (16, 44100), (24, 192_000), (16, 48000)])
    func readsTheHeaderOfAFile(bits: Int, rate: Int) {
        #expect(soundDetails(header: header(bits: bits, rate: rate)) == SoundDetails(bits: bits, rate: rate))
        // A slice does not begin at 0.
        #expect(soundDetails(header: (Data([0]) + header(bits: bits, rate: rate)).dropFirst()) == SoundDetails(bits: bits, rate: rate))
    }

    @Test func otherFilesHaveNoDetails() {
        #expect(soundDetails(header: Data("ID3".utf8) + Data(count: 60)) == nil)
        #expect(soundDetails(header: header(bits: 16, rate: 44100).prefix(20)) == nil)
        #expect(soundDetails(header: Data()) == nil)
    }

    @Test func asksTheMusicServerOnce() async throws {
        let server = StubServer(Self.answer(#","bitDepth":24,"samplingRate":96000"#))
        let finder = finder()
        #expect(finder.details(of: flac) == nil)
        await finder.find(flac, stream(server))
        #expect(finder.details(of: flac) == SoundDetails(bits: 24, rate: 96000))
        let request = try #require(server.requests.first)
        #expect(request.url.path() == "/navidrome/rest/getSong" && request.headers["Cookie"] == "auth_token=abc")
        let items = try #require(URLComponents(url: request.url, resolvingAgainstBaseURL: false)?.queryItems)
        #expect(items.map { "\($0.name)=\($0.value ?? "")" } == ["u=alice", "t=key", "s=salt", "v=1.16.1", "c=app", "f=json", "id=big"])
        await finder.find(flac, stream(server))
        #expect(server.requests.count == 1)
    }

    /// A better file can take the place of an old one, under the same name.
    @Test func anotherFileIsAskedForAgain() async {
        let server = StubServer(Self.answer(#","bitDepth":16,"samplingRate":44100"#))
        let finder = finder()
        await finder.find(flac, stream(server))
        var better = flac
        better.sizeBytes = 90_000_000
        #expect(finder.details(of: better) == nil)
        await finder.find(better, stream(server))
        #expect(server.requests.count == 2 && finder.details(of: better) != nil)
    }

    @Test(arguments: [StubServer.Reply(status: 500), .init(body: "<html></html>"), answer(""), answer(#","bitDepth":0,"samplingRate":44100"#)])
    func aFailureLeavesTheTypeAlone(reply: StubServer.Reply) async {
        let server = StubServer(reply)
        let finder = finder()
        await finder.find(flac, stream(server))
        #expect(finder.details(of: flac) == nil)
        await finder.find(flac, stream(server))
        #expect(server.requests.count == 2)
    }

    @Test func aConvertedOrLossySongAsksNothing() async {
        let server = StubServer(Self.answer(#","bitDepth":16,"samplingRate":44100"#))
        let finder = finder()
        await finder.find(flac, stream(server, format: "mp3"))
        await finder.find(.fake("a"), stream(server, format: "mp3"))
        #expect(server.requests.isEmpty)
    }

    @Test func readsADownloadedFile() async throws {
        let file = URL.temporaryDirectory.appending(path: "SoundDetails-\(UUID().uuidString).flac")
        try (header(bits: 24, rate: 48000) + Data(count: 5000)).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        let finder = finder { $0 == "song" ? file : nil }
        await finder.find(flac, .localFile(path: "gone", format: "flac", bitRate: 912))
        #expect(finder.details(of: flac) == nil)
        await finder.find(flac, .localFile(path: "song", format: "flac", bitRate: 912))
        #expect(finder.details(of: flac) == SoundDetails(bits: 24, rate: 48000))
    }

    @Test func signingOutForgetsThem() async {
        let server = StubServer(Self.answer(#","bitDepth":16,"samplingRate":44100"#))
        let finder = finder()
        let search = Task { await finder.find(flac, stream(server)) }
        finder.close()
        await search.value
        await finder.find(flac, stream(server))
        finder.close()
        #expect(finder.details(of: flac) == nil)
    }
}
