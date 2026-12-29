import Foundation
import Network
import SoulbeetCore

/// A music server on this Mac that sends half of every song, and the rest when `finish()` is called.
/// For the real core, which does not use Apple's networking.
final class MusicServer: @unchecked Sendable {
    static let song = Data([0x66, 0x4C, 0x61, 0x43]) + Data(count: 199_996)  // Begins like a FLAC file.

    private let queue = DispatchQueue(label: "MusicServer")
    private let listener: NWListener
    /// Songs that were asked for and wait for their second half.
    private var open: [NWConnection] = []
    private var isFinished = false

    init() async throws {
        let options = NWParameters.tcp
        options.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any)
        listener = try NWListener(using: options)
        listener.newConnectionHandler = { [weak self] in self?.answer($0) }
        await withCheckedContinuation { ready in
            listener.stateUpdateHandler = { [listener] state in
                if case .ready = state {
                    listener.stateUpdateHandler = nil
                    ready.resume()
                }
            }
            listener.start(queue: queue)
        }
    }

    deinit { listener.cancel() }

    var credentials: FfiNavidromeCredentials {
        FfiNavidromeCredentials(
            baseUrl: "http://127.0.0.1:\(listener.port?.rawValue ?? 0)", username: "alice", subsonicSalt: "s", subsonicToken: "t",
            apiVersion: "1.16.1", clientName: "test")
    }

    var openCount: Int { queue.sync { open.count } }

    func finish() {
        queue.sync {
            isFinished = true
            open.forEach(sendRest)
            open = []
        }
    }

    private func answer(_ connection: NWConnection) {
        connection.start(queue: queue)
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [weak self] _, _, _, _ in
            guard let self else { return }
            let head = "HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\nContent-Length: \(Self.song.count)\r\nConnection: close\r\n\r\n"
            connection.send(content: Data(head.utf8) + Self.song.prefix(Self.song.count / 2), completion: .idempotent)
            if isFinished { sendRest(connection) } else { open.append(connection) }
        }
    }

    private func sendRest(_ connection: NWConnection) {
        connection.send(content: Self.song.suffix(Self.song.count / 2), isComplete: true, completion: .contentProcessed { _ in })
    }
}
