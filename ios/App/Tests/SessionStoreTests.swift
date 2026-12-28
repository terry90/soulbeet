import Foundation
import Security
import Testing

@testable import Soulbeet

struct SessionStoreTests {
    private let service = "SessionStoreTests-\(UUID().uuidString)"
    private let mark = URL.temporaryDirectory.appending(path: "\(UUID().uuidString)/installed")
    private var store: SessionStore { SessionStore(service: service, mark: mark) }

    private func session(_ token: String) -> SavedSession {
        SavedSession(
            account: Account(server: URL(string: "https://example.com/music")!, userID: "u1", username: "alice"),
            token: token, renewedAt: Date(timeIntervalSince1970: 1000), isLeaving: false)
    }

    @Test func remembersTheSession() throws {
        defer { try? store.clear() }
        #expect(try store.load() == nil)
        for token in ["first", "second"] {
            try store.save(session(token))
            #expect(try store.load() == session(token))
        }
        try store.clear()
        #expect(try store.load() == nil)
    }

    /// iOS keeps the Keychain entry when the app is deleted.
    @Test func forgetsTheSessionOfADeletedApp() throws {
        defer { try? store.clear() }
        _ = try store.load()
        try store.save(session("old"))
        let reinstalled = SessionStore(service: service, mark: mark.appendingPathExtension("new"))
        #expect(try reinstalled.load() == nil)
        #expect(try store.load() == nil)
        try reinstalled.save(session("new"))
        #expect(try reinstalled.load() == session("new"))
    }

    @Test func reportsWhatItCannotRead() throws {
        defer { try? store.clear() }
        #expect(try store.load() == nil)
        let entry: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: "session",
        ]
        let odd = entry.merging([kSecValueData: Data("odd".utf8)]) { $1 }
        #expect(SecItemAdd(odd as CFDictionary, nil) == errSecSuccess)
        #expect(throws: (any Error).self) { try store.load() }
        #expect(SecItemCopyMatching(entry as CFDictionary, nil) == errSecSuccess)
    }
}
