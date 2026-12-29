import Foundation
import Testing

@testable import Soulbeet

struct PairingTests {
    private static let token = String(repeating: "aB3-_", count: 8) + "xyz"
    private static let server = "https%3A%2F%2Fmusic.example.com%2F"

    @Test func readsAPairingLink() throws {
        let link = try #require(PairingLink(" soulbeet://pair?v=1&s=\(Self.server)&t=\(Self.token)\n"))
        #expect(link.server.url.absoluteString == "https://music.example.com")
        #expect(link.token == Self.token)
    }

    @Test(arguments: [
        "",
        "https://music.example.com",
        "soulbeet://auth/callback?code=1",
        "soulbeet://pair?v=2&s=\(server)&t=\(token)",
        "soulbeet://pair?s=\(server)&t=\(token)",
        "soulbeet://pair?v=1&s=javascript%3Aalert(1)&t=\(token)",
        "soulbeet://pair?v=1&s=music.example.com&t=\(token)",
        "soulbeet://pair?v=1&s=\(server)&t=short",
        "soulbeet://pair?v=1&s=\(server)&t=\(token)%20",
        "soulbeet://pair?v=1&s=\(server)",
        "soulbeet://pair?v=1&t=\(token)",
    ])
    func refusesOtherCodes(text: String) {
        #expect(PairingLink(text) == nil)
    }

    @Test(arguments: [
        ("k7p4-m9x2", "K7P4-M9X2"),
        ("  k7p4  m9x2 ", "K7P4-M9X2"),
        ("oIl0-1234", "0110-1234"),
    ])
    func cleansTypedPairingCodes(typed: String, expected: String) {
        #expect(pairingCode(from: typed) == expected)
    }

    @Test(arguments: ["", "K7P4-M9X", "K7P4-M9X22", "K7P4-U9X2", "K7P4!M9X", "K7P4-M9Xé"])
    func refusesIncompletePairingCodes(typed: String) {
        #expect(pairingCode(from: typed) == nil)
    }
}
