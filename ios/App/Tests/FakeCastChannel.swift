import Foundation
import SoulbeetCore
import Synchronization

@testable import Soulbeet

/// Records what was sent. Tests answer for the speaker.
final class FakeCastChannel: CastChannel {
    struct Sent {
        let destination: String
        let namespace: String
        let type: String
        nonisolated(unsafe) let values: [String: Any]
        var request: Int { values["requestId"] as? Int ?? 0 }
        var items: [[String: Any]] { values["items"] as? [[String: Any]] ?? [] }
        /// Songs in it, by their ID in the library.
        var songs: [String] { items.compactMap { ($0["customData"] as? [String: Any])?["song"] as? String } }
    }
    private struct State {
        var sent: [Sent] = []
        var isClosed = false
    }
    private let state = Mutex(State())
    private let stream: AsyncThrowingStream<CastMessage, any Error>
    private let output: AsyncThrowingStream<CastMessage, any Error>.Continuation

    init() { (stream, output) = AsyncThrowingStream.makeStream() }

    var sent: [Sent] { state.withLock { $0.sent } }
    var types: [String] { sent.map(\.type) }
    var isClosed: Bool { state.withLock { $0.isClosed } }
    func last(_ type: String) -> Sent? { sent.last { $0.type == type } }

    func messages() -> AsyncThrowingStream<CastMessage, any Error> { stream }
    func send(_ message: CastMessage) {
        let values = (try? JSONSerialization.jsonObject(with: Data(message.json.utf8))) as? [String: Any] ?? [:]
        let sent = Sent(
            destination: message.destination, namespace: message.namespace, type: values["type"] as? String ?? "", values: values)
        state.withLock { $0.sent.append(sent) }
    }
    func close() {
        state.withLock { $0.isClosed = true }
        output.finish()
    }

    // MARK: The speaker

    func say(_ values: [String: Any], from source: String = CastMessage.speaker, _ namespace: CastMessage.Namespace = .receiver) {
        let data = (try? JSONSerialization.data(withJSONObject: values)) ?? Data()
        output.yield(CastMessage(source: source, destination: "*", namespace, String(decoding: data, as: UTF8.self)))
    }

    func breakDown() { output.finish(throwing: CastLoss.closed) }

    /// What runs on the speaker.
    func status(_ request: Int = 0, app: String? = "CC1AD845", session: String = "s1", level: Double = 0.5, idle: Bool = false) {
        var status: [String: Any] = ["volume": ["level": level, "muted": false]]
        if let app {
            status["applications"] = [
                ["appId": app, "sessionId": session, "transportId": "t-\(session)", "isIdleScreen": idle] as [String: Any]
            ]
        }
        say(["type": "RECEIVER_STATUS", "requestId": request, "status": status])
    }

    func media(_ request: Int = 0, _ values: [String: Any], number: Int = 7) {
        var values = values
        values["mediaSessionId"] = number
        say(["type": "MEDIA_STATUS", "requestId": request, "status": [values]], from: "t-s1", .media)
    }
}

extension FfiTrack {
    func on(_ suffix: String, isLossless: Bool = false) -> FfiTrack {
        var song = self
        song.suffix = suffix
        song.isLossless = isLossless
        return song
    }
}
