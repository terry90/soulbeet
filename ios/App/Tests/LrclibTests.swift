import Foundation
import Testing

@testable import Soulbeet

@Suite(.timeLimit(.minutes(1)))
struct LrclibTests {
    private func client(_ reply: StubServer.Reply) -> (StubServer, Lrclib) {
        let server = StubServer(reply)
        return (server, Lrclib(server: server.url, configuration: StubServer.configuration))
    }

    @Test func sendsOnlyTheWords() async throws {
        let (server, client) = client(.init(body: "[]"))
        #expect(try await client.search(title: "Salt + Tide & 1/2", artist: "Ann").isEmpty)
        let request = try #require(server.requests.first)
        #expect(request.method == "GET" && request.url.path() == "/api/search")
        #expect(request.url.query(percentEncoded: true) == "artist_name=Ann&track_name=Salt%20%2B%20Tide%20%26%201/2")
        #expect(request.headers["User-Agent"]?.hasPrefix("Soulbeet-iOS/") == true)
        #expect(request.headers["User-Agent"]?.contains("http") == false && request.headers["Cookie"] == nil)
        _ = try await client.search(title: "Tide", artist: "")
        #expect(server.requests.last?.url.query() == "track_name=Tide")
    }

    @Test func readsWhatHasLyrics() async throws {
        let (_, client) = client(
            .init(
                body: #"""
                    [{"id":1,"trackName":"Tide","artistName":"Ann","albumName":"Sea","duration":200.5,"instrumental":false,
                      "plainLyrics":"low water","syncedLyrics":"[00:01.50] low water\n[00:04.00] slow light"},
                     {"id":2,"trackName":"Tide","artistName":"Ann","albumName":null,"duration":null,"instrumental":false,
                      "plainLyrics":"low water\n\nslow light","syncedLyrics":null},
                     {"id":3,"trackName":"Tide","artistName":"Ann","instrumental":true,"plainLyrics":"x","syncedLyrics":null},
                     {"id":4,"trackName":"Tide","artistName":"Ann","instrumental":false,"plainLyrics":"  ","syncedLyrics":""}]
                    """#))
        let found = try await client.search(title: "Tide", artist: "Ann")
        #expect(found.map(\.id) == [1, 2])
        #expect(found[0].lyrics.lines.map(\.start) == [1.5, 4] && found[0].text.hasPrefix("[00:01.50]"))
        #expect(found[0].album == "Sea" && found[0].seconds == 200.5)
        #expect(!found[1].lyrics.isTimed && found[1].lyrics.lines.map(\.text) == ["low water", "slow light"])
    }

    @Test(arguments: [
        (StubServer.Reply(status: 429, headers: ["Retry-After": "7"]), LrclibError.busy(seconds: 7), "LRCLIB is busy. Try again in 7 seconds."),
        (.init(status: 503), .busy(seconds: nil), "LRCLIB is busy. Wait a while, then try again."),
        (.init(status: 500), .unusable, "LRCLIB could not be reached. Try again later."),
        (.init(body: "<html></html>"), .unusable, "LRCLIB could not be reached. Try again later."),
    ])
    func tellsWhatIsWrong(reply: StubServer.Reply, error: LrclibError, text: String) async {
        let (_, client) = client(reply)
        await #expect(throws: error) { try await client.search(title: "Tide", artist: "Ann") }
        #expect(plainText(error) == text)
    }

    @Test func noAnswerIsNotNothing() async {
        let nowhere = Lrclib(server: URL(string: "https://nowhere.example.com")!, configuration: StubServer.configuration)
        await #expect(throws: LrclibError.unusable) { try await nowhere.search(title: "Tide", artist: "Ann") }
    }
}
