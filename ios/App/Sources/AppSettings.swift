import Foundation
import Observation

/// How streams arrive on this iPhone. Downloads and Cast speakers are not affected.
enum StreamQuality: String, CaseIterable {
    case original, high, medium, low

    /// In kbps. Nil for the original file.
    var bitRate: UInt32? {
        switch self {
        case .original: nil
        case .high: 320
        case .medium: 192
        case .low: 128
        }
    }
}

/// What the user chose for this phone. Settings of the account are on the server.
@MainActor
@Observable
final class AppSettings {
    var wifiQuality: StreamQuality { didSet { defaults?.set(wifiQuality.rawValue, forKey: "wifiQuality") } }
    var mobileQuality: StreamQuality { didSet { defaults?.set(mobileQuality.rawValue, forKey: "mobileQuality") } }
    var balance: Balance {
        didSet {
            defaults?.set(balance.rawValue, forKey: "balance")
            // Saved in both directions: whoever chose a method before the switch came has none saved yet.
            if let method = [balance, oldValue].first(where: { $0 != .off }) { lastBalance = method }
        }
    }
    /// How the volume was kept consistent the last time. It comes back with the switch.
    private var lastBalance: Balance { didSet { defaults?.set(lastBalance.rawValue, forKey: "lastBalance") } }
    var keepsVolume: Bool {
        get { balance != .off }
        set { if newValue != keepsVolume { balance = newValue ? lastBalance : .off } }
    }
    /// In decibels, on top of what keeps the volume consistent.
    var volumeAdjustment: Double { didSet { defaults?.set(volumeAdjustment, forKey: "volumeAdjustment") } }
    static let adjustments = -6.0...6
    var hasUsualVolume: Bool { balance == .automatic && volumeAdjustment == 0 }
    func restoreVolume() { (balance, volumeAdjustment) = (.automatic, 0) }
    /// For music that others share. iOS has to allow them, too.
    var showsShareAlerts: Bool { didSet { defaults?.set(showsShareAlerts, forKey: "showsShareAlerts") } }
    /// For mixes that suit the weather. iOS has to allow it, too.
    var usesPlaceForWeather: Bool { didSet { defaults?.set(usesPlaceForWeather, forKey: "usesPlaceForWeather") } }
    /// Nothing leaves the phone. For checks, the launch argument "-offlineOnly YES" does the same until the next start.
    var isOfflineOnly: Bool { didSet { defaults?.set(isOfflineOnly, forKey: "offlineOnly") } }
    /// While nothing plays here, the iPhone controls the device that plays.
    var followsDevices: Bool { didSet { defaults?.set(followsDevices, forKey: "followsDevices") } }
    var lookChoice: Look { didSet { defaults?.set(lookChoice.rawValue, forKey: "look") } }
    /// The look that applies on this phone.
    var look: Look { .shown(choice: lookChoice, supportsGlass: Look.supportsGlass) }
    var theme: Theme { didSet { defaults?.set(theme.rawValue, forKey: "theme") } }
    /// How many songs load at the same time.
    var concurrentDownloads: Int { didSet { defaults?.set(concurrentDownloads, forKey: "concurrentDownloads") } }
    /// How much room all downloads may take, in GB. Nil when only the phone limits them.
    var musicLimit: Int? { didSet { defaults?.set(musicLimit, forKey: "musicLimit") } }
    nonisolated static let limitChoices = [1, 2, 4, 8, 16, 32]
    /// The line that is sung, between the cover and the title.
    var showsLyricsInPlayer: Bool { didSet { defaults?.set(showsLyricsInPlayer, forKey: "lyricsInPlayer") } }
    static let downloadChoices = 1...4
    /// How other devices show this iPhone. iOS tells apps no better name.
    var deviceName: String { didSet { defaults?.set(deviceName, forKey: "deviceName") } }
    @ObservationIgnored private let defaults: UserDefaults?

    /// Without defaults, the choices last as long as this object.
    init(defaults: UserDefaults? = nil) {
        self.defaults = defaults
        wifiQuality = defaults?.string(forKey: "wifiQuality").flatMap(StreamQuality.init) ?? .original
        mobileQuality = defaults?.string(forKey: "mobileQuality").flatMap(StreamQuality.init) ?? .high
        let balance = defaults?.string(forKey: "balance").flatMap(Balance.init) ?? .automatic
        self.balance = balance
        // Before this was kept, only the choice itself is known.
        lastBalance = defaults?.string(forKey: "lastBalance").flatMap(Balance.init) ?? (balance == .off ? .automatic : balance)
        let adjustment = defaults?.double(forKey: "volumeAdjustment") ?? 0
        volumeAdjustment = Self.adjustments.contains(adjustment) ? adjustment : 0
        showsShareAlerts = defaults?.bool(forKey: "showsShareAlerts") ?? false
        usesPlaceForWeather = defaults?.bool(forKey: "usesPlaceForWeather") ?? false
        isOfflineOnly = defaults.map(Self.isOfflineOnly) ?? false
        followsDevices = defaults?.bool(forKey: "followsDevices") ?? false
        lookChoice = defaults?.string(forKey: "look").flatMap(Look.init) ?? .glass
        theme = defaults?.string(forKey: "theme").flatMap(Theme.init) ?? .midnight
        deviceName = defaults.map(Self.deviceName) ?? "iPhone"
        showsLyricsInPlayer = defaults?.bool(forKey: "lyricsInPlayer") ?? false
        musicLimit = defaults.flatMap(Self.musicLimit)
        let saved = defaults?.object(forKey: "concurrentDownloads") as? Int ?? 2
        concurrentDownloads = min(max(saved, Self.downloadChoices.lowerBound), Self.downloadChoices.upperBound)
    }

    nonisolated static func deviceName(in defaults: UserDefaults) -> String {
        defaults.string(forKey: "deviceName") ?? "iPhone"
    }

    private nonisolated static func musicLimit(in defaults: UserDefaults) -> Int? {
        let saved = defaults.integer(forKey: "musicLimit")
        return limitChoices.contains(saved) ? saved : nil
    }

    nonisolated static func maxBytes(in defaults: UserDefaults) -> UInt64 { maxBytes(limit: musicLimit(in: defaults)) }
    /// The core always wants a limit.
    nonisolated static func maxBytes(limit: Int?) -> UInt64 { limit.map { UInt64($0) * 1_000_000_000 } ?? UInt64(Int64.max) }

    nonisolated static func isOfflineOnly(in defaults: UserDefaults) -> Bool { defaults.bool(forKey: "offlineOnly") }
}
