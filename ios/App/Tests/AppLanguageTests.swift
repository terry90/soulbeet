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

    @Test func offersEveryTranslation() { #expect(Set(AppLanguage.choices.map(\.code)) == Set(Translations.languages)) }
}
