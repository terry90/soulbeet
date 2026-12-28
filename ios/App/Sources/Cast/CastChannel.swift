import Foundation
import Network

/// The line to one speaker. Ends by throwing, or by finishing after `close`.
protocol CastChannel: AnyObject, Sendable {
    func messages() -> AsyncThrowingStream<CastMessage, any Error>
    func send(_ message: CastMessage)
    func close()
}

enum CastLoss: Error { case silent, closed }

extension CastSpeaker {
    func open() -> any CastChannel { NetworkChannel(to: endpoint) }
}

/// Encrypted, on the speaker's own port. Everything happens on one queue.
final class NetworkChannel: CastChannel, @unchecked Sendable {
    private let queue = DispatchQueue(label: "cast")
    private let connection: NWConnection
    private var reader = CastReader()
    private var output: AsyncThrowingStream<CastMessage, any Error>.Continuation?
    private var beat: (any DispatchSourceTimer)?
    private var heard = DispatchTime.now()
    private var isOver = false

    init(to endpoint: NWEndpoint) {
        let tls = NWProtocolTLS.Options()
        // Speakers sign their certificates themselves. Holds for this connection only.
        sec_protocol_options_set_verify_block(tls.securityProtocolOptions, { _, _, answer in answer(true) }, queue)
        connection = NWConnection(to: endpoint, using: NWParameters(tls: tls))
    }

    /// Call once. Connects.
    func messages() -> AsyncThrowingStream<CastMessage, any Error> {
        AsyncThrowingStream { output in
            output.onTermination = { [weak self] _ in self?.close() }
            queue.async { [self] in
                self.output = output
                guard !isOver else { return output.finish() }
                connection.stateUpdateHandler = { [weak self] state in
                    switch state {
                    case .ready: self?.ready()
                    case .failed, .cancelled: self?.end(CastLoss.closed)
                    default: break
                    }
                }
                // Also without ever being reached.
                startBeat()
                connection.start(queue: queue)
            }
        }
    }

    /// Before the line stands, the system keeps it.
    func send(_ message: CastMessage) {
        connection.send(content: message.frame, completion: .contentProcessed { _ in })
    }

    func close() {
        queue.async { [self] in
            guard !isOver else { return }
            isOver = true
            beat?.cancel()
            output?.finish()
            // What was sent last still goes out.
            connection.send(content: nil, contentContext: .finalMessage, isComplete: true, completion: .contentProcessed { [connection] _ in
                connection.cancel()
            })
            queue.asyncAfter(deadline: .now() + 2) { [connection] in connection.cancel() }
        }
    }

    private func ready() {
        heard = .now()
        read()
    }

    private func startBeat() {
        heard = .now()
        let beat = DispatchSource.makeTimerSource(queue: queue)
        beat.schedule(deadline: .now() + 5, repeating: 5)
        beat.setEventHandler { [weak self] in
            guard let self else { return }
            guard DispatchTime.now() < heard + 15 else { return end(CastLoss.silent) }
            if connection.state == .ready { send(CastMessage(.heartbeat, #"{"type":"PING"}"#)) }
        }
        beat.resume()
        self.beat = beat
    }

    private func read() {
        connection.receive(minimumIncompleteLength: 1, maximumLength: CastReader.most) { [weak self] data, _, isDone, error in
            guard let self, !isOver else { return }
            if let data, !data.isEmpty {
                heard = .now()
                do {
                    for message in try reader.add(data) { received(message) }
                } catch {
                    return end(error)
                }
            }
            if isDone || error != nil { end(CastLoss.closed) } else { read() }
        }
    }

    private func received(_ message: CastMessage) {
        guard message.namespace == CastMessage.Namespace.heartbeat.rawValue else {
            output?.yield(message)
            return
        }
        if message.json.contains("PING") {
            send(CastMessage(destination: message.source, .heartbeat, #"{"type":"PONG"}"#))
        }
    }

    private func end(_ error: any Error) {
        guard !isOver else { return }
        isOver = true
        beat?.cancel()
        output?.finish(throwing: error)
        connection.cancel()
    }
}
