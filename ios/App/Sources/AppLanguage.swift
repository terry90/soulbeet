import Foundation
import Observation
import Synchronization

/// The language of the translated pages. iOS keeps the choice where its own setting for this app keeps it, so both always agree.
@Observable
final class AppLanguage: Sendable {
    static let shared = AppLanguage()
    /// Each in its own language.
    static let choices: [(code: String, name: String)] = [
        ("en", "English"), ("fr", "Français"), ("de", "Deutsch"), ("es", "Español"), ("ru", "Русский"),
    ]
    private static let key = "AppleLanguages"

    @ObservationIgnored private let now: Mutex<String?>
    @ObservationIgnored private let domain: String

    /// Other than the standard domain only for tests.
    init(domain: String? = nil) {
        self.domain = domain ?? Bundle.main.bundleIdentifier ?? ""
        let saved = UserDefaults.standard.persistentDomain(forName: self.domain)?[Self.key] as? [String]
        let code = saved?.first.flatMap { Locale(identifier: $0).language.languageCode?.identifier }
        now = Mutex(Self.choices.map(\.code).first { $0 == code })
    }

    /// Nil follows the iPhone. The texts change at once. What iOS itself shows for the app follows at the next start.
    var choice: String? {
        get {
            access(keyPath: \.choice)
            return now.withLock { $0 }
        }
        set {
            withMutation(keyPath: \.choice) {
                now.withLock { $0 = newValue }
                var saved = UserDefaults.standard.persistentDomain(forName: domain) ?? [:]
                saved[Self.key] = newValue.map { [$0] }
                UserDefaults.standard.setPersistentDomain(saved, forName: domain)
            }
        }
    }

    /// The language that applies.
    var code: String {
        if let choice { return choice }
        let wanted = UserDefaults.standard.stringArray(forKey: Self.key) ?? Locale.preferredLanguages
        return Bundle.preferredLocalizations(from: Self.choices.map(\.code), forPreferences: wanted).first ?? "en"
    }

    /// Holds the texts.
    var bundle: Bundle { Self.bundle(for: code) }

    static func bundle(for code: String) -> Bundle { Bundle.main.path(forResource: code, ofType: "lproj").flatMap(Bundle.init) ?? .main }

    /// For the plural forms.
    var locale: Locale { Self.locale(for: code) }

    /// The clock and the numbers stay those of the phone.
    static func locale(for code: String, on phone: Locale = .autoupdatingCurrent) -> Locale {
        var parts = Locale.Components(locale: phone)
        parts.languageComponents = Locale.Language.Components(languageCode: .init(code), region: phone.region)
        parts.hourCycle = phone.hourCycle
        return Locale(components: parts)
    }
}
