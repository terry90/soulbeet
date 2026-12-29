import Foundation
import Observation

/// The covers and lyrics that could be overwritten.
struct ReplacementList: Decodable, Equatable, Sendable {
    struct File: Decodable, Equatable, Sendable, Identifiable {
        let fileId, asset, songId, title, artist, album, fileName: String
        let place: String?
        var id: String { fileId }
        var isCover: Bool { asset == "artwork" }
    }
    /// Nil when there is nothing.
    let reviewId: String?
    let files: [File]
    let total: Int
    let offset: Int?
    let unsupported: Int?
}

@MainActor
protocol CareReplacing {
    func reviewReplacement(covers: Bool, lyrics: Bool, folder: String?, from offset: Int) async throws -> ReplacementList
    func replace(review: String, files: [String]) async throws -> CareRun
}

/// Replaces covers and lyrics that are there already, but only the ones that were ticked in a list.
@MainActor
@Observable
final class ReplacementReview {
    var covers = true
    var lyrics = true
    private(set) var list: ReplacementList?
    var ticked: Set<String> = []
    private(set) var problem: String?
    private(set) var isChecking = false
    private(set) var isStarting = false
    private(set) var hasStarted = false
    private let server: any CareReplacing
    private let folder: String?
    private let onStarted: (CareRun) -> Void
    private let onUnsure: () async -> Void

    init(server: any CareReplacing, folder: String?, onStarted: @escaping (CareRun) -> Void, onUnsure: @escaping () async -> Void) {
        self.server = server
        self.folder = folder
        self.onStarted = onStarted
        self.onUnsure = onUnsure
    }

    var isBusy: Bool { isChecking || isStarting }
    var files: [ReplacementList.File] { list?.files ?? [] }
    private var picked: [ReplacementList.File] { files.filter { ticked.contains($0.fileId) } }
    var canReplace: Bool { !isBusy && list?.reviewId != nil && !picked.isEmpty }

    /// Of the ticked files, for a button.
    var count: String {
        let covers = picked.count(where: \.isCover)
        if covers == picked.count { return many(covers, "Cover") }
        return covers == 0 ? "Lyrics for \(many(picked.count, "Song"))" : many(picked.count, "File")
    }

    /// The part of a long list that is shown, counted from 1.
    var range: ClosedRange<Int>? {
        guard let list, !list.files.isEmpty else { return nil }
        return start + 1...start + list.files.count
    }
    private var start: Int { list?.offset ?? 0 }
    var next: Int? { range.flatMap { $0.upperBound < list?.total ?? 0 ? $0.upperBound : nil } }
    var previous: Int? { start > 0 ? max(0, start - max(files.count, Self.part)) : nil }
    /// So many files the server names at once.
    private static let part = 2000

    /// Changes nothing.
    func check() async { await show(from: 0) }

    /// Another part of the list. What was ticked in this one is not replaced.
    func show(from offset: Int) async {
        guard !isBusy, covers || lyrics else { return }
        problem = nil
        await read(from: offset)
    }

    private func read(from offset: Int) async {
        isChecking = true
        defer { isChecking = false }
        (list, ticked) = (nil, [])
        do { list = try await server.reviewReplacement(covers: covers, lyrics: lyrics, folder: folder, from: offset) } catch {
            problem = careText(error)
        }
    }

    func back() {
        guard !isBusy else { return }
        (list, ticked, problem) = (nil, [], nil)
    }

    /// Call only after the user has confirmed it.
    func replace() async {
        guard canReplace, let review = list?.reviewId else { return }
        isStarting = true
        problem = nil
        do {
            let run = try await server.replace(review: review, files: picked.map(\.fileId))
            isStarting = false
            hasStarted = true
            onStarted(run)
        } catch {
            isStarting = false
            switch fate(of: error) {
            case .notSent: problem = careText(error)
            case .refused where (error as? ServerRefusal)?.code == "delete_changed_since_preview":
                await read(from: start)
                problem = problem ?? "Your files changed or this list got too old. Nothing was replaced. Look through the new list."
            case .refused:
                (list, ticked) = (nil, [])
                problem = careText(error)
            case .unknown:
                (list, ticked) = (nil, [])
                problem = "Could not tell whether it started. Close this page to see what Care is doing."
                await onUnsure()
            }
        }
    }
}
