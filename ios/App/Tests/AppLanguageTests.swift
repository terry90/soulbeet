import Foundation
import Observation
import Synchronization
import Testing

@testable import Soulbeet

struct AppLanguageTests {
    private func withDomain(_ saved: [String: Any] = [:], _ test: (String) throws -> Void) rethrows {
        let domain = "AppLanguageTests-\(UUID().uuidString)"
        UserDefaults.standard.setPersistentDomain(saved, forName: domain)
        defer { UserDefaults.standard.removePersistentDomain(forName: domain) }
        try test(domain)
    }

    @Test func aChoiceAppliesAtOnceAndStays() throws {
        try withDomain(["theme": "pureBlack"]) { domain in
            let language = AppLanguage(domain: domain)
            #expect(language.choice == nil)
            for (code, text) in [("de", "Allgemein"), ("fr", "Général"), ("en", "General")] {
                language.choice = code
                #expect(language.code == code && SettingsWord.general.text(in: language.bundle) == text)
                #expect(AppLanguage(domain: domain).choice == code)
            }
            language.choice = nil
            #expect(AppLanguage(domain: domain).choice == nil)
            // The other settings of the app lie in the same place.
            let left = try #require(UserDefaults.standard.persistentDomain(forName: domain))
            #expect(left.count == 1 && left["theme"] as? String == "pureBlack")
        }
    }

    /// iOS adds the region.
    @Test(arguments: [("de-US", "de"), ("ru-RU", "ru"), ("pt-BR", nil)] as [(String, String?)])
    func knowsWhatWasChosenInTheSettingsOfIOS(saved: String, choice: String?) {
        withDomain(["AppleLanguages": [saved]]) { #expect(AppLanguage(domain: $0).choice == choice) }
    }

    @Test func pagesHearOfAChange() {
        withDomain { domain in
            let language = AppLanguage(domain: domain)
            let heard = Mutex(false)
            withObservationTracking {
                _ = language.bundle
            } onChange: {
                heard.withLock { $0 = true }
            }
            language.choice = "es"
            #expect(heard.withLock { $0 })
        }
    }

    /// Only the words follow the language. The clock and the numbers are those of the phone.
    @Test(arguments: [("en", "en_GB", "15:30"), ("en", "de_DE", "15:30"), ("en", "en_US", "3:30 PM"), ("de", "en_US@hours=h23", "15:30"), ("ru", "ru_RU", "15:30")])
    func keepsTheClockOfThePhone(code: String, phone: String, time: String) throws {
        let locale = AppLanguage.locale(for: code, on: Locale(identifier: phone))
        var style = Date.FormatStyle.dateTime.hour().minute().locale(locale)
        style.timeZone = .gmt
        #expect(Date(timeIntervalSince1970: 15.5 * 3600).formatted(style).replacing("\u{202F}", with: " ") == time)
        #expect(locale.language.languageCode?.identifier == code && locale.region == Locale(identifier: phone).region)
    }

    @Test func countsInRussianEverywhere() throws {
        let bundle = try Translations.bundle("ru")
        for phone in ["ru_RU", "en_US"] {
            let locale = AppLanguage.locale(for: "ru", on: Locale(identifier: phone))
            #expect(SettingsWord.tracks.text(count: 3, in: bundle, locale: locale) == SettingsWord.tracks.text(count: 3, in: bundle, locale: Locale(identifier: "ru")))
        }
    }

    @Test func offersEveryTranslation() { #expect(Set(AppLanguage.choices.map(\.code)) == Set(Translations.languages)) }
}
