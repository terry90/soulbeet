import AuthenticationServices
import Foundation
import Testing

@testable import Soulbeet

@Suite(.timeLimit(.minutes(1)))
struct BrowserSignInTests {
    private func query(_ url: URL) -> [String: String] {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        return Dictionary(items.map { ($0.name, $0.value ?? "") }) { first, _ in first }
    }

    private func callback(_ query: String) -> URL { URL(string: "soulbeet://auth/callback?\(query)")! }

    /// The example of RFC 7636.
    @Test func makesTheChallenge() {
        #expect(
            BrowserFlow.challenge(for: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk")
                == "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")
    }

    @Test func opensTheServersSignIn() {
        let flow = BrowserFlow()
        let url = flow.loginURL(server: URL(string: "https://example.com/music")!)
        #expect(url.absoluteString.hasPrefix("https://example.com/music/api/auth/oidc/login?"))
        #expect(
            query(url) == [
                "native_redirect": "soulbeet://auth/callback",
                "code_challenge": BrowserFlow.challenge(for: flow.verifier),
                "client_state": flow.state,
            ])
    }

    /// The server refuses other lengths and characters.
    @Test func makesNewSecretsEveryTime() {
        let flows = (0..<50).map { _ in BrowserFlow() }
        #expect(Set(flows.map(\.verifier)).count == 50 && Set(flows.map(\.state)).count == 50)
        for flow in flows {
            #expect(flow.verifier.wholeMatch(of: /[A-Za-z0-9_-]{43}/) != nil)
            #expect(flow.state.wholeMatch(of: /[A-Za-z0-9_-]{32}/) != nil)
        }
    }

    @Test func takesTheCodeOfItsOwnSignIn() throws {
        let flow = BrowserFlow()
        #expect(try flow.code(from: callback("code=abc&state=\(flow.state)")) == "abc")
    }

    @Test func refusesOtherAnswers() {
        let flow = BrowserFlow()
        for url in [
            callback("code=abc&state=\(BrowserFlow().state)"),
            callback("code=abc"),
            callback("code=abc&state="),
            callback("state=\(flow.state)"),
            callback("code=&state=\(flow.state)"),
            callback("error=denied&state=other"),
            URL(string: "soulbeet://pair?code=abc&state=\(flow.state)")!,
        ] {
            #expect(throws: SignInError.browser("expired"), "\(url)") { try flow.code(from: url) }
        }
    }

    @Test(arguments: ["not_registered", "denied", "disabled", "password_change_required", "failed"])
    func passesOnTheServersReason(code: String) {
        let flow = BrowserFlow()
        #expect(throws: SignInError.browser(code)) {
            try flow.code(from: callback("error=\(code)&state=\(flow.state)"))
        }
    }

    // MARK: The whole way

    private func client(_ server: StubServer) -> SignInClient {
        SignInClient(server: server.url, configuration: StubServer.configuration)
    }

    @Test func signsInThroughTheBrowser() async throws {
        let server = StubServer(.init(body: #"{"auth_token":"abc","user_id":"u1","username":"alice"}"#))
        var opened: URL?
        let signedIn = try await signInWithBrowser(client(server)) { url in
            opened = url
            return callback("code=one-time&state=\(query(url)["client_state"]!)")
        }
        #expect(
            signedIn
                == SignedIn(account: Account(server: server.url, userID: "u1", username: "alice"), token: "abc"))
        let request = try #require(server.requests.first)
        #expect(request.json["code"] as? String == "one-time")
        // The verifier has to be the one behind the challenge the browser got.
        let verifier = try #require(request.json["code_verifier"] as? String)
        #expect(try BrowserFlow.challenge(for: verifier) == query(#require(opened))["code_challenge"])
    }

    @Test func closingTheBrowserIsNoError() async throws {
        let server = StubServer(.init())
        let signedIn = try await signInWithBrowser(client(server)) { _ in
            throw ASWebAuthenticationSessionError(.canceledLogin)
        }
        #expect(signedIn == nil && server.requests.isEmpty)
    }

    @Test func aForeignAnswerIsNeverSentOn() async {
        let server = StubServer(.init())
        await #expect(throws: SignInError.browser("expired")) {
            try await signInWithBrowser(client(server)) { _ in callback("code=abc&state=other") }
        }
        #expect(server.requests.isEmpty)
    }
}
