import Foundation

/// One message to or from a Google Cast speaker: a few fields of protobuf around a text in JSON.
/// Its text can hold the key of the music server, so it never describes itself.
struct CastMessage: Equatable, Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    enum Namespace: String {
        case connection = "urn:x-cast:com.google.cast.tp.connection"
        case heartbeat = "urn:x-cast:com.google.cast.tp.heartbeat"
        case receiver = "urn:x-cast:com.google.cast.receiver"
        case media = "urn:x-cast:com.google.cast.media"
    }

    static let speaker = "receiver-0"
    var source = "sender-soulbeet"
    var destination = speaker
    var namespace: String
    var json: String

    init(source: String = "sender-soulbeet", destination: String = speaker, _ namespace: Namespace, _ json: String) {
        self.source = source
        self.destination = destination
        self.namespace = namespace.rawValue
        self.json = json
    }

    var description: String { "CastMessage(\(namespace))" }
    var debugDescription: String { description }
    var customMirror: Mirror { Mirror(self, children: []) }

    /// The length in four bytes, then the message.
    var frame: Data {
        var body = Data([1 << 3, 0])
        for (field, text) in [(2, source), (3, destination), (4, namespace)] { body.append(field: field, text) }
        body.append(contentsOf: [5 << 3, 0])
        body.append(field: 6, json)
        return withUnsafeBytes(of: UInt32(body.count).bigEndian) { Data($0) } + body
    }
}

enum CastError: Error { case tooLong, unreadable }

/// Puts the messages together again from whatever pieces arrive.
struct CastReader {
    static let most = 65_536
    private var waiting = Data()

    mutating func add(_ data: Data) throws -> [CastMessage] {
        waiting.append(data)
        var messages: [CastMessage] = []
        while waiting.count >= 4 {
            let length = waiting.prefix(4).reduce(0) { $0 << 8 | Int($1) }
            guard length <= Self.most else { throw CastError.tooLong }
            guard waiting.count >= 4 + length else { break }
            if let message = try CastMessage(body: Data(waiting.dropFirst(4).prefix(length))) { messages.append(message) }
            waiting = Data(waiting.dropFirst(4 + length))
        }
        return messages
    }
}

extension CastMessage {
    /// Nil when it holds bytes instead of text, which nothing here uses.
    fileprivate init?(body: Data) throws {
        var bytes = body[...]
        var texts: [Int: String] = [:]
        while !bytes.isEmpty {
            let key = try bytes.takeNumber()
            switch key & 7 {
            case 0: _ = try bytes.takeNumber()
            case 1: _ = try bytes.take(8)
            case 2: texts[key >> 3] = String(decoding: try bytes.take(try bytes.takeNumber()), as: UTF8.self)
            case 5: _ = try bytes.take(4)
            default: throw CastError.unreadable
            }
        }
        guard let source = texts[2], let destination = texts[3], let namespace = texts[4] else { throw CastError.unreadable }
        guard let json = texts[6] else { return nil }
        self.source = source
        self.destination = destination
        self.namespace = namespace
        self.json = json
    }
}

extension Data {
    fileprivate mutating func append(field: Int, _ text: String) {
        append(UInt8(field << 3 | 2))
        var length = text.utf8.count
        while length > 0x7f {
            append(UInt8(length & 0x7f | 0x80))
            length >>= 7
        }
        append(UInt8(length))
        append(contentsOf: text.utf8)
    }
}

extension Data.SubSequence {
    fileprivate mutating func take(_ count: Int) throws -> Data {
        guard count >= 0, self.count >= count else { throw CastError.unreadable }
        defer { removeFirst(count) }
        return Data(prefix(count))
    }

    fileprivate mutating func takeNumber() throws -> Int {
        var number: UInt64 = 0
        for shift in stride(from: 0, to: 64, by: 7) {
            guard let byte = popFirst() else { throw CastError.unreadable }
            number |= UInt64(byte & 0x7f) << UInt64(shift)
            if byte < 0x80 { return Int(truncatingIfNeeded: number) }
        }
        throw CastError.unreadable
    }
}
