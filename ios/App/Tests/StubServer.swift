import Foundation
import Synchronization

/// Answers requests to one made-up host without a network. Every test gets its own host, so tests can run at once.
final class StubServer: Sendable {
    struct Request: Sendable {
        let url: URL
        let method: String
        let headers: [String: String]
        let body: Data
        var json: [String: Any] { (try? JSONSerialization.jsonObject(with: body)) as? [String: Any] ?? [:] }
    }

    struct Reply: Sendable {
        var status = 200
        var headers: [String: String] = [:]
        var body = "{}"
    }

    let host = "\(UUID().uuidString.lowercased()).example.com"
    var url: URL { URL(string: "https://\(host)")! }
    private let answer: @Sendable (Request) -> Reply
    private let seen = Mutex<[Request]>([])
    var requests: [Request] { seen.withLock { $0 } }

    init(_ answer: @escaping @Sendable (Request) -> Reply) {
        self.answer = answer
        StubProtocol.servers.withLock { $0[host] = self }
    }

    convenience init(_ reply: Reply) { self.init { _ in reply } }

    static var configuration: URLSessionConfiguration {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [StubProtocol.self]
        return configuration
    }

    fileprivate func reply(to request: Request) -> Reply {
        seen.withLock { $0.append(request) }
        return answer(request)
    }
}

private final class StubProtocol: URLProtocol {
    static let servers = Mutex<[String: StubServer]>([:])

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let url = request.url, let host = url.host(),
            let server = Self.servers.withLock({ $0[host] })
        else {
            client?.urlProtocol(self, didFailWithError: URLError(.cannotFindHost))
            return
        }
        let reply = server.reply(
            to: .init(
                url: url, method: request.httpMethod ?? "GET", headers: request.allHTTPHeaderFields ?? [:],
                body: request.httpBody ?? request.httpBodyStream.map(Self.read) ?? Data()))
        let response = HTTPURLResponse(
            url: url, statusCode: reply.status, httpVersion: "HTTP/1.1", headerFields: reply.headers)!
        if (300..<400).contains(reply.status), let location = reply.headers["Location"],
            let target = URL(string: location, relativeTo: url)?.absoluteURL
        {
            // As the system does it for 301 and 302: the next request is a GET without a body.
            client?.urlProtocol(self, wasRedirectedTo: URLRequest(url: target), redirectResponse: response)
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(reply.body.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    private static func read(_ stream: InputStream) -> Data {
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while case let count = stream.read(&buffer, maxLength: buffer.count), count > 0 {
            data.append(buffer, count: count)
        }
        return data
    }
}
