import Foundation
import Observation
import SoulbeetCore

/// Notifications of the account. Soulbeet uses them for music that others share.
@MainActor
@Observable
final class Inbox {
    /// The newest first.
    private(set) var items: [FfiUserNotification] = []
    private(set) var unread = 0
    private(set) var isLoaded = false
    private(set) var failure: String?
    @ObservationIgnored private var newest: String?
    /// Counts what happens to the list, so that an answer from before takes nothing back.
    @ObservationIgnored private var changes = 0

    /// As many as Soulbeet's Android app shows.
    private static let limit: UInt32 = 50

    /// Gets every new list.
    @ObservationIgnored var onRefresh: ([FfiUserNotification]) async -> Void = { _ in }

    private let connection: Connection
    private let core: () -> (any SessionCore)?

    init(connection: Connection, core: @escaping () -> (any SessionCore)?) {
        self.connection = connection
        self.core = core
    }

    private var reachable: (any SessionCore)? { connection.settings.isOfflineOnly ? nil : core() }

    func refresh() async {
        guard let core = reachable else { return }
        changes += 1
        let change = changes
        do {
            let page = try await core.listNotifications(limit: Self.limit, offset: nil, unreadOnly: nil)
            guard change == changes else { return }
            items = page.items
            unread = Int(clamping: page.unreadCount)
            newest = page.newestId ?? page.items.first?.id
            isLoaded = true
            failure = nil
            await onRefresh(page.items)
        } catch {
            if change == changes { failure = plainText(error) }
        }
    }

    func markRead(_ id: String) async {
        guard let index = items.firstIndex(where: { $0.id == id }), items[index].readAt == nil else { return }
        await change {
            self.items[index].readAt = "now"
            self.unread = max(0, self.unread - 1)
        } on: {
            _ = try await $0.markNotificationsRead(ids: [id], all: false)
        }
    }

    /// What came after the last look stays unread.
    func markAllRead() async {
        let newest = newest
        await change {
            for index in self.items.indices { self.items[index].readAt = self.items[index].readAt ?? "now" }
            self.unread = 0
        } on: {
            _ = try await $0.markAllNotificationsRead(upTo: newest)
        }
    }

    func dismiss(_ id: String) async {
        guard let item = items.first(where: { $0.id == id }) else { return }
        await change {
            self.items.removeAll { $0.id == id }
            if item.readAt == nil { self.unread = max(0, self.unread - 1) }
        } on: {
            _ = try await $0.dismissNotifications(ids: [id], all: false)
        }
    }

    /// The songs behind a notification.
    func songs(of batchID: String) async throws -> FfiShareBatchDetail {
        guard let core = reachable else { throw FfiError.Offline(detail: "") }
        return try await core.getShareBatch(batchId: batchID, recipientUserId: nil)
    }

    func close() {
        changes += 1
        items = []
        unread = 0
        newest = nil
        isLoaded = false
        failure = nil
    }

    /// Shows the change at once, and takes it back when the server does not accept it.
    private func change(_ show: () -> Void, on send: (any SessionCore) async throws -> Void) async {
        guard let core = reachable else { return }
        let before = (items, unread)
        changes += 1
        let change = changes
        failure = nil
        show()
        do {
            try await send(core)
            if core === self.core() { await refresh() }
        } catch {
            guard core === self.core() else { return }
            if change == changes { (items, unread) = before } else { await refresh() }
            failure = plainText(error)
        }
    }
}

/// In Soulbeet's words. In English, until the page with the notifications is translated, too.
func notificationText(
    _ item: FfiUserNotification, in bundle: Bundle = AppLanguage.bundle(for: "en"), locale: Locale = Locale(identifier: "en")
) -> (title: String, detail: String) {
    guard let share = item.sharePayload else { return (item.title, item.body) }
    func text(_ word: ShareWord, _ values: [String: String] = [:], count: Int? = nil) -> String {
        word.text(values, count: count, in: bundle, locale: locale)
    }
    func filled(_ name: String, or other: ShareWord) -> String {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return name.isEmpty ? text(other) : name
    }
    let sender = ["sender": filled(share.senderUsername, or: .someone)]
    let artist = filled(share.leadArtist, or: .unknownArtist)
    let song = filled(share.leadTitle, or: .untitledSong)
    if share.isAlbum { return (text(.sharedAlbum, sender), "\(filled(share.leadAlbum, or: .album)) · \(artist)") }
    if share.trackCount <= 1 { return (text(.sharedSong, sender), "\(song) · \(artist)") }
    let count = Int(share.trackCount)
    return (text(.sharedSongs, sender, count: count), "\(text(.andMore, ["title": song], count: count - 1)) · \(artist)")
}
