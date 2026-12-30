import Foundation

struct Account: Codable, Hashable {
    let server: URL
    let userID: String
    let username: String
}

struct SignedIn: Equatable {
    let account: Account
    let token: String
}

enum SignInError: Error, Equatable {
    case badAddress, wrongPassword, mustChangePassword, noMusicServer, notSoulbeet, sessionEnded, codeNotAccepted, notOffered
    /// Browser sign-in failed, with the server's code for it.
    case browser(String)
    /// The address leads to another host, or from HTTPS to HTTP.
    case otherServer(String)
    /// Too many attempts, with the seconds to wait when the server names them.
    case wait(Int?)
    case server(Int)
}

/// The server said no. Its text is never shown.
struct ServerRefusal: Error {
    let status: Int
    let body: Data
}

/// The sign-in requests, which the core does not offer. Status codes: `api/src/server_fns/mod.rs`.
struct SignInClient {
    let server: URL
    var configuration = URLSessionConfiguration.ephemeral

    /// The name of the browser sign-in, or nil when the server has none.
    func options() async throws -> String? {
        // Soulbeet always names it, even without one. Other websites do not know it.
        let answer = try await send("GET", "api/auth/options", patience: 15)
        try answer.expectSuccess()
        guard let provider = try answer.decode([String: SomeValue].self)["sso_provider"] else { throw SignInError.notSoulbeet }
        let name = provider.text?.trimmingCharacters(in: .whitespaces)
        return name?.isEmpty == false ? name : nil
    }

    func signIn(username: String, password: String) async throws -> SignedIn {
        struct User: Decodable {
            let user_id: String
            let username: String
            let password_change_required: Bool?
        }
        let path = "api/auth/login"
        let answer = try await send("POST", path, fields: ["username": username, "password": password])
        if answer.status == 401 { throw SignInError.wrongPassword }
        try answer.expectSuccess()
        let user = try answer.decode(User.self)
        if user.password_change_required == true { throw SignInError.mustChangePassword }
        return SignedIn(
            account: Account(server: answer.server(of: path) ?? server, userID: user.user_id, username: user.username),
            token: try answer.session())
    }

    func redeem(token: String) async throws -> SignedIn {
        try await redeem(["token": token, "manual_code": nil])
    }

    func redeem(code: String) async throws -> SignedIn {
        try await redeem(["token": nil, "manual_code": code])
    }

    private func redeem(_ fields: [String: String?]) async throws -> SignedIn {
        try await trade("api/auth/pairing/redeem", fields, refused: .codeNotAccepted)
    }

    func exchange(code: String, verifier: String) async throws -> SignedIn {
        try await trade(
            "api/auth/handoff/exchange", ["code": code, "code_verifier": verifier], refused: .browser("expired"))
    }

    /// A new session of 30 days for the same account.
    func renew(token: String) async throws -> String {
        let answer = try await send("POST", "api/auth/refresh", token: token)
        if answer.status == 401 { throw SignInError.sessionEnded }
        try answer.expectSuccess()
        return try answer.session()
    }

    /// The answer of an address that only reads.
    func get(_ path: String, query: [URLQueryItem], token: String, patience: TimeInterval = 30) async throws -> Data {
        let answer = try await send("GET", path, query: query, token: token, patience: patience)
        if answer.status == 401 { throw SignInError.sessionEnded }
        try answer.expectSuccess()
        return answer.body
    }

    /// The answer to a request that changes something. It is sent once.
    func post(_ path: String, body: Data, token: String, patience: TimeInterval = 30) async throws -> Data {
        let answer = try await send("POST", path, body: body, token: token, patience: patience)
        if answer.status == 401 { throw SignInError.sessionEnded }
        guard answer.status == 200 else { throw ServerRefusal(status: answer.status, body: answer.body) }
        return answer.body
    }

    /// Ends the session on the server, so a copy of it stops working too.
    func signOut(token: String) async throws {
        try await send("POST", "api/auth/logout", token: token).expectSuccess()
    }

    /// Trades a one-time code for a session.
    private func trade(_ path: String, _ fields: [String: String?], refused: SignInError) async throws -> SignedIn {
        struct Session: Decodable {
            let auth_token: String
            let user_id: String
            let username: String
        }
        let device = ["device_name": "iPhone", "platform": "ios"] as [String: String?]
        let answer = try await send("POST", path, fields: fields.merging(device) { $1 })
        switch answer.status {
        case 401, 409: throw refused
        case 403: throw SignInError.mustChangePassword
        default: try answer.expectSuccess()
        }
        let session = try answer.decode(Session.self)
        return SignedIn(
            account: Account(
                server: answer.server(of: path) ?? server, userID: session.user_id, username: session.username),
            token: session.auth_token)
    }

    private func send(
        _ method: String, _ path: String, query: [URLQueryItem] = [], fields: [String: String?] = [:],
        body: Data? = nil, token: String? = nil, patience: TimeInterval = 30
    ) async throws -> Answer {
        var request = URLRequest(url: address(path, query), timeoutInterval: patience)
        request.httpMethod = method
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        if method == "POST" {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = try body ?? JSONEncoder().encode(fields)
        }
        if let token { request.setValue("auth_token=\(token)", forHTTPHeaderField: "Cookie") }

        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        let session = URLSession(configuration: configuration)
        defer { session.finishTasksAndInvalidate() }
        let (body, response) = try await session.data(for: request, delegate: RedirectRule(request: request))
        guard let response = response as? HTTPURLResponse else { throw SignInError.notSoulbeet }
        return try Answer(response: response, body: body)
    }
}

extension SignInClient {
    fileprivate func address(_ path: String, _ query: [URLQueryItem]) -> URL {
        let address = server.appending(path: path)
        guard !query.isEmpty, var parts = URLComponents(url: address, resolvingAgainstBaseURL: false) else { return address }
        parts.queryItems = query
        // The system leaves a plus as it is, and the server would read a space.
        parts.percentEncodedQuery = parts.percentEncodedQuery?.replacing("+", with: "%2B")
        return parts.url ?? address
    }
}

/// Keeps a password or session from following a redirect to another server.
private final class RedirectRule: NSObject, URLSessionTaskDelegate {
    private let request: URLRequest

    init(request: URLRequest) { self.request = request }

    func urlSession(
        _ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
        newRequest: URLRequest
    ) async -> URLRequest? {
        guard let old = response.url, let new = newRequest.url,
            new.host()?.lowercased() == old.host()?.lowercased(),
            new.scheme?.lowercased() == "https" || old.scheme?.lowercased() == "http"
        else { return nil }
        guard new.path() == request.url?.path() else { return newRequest }
        // The system would turn a POST into a GET.
        var same = request
        same.url = new
        return same
    }
}

/// Text, or anything else.
private struct SomeValue: Decodable {
    let text: String?
    init(from decoder: any Decoder) throws { text = try? decoder.singleValueContainer().decode(String.self) }
}

private struct Answer {
    let response: HTTPURLResponse
    let body: Data
    var status: Int { response.statusCode }

    init(response: HTTPURLResponse, body: Data) throws {
        self.response = response
        self.body = body
        switch response.statusCode {
        case 300..<400:
            // Only a redirect that was not followed ends here.
            guard let location = response.value(forHTTPHeaderField: "Location"),
                let target = URL(string: location, relativeTo: response.url)?.absoluteURL,
                let host = target.host()
            else { throw SignInError.notSoulbeet }
            let sameHost = host.lowercased() == response.url?.host()?.lowercased()
            throw SignInError.otherServer(sameHost ? "\(target.scheme ?? "http")://\(host)" : host)
        case 404, 405: throw SignInError.notSoulbeet
        case 429: throw SignInError.wait(Self.secondsToWait(body))
        default: break
        }
    }

    func expectSuccess() throws {
        guard status == 200 else { throw SignInError.server(status) }
    }

    /// Another website can answer 200 with a page of its own.
    func decode<T: Decodable>(_ type: T.Type) throws -> T {
        do { return try JSONDecoder().decode(type, from: body) } catch { throw SignInError.notSoulbeet }
    }

    func session() throws -> String {
        guard let url = response.url, let headers = response.allHeaderFields as? [String: String],
            let cookie = HTTPCookie.cookies(withResponseHeaderFields: headers, for: url)
                .first(where: { $0.name == "auth_token" && !$0.value.isEmpty })
        else { throw SignInError.notSoulbeet }
        return cookie.value
    }

    /// Where the server really is, after a redirect to HTTPS.
    func server(of path: String) -> URL? {
        guard let address = response.url?.absoluteString, address.hasSuffix("/" + path) else { return nil }
        return URL(string: String(address.dropLast(path.count + 1)))
    }

    /// Servers before v1.0.0 say it only in their text.
    private static func secondsToWait(_ body: Data) -> Int? {
        struct Refusal: Decodable {
            struct Payload: Decodable { let ServerError: Reason }
            struct Reason: Decodable { let details: Details }
            struct Details: Decodable { let seconds: Int }
            let data: Payload
        }
        return try? JSONDecoder().decode(Refusal.self, from: body).data.ServerError.details.seconds
    }
}
