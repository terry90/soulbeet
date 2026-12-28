import Foundation
import SoulbeetCore

/// Asks the server to do what the core has no functions for. Nothing is sent a second time by itself.
struct ServerWriter {
    let session: SessionService
    let connection: Connection

    /// Throws a `ServerRefusal` when the server does not want to.
    @MainActor
    func post<T: Decodable>(
        _ type: T.Type, _ path: String, _ fields: some Encodable, patience: TimeInterval = 30
    ) async throws -> T {
        guard !connection.settings.isOfflineOnly else { throw FfiError.Offline(detail: "") }
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        do {
            let answer = try await session.post(path, body: try JSONEncoder().encode(fields), patience: patience)
            return try decoder.decode(type, from: answer)
        } catch is DecodingError {
            // To an address it does not know, the server answers with its website.
            throw SignInError.notOffered
        } catch SignInError.notSoulbeet {
            throw SignInError.notOffered
        }
    }
}

/// An answer without anything in it.
struct Nothing: Decodable {
    init(from decoder: any Decoder) throws {
        guard try decoder.singleValueContainer().decodeNil() else {
            throw DecodingError.dataCorrupted(.init(codingPath: [], debugDescription: "Something was there."))
        }
    }
}

extension ServerRefusal {
    /// Soulbeet's own word for what went wrong. Its text can hold paths, so it is never shown.
    var code: String? {
        struct Answer: Decodable {
            struct Content: Decodable { let ServerError: Failure? }
            struct Failure: Decodable { let details: Details? }
            struct Details: Decodable { let code: String? }
            let data: Content?
        }
        return try? JSONDecoder().decode(Answer.self, from: body).data?.ServerError?.details?.code
    }
}

enum Fate { case refused, notSent, unknown }

/// What became of a change that ended with an error. In doubt, the server may have made it.
func fate(of error: any Error) -> Fate {
    switch error {
    case let refusal as ServerRefusal: refusal.code != nil || refusal.status < 500 ? .refused : .unknown
    case FfiError.Offline, SignInError.sessionEnded: .notSent
    case let error as URLError:
        [.notConnectedToInternet, .cannotFindHost, .cannotConnectToHost, .dnsLookupFailed, .dataNotAllowed].contains(error.code)
            ? .notSent : .unknown
    default: .unknown
    }
}

func plainText(_ refusal: ServerRefusal) -> String {
    switch refusal.code {
    case "playlist_name_taken": "You already have a playlist with this name."
    case "playlist_changed": "This playlist has changed. Try again."
    case "playlist_not_found": "This playlist is no longer on the server."
    case "playlist_not_owner": "This playlist belongs to someone else."
    case "playlist_not_editable": "Soulbeet manages this playlist, so it cannot be changed here."
    case "playlist_not_written": "Navidrome did not save the change."
    default: plainText(SignInError.server(refusal.status) as any Error)
    }
}
