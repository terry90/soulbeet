import Foundation
import Testing

@testable import Soulbeet

struct SettingsWordTests {
    @Test(arguments: Translations.languages) func saysTheSameAsTheCatalogs(language: String) throws {
        let catalog = try Translations.catalog(language)
        let texts = try Translations.table("Settings", "strings", language)
        #expect(Set(texts.keys) == Set(SettingsWord.allCases.map(\.rawValue)))
        for (key, text) in texts { #expect(text as? String == catalog[key] as? String, "\(key)") }
    }
}
