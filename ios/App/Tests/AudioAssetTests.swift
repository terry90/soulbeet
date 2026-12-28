import AVFoundation
import SoulbeetCore
import Testing

@testable import Soulbeet

struct AudioAssetTests {
    private let storage = DownloadStorage(folder: URL.temporaryDirectory.appending(path: "none"), songs: URL.temporaryDirectory.appending(path: "songs"))

    @Test func turnsTheCookieHeaderIntoACookie() throws {
        let url = try #require(URL(string: "https://example.com/music/api/navidrome-proxy/rest/stream?id=1"))
        let cookie = try #require(cookies(from: [.init(name: "Cookie", value: "auth_token=a.b=c")], for: url).first)
        #expect(cookie.name == "auth_token" && cookie.value == "a.b=c")
        #expect(cookie.domain == "example.com" && cookie.path == "/" && cookie.isSecure)
    }

    @Test func readsSeveralCookiesFromAnyHeaderCase() throws {
        let url = try #require(URL(string: "http://192.168.1.5:9765/x"))
        let found = cookies(from: [.init(name: "cookie", value: "a=1; b=2")], for: url)
        #expect(found.map(\.name) == ["a", "b"])
        #expect(found.allSatisfy { !$0.isSecure })
    }

    @Test func directStreamsNeedNoCookie() throws {
        let url = try #require(URL(string: "https://example.com/rest/stream"))
        #expect(cookies(from: [], for: url).isEmpty)
        #expect(cookies(from: [.init(name: "Accept", value: "a=b")], for: url).isEmpty)
    }

    @Test(arguments: ["mp3", "m4a", "aac", "flac", "WAV", "aiff"])
    func playsNativeTypes(suffix: String) { #expect(playsDirectly(suffix: suffix)) }

    @Test(arguments: ["opus", "ogg", "wma", nil])
    func convertsOtherTypes(suffix: String?) { #expect(!playsDirectly(suffix: suffix)) }

    @Test func missingDownloadThrows() {
        #expect(throws: PlaybackError.self) {
            try makeAsset(.localFile(path: "content://other/a.mp3", format: "mp3", bitRate: nil), storage: storage)
        }
    }

    /// A quiet start and a loud end, without a seek table: a guessed position lands far too early,
    /// while the player still shows the time that was asked for.
    @MainActor @Test func skipsToTheRightPlaceInFLAC() async throws {
        let root = FileManager.default.temporaryDirectory.appending(path: "AudioAssetTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let address = root.appending(path: "sample.flac").path
        let sample = URL(filePath: address)
        try writeFLAC(to: sample, quiet: 60, loud: 60)
        let storage = DownloadStorage(folder: root.appending(path: "Audio"), songs: root)

        let item = AVPlayerItem(
            asset: try makeAsset(.localFile(path: address, format: "flac", bitRate: nil), storage: storage))
        let player = AVPlayer(playerItem: item)
        player.isMuted = true
        player.play()
        while item.currentTime().seconds < 0.2 { try await Task.sleep(for: .milliseconds(20)) }
        await player.seek(to: CMTime(seconds: 117, preferredTimescale: 600))
        let start = ContinuousClock.now
        while player.timeControlStatus != .paused, ContinuousClock.now - start < .seconds(10) {
            try await Task.sleep(for: .milliseconds(20))
        }
        let took = ContinuousClock.now - start
        #expect(took > .seconds(2) && took < .seconds(5), "The end came after \(took), not 3 seconds.")
    }

    private func writeFLAC(to url: URL, quiet: Int, loud: Int) throws {
        let rate = 44_100
        let file = try AVAudioFile(
            forWriting: url,
            settings: [AVFormatIDKey: kAudioFormatFLAC, AVSampleRateKey: rate, AVNumberOfChannelsKey: 1])
        let buffer = try #require(
            AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(rate)))
        buffer.frameLength = AVAudioFrameCount(rate)
        let samples = try #require(buffer.floatChannelData?[0])
        for second in 0..<(quiet + loud) {
            for i in 0..<rate { samples[i] = second < quiet ? 0 : Float.random(in: -0.5...0.5) }
            try file.write(from: buffer)
        }
    }

    @Test func streamsKeepTheirAddress() throws {
        let address = "https://example.com/rest/stream?id=1&format=mp3"
        let asset = try makeAsset(.streamUrl(url: address, format: "mp3", bitRate: 320, headers: []), storage: storage)
        #expect(asset.url.absoluteString == address)
    }
}
