import Foundation
import Testing

@testable import Soulbeet

@MainActor
struct AppSettingsTests {
    @Test func remembersEveryChoice() throws {
        let name = "AppSettingsTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        let settings = AppSettings(defaults: defaults)
        #expect(settings.wifiQuality == .original && settings.mobileQuality == .high)
        #expect(!settings.isOfflineOnly && settings.lookChoice == .glass)
        #expect(!AppSettings.isOfflineOnly(in: defaults))
        settings.wifiQuality = .medium
        settings.mobileQuality = .low
        settings.isOfflineOnly = true
        settings.lookChoice = .classic
        #expect(settings.theme == .midnight)
        settings.theme = .pureBlack
        #expect(settings.concurrentDownloads == 2 && !settings.showsLyricsInPlayer)
        settings.showsLyricsInPlayer = true
        settings.concurrentDownloads = 4
        #expect(settings.musicLimit == nil)
        settings.musicLimit = 8
        #expect(!settings.followsDevices)
        settings.followsDevices = true
        let next = AppSettings(defaults: defaults)
        #expect(next.wifiQuality == .medium && next.mobileQuality == .low)
        #expect(next.isOfflineOnly && next.lookChoice == .classic && next.theme == .pureBlack)
        #expect(AppSettings.isOfflineOnly(in: defaults))
        #expect(next.concurrentDownloads == 4 && next.showsLyricsInPlayer && next.followsDevices)
        #expect(next.musicLimit == 8 && AppSettings.maxBytes(in: defaults) == 8_000_000_000)
        next.musicLimit = nil
        #expect(AppSettings(defaults: defaults).musicLimit == nil && AppSettings.maxBytes(in: defaults) == UInt64(Int64.max))
        // Not one of the choices.
        defaults.set(3, forKey: "musicLimit")
        #expect(AppSettings(defaults: defaults).musicLimit == nil && AppSettings.maxBytes(in: defaults) == UInt64(Int64.max))
        for (saved, used) in [(0, 1), (9, 4)] {
            defaults.set(saved, forKey: "concurrentDownloads")
            #expect(AppSettings(defaults: defaults).concurrentDownloads == used)
        }
    }

    /// The switch brings back how the volume was kept consistent before.
    @Test func theVolumeSwitchRemembersItsMethod() throws {
        let name = "AppSettingsTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        defaults.set("album", forKey: "balance")
        let settings = AppSettings(defaults: defaults)
        #expect(settings.keepsVolume)
        settings.keepsVolume = false
        #expect(settings.balance == .off)
        let next = AppSettings(defaults: defaults)
        #expect(!next.keepsVolume)
        next.keepsVolume = true
        #expect(next.balance == .album)
        next.balance = .off
        next.keepsVolume = true
        #expect(next.balance == .album)
    }

    @Test(arguments: [(-4.5, -4.5), (6, 6), (9, 0), (.nan, 0)] as [(Double, Double)])
    func remembersAnAdjustmentInRange(saved: Double, used: Double) throws {
        let name = "AppSettingsTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        #expect(AppSettings(defaults: defaults).hasUsualVolume)
        AppSettings(defaults: defaults).volumeAdjustment = saved
        let settings = AppSettings(defaults: defaults)
        #expect(settings.volumeAdjustment == used && settings.hasUsualVolume == (used == 0))
        settings.balance = .off
        settings.restoreVolume()
        #expect(settings.hasUsualVolume && AppSettings(defaults: defaults).hasUsualVolume)
    }

    /// Who turned it off before the switch came gets the usual method.
    @Test func anOldOffHasAMethodToo() throws {
        let name = "AppSettingsTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        defaults.set("off", forKey: "balance")
        let settings = AppSettings(defaults: defaults)
        #expect(!settings.keepsVolume)
        settings.keepsVolume = true
        #expect(settings.balance == .automatic)
    }

    /// Until 0.6.8 mobile data began at 192 kbps. Only who chose that keeps it.
    @Test func anOldChoiceStays() throws {
        let name = "AppSettingsTests-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: name))
        defer { defaults.removePersistentDomain(forName: name) }
        defaults.set("medium", forKey: "mobileQuality")
        let settings = AppSettings(defaults: defaults)
        #expect(settings.mobileQuality == .medium && settings.wifiQuality == .original)
    }

    @Test func theNetworkDecidesTheQuality() {
        let connection = Connection()
        connection.settings.wifiQuality = .medium
        connection.settings.mobileQuality = .low
        connection.update(isOnline: true, isLimited: false)
        #expect(connection.quality == .medium)
        connection.update(isOnline: true, isLimited: true)
        #expect(connection.quality == .low)
    }

    @Test func offlineOnlyLooksLikeNoNetwork() {
        let connection = Connection()
        connection.update(isOnline: true, isLimited: false)
        #expect(connection.isOnline)
        connection.settings.isOfflineOnly = true
        #expect(!connection.isOnline)
        // iOS reports a change of the network meanwhile.
        connection.update(isOnline: true, isLimited: true)
        #expect(!connection.isOnline)
        connection.settings.isOfflineOnly = false
        #expect(connection.isOnline)
    }
}
