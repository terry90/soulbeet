import Foundation
import Security

struct SavedSession: Codable, Equatable {
    var account: Account
    var token: String
    var renewedAt: Date
    /// Signing out has begun. The next start finishes it if the app is closed before the end.
    var isLeaving: Bool
}

/// Keeps the session in the Keychain, readable while the phone is locked.
struct SessionStore {
    var service = "dev.rizwanahsan99.soulbeet"
    /// Exists once this install has started. It goes with the app, which the Keychain entry does not.
    var mark = URL.applicationSupportDirectory.appending(path: "installed", directoryHint: .notDirectory)

    private var query: [CFString: Any] {
        [kSecClass: kSecClassGenericPassword, kSecAttrService: service, kSecAttrAccount: "session"]
    }

    /// Throws when the Keychain cannot be read, for example before the first unlock. That is not "signed out".
    func load() throws -> SavedSession? {
        var request = query
        request[kSecReturnData] = true
        var found: CFTypeRef?
        let status = SecItemCopyMatching(request as CFDictionary, &found)
        if status != errSecItemNotFound { try check(status) }

        guard FileManager.default.fileExists(atPath: mark.path) else {
            try clear()
            try FileManager.default.createDirectory(
                at: mark.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data().write(to: mark)
            return nil
        }
        return try (found as? Data).map { try JSONDecoder().decode(SavedSession.self, from: $0) }
    }

    func save(_ session: SavedSession) throws {
        let values: [CFString: Any] = [
            kSecValueData: try JSONEncoder().encode(session),
            kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        // Replaced in place, so there is no moment without a session.
        let status = SecItemUpdate(query as CFDictionary, values as CFDictionary)
        guard status == errSecItemNotFound else { return try check(status) }
        try check(SecItemAdd(query.merging(values) { $1 } as CFDictionary, nil))
    }

    func clear() throws {
        let status = SecItemDelete(query as CFDictionary)
        if status != errSecItemNotFound { try check(status) }
    }

    private func check(_ status: OSStatus) throws {
        guard status == errSecSuccess else { throw NSError(domain: "Keychain", code: Int(status)) }
    }
}
