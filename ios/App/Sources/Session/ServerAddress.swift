import Foundation
import SoulbeetCore

struct ServerAddress: Equatable {
    let url: URL

    /// Whether a password sent there can be read on the way: plain HTTP to a public address.
    var isExposed: Bool { isPublicHttpAddress(address: url.absoluteString) }

    init(typed: String) throws {
        var address = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        if !address.contains("://") { address = "https://" + address }
        guard var parts = URLComponents(string: address),
            let scheme = parts.scheme?.lowercased(), ["http", "https"].contains(scheme),
            let host = parts.host, !host.isEmpty, parts.user == nil
        else { throw SignInError.badAddress }
        parts.scheme = scheme
        parts.encodedHost = parts.encodedHost?.lowercased()
        parts.query = nil
        parts.fragment = nil
        while parts.path.hasSuffix("/") { parts.path.removeLast() }
        guard let url = parts.url else { throw SignInError.badAddress }
        self.url = url
    }
}
