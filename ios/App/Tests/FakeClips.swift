import Foundation
import SoulbeetCore

@testable import Soulbeet

/// Plays nothing. Tests say what happens.
@MainActor
final class FakeClipOutput: ClipOutput {
    var onReport: (UInt64, FfiClipReport) -> Void = { _, _ in }
    var delay: UInt64 = 0
    var canOpen = true
    /// What it was told, in order, such as "load 1".
    private(set) var told: [String] = []
    private(set) var addresses: [URL] = []
    /// While it was told to open. Opening can take a while.
    var onOpen: () -> Void = {}

    func load(_ address: URL, attempt: UInt64) {
        told.append("load \(attempt)")
        addresses.append(address)
    }
    func open() -> Bool {
        told.append("open")
        onOpen()
        return canOpen
    }
    func play(_ attempt: UInt64) { told.append("play \(attempt)") }
    func stop(_ attempt: UInt64) { told.append("stop \(attempt)") }
    func close() { told.append("close") }
    func forget() { told = [] }
}

final class FakeClip: FfiClipProtocol {
    private let text: String
    private let length: UInt32
    private let edition: String?
    init(_ text: String = "https://clips.invalid/a", seconds: UInt32 = 30, from edition: String? = nil) {
        self.text = text
        length = seconds
        self.edition = edition
    }
    func address() -> String { text }
    func seconds() -> UInt32 { length }
    func otherEdition() -> String? { edition }
}

/// A clock that only tests move.
@MainActor
final class FakeTime {
    /// Milliseconds.
    private(set) var now: UInt64 = 100_000

    func wait(_ time: UInt64) async throws {
        let end = now + time
        while now < end { try await Task.sleep(for: .milliseconds(1)) }
    }

    /// Without giving anybody a chance to notice.
    func jump(_ time: UInt64) { now += time }

    /// Whoever waited for it has gone on.
    func pass(_ time: UInt64) async throws {
        // They may be about to begin.
        try await Task.sleep(for: .milliseconds(30))
        now += time
        try await Task.sleep(for: .milliseconds(30))
    }
}
