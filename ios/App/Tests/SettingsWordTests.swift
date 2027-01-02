import Foundation
import Testing

@testable import Soulbeet

struct SettingsWordTests {
    @Test(arguments: Translations.languages) func saysTheSameAsTheCatalogs(language: String) throws {
        let catalog = try Translations.catalog(language)
        var texts = try Translations.table("Settings", "strings", language)
        for (key, rule) in try Translations.table("Settings", "stringsdict", language) {
            let forms = try #require((rule as? [String: Any])?["count"] as? [String: String])
            texts[key] = forms.filter { !$0.key.hasPrefix("NS") }.mapValues { $0.replacing("%ld", with: "{count}") }
        }
        #expect(Set(texts.keys) == Set(SettingsWord.allCases.map(\.rawValue)))
        for (key, text) in texts { #expect(text as? NSObject == catalog[key] as? NSObject, "\(key)") }
    }

    @Test(arguments: [("en", 1, "1 track"), ("en", 79, "79 tracks"), ("de", 2, "2 Titel"), ("ru", 21, "21 трек"), ("ru", 3, "3 трека"), ("ru", 45, "45 треков")])
    func countsInEveryLanguage(language: String, count: Int, text: String) throws {
        #expect(SettingsWord.tracks.text(count: count, in: try Translations.bundle(language), locale: Locale(identifier: language)) == text)
    }
}
