import Foundation
import Testing

@testable import Soulbeet

struct SignInWordTests {
    private static let languages = ["en", "fr", "de", "es", "ru"]
    private static let project = URL(filePath: #filePath).deletingLastPathComponent().appending(path: "../../..")

    private func bundle(_ language: String) throws -> Bundle {
        let path = try #require(Bundle.main.path(forResource: language, ofType: "lproj"))
        return try #require(Bundle(path: path))
    }

    /// The translations every Soulbeet client shares.
    private func catalog(_ language: String) throws -> [String: Any] {
        let folder = Self.project.appending(path: "locales/\(language)")
        return try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "json" }
            .reduce(into: [:]) { all, file in
                let texts = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any]
                all.merge(try #require(texts)) { $1 }
            }
    }

    private func table(_ name: String, _ type: String, _ language: String) throws -> [String: Any] {
        let path = try #require(bundle(language).path(forResource: name, ofType: type), "\(name).\(type), \(language)")
        return try #require(NSDictionary(contentsOfFile: path) as? [String: Any])
    }

    @Test(arguments: languages) func saysTheSameAsTheCatalogs(language: String) throws {
        let catalog = try catalog(language)
        var texts = try table("SignIn", "strings", language)
        for (key, rule) in try table("SignIn", "stringsdict", language) {
            let forms = try #require((rule as? [String: Any])?["count"] as? [String: String])
            texts[key] = forms.filter { !$0.key.hasPrefix("NS") }.mapValues { $0.replacing("%ld", with: "{count}") }
        }
        #expect(Set(texts.keys) == Set(SignInWord.allCases.map(\.rawValue)))
        for (key, text) in texts { #expect(text as? NSObject == catalog[key] as? NSObject, "\(key)") }

        let prompts = try table("InfoPlist", "strings", language)
        #expect(prompts["NSCameraUsageDescription"] as? String == catalog["ios.permission.camera"] as? String)
        #expect(prompts["NSLocalNetworkUsageDescription"] as? String == catalog["ios.permission.local_network"] as? String)
        #expect(prompts.count == 2)
    }

    /// iOS shows the ones in the project file when it has no translation.
    @Test func thePromptsAreTheOnesOfTheProject() throws {
        for (key, text) in try table("InfoPlist", "strings", "en") {
            #expect(Bundle.main.infoDictionary?[key] as? String == text as? String)
        }
    }

    @Test(arguments: [
        ("en", 1, "Too many attempts. Try again in 1 second."), ("en", 42, "Too many attempts. Try again in 42 seconds."),
        ("fr", 1, "Trop de tentatives. Réessayez dans 1 seconde."), ("de", 42, "Zu viele Versuche. Versuch es in 42 Sekunden erneut."),
        ("ru", 21, "Слишком много попыток. Попробуйте снова через 21 секунду."),
        ("ru", 42, "Слишком много попыток. Попробуйте снова через 42 секунды."),
        ("ru", 45, "Слишком много попыток. Попробуйте снова через 45 секунд."),
    ])
    func countsInEveryLanguage(language: String, seconds: Int, text: String) throws {
        #expect(SignInWord.waitSeconds.text(count: seconds, in: try bundle(language), locale: Locale(identifier: language)) == text)
    }

    @Test func fillsInNames() throws {
        #expect(SignInWord.scanTitle.text(["server": "a.example"], in: try bundle("de")) == "Bei a.example anmelden?")
    }

    /// A text typed here would stay English for everybody.
    @Test(arguments: ["SignInScreen", "SignInModel", "CodeScanner"]) func thePagesHoldNoTextsOfTheirOwn(file: String) throws {
        let source = try String(contentsOf: Self.project.appending(path: "ios/App/Sources/Screens/\(file).swift"), encoding: .utf8)
        let texts = source.matches(of: /"([A-Z][a-z][^"]*)"/).map { String($0.1) }
        #expect(texts.filter { $0 != "Beet" } == [])
    }
}
