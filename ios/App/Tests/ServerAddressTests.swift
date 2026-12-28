import Foundation
import Testing

@testable import Soulbeet

struct ServerAddressTests {
    @Test(arguments: [
        (" music.example.com/ ", "https://music.example.com"),
        ("https://example.com/music/", "https://example.com/music"),
        ("https://example.com/music?a=1#b", "https://example.com/music"),
        ("HTTP://192.168.1.5:9765", "http://192.168.1.5:9765"),
        // The same server, so the same account keeps its library.
        ("Music.Example.com/Music", "https://music.example.com/Music"),
        ("http://[FD00::5]:9765", "http://[fd00::5]:9765"),
    ])
    func cleansTypedAddresses(typed: String, expected: String) throws {
        #expect(try ServerAddress(typed: typed).url.absoluteString == expected)
    }

    @Test(arguments: ["", "https://", "ftp://example.com", "http://nas:secret@music.example.com"])
    func refusesUnusableAddresses(typed: String) {
        #expect(throws: SignInError.badAddress) { try ServerAddress(typed: typed) }
    }

    /// Soulbeet's own list, so the app warns for the same addresses as the website and Android.
    @Test func warnsOnlyForPublicAddressesWithoutEncryption() throws {
        let list = URL(filePath: #filePath).deletingLastPathComponent()
            .appending(path: "../../vendor/soulbeet/lib/shared/tests/server_addresses.json")
        let groups = try JSONDecoder().decode([String: [String]].self, from: Data(contentsOf: list))
        for (group, exposed) in [("protected", false), ("this_computer", false), ("open", true)] {
            let addresses = try #require(groups[group]).compactMap { try? ServerAddress(typed: $0) }
            #expect(addresses.count > 5)
            for address in addresses {
                #expect(address.isExposed == exposed, "\(address.url)")
            }
        }
    }
}
