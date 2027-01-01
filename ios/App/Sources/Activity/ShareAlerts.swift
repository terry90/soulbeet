import BackgroundTasks
import Foundation
import Observation
import SoulbeetCore
import UserNotifications

struct ShareAlert: Equatable, Identifiable, Sendable {
    /// Of the notification.
    let id: String
    let batchID: String
    let title: String
    let detail: String
    /// Of several at once, only one makes a sound.
    let isSilent: Bool
}

/// The alerts of iOS.
protocol AlertCenter: Sendable {
    func isBlocked() async -> Bool
    /// iOS asks only once. After that, this answers what was chosen then.
    func ask() async -> Bool
    func post(_ alert: ShareAlert) async
    func shown() async -> [String]
    func remove(_ ids: [String])
    /// Asks iOS for a moment in the background. When it comes is up to iOS.
    func planCheck(_ isWanted: Bool)
}

/// Tells about music that others share while the app is not on screen.
@MainActor
@Observable
final class ShareAlerts {
    /// The alert that was tapped.
    var opened: OpenedShare?
    /// iOS lets no alerts of the app through.
    private(set) var isBlocked = false
    @ObservationIgnored var isOnScreen = false

    struct OpenedShare: Equatable, Identifiable {
        let id: String
        let batchID: String
    }

    private let settings: AppSettings
    private let center: any AlertCenter
    private let defaults: UserDefaults?
    /// The newest first. Nil until the first look, which finds only what was there before.
    private var seen: [String]? { didSet { defaults?.set(seen, forKey: Self.key) } }
    private static let key = "seenShares"

    init(settings: AppSettings, center: any AlertCenter, defaults: UserDefaults?) {
        self.settings = settings
        self.center = center
        self.defaults = defaults
        seen = defaults?.stringArray(forKey: Self.key)
    }

    var isOn: Bool { settings.showsShareAlerts && !isBlocked }
    /// The listener wants them, and only iOS stands in the way.
    var needsPermission: Bool { settings.showsShareAlerts && isBlocked }

    func turn(on: Bool) async {
        settings.showsShareAlerts = on
        guard on else { return center.remove(await center.shown()) }
        isBlocked = !(await center.ask())
    }

    /// It can change in the settings of iOS at any time.
    func checkPermission() async { isBlocked = await center.isBlocked() }

    /// Call when the app leaves the screen, and when a check begins: iOS grants only one at a time.
    func planCheck() { center.planCheck(settings.showsShareAlerts) }

    /// Call with every new list of the inbox.
    func received(_ items: [FfiUserNotification]) async {
        let old = seen
        seen = Array((items.map(\.id) + (old ?? []).filter { id in !items.contains { $0.id == id } }).prefix(200))
        // What was read or dismissed on another device needs no alert any more.
        let unread = Set(items.filter { $0.readAt == nil }.map(\.id))
        let gone = await center.shown().filter { !unread.contains($0) }
        if !gone.isEmpty { center.remove(gone) }
        guard let old, !isOnScreen, settings.showsShareAlerts else { return }
        // Only from the top: below it, something older can move up into the list.
        let new = items.prefix { !old.contains($0.id) }.filter { unread.contains($0.id) }
        for (index, item) in new.enumerated() {
            guard let share = item.sharePayload else { continue }
            let text = notificationText(item, in: AppLanguage.shared.bundle, locale: AppLanguage.shared.locale)
            await center.post(
                ShareAlert(id: item.id, batchID: share.batchId, title: text.title, detail: text.detail, isSilent: index > 0))
        }
    }

    /// For another account, everything starts again.
    func close() async {
        seen = nil
        opened = nil
        center.planCheck(false)
        center.remove(await center.shown())
    }
}

struct SystemAlerts: AlertCenter {
    static let check = (Bundle.main.bundleIdentifier ?? "") + ".shares"
    private var center: UNUserNotificationCenter { .current() }

    func isBlocked() async -> Bool { await center.notificationSettings().authorizationStatus == .denied }

    func ask() async -> Bool { (try? await center.requestAuthorization(options: [.alert, .sound])) ?? false }

    func post(_ alert: ShareAlert) async {
        let content = UNMutableNotificationContent()
        content.title = alert.title
        content.body = alert.detail
        content.sound = alert.isSilent ? nil : .default
        content.threadIdentifier = "shares"
        content.userInfo = ["batch": alert.batchID]
        try? await center.add(UNNotificationRequest(identifier: alert.id, content: content, trigger: nil))
    }

    func shown() async -> [String] { await center.deliveredNotifications().map(\.request.identifier) }

    func remove(_ ids: [String]) { center.removeDeliveredNotifications(withIdentifiers: ids) }

    func planCheck(_ isWanted: Bool) {
        guard isWanted else { return BGTaskScheduler.shared.cancel(taskRequestWithIdentifier: Self.check) }
        let request = BGAppRefreshTaskRequest(identifier: Self.check)
        request.earliestBeginDate = .now + 15 * 60
        try? BGTaskScheduler.shared.submit(request)
    }
}

/// iOS reports a tap as soon as the app has started, which can be before anything else is there.
@MainActor
final class AlertTaps: NSObject, UNUserNotificationCenterDelegate {
    static let shared = AlertTaps()
    var onTap: ((ShareAlerts.OpenedShare) -> Void)? {
        didSet {
            if let onTap, let waiting { onTap(waiting) }
            waiting = nil
        }
    }
    private var waiting: ShareAlerts.OpenedShare?

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
        withCompletionHandler completionHandler: @escaping () -> Void
    ) {
        let request = response.notification.request
        let batchID = request.content.userInfo["batch"] as? String
        if response.actionIdentifier == UNNotificationDefaultActionIdentifier, let batchID {
            let share = ShareAlerts.OpenedShare(id: request.identifier, batchID: batchID)
            Task { @MainActor in self.tapped(share) }
        }
        completionHandler()
    }

    func tapped(_ share: ShareAlerts.OpenedShare) {
        if let onTap { onTap(share) } else { waiting = share }
    }
}
