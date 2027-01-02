import Foundation
import SoulbeetCore
import SwiftUI
import Synchronization
import Testing

@testable import Soulbeet

final class FakeAlerts: AlertCenter {
    struct Now {
        var allows = true
        var isUnasked = false
        var holdsAnswer = false
        var posted: [ShareAlert] = []
        var shown: [String] = []
        var isPlanned = false
    }
    private let now = Mutex(Now())

    var allows: Bool { get { now.withLock { $0.allows } } set { now.withLock { $0.allows = newValue } } }
    var isUnasked: Bool { get { now.withLock { $0.isUnasked } } set { now.withLock { $0.isUnasked = newValue } } }
    /// The question is still on screen.
    var holdsAnswer: Bool { get { now.withLock { $0.holdsAnswer } } set { now.withLock { $0.holdsAnswer = newValue } } }
    var posted: [ShareAlert] { now.withLock { $0.posted } }
    var isPlanned: Bool { now.withLock { $0.isPlanned } }

    func permission() async -> Permission { isUnasked ? .unasked : allows ? .allowed : .denied }
    func ask() async -> Bool {
        while holdsAnswer { await Task.yield() }
        isUnasked = false
        return allows
    }
    func post(_ alert: ShareAlert) async {
        now.withLock {
            $0.posted.append(alert)
            $0.shown.append(alert.id)
        }
    }
    func shown() async -> [String] { now.withLock { $0.shown } }
    func remove(_ ids: [String]) { now.withLock { $0.shown.removeAll { ids.contains($0) } } }
    func planCheck(_ isWanted: Bool) { now.withLock { $0.isPlanned = isWanted } }
}

/// One after the other: two of them need the window in front.
@MainActor
@Suite(.serialized)
struct ShareAlertsTests {
    let center = FakeAlerts()
    let settings = AppSettings()
    let name = "ShareAlertsTests-\(UUID().uuidString)"

    private func open(_ items: [FfiUserNotification]? = [.share("a")]) async throws -> ShareAlerts {
        settings.showsShareAlerts = true
        let alerts = ShareAlerts(settings: settings, center: center, defaults: try #require(UserDefaults(suiteName: name)))
        if let items { await alerts.received(items) }
        return alerts
    }

    private func forget() { UserDefaults.standard.removePersistentDomain(forName: name) }

    @Test func tellsOnlyWhatIsNew() async throws {
        defer { forget() }
        let alerts = try await open()
        #expect(center.posted.isEmpty)
        await alerts.received([.share("c", from: "mia", isAlbum: true), .share("b"), .share("a")])
        #expect(center.posted.map(\.id) == ["c", "b"] && center.posted.map(\.isSilent) == [false, true])
        #expect(center.posted.first?.title == "mia shared an album" && center.posted.first?.batchID == "batch-c")
        // Also after a restart.
        await (try await open(nil)).received([.share("c"), .share("b"), .share("a")])
        #expect(center.posted.count == 2)
    }

    @Test func theFirstShareEverIsNew() async throws {
        defer { forget() }
        let alerts = try await open([])
        await alerts.received([.share("a")])
        #expect(center.posted.map(\.id) == ["a"])
    }

    /// When a newer one is dismissed, one from before the list moves up into it.
    @Test func anOldOneThatMovesUpIsNotNew() async throws {
        defer { forget() }
        let alerts = try await open([.share("c"), .share("b")])
        await alerts.received([.share("c"), .share("a")])
        #expect(center.posted.isEmpty)
    }

    @Test(arguments: [true, false]) func staysQuiet(onScreen: Bool) async throws {
        defer { forget() }
        let alerts = try await open()
        if onScreen { alerts.isOnScreen = true } else { settings.showsShareAlerts = false }
        await alerts.received([.share("b"), .share("a")])
        alerts.isOnScreen = false
        settings.showsShareAlerts = true
        await alerts.received([.share("b"), .share("a")])
        #expect(center.posted.isEmpty)
    }

    @Test func whatWasReadElsewhereGoes() async throws {
        defer { forget() }
        let alerts = try await open()
        await alerts.received([.share("c", isRead: true), .share("b"), .share("a")])
        #expect(center.posted.map(\.id) == ["b"])
        await alerts.received([.share("b", isRead: true), .share("a")])
        #expect(await center.shown() == [])
    }

    @Test func anotherAccountStartsAgain() async throws {
        defer { forget() }
        let alerts = try await open()
        await alerts.received([.share("b"), .share("a")])
        alerts.planCheck()
        #expect(center.isPlanned)
        await alerts.close()
        #expect(await center.shown() == [] && !center.isPlanned)
        await alerts.received([.share("y"), .share("x")])
        #expect(center.posted.count == 1)
    }

    @Test func iOSHasTheLastWord() async throws {
        defer { forget() }
        let alerts = try await open()
        await alerts.turn(on: false)
        #expect(!alerts.isOn && !alerts.needsPermission)
        center.allows = false
        await alerts.checkPermission()
        #expect(!alerts.needsPermission)
        await alerts.turn(on: true)
        #expect(!alerts.isOn && alerts.needsPermission)
        center.allows = true
        await alerts.checkPermission()
        #expect(alerts.isOn && !alerts.needsPermission)
    }

    /// From a backup of another phone. Only turning them on again lets iOS ask.
    @Test func aBackupMustAskAgain() async throws {
        defer { forget() }
        center.isUnasked = true
        let alerts = try await open()
        await alerts.checkPermission()
        #expect(!alerts.isOn && !alerts.needsPermission)
        center.holdsAnswer = true
        async let turned: Void = alerts.turn(on: true)
        for _ in 0..<20 { await Task.yield() }
        // The question covers the page, which then looks.
        await alerts.checkPermission()
        #expect(alerts.isOn)
        center.holdsAnswer = false
        await turned
        #expect(alerts.isOn && !center.isUnasked)
    }

    @Test(arguments: Translations.languages) func saysTheSameAsTheCatalogs(language: String) throws {
        let catalog = try Translations.catalog(language)
        var texts = try Translations.table("Notifications", "strings", language)
        for (key, rule) in try Translations.table("Notifications", "stringsdict", language) {
            let forms = try #require((rule as? [String: Any])?["count"] as? [String: String])
            texts[key] = forms.filter { !$0.key.hasPrefix("NS") }.mapValues { $0.replacing("%ld", with: "{count}") }
        }
        #expect(Set(texts.keys) == Set(ShareWord.allCases.map(\.rawValue)))
        for (key, text) in texts { #expect(text as? NSObject == catalog[key] as? NSObject, "\(key)") }
    }

    @Test func countsInRussian() throws {
        let text = notificationText(.share("a", songs: 3), in: try Translations.bundle("ru"), locale: Locale(identifier: "ru"))
        #expect(text.title == "bob поделился: 3 трека" && text.detail == "Paper Lanterns и ещё 2 · Static Harbor")
    }

    /// A check in the background opens the library by itself.
    @Test func aCheckInTheBackgroundTells() async throws {
        let stage = try await Stage { $0.notifications = [.share("a")] }
        stage.services.connection.settings.showsShareAlerts = true
        await stage.services.checkShares()
        #expect(stage.alerts.posted.isEmpty && stage.alerts.isPlanned)
        stage.core.answers.notifications.insert(.share("b"), at: 0)
        await stage.services.checkShares()
        #expect(stage.alerts.posted.map(\.id) == ["b"])
    }

    /// Over whatever page is open.
    @Test func aTapOpensTheMusic() async throws {
        let stage = try await Stage { $0.notifications = [.share("a")] }
        try await stage.show(MainScreen(account: stage.account))
        let root = try #require(stage.window?.rootViewController)
        root.present(UIHostingController(rootView: Text("Another page")), animated: false)
        stage.window?.makeKey()
        stage.services.alerts.opened = .init(id: "a", batchID: "batch-a")
        try await stage.settle()
        func stack(in controller: UIViewController?) -> UINavigationController? {
            controller as? UINavigationController ?? controller?.children.lazy.compactMap(stack).first
        }
        // Other tests may slow it down.
        for _ in 0..<40 where stack(in: root.presentedViewController)?.viewControllers.count != 2 { try await Task.sleep(for: .milliseconds(150)) }
        try await stage.settle()
        let pages = try #require(stack(in: root.presentedViewController))
        #expect(pages.viewControllers.count == 2)
        #expect(stage.services.alerts.opened == nil && stage.services.inbox.unread == 0)
        try stage.save("share-from-an-alert")
    }

    /// The page that had opened a sheet knows that it is closed.
    @Test func closedSheetsCanOpenAgain() async throws {
        let stage = try await Stage()
        let sheet = SheetState()
        try await stage.show(SheetPage(state: sheet))
        stage.window?.makeKey()
        for _ in 1...2 {
            sheet.isOpen = true
            try await stage.settle()
            #expect(stage.window?.rootViewController?.presentedViewController != nil)
            await closeSheets()
            try await stage.settle()
            #expect(!sheet.isOpen)
        }
    }
}

@MainActor @Observable private final class SheetState { var isOpen = false }

private struct SheetPage: View {
    @Bindable var state: SheetState
    var body: some View { ScrollView { Text("Below") }.sheet(isPresented: $state.isOpen) { ScrollView { Text("Above") } } }
}
