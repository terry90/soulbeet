import Foundation
import Testing

@testable import Soulbeet

@Suite(.timeLimit(.minutes(1)))
struct SignInClientTests {
    private static let cookie = ["Set-Cookie": "auth_token=abc.def; Path=/; HttpOnly; Secure"]
    private static let account = #"{"user_id":"u1","username":"alice","password_change_required":false}"#
    private static let exchanged =
        #"{"auth_token":"abc.def","auth_kind":"bearer","user_id":"u1","username":"alice","role":"user","password_change_required":false,"bootstrap":{}}"#

    private func client(_ server: StubServer) -> SignInClient {
        SignInClient(server: server.url, configuration: StubServer.configuration)
    }

    private func signedIn(_ server: URL) -> SignedIn {
        SignedIn(account: Account(server: server, userID: "u1", username: "alice"), token: "abc.def")
    }

    // MARK: Password

    @Test func signsInWithAPassword() async throws {
        let server = StubServer(.init(headers: Self.cookie, body: Self.account))
        #expect(try await client(server).signIn(username: "alice", password: "pw") == signedIn(server.url))
        let request = try #require(server.requests.first)
        #expect(request.url.path() == "/api/auth/login" && request.method == "POST")
        #expect(request.json as? [String: String] == ["username": "alice", "password": "pw"])
    }

    @Test func keepsTheServersFolder() async throws {
        let server = StubServer(.init(headers: Self.cookie, body: Self.account))
        let folder = server.url.appending(path: "music")
        let client = SignInClient(server: folder, configuration: StubServer.configuration)
        #expect(try await client.signIn(username: "alice", password: "pw") == signedIn(folder))
        #expect(server.requests.first?.url.path() == "/music/api/auth/login")
    }

    @Test(arguments: [
        (StubServer.Reply(status: 401), SignInError.wrongPassword),
        (.init(status: 429), .wait(nil)),
        (.init(status: 429, body: #"{"data":{"ServerError":{"details":{"reason":"wait","seconds":42}}}}"#), .wait(42)),
        (.init(status: 404), .notSoulbeet),
        (.init(status: 502), .server(502)),
        (.init(headers: cookie, body: #"{"user_id":"u1","username":"alice","password_change_required":true}"#), .mustChangePassword),
        (.init(body: account), .notSoulbeet),
        (.init(headers: cookie, body: "<html>"), .notSoulbeet),
    ])
    func explainsARefusedPassword(reply: StubServer.Reply, error: SignInError) async {
        await #expect(throws: error) {
            try await client(StubServer(reply)).signIn(username: "alice", password: "pw")
        }
    }

    // MARK: Pairing and browser

    @Test func pairsWithAScannedToken() async throws {
        let server = StubServer(.init(body: Self.exchanged))
        #expect(try await client(server).redeem(token: "scanned") == signedIn(server.url))
        let request = try #require(server.requests.first)
        #expect(request.url.path() == "/api/auth/pairing/redeem")
        #expect(request.json["token"] as? String == "scanned")
        #expect(request.json["manual_code"] is NSNull)
        #expect(request.json["platform"] as? String == "ios")
        #expect(request.json["device_name"] as? String == "iPhone")
    }

    @Test func pairsWithATypedCode() async throws {
        let server = StubServer(.init(body: Self.exchanged))
        #expect(try await client(server).redeem(code: "K7P4-M9X2") == signedIn(server.url))
        let request = try #require(server.requests.first)
        #expect(request.json["manual_code"] as? String == "K7P4-M9X2")
        #expect(request.json["token"] is NSNull)
    }

    @Test func exchangesABrowserCode() async throws {
        let server = StubServer(.init(body: Self.exchanged))
        #expect(try await client(server).exchange(code: "c", verifier: "v") == signedIn(server.url))
        let request = try #require(server.requests.first)
        #expect(request.url.path() == "/api/auth/handoff/exchange")
        #expect(request.json["code"] as? String == "c" && request.json["code_verifier"] as? String == "v")
        #expect(request.json["platform"] as? String == "ios")
    }

    @Test(arguments: [
        (409, SignInError.codeNotAccepted, SignInError.browser("expired")),
        (401, .codeNotAccepted, .browser("expired")),
        (403, .mustChangePassword, .mustChangePassword),
        (429, .wait(nil), .wait(nil)),
        (500, .server(500), .server(500)),
    ])
    func explainsARefusedCode(status: Int, pairing: SignInError, browser: SignInError) async {
        let client = client(StubServer(.init(status: status)))
        await #expect(throws: pairing) { try await client.redeem(token: "t") }
        await #expect(throws: pairing) { try await client.redeem(code: "K7P4-M9X2") }
        await #expect(throws: browser) { try await client.exchange(code: "c", verifier: "v") }
    }

    // MARK: Options, renewing and signing out

    @Test(arguments: [
        (#"{"sso_provider":"Pocket ID"}"#, "Pocket ID"), (#"{"sso_provider":null}"#, nil), (#"{"sso_provider":" "}"#, nil),
    ])
    func namesTheBrowserSignIn(body: String, name: String?) async throws {
        #expect(try await client(StubServer(.init(body: body))).options() == name)
    }

    @Test func refusesOptionsFromAnotherWebsite() async {
        await #expect(throws: SignInError.notSoulbeet) {
            try await client(StubServer(.init(body: "<html>"))).options()
        }
    }

    @Test func renewsTheSession() async throws {
        let server = StubServer(.init(headers: ["Set-Cookie": "auth_token=new; Path=/"], body: "null"))
        #expect(try await client(server).renew(token: "old") == "new")
        let request = try #require(server.requests.first)
        #expect(request.url.path() == "/api/auth/refresh" && request.method == "POST")
        #expect(request.headers["Cookie"] == "auth_token=old")
    }

    /// Only 401 ends a session. Everything else can be a server that is down.
    @Test(arguments: [
        (StubServer.Reply(status: 401), SignInError.sessionEnded),
        (.init(status: 500), .server(500)),
        (.init(status: 403), .server(403)),
        (.init(body: "<html>"), .notSoulbeet),
    ])
    func saysWhetherTheSessionEnded(reply: StubServer.Reply, error: SignInError) async {
        await #expect(throws: error) { try await client(StubServer(reply)).renew(token: "old") }
    }

    @Test func signsOut() async throws {
        let server = StubServer(.init(body: "null"))
        try await client(server).signOut(token: "old")
        let request = try #require(server.requests.first)
        #expect(request.url.path() == "/api/auth/logout" && request.method == "POST")
        #expect(request.headers["Cookie"] == "auth_token=old")
        await #expect(throws: SignInError.server(500)) {
            try await client(StubServer(.init(status: 500))).signOut(token: "old")
        }
    }

    // MARK: Redirects

    @Test(arguments: [301, 302, 307, 308])
    func sendsNoPasswordToAnotherServer(status: Int) async {
        let other = StubServer(.init(headers: Self.cookie, body: Self.account))
        let server = StubServer(
            .init(status: status, headers: ["Location": "https://\(other.host)/api/auth/login"]))
        await #expect(throws: SignInError.otherServer(other.host)) {
            try await client(server).signIn(username: "alice", password: "pw")
        }
        #expect(other.requests.isEmpty)
    }

    @Test func sendsNoPasswordWithoutEncryptionAfterHTTPS() async {
        let server = StubServer { request in
            .init(status: 308, headers: ["Location": "http://\(request.url.host()!)/api/auth/login"])
        }
        await #expect(throws: SignInError.otherServer("http://\(server.host)")) {
            try await client(server).signIn(username: "alice", password: "pw")
        }
        #expect(server.requests.count == 1)
    }

    /// Many servers send HTTP on to HTTPS. The password form has to arrive there whole.
    @Test func followsTheSameServerToHTTPS() async throws {
        let server = StubServer { request in
            request.url.scheme == "http"
                ? .init(status: 301, headers: ["Location": "https://\(request.url.host()!)\(request.url.path())"])
                : .init(headers: Self.cookie, body: Self.account)
        }
        let client = SignInClient(
            server: URL(string: "http://\(server.host)")!, configuration: StubServer.configuration)
        #expect(try await client.signIn(username: "alice", password: "pw") == signedIn(server.url))
        let last = try #require(server.requests.last)
        #expect(last.method == "POST" && last.json["password"] as? String == "pw")
    }
}
