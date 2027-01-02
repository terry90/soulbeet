import Foundation
import Testing

/// What the app and the shared catalogs say in each language.
enum Translations {
    static let languages = ["en", "fr", "de", "es", "ru"]
    static let project = URL(filePath: #filePath).deletingLastPathComponent().appending(path: "../../..")

    static func bundle(_ language: String) throws -> Bundle {
        let path = try #require(Bundle.main.path(forResource: language, ofType: "lproj"))
        return try #require(Bundle(path: path))
    }

    /// The translations every Soulbeet client shares.
    static func catalog(_ language: String) throws -> [String: Any] {
        let folder = project.appending(path: "locales/\(language)")
        return try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "json" }
            .reduce(into: [:]) { all, file in
                let texts = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any]
                all.merge(try #require(texts)) { $1 }
            }
    }

    static func table(_ name: String, _ type: String, _ language: String) throws -> [String: Any] {
        let path = try #require(bundle(language).path(forResource: name, ofType: type), "\(name).\(type), \(language)")
        return try #require(NSDictionary(contentsOfFile: path) as? [String: Any])
    }
}
