import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
struct InboxTests {
    let core = FakeCore()
    let connection = Connection()

    private func open(_ notifications: [FfiUserNotification]) async -> Inbox {
        core.answers.notifications = notifications
        let inbox = Inbox(connection: connection) { [core] in core }
        await inbox.refresh()
        return inbox
    }

    private func asked(_ times: Int) async { while core.journal.all.count(where: { $0 == "inbox" }) < times { await Task.yield() } }

    @Test func readingOneLowersTheCount() async {
        let inbox = await open([.share("b"), .share("a")])
        #expect(inbox.unread == 2)
        await inbox.markRead("a")
        #expect(inbox.unread == 1 && inbox.items.map { $0.readAt != nil } == [false, true])
        await inbox.markRead("a")
        #expect(core.journal.all.filter { $0.hasPrefix("read") } == ["read a"])
    }

    @Test func aReadThatFailsComesBack() async {
        let inbox = await open([.share("b"), .share("a")])
        core.answers.notificationError = .Http(detail: "https://secret")
        await inbox.markRead("a")
        #expect(inbox.unread == 2 && inbox.items.allSatisfy { $0.readAt == nil })
        #expect(inbox.failure == "The connection to the server failed.")
        core.answers.notificationError = nil
        await inbox.refresh()
        #expect(inbox.failure == nil)
    }

    @Test func marksAllUpToTheNewestShown() async {
        let inbox = await open([.share("b"), .share("a")])
        // It came in the meantime, and nobody has seen it.
        core.answers.notifications.insert(.share("c"), at: 0)
        await inbox.markAllRead()
        #expect(core.journal.all.contains("read all to b"))
        #expect(inbox.unread == 1 && inbox.items.first?.id == "c" && inbox.items.first?.readAt == nil)
    }

    @Test func dismissingRemovesOne() async {
        let inbox = await open([.share("b"), .share("a", isRead: true)])
        await inbox.dismiss("b")
        #expect(inbox.items.map(\.id) == ["a"] && inbox.unread == 0)
    }

    @Test func aDismissThatFailsComesBack() async {
        let inbox = await open([.share("c"), .share("b"), .share("a")])
        core.answers.notificationError = .Http(detail: "")
        await inbox.dismiss("b")
        #expect(inbox.items.map(\.id) == ["c", "b", "a"] && inbox.unread == 3 && inbox.failure != nil)
    }

    /// The list was asked for before the change, and answers after it.
    @Test func anOlderListTakesNothingBack() async {
        let inbox = await open([.share("a")])
        core.answers.holdsNotifications = true
        let late = Task { await inbox.refresh() }
        await asked(2)
        let read = Task { await inbox.markRead("a") }
        while !core.journal.all.contains("read a") { await Task.yield() }
        core.answers.holdsNotifications = false
        await late.value
        await read.value
        #expect(inbox.unread == 0 && inbox.items.first?.readAt != nil)
    }

    @Test func offlineOnlyAsksNothing() async {
        connection.settings.isOfflineOnly = true
        let inbox = await open([.share("a")])
        await inbox.markRead("a")
        await inbox.markAllRead()
        await inbox.dismiss("a")
        #expect(core.journal.all.isEmpty && inbox.failure == nil)
    }

    @Test func forgetsTheOldAccount() async {
        let inbox = await open([.share("a")])
        core.answers.holdsNotifications = true
        let late = Task { await inbox.refresh() }
        await asked(2)
        inbox.close()
        core.answers.holdsNotifications = false
        await late.value
        #expect(inbox.items.isEmpty && inbox.unread == 0 && !inbox.isLoaded)
    }

    @Test func tellsWhoSharedWhat() {
        func words(_ item: FfiUserNotification) -> [String] { [notificationText(item).title, notificationText(item).detail] }
        #expect(words(.share("a")) == ["bob shared a song", "Paper Lanterns · Static Harbor"])
        #expect(words(.share("a", isAlbum: true, songs: 9)) == ["bob shared an album", "Paper Harbor · Static Harbor"])
        #expect(words(.share("a", songs: 3)) == ["bob shared 3 songs", "Paper Lanterns and 2 more · Static Harbor"])
        #expect(words(.share("a", from: " ")).first == "Someone shared a song")
        var other = FfiUserNotification.share("a")
        other.sharePayload = nil
        other.title = "Hello"
        other.body = "World"
        #expect(words(other) == ["Hello", "World"])
    }

    @Test func readsBothKindsOfTimes() {
        let date = Date(timeIntervalSince1970: 1_766_224_800)
        for text in ["2025-12-20T10:00:00Z", "2025-12-20T10:00:00.000Z", "2025-12-20T11:00:00+01:00", "2025-12-20 10:00:00"] {
            #expect(serverDate(text) == date, "\(text)")
        }
        #expect(serverDate("soon") == nil && serverDate("") == nil)
    }
}
