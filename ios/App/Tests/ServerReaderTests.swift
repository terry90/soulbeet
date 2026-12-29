import Foundation
import SoulbeetCore
import Synchronization
import Testing

@testable import Soulbeet

/// A signed-in session whose server answers with what a test gives it.
@MainActor
final class ServerBench {
    let core = FakeCore()
    let connection = Connection()
    let session: SessionService
    let server: StubServer
    let replies = Replies()
    private let store: SessionStore
    private let folder = URL.temporaryDirectory.appending(path: "ServerBench-\(UUID().uuidString)")
    var reader: ServerReader { ServerReader(session: session, connection: connection) }

    /// By path. An unknown address answers with the website, as Soulbeet does.
    final class Replies: Sendable {
        let all = Mutex<[String: StubServer.Reply]>([:])
        subscript(path: String) -> String {
            get { all.withLock { $0[path]?.body ?? "" } }
            set { all.withLock { $0[path] = StubServer.Reply(body: newValue) } }
        }
        func set(_ path: String, _ reply: StubServer.Reply) { all.withLock { $0[path] = reply } }
    }

    init() async throws {
        let replies = replies
        server = StubServer { request in
            replies.all.withLock { $0[request.url.path()] } ?? StubServer.Reply(body: "<!DOCTYPE html><html></html>")
        }
        store = SessionStore(service: folder.lastPathComponent, mark: folder.appending(path: "installed"))
        _ = try store.load()
        try store.save(
            SavedSession(
                account: Account(server: server.url, userID: "u1", username: "alice"), token: "abc", renewedAt: .now, isLeaving: false))
        session = SessionService(
            store: store, cores: FakeCores(core), client: { SignInClient(server: $0, configuration: StubServer.configuration) },
            stepLimit: .milliseconds(200))
        await session.start()
    }

    isolated deinit {
        try? store.clear()
        try? FileManager.default.removeItem(at: folder)
    }
}

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct ServerReaderTests {
    private func failure(_ work: () async throws -> [String]) async -> (any Error)? {
        do { _ = try await work(); return nil } catch { return error }
    }

    @Test func sendsTheSessionAsACookie() async throws {
        let bench = try await ServerBench()
        bench.replies["/api/list"] = #"["one"]"#
        let rows = try await bench.reader.read([String].self, "api/list", ["title": "Rock + Roll & 1/2", "none": nil])
        let request = try #require(bench.server.requests.first)
        #expect(rows == ["one"] && request.method == "GET" && request.headers["Cookie"] == "auth_token=abc")
        #expect(!request.url.absoluteString.contains("abc"))
        // A server reads a bare plus as a space.
        #expect(request.url.query(percentEncoded: true) == "title=Rock%20%2B%20Roll%20%26%201/2")
    }

    @Test func aWebPageMeansNotOffered() async throws {
        let bench = try await ServerBench()
        #expect(await failure { try await bench.reader.read([String].self, "api/new") } as? SignInError == .notOffered)
        bench.replies.set("/api/old", .init(status: 404))
        #expect(await failure { try await bench.reader.read([String].self, "api/old") } as? SignInError == .notOffered)
        #expect(plainText(SignInError.notOffered) == "Your server does not offer this yet.")
    }

    @Test func offlineOnlySendsNothing() async throws {
        let bench = try await ServerBench()
        bench.connection.settings.isOfflineOnly = true
        let error = await failure { try await bench.reader.read([String].self, "api/list") }
        guard case FfiError.Offline? = error else { Issue.record("\(String(describing: error))"); return }
        #expect(bench.server.requests.isEmpty)
    }

    @Test func a401EndsTheSession() async throws {
        let bench = try await ServerBench()
        bench.replies.set("/api/list", .init(status: 401))
        #expect(await failure { try await bench.reader.read([String].self, "api/list") } as? SignInError == .sessionEnded)
        guard case .ended = bench.session.state else { Issue.record("still signed in"); return }
        _ = await failure { try await bench.reader.read([String].self, "api/list") }
        #expect(bench.server.requests.count == 1)
    }

    @Test func doesNotFollowToAnotherHost() async throws {
        let bench = try await ServerBench()
        let other = StubServer(.init(body: #"["stolen"]"#))
        bench.replies.set("/api/list", .init(status: 302, headers: ["Location": other.url.absoluteString + "/api/list"]))
        #expect(await failure { try await bench.reader.read([String].self, "api/list") } != nil)
        #expect(other.requests.isEmpty)
    }

    @Test func anErrorShowsNothingOfTheAnswer() async throws {
        let bench = try await ServerBench()
        bench.replies.set("/api/list", .init(status: 500, body: "/music/secret"))
        let error = try #require(await failure { try await bench.reader.read([String].self, "api/list") })
        #expect(plainText(error) == "The server answered with error 500.")
    }
}
