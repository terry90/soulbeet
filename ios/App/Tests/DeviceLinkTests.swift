import CoreImage
import Foundation
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class DeviceLinkTests {
    static let create = "/api/auth/pairing/create", status = "/api/auth/pairing/status", revoke = "/api/auth/pairing/revoke"
    private let bench: ServerBench
    private var link: DeviceLink!
    private var now = ContinuousClock.now

    static func code(_ id: String = "p1", server: String = "https://music.example.com", lasts: Int = 90, isOpen: Bool = false) -> String {
        #"{"pairing_id":"\#(id)","server_url":"\#(server)","qr_uri":"soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=made-up-for-pictures-0123456789abcdef","qr_svg":"<svg/>","manual_code":"K7P4-M9X2","expires_at":1,"ttl_secs":\#(lasts),"is_cleartext_public_http":\#(isOpen)}"#
    }

    init() async throws {
        bench = try await ServerBench()
        weak var owner: DeviceLinkTests?
        link = DeviceLink(
            reader: bench.reader, writer: ServerWriter(session: bench.session, connection: bench.connection), now: { owner?.now ?? .now },
            tick: .milliseconds(5))
        owner = self
        bench.replies[Self.create] = Self.code()
        bench.replies[Self.status] = #"{"state":"pending"}"#
        bench.replies[Self.revoke] = "null"
    }

    isolated deinit { link.close() }

    private func asked(_ path: String) -> [StubServer.Request] { bench.server.requests.filter { $0.url.path() == path } }
    private var revoked: [String] { asked(Self.revoke).compactMap { $0.json["pairing_id"] as? String } }

    private func eventually(_ condition: () -> Bool) async throws {
        for _ in 0..<400 where !condition() { try await Task.sleep(for: .milliseconds(5)) }
        #expect(condition(), "\(String(describing: link.phase)) \(bench.server.requests.map(\.url))")
    }

    private func opened() async throws {
        link.open()
        try await eventually { link.code != nil }
    }

    @Test func showsACodeAndCountsDown() async throws {
        try await opened()
        #expect(link.code?.typed == "K7P4-M9X2" && link.code?.server == "https://music.example.com" && link.lasts == 90)
        // The server counts whole seconds, so the code can end almost one sooner.
        #expect(link.secondsLeft == 89)
        now += .seconds(60)
        try await eventually { link.secondsLeft == 29 }
        #expect(asked(Self.create).count == 1)
    }

    /// Opening the page again in the meantime must not make another one.
    @Test func opensOnce() async throws {
        try await opened()
        link.open()
        try await Task.sleep(for: .milliseconds(30))
        #expect(asked(Self.create).count == 1 && revoked == [])
    }

    @Test(arguments: [("\"Living room TV\"", "Living room TV" as String?), ("null", nil)])
    func tellsWhenADeviceIsLinked(name: String, device: String?) async throws {
        try await opened()
        bench.replies[Self.status] = #"{"state":"redeemed","redeemed_device_name":\#(name)}"#
        now += .seconds(2)
        try await eventually { link.phase == .linked(device) }
        #expect(asked(Self.status).last?.url.query() == "id=p1")
        link.close()
        try await Task.sleep(for: .milliseconds(30))
        #expect(revoked == [])
    }

    /// The server may still accept it a moment longer, and nobody sees it any more.
    @Test func anExpiredCodeIsRevoked() async throws {
        try await opened()
        now += .seconds(90)
        try await eventually { link.phase == .expired && revoked == ["p1"] }
        #expect(link.code == nil && link.secondsLeft == 0)
    }

    @Test func aDeviceCanBeLinkedInTheLastMoment() async throws {
        try await opened()
        bench.replies[Self.status] = #"{"state":"redeemed"}"#
        now += .seconds(90)
        try await eventually { link.phase == .linked(nil) }
        #expect(revoked == [])
    }

    /// Made on another device, a new code ends this one.
    @Test(arguments: [200, 404])
    func aCodeCanEndElsewhere(status: Int) async throws {
        try await opened()
        bench.replies.set(Self.status, .init(status: status, body: #"{"state":"revoked"}"#))
        now += .seconds(2)
        try await eventually { link.phase == .cancelled }
    }

    @Test func believesTheServerWhenItEndsSooner() async throws {
        try await opened()
        bench.replies[Self.status] = #"{"state":"pending","expires_in_secs":10}"#
        now += .seconds(2)
        try await eventually { link.secondsLeft == 9 }
    }

    @Test func closingThePageEndsTheCode() async throws {
        try await opened()
        link.close()
        try await eventually { revoked == ["p1"] }
        #expect(link.code == nil)
    }

    @Test func aCodeThatComesTooLateEndsToo() async throws {
        link.open()
        try await eventually { !asked(Self.create).isEmpty }
        link.close()
        try await eventually { revoked == ["p1"] }
        #expect(link.code == nil)
    }

    @Test func aNewCodeEndsTheOldOne() async throws {
        try await opened()
        bench.replies[Self.create] = Self.code("p2")
        link.again()
        // Two taps are one wish.
        link.again()
        try await eventually { link.code?.id == "p2" && revoked == ["p1"] }
        #expect(asked(Self.create).count == 2)
        now += .seconds(1)
        link.again()
        try await eventually { revoked == ["p1", "p2"] }
    }

    @Test func saysHowLongToWait() async throws {
        bench.replies.set(Self.create, .init(status: 429, body: #"{"data":{"ServerError":{"details":{"reason":"wait","seconds":30}}}}"#))
        link.open()
        try await eventually { link.phase == .failed(.tooMany) && link.secondsLeft == 30 }
        now += .seconds(30)
        try await eventually { link.secondsLeft == 0 }
        #expect(link.phase == .failed(.tooMany))
    }

    @Test func explainsWhyThereIsNoCode() async throws {
        bench.replies.set(Self.create, .init(status: 403))
        link.open()
        try await eventually { link.phase == .failed(.choosePassword) }
        bench.replies.set(Self.create, .init(body: "<html></html>"))
        link.again()
        try await eventually { link.phase == .failed(.other(plainText(SignInError.notOffered))) }
        bench.connection.settings.isOfflineOnly = true
        now += .seconds(1)
        link.again()
        try await eventually { link.phase == .failed(.other(SettingsWord.accountOffline.text)) }
    }

    /// One lost answer or two are not worth a word.
    @Test func saysWhenTheCodeCannotBeChecked() async throws {
        try await opened()
        bench.replies.set(Self.status, .init(status: 500))
        for count in 1...3 {
            #expect(!link.isUnchecked)
            now += .seconds(2)
            try await eventually { asked(Self.status).count == count && !link.isAsking }
        }
        #expect(link.isUnchecked && link.code != nil)
        bench.replies[Self.status] = #"{"state":"pending"}"#
        link.checkAgain()
        try await eventually { !link.isUnchecked }
        #expect(asked(Self.status).count == 4)
    }

    @Test(arguments: [
        ("http://localhost:9765", true), ("http://127.0.0.1", true), ("http://[::1]:9765", true), ("https://music.example.com", false), ("http://10.0.0.5", false),
    ])
    func knowsAddressesOfTheServerItself(address: String, isOnlyThere: Bool) { #expect(isOnlyOnTheServer(address) == isOnlyThere) }

    /// A camera must find in the picture what the server wrote.
    @Test func theSquaresHoldTheLink() throws {
        let uri = "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=made-up-0123456789abcdef0123456789"
        let squares = CIImage(cgImage: try #require(qrSquares(uri)))
        let large = squares.transformed(by: .init(scaleX: 8, y: 8)).composited(over: CIImage(color: .white).cropped(to: CGRect(x: -80, y: -80, width: 900, height: 900)))
        let reader = try #require(CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh]))
        #expect(reader.features(in: large).compactMap { ($0 as? CIQRCodeFeature)?.messageString } == [uri])
    }
}
