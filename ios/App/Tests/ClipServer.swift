import Foundation
import Network
import SoulbeetCore

/// A Soulbeet server on this Mac that knows previews, and a real core that asks it: only the core can make an answer.
/// A key with "none" in it has no preview, one with "later" has one the second time, and that of one with "other" is from
/// another edition. The addresses lead nowhere.
final class ClipServer: @unchecked Sendable {
    private let queue = DispatchQueue(label: "ClipServer")
    private let listener: NWListener
    private var asked: Set<String> = []
    private let folder = URL.temporaryDirectory.appending(path: "ClipServer-\(UUID().uuidString)")
    private var core: SoulbeetCoreHandle?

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
        core = try await .forClips(at: "http://127.0.0.1:\(listener.port?.rawValue ?? 0)", in: folder)
    }

    deinit {
        listener.cancel()
        try? FileManager.default.removeItem(at: folder)
    }

    func findClips(ask: FfiClipAsk) async throws -> FfiClipAnswer {
        guard let core else { throw FfiError.Offline(detail: "") }
        return try await core.findClips(ask: ask)
    }

    private func answer(_ connection: NWConnection) {
        connection.start(queue: queue)
        read(connection, Data())
    }

    private func read(_ connection: NWConnection, _ before: Data) {
        connection.receive(minimumIncompleteLength: 1, maximumLength: 65_536) { [weak self] data, _, isOver, error in
            guard let self else { return }
            let all = before + (data ?? Data())
            guard let body = clipAnswer(to: all, asked: &asked) else {
                if !isOver, error == nil { read(connection, all) }
                return
            }
            connection.send(content: body, isComplete: true, completion: .contentProcessed { _ in connection.cancel() })
        }
    }
}

/// Nil until the whole question is there.
func clipAnswer(to request: Data, asked: inout Set<String>) -> Data? {
    guard let gap = request.range(of: Data("\r\n\r\n".utf8)),
        let said = try? JSONSerialization.jsonObject(with: Data(request[gap.upperBound...])) as? [String: Any],
        let keys = (said["ask"] as? [String: Any])?["keys"] as? [String]
    else { return nil }
    let clips = keys.map { key -> [String: Any] in
        let isNew = asked.insert(key).inserted
        if key.contains("none") { return ["key": key, "state": "none"] }
        if key.contains("later"), isNew { return ["key": key, "state": ["later": ["retry_secs": 5]]] }
        var ready: [String: Any] = ["address": "https://clips.invalid/\(key)", "seconds": 30]
        if key.contains("other") { ready["other_edition"] = "Morning Light (Deluxe)" }
        return ["key": key, "state": ["ready": ready]]
    }
    guard let body = try? JSONSerialization.data(withJSONObject: ["clips": clips]) else { return nil }
    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: \(body.count)\r\nConnection: close\r\n\r\n"
    return Data(head.utf8) + body
}

extension SoulbeetCoreHandle {
    static func forClips(at address: String, in folder: URL) async throws -> SoulbeetCoreHandle {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return try await open(
            config: FfiClientConfig(
                dbPath: folder.appending(path: "library.sqlite").path, cacheDir: folder.path, coverArtDir: folder.path,
                soulbeetBaseUrl: address, soulbeetAuth: .sessionCookie(token: "test"), navidrome: nil, deviceId: "test",
                deviceName: "Test", platform: .android, offlineOnly: false,
                cachePolicy: FfiCachePolicy(
                    maxBytes: 1_000_000, coverArtMaxBytes: 1_000_000, wifiOnlyAutoCache: true, prefetchQueueCount: 0,
                    autoPinStarred: false, autoPinWeeklyRadar: false, autoPinActiveSeasonal: false, autoPinDriveMix: false)))
    }
}
