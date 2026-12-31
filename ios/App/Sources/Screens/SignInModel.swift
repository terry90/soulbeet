import Foundation
import Observation

/// Every way to sign in, with the questions that come before one takes effect.
@MainActor
@Observable
final class SignInModel {
    enum Way: Equatable {
        case password(username: String, password: String)
        case browser
        case code(String)
        case scanned(token: String)
    }

    enum Question: Equatable {
        /// What is sent there can be read on the way.
        case exposed(ServerAddress, Way)
        case scanned(PairingLink)
        /// The new account replaces a library that holds something. The loss is nil when it cannot be counted.
        case replace(SignedIn, Loss?)
    }

    var question: Question?
    var username = ""
    /// Shows the address in the system's sign-in window and returns the one it came back with.
    var openBrowser: ((URL) async throws -> URL)?
    private(set) var error: String?
    private(set) var isWorking = false
    private(set) var server: ServerAddress?
    /// The server's name for its browser sign-in, if it has one.
    private(set) var browserName: String?

    private static let halfCode = "A pairing code has 8 letters and numbers, like K7P4-M9X2."
    private let session: SessionService
    private let client: (URL) -> SignInClient

    init(session: SessionService, client: @escaping (URL) -> SignInClient = { SignInClient(server: $0) }) {
        self.session = session
        self.client = client
    }

    /// Goes on only when a Soulbeet server answers there.
    func choose(typed: String) async {
        await work {
            let address = try ServerAddress(typed: typed)
            browserName = try await client(address.url).options()
            server = address
        }
    }

    /// For an account whose session has ended.
    func prepare(for account: Account) async {
        username = account.username
        await work {
            let address = try ServerAddress(typed: account.server.absoluteString)
            browserName = nil
            do {
                browserName = try await client(address.url).options()
            } catch let error as SignInError {
                // A password cannot work there either. After any other problem, it still may.
                if case .otherServer = error { throw error }
            } catch {}
            server = address
        }
    }

    func leaveServer() {
        server = nil
        browserName = nil
        error = nil
    }

    func signIn(_ way: Way) async {
        guard let server else { return }
        if case .code(let typed) = way, pairingCode(from: typed) == nil {
            return error = Self.halfCode
        }
        guard !server.isExposed else { return question = .exposed(server, way) }
        await signIn(way, at: server)
    }

    /// With a typed code, for a server that was not asked anything yet.
    func link(address typed: String, code: String) async {
        guard !isWorking else { return }
        guard pairingCode(from: code) != nil else { return error = Self.halfCode }
        do {
            let server = try ServerAddress(typed: typed)
            error = nil
            guard !server.isExposed else { return question = .exposed(server, .code(code)) }
            await signIn(.code(code), at: server)
        } catch { self.error = connectText(error) }
    }

    func scanned(_ link: PairingLink) {
        error = nil
        question = .scanned(link)
    }

    func confirm(_ question: Question) async {
        self.question = nil
        switch question {
        case .exposed(let server, let way): await signIn(way, at: server)
        // The question warned about an exposed address too.
        case .scanned(let link): await signIn(.scanned(token: link.token), at: link.server)
        case .replace(let signedIn, _): await work { try await finish(signedIn) }
        }
    }

    func cancel(_ question: Question) async {
        self.question = nil
        if case .replace(let signedIn, _) = question {
            try? await client(signedIn.account.server).signOut(token: signedIn.token)
        }
    }

    private func signIn(_ way: Way, at server: ServerAddress) async {
        await work {
            let client = client(server.url)
            let signedIn: SignedIn
            switch way {
            case .password(let username, let password):
                signedIn = try await client.signIn(username: username, password: password)
            case .browser:
                guard let openBrowser, let done = try await signInWithBrowser(client, open: openBrowser) else { return }
                signedIn = done
            case .code(let typed):
                guard let code = pairingCode(from: typed) else { return }
                signedIn = try await client.redeem(code: code)
            case .scanned(let token):
                signedIn = try await client.redeem(token: token)
            }
            if session.core != nil, !session.hasLibrary(of: signedIn.account) {
                let loss = await session.whatWouldBeLost()
                if loss?.isNothing != true { return question = .replace(signedIn, loss) }
            }
            try await finish(signedIn)
        }
    }

    private func finish(_ signedIn: SignedIn) async throws {
        try await session.finish(signedIn)
        username = ""
        leaveServer()
    }

    private func work(_ steps: () async throws -> Void) async {
        guard !isWorking else { return }
        isWorking = true
        defer { isWorking = false }
        error = nil
        do { try await steps() } catch { self.error = connectText(error) }
    }
}

/// Why an address does not work, for somebody who just typed it.
func connectText(_ error: any Error) -> String {
    switch (error as? URLError)?.code {
    case .cannotFindHost, .dnsLookupFailed:
        "No server was found at this address. Check the spelling."
    case .timedOut, .cannotConnectToHost, .networkConnectionLost:
        "The server does not answer. Check the address and its port, and that the server is running."
    case .secureConnectionFailed:
        "No secure connection was possible. If your server has no https, start the address with http://."
    case .serverCertificateUntrusted, .serverCertificateHasBadDate, .serverCertificateNotYetValid, .serverCertificateHasUnknownRoot:
        "Your iPhone does not trust the certificate of this server."
    case .notConnectedToInternet:
        // iOS says the same when the local network is not allowed.
        "Your iPhone could not connect. Check the connection, and in iOS Settings that Soulbeet may use the Local Network."
    default: plainText(error)
    }
}

func lossText(_ loss: Loss?) -> String {
    guard let loss else {
        return "This deletes the library on this iPhone. Changes that were not sent to the server may be lost."
    }
    var parts: [String] = []
    if loss.unsentChanges > 0 {
        parts.append(
            loss.unsentChanges == 1
                ? "1 change that was not sent to the server"
                : "\(loss.unsentChanges) changes that were not sent to the server")
    }
    if loss.downloads > 0 {
        parts.append("\(loss.downloads) downloaded \(loss.downloads == 1 ? "song" : "songs") from this iPhone")
    }
    return "This deletes \(parts.joined(separator: " and "))."
}
