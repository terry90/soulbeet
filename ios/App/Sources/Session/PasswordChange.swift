import Foundation
import Observation
import SoulbeetCore

/// A new password, from its fields to the answer of the server.
@MainActor
@Observable
final class PasswordChange {
    enum Field { case current, new, again }

    struct Problem: Equatable {
        let text: String
        /// Nil when it belongs to none of the fields.
        var field: Field?
    }

    var current = "" { didSet { forget() } }
    var new = "" { didSet { forget() } }
    var again = "" { didSet { forget() } }
    private(set) var problem: Problem?
    private(set) var isWorking = false
    private(set) var isDone = false

    func send(with session: SessionService) async -> Bool {
        guard !isWorking else { return false }
        problem = mistake
        guard problem == nil else { return false }
        isWorking = true
        defer { isWorking = false }
        do {
            try await session.changePassword(from: current, to: new)
        } catch {
            problem = Self.problem(error)
            return false
        }
        (current, new, again) = ("", "", "")
        isDone = true
        return true
    }

    private var mistake: Problem? {
        if current.isEmpty { return Problem(text: SettingsWord.enterCurrentPassword.text, field: .current) }
        if new.unlessBlank == nil { return Problem(text: SettingsWord.enterNewPassword.text, field: .new) }
        return new == again ? nil : Problem(text: SettingsWord.passwordsDiffer.text, field: .again)
    }

    private func forget() {
        problem = nil
        isDone = false
    }

    /// Soulbeet tells its refusals apart only by their English text.
    private static func problem(_ error: any Error) -> Problem {
        switch error {
        case FfiError.ServerHttp(_, "Wrong password."): Problem(text: SettingsWord.wrongPassword.text, field: .current)
        case FfiError.ServerHttp(_, "Choose a password other than the default one."):
            Problem(text: SettingsWord.defaultPassword.text, field: .new)
        case FfiError.ServerHttp(_, "Password cannot be empty"): Problem(text: SettingsWord.enterNewPassword.text, field: .new)
        case FfiError.ServerHttp(status: 409, let said) where said.contains("Navidrome"): Problem(text: SettingsWord.passwordNotInNavidrome.text)
        case FfiError.ServerHttp(status: 409, let said) where said.hasPrefix("Ask an admin to set a password"):
            Problem(text: SettingsWord.noPassword.text)
        case FfiError.ServerHttp(status: 429, _): Problem(text: plainText(SignInError.wait(nil)))
        case FfiError.ServerHttp(status: 404, _): Problem(text: plainText(SignInError.notOffered))
        case FfiError.Offline: Problem(text: SettingsWord.accountOffline.text)
        default: Problem(text: plainText(error))
        }
    }
}
