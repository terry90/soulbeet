import Foundation

/// The QR code on the Soulbeet website: `soulbeet://pair?v=1&s=<server>&t=<token>`.
/// Same rules as `lib/shared/src/handoff.rs`, which the core does not offer to Swift.
struct PairingLink: Equatable {
    let server: ServerAddress
    let token: String

    init?(_ text: String) {
        let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        let start = "soulbeet://pair?"
        guard text.hasPrefix(start) else { return nil }
        var values: [Substring: String] = [:]
        for pair in text.dropFirst(start.count).split(separator: "&") {
            let parts = pair.split(separator: "=", maxSplits: 1, omittingEmptySubsequences: false)
            guard parts.count == 2, let value = String(parts[1]).removingPercentEncoding else { return nil }
            values[parts[0]] = value
        }
        guard values["v"] == "1",
            let address = values["s"], address.hasPrefix("http://") || address.hasPrefix("https://"),
            let server = try? ServerAddress(typed: address),
            let token = values["t"], token.wholeMatch(of: /[A-Za-z0-9_-]{32,128}/) != nil
        else { return nil }
        self.server = server
        self.token = token
    }
}

/// The typed form of a pairing code as `XXXX-XXXX`, or nil when it cannot be one.
func pairingCode(from typed: String) -> String? {
    let lookalikes: [Character: Character] = ["O": "0", "I": "1", "L": "1"]
    let code = typed.uppercased().filter { !$0.isWhitespace && $0 != "-" }.map { lookalikes[$0] ?? $0 }
    guard code.count == 8, code.allSatisfy("0123456789ABCDEFGHJKMNPQRSTVWXYZ".contains) else { return nil }
    return "\(String(code[..<4]))-\(String(code[4...]))"
}
