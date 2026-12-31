import AuthenticationServices
import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
final class SignInModelTests {
    private let journal = Journal()
    private let core: FakeCore
    private let store: SessionStore
    private let folder = URL.temporaryDirectory.appending(path: "SignInModelTests-\(UUID().uuidString)")
    private let session: SessionService
    private let model: SignInModel

    init() {
        core = FakeCore(journal)
        store = SessionStore(service: folder.lastPathComponent, mark: folder.appending(path: "installed"))
        let client = { (url: URL) in SignInClient(server: url, configuration: StubServer.configuration) }
        session = SessionService(store: store, cores: FakeCores(core), client: client, stepLimit: .milliseconds(200))
        model = SignInModel(session: session, client: client)
    }

    isolated deinit {
        try? store.clear()
        try? FileManager.default.removeItem(at: folder)
    }

    /// Accepts the password "right" and the pairing codes, for the user with the typed name.
    private func soulbeet(browser: String? = nil) -> StubServer {
        StubServer { request in
            let name = request.json["username"] as? String ?? "alice"
            let user = #""user_id":"id-\#(name)","username":"\#(name)""#
            switch request.url.lastPathComponent {
            case "options": return .init(body: browser.map { #"{"sso_provider":"\#($0)"}"# } ?? #"{"sso_provider":null}"#)
            case "login" where request.json["password"] as? String != "right": return .init(status: 401)
            case "login": return .init(headers: ["Set-Cookie": "auth_token=\(name)-token"], body: "{\(user)}")
            case "redeem", "exchange": return .init(body: #"{"auth_token":"code-token",\#(user)}"#)
            default: return .init(body: "null")
            }
        }
    }

    private func paths(_ server: StubServer) -> [String] { server.requests.map(\.url.lastPathComponent) }

    private func signIn(_ server: StubServer, as name: String = "alice", password: String = "right") async {
        await model.choose(typed: server.url.absoluteString)
        await model.signIn(.password(username: name, password: password))
    }

    private func signedInAs(_ name: String, at server: StubServer) -> SessionService.State {
        .signedIn(Account(server: server.url, userID: "id-\(name)", username: name))
    }

    // MARK: The address

    @Test func asksForAUsableAddress() async {
        await session.start()
        await model.choose(typed: "ftp://nas")
        #expect(model.server == nil && model.error == plainText(SignInError.badAddress))
    }

    @Test func offersTheBrowserSignInOfTheServer() async throws {
        await session.start()
        let server = soulbeet(browser: "Pocket ID")
        await model.choose(typed: server.host)
        #expect(model.server?.url == server.url && model.browserName == "Pocket ID" && model.error == nil)
        model.leaveServer()
        #expect(model.server == nil && model.browserName == nil)
    }

    @Test(arguments: [
        (StubServer.Reply(status: 500), "The server answered with error 500."),
        (.init(status: 404), "The address answered, but not like a Soulbeet server."),
        (.init(body: "<html>"), "The address answered, but not like a Soulbeet server."),
        // Another website.
        (.init(body: #"{"status":"ok"}"#), "The address answered, but not like a Soulbeet server."),
    ])
    func staysWhenNoSoulbeetAnswers(reply: StubServer.Reply, error: String) async {
        await session.start()
        await model.choose(typed: StubServer(reply).host)
        #expect(model.server == nil && model.error == error && !model.isWorking)
    }

    @Test func staysWhenThereIsNoServer() async {
        await session.start()
        await model.choose(typed: "nobody.example.com")
        #expect(model.server == nil && model.error == "No server was found at this address. Check the spelling.")
        // The next try works.
        let server = soulbeet()
        await model.choose(typed: server.host)
        #expect(model.server?.url == server.url && model.error == nil)
    }

    @Test(arguments: [
        (URLError.Code.timedOut, "does not answer"), (.cannotConnectToHost, "does not answer"),
        (.secureConnectionFailed, "http://"), (.serverCertificateUntrusted, "certificate"),
        (.notConnectedToInternet, "Local Network"), (.badServerResponse, "could not be reached"),
    ])
    func explainsWhyTheServerCannotBeReached(code: URLError.Code, words: String) {
        #expect(connectText(URLError(code)).contains(words))
    }

    /// The address worked before, and the page has nowhere else to go.
    @Test func signsInAgainEvenWhenTheServerDoesNotAnswerYet() async {
        await session.start()
        let server = StubServer(.init(status: 500))
        await model.prepare(for: Account(server: server.url, userID: "id-alice", username: "alice"))
        #expect(model.server?.url == server.url && model.username == "alice" && model.error == nil)
    }

    @Test func staysWhenTheAddressLeadsElsewhere() async {
        await session.start()
        await model.choose(typed: StubServer(.init(status: 302, headers: ["Location": "https://login.example.org/"])).host)
        #expect(model.server == nil && model.error == plainText(SignInError.otherServer("login.example.org")))
    }

    // MARK: Signing in

    @Test func signsInWithAPassword() async {
        await session.start()
        let server = soulbeet()
        await signIn(server)
        #expect(session.state == signedInAs("alice", at: server) && model.question == nil && model.error == nil)
        #expect(!model.isWorking && model.server == nil)
    }

    @Test func saysThatThePasswordIsWrong() async {
        await session.start()
        await signIn(soulbeet(), password: "wrong")
        #expect(model.error == plainText(SignInError.wrongPassword) && !model.isWorking)
        #expect(session.state == .signedOut && model.server != nil)
    }

    @Test func signsInWithATypedCode() async {
        await session.start()
        let server = soulbeet()
        await model.choose(typed: server.host)
        await model.signIn(.code("k7p4 m9x2"))
        #expect(session.state == signedInAs("alice", at: server))
        #expect(server.requests.last?.json["manual_code"] as? String == "K7P4-M9X2")
    }

    @Test func sendsNoIncompleteCode() async {
        await session.start()
        let server = soulbeet()
        await model.choose(typed: server.host)
        await model.signIn(.code("k7p4"))
        #expect(model.error != nil && paths(server) == ["options"])
    }

    // MARK: A code with its address, on the first page

    @Test func linksWithATypedAddressAndCode() async {
        await session.start()
        let server = soulbeet()
        await model.link(address: server.host, code: "k7p4 m9x2")
        #expect(session.state == signedInAs("alice", at: server) && model.error == nil && !model.isWorking)
        #expect(paths(server).first == "redeem" && server.requests.first?.json["manual_code"] as? String == "K7P4-M9X2")
    }

    @Test func linkingSendsNothingUntilBothAreUsable() async {
        await session.start()
        let server = soulbeet()
        await model.link(address: server.host, code: "k7p4")
        #expect(model.error == "A pairing code has 8 letters and numbers, like K7P4-M9X2.")
        await model.link(address: "ftp://nas", code: "K7P4-M9X2")
        #expect(model.error == plainText(SignInError.badAddress))
        #expect(server.requests.isEmpty && model.question == nil && session.state == .signedOut)
    }

    /// The second page would open behind the sheet if the model kept the server.
    @Test func aRefusedCodeStaysOnTheFirstPage() async {
        await session.start()
        await model.link(address: StubServer(.init(status: 401)).host, code: "K7P4-M9X2")
        #expect(model.error == plainText(SignInError.codeNotAccepted) && model.server == nil && !model.isWorking)
        #expect(session.state == .signedOut)
    }

    @Test func warnsBeforeALinkCanBeRead() async throws {
        await session.start()
        let server = soulbeet()
        await model.link(address: "http://\(server.host)", code: "K7P4-M9X2")
        let question = try #require(model.question)
        guard case .exposed(_, .code) = question else { return #expect(Bool(false), "\(question)") }
        #expect(server.requests.isEmpty)
        await model.cancel(question)
        #expect(model.question == nil && server.requests.isEmpty)
        await model.confirm(question)
        guard case .signedIn = session.state else { return #expect(Bool(false), "\(session.state)") }
    }

    @Test func closingTheBrowserChangesNothing() async {
        await session.start()
        let server = soulbeet(browser: "Pocket ID")
        await model.choose(typed: server.host)
        model.openBrowser = { _ in throw ASWebAuthenticationSessionError(.canceledLogin) }
        await model.signIn(.browser)
        #expect(model.error == nil && !model.isWorking && session.state == .signedOut)
    }

    // MARK: Questions

    @Test func warnsBeforeAPasswordCanBeRead() async throws {
        await session.start()
        let server = soulbeet()
        await model.choose(typed: "http://\(server.host)")
        await model.signIn(.password(username: "alice", password: "right"))
        let question = try #require(model.question)
        guard case .exposed = question else { return #expect(Bool(false), "\(question)") }
        #expect(paths(server) == ["options"])
        await model.cancel(question)
        #expect(model.question == nil && paths(server) == ["options"])

        await model.signIn(.password(username: "alice", password: "right"))
        await model.confirm(question)
        guard case .signedIn = session.state else { return #expect(Bool(false), "\(session.state)") }
    }

    /// A code or the browser sends no password.
    @Test func theWarningNamesWhatIsSent() throws {
        let server = try ServerAddress(typed: "http://music.example.com")
        func text(_ way: SignInModel.Way) -> String { SignInModel.Question.exposed(server, way).message }
        #expect(text(.password(username: "a", password: "b")).contains("your password"))
        #expect(text(.code("K7P4M9X2")).contains("your sign-in") && text(.browser).contains("your sign-in"))
    }

    @Test func asksBeforeUsingAScannedCode() async throws {
        await session.start()
        let server = soulbeet()
        let token = String(repeating: "a", count: 43)
        let link = try #require(PairingLink("soulbeet://pair?v=1&s=https%3A%2F%2F\(server.host)&t=\(token)"))
        model.scanned(link)
        #expect(model.question == .scanned(link) && server.requests.isEmpty)
        await model.cancel(.scanned(link))
        #expect(model.question == nil && server.requests.isEmpty)
        await model.confirm(.scanned(link))
        #expect(session.state == signedInAs("alice", at: server))
        #expect(server.requests.last?.json["token"] as? String == token)
    }

    /// An ended session of alice, with a library on the phone.
    private func endedSession(at server: StubServer, downloads: Int) async {
        await session.start()
        await signIn(server)
        core.answers.downloads = downloads
        session.sessionEnded()
        guard case .ended(let account) = session.state else { return #expect(Bool(false)) }
        await model.prepare(for: account)
        #expect(model.server?.url == server.url && model.username == "alice")
    }

    @Test func theSameAccountKeepsItsLibraryWithoutAQuestion() async {
        let server = soulbeet()
        await endedSession(at: server, downloads: 3)
        await model.signIn(.password(username: "alice", password: "right"))
        #expect(session.state == signedInAs("alice", at: server) && model.question == nil)
        #expect(!journal.all.contains("shutdown"))
    }

    @Test func asksBeforeAnotherAccountReplacesTheLibrary() async throws {
        let server = soulbeet()
        await endedSession(at: server, downloads: 3)
        await model.signIn(.password(username: "bob", password: "right"))
        let question = try #require(model.question)
        guard case .replace(_, let loss) = question else { return #expect(Bool(false), "\(question)") }
        #expect(loss == Loss(unsentChanges: 0, downloads: 3))

        await model.cancel(question)
        #expect(paths(server).last == "logout" && !journal.all.contains("shutdown"))
        guard case .ended = session.state else { return #expect(Bool(false), "\(session.state)") }

        await model.confirm(question)
        #expect(session.state == signedInAs("bob", at: server) && journal.all.contains("shutdown"))
    }

    @Test func anotherAccountNeedsNoQuestionWhenNothingIsLost() async {
        let server = soulbeet()
        await endedSession(at: server, downloads: 0)
        await model.signIn(.password(username: "bob", password: "right"))
        #expect(session.state == signedInAs("bob", at: server) && model.question == nil)
    }

    @Test func asksWhenTheLossIsUnknown() async throws {
        let server = soulbeet()
        await endedSession(at: server, downloads: 0)
        core.answers.summary = .failure(.Database(detail: ""))
        await model.signIn(.password(username: "bob", password: "right"))
        guard case .replace(_, nil) = model.question else { return #expect(Bool(false)) }
    }

    @Test func namesWhatWouldBeLost() {
        #expect(Loss(unsentChanges: 0, downloads: 0).isNothing && !Loss(unsentChanges: 1, downloads: 0).isNothing)
        #expect(lossText(Loss(unsentChanges: 1, downloads: 0)) == "1 change that was not sent to the server will be lost.")
        #expect(lossText(Loss(unsentChanges: 0, downloads: 12)) == "12 downloaded songs will be deleted from this iPhone.")
        #expect(
            lossText(Loss(unsentChanges: 2, downloads: 1))
                == "2 changes that were not sent to the server will be lost. 1 downloaded song will be deleted from this iPhone.")
        #expect(lossText(nil) == "This deletes the library on this iPhone. Changes that were not sent to the server may be lost.")
    }
}
