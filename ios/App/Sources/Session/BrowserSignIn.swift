import AuthenticationServices
import CryptoKit
import Foundation
import SwiftUI

/// One sign-in through the browser. The verifier never leaves the app before the last step,
/// so another app that catches the returned code cannot use it.
struct BrowserFlow {
    let verifier = randomText(bytes: 32)
    let state = randomText(bytes: 24)

    static func challenge(for verifier: String) -> String {
        urlSafe(Data(SHA256.hash(data: Data(verifier.utf8))))
    }

    func loginURL(server: URL) -> URL {
        server.appending(path: "api/auth/oidc/login").appending(queryItems: [
            // The server accepts exactly this address.
            URLQueryItem(name: "native_redirect", value: "soulbeet://auth/callback"),
            URLQueryItem(name: "code_challenge", value: Self.challenge(for: verifier)),
            URLQueryItem(name: "client_state", value: state),
        ])
    }

    /// The one-time code, if the browser came back from this sign-in.
    func code(from callback: URL) throws -> String {
        let items = URLComponents(url: callback, resolvingAgainstBaseURL: false)?.queryItems ?? []
        func value(_ name: String) -> String? { items.first { $0.name == name }?.value }
        guard callback.host() == "auth", callback.path() == "/callback", value("state") == state else {
            throw SignInError.browser("expired")
        }
        if let error = value("error") { throw SignInError.browser(error) }
        guard let code = value("code"), !code.isEmpty else { throw SignInError.browser("expired") }
        return code
    }
}

/// Signs in through the browser, or gives nil when the user closes it.
/// - Parameter open: shows the address and returns the one the browser came back with.
@MainActor
func signInWithBrowser(_ client: SignInClient, open: (URL) async throws -> URL) async throws -> SignedIn? {
    let flow = BrowserFlow()
    let callback: URL
    do {
        callback = try await open(flow.loginURL(server: client.server))
    } catch ASWebAuthenticationSessionError.canceledLogin {
        return nil
    }
    return try await client.exchange(code: try flow.code(from: callback), verifier: flow.verifier)
}

extension WebAuthenticationSession {
    /// Shares its cookies with Safari, so an existing sign-in at the provider is used again.
    @MainActor
    func open(_ url: URL) async throws -> URL {
        try await authenticate(using: url, callback: .customScheme("soulbeet"), additionalHeaderFields: [:])
    }
}

private func randomText(bytes count: Int) -> String {
    var bytes = [UInt8](repeating: 0, count: count)
    let status = SecRandomCopyBytes(kSecRandomDefault, count, &bytes)
    precondition(status == errSecSuccess, "No random numbers")
    return urlSafe(Data(bytes))
}

private func urlSafe(_ data: Data) -> String {
    data.base64EncodedString()
        .replacing("+", with: "-").replacing("/", with: "_").replacing("=", with: "")
}
