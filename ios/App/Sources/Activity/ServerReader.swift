import Foundation
import SoulbeetCore

/// Asks the server for what the core has no functions for. It only reads.
struct ServerReader {
    let session: SessionService
    let connection: Connection

    /// Leaves out questions without a value.
    @MainActor
    func read<T: Decodable>(
        _ type: T.Type, _ path: String, _ query: [String: String?] = [:], patience: TimeInterval = 30
    ) async throws -> T {
        guard !connection.settings.isOfflineOnly else { throw FfiError.Offline(detail: "") }
        let items = query.compactMap { name, value in value.map { URLQueryItem(name: name, value: $0) } }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        do {
            let answer = try await session.get(path, query: items.sorted { $0.name < $1.name }, patience: patience)
            return try decoder.decode(type, from: answer)
        } catch is DecodingError {
            // To an address it does not know, the server answers with its website.
            throw SignInError.notOffered
        } catch SignInError.notSoulbeet {
            throw SignInError.notOffered
        }
    }
}
