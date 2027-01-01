import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

@MainActor
@Suite(.timeLimit(.minutes(1)))
struct PasswordChangeTests {
    private let bench: ServerBench
    private let change = PasswordChange()

    init() async throws { bench = try await ServerBench() }

    private func fill(_ current: String, _ new: String, _ again: String) {
        change.current = current
        change.new = new
        change.again = again
    }

    private var sent: [String] { bench.core.journal.all.filter { $0.hasPrefix("password") } }

    @Test(arguments: [
        ("", "b", "b", PasswordChange.Field.current, SettingsWord.enterCurrentPassword), ("a", " ", " ", .new, .enterNewPassword),
        ("a", "b", "c", .again, .passwordsDiffer),
    ])
    func checksTheFieldsFirst(current: String, new: String, again: String, field: PasswordChange.Field, word: SettingsWord) async {
        fill(current, new, again)
        #expect(await !change.send(with: bench.session))
        #expect(change.problem == .init(text: word.text, field: field) && sent.isEmpty)
        change.new = "d"
        #expect(change.problem == nil)
    }

    @Test func forgetsThePasswordsAfterwards() async {
        fill("a", "b", "b")
        #expect(await change.send(with: bench.session))
        #expect(sent == ["password a b"] && change.isDone && change.problem == nil)
        #expect(change.current.isEmpty && change.new.isEmpty && change.again.isEmpty)
        change.current = "x"
        #expect(!change.isDone)
    }

    /// The texts are those of `api/src/server_fns/user.rs`, `user/owner_password.rs` and `auth.rs`.
    @Test(arguments: [
        ("Wrong password.", PasswordChange.Field.current as PasswordChange.Field?, SettingsWord.wrongPassword),
        ("Choose a password other than the default one.", .new, .defaultPassword),
        ("Password cannot be empty", .new, .enterNewPassword),
        ("Could not change your password in Navidrome. Try again when it is available.", nil, .passwordNotInNavidrome),
        ("Navidrome did not answer, so nothing changed. Try again later.", nil, .passwordNotInNavidrome),
        ("Ask an admin to set a password in Settings > Users & Libraries. This removes any single sign-on link. You can link it again in Settings > Account.", nil, .noPassword),
    ])
    func explainsARefusal(said: String, field: PasswordChange.Field?, word: SettingsWord) async {
        fill("a", "b", "b")
        bench.core.answers.password = .failure(.ServerHttp(status: 409, body: said))
        #expect(await !change.send(with: bench.session))
        #expect(change.problem == .init(text: word.text, field: field) && change.current == "a" && !change.isWorking)
    }

    /// What the server writes into other errors is not for listeners.
    @Test(arguments: [
        (FfiError.ServerHttp(status: 500, body: "secret"), plainText(SignInError.server(500))),
        (.ServerHttp(status: 429, body: "secret"), plainText(SignInError.wait(nil))),
        (.ServerHttp(status: 404, body: ""), plainText(SignInError.notOffered)),
        (.Offline(detail: ""), SettingsWord.accountOffline.text), (.Http(detail: ""), plainText(FfiError.Http(detail: ""))),
    ])
    func explainsOtherErrors(error: FfiError, text: String) async {
        fill("a", "b", "b")
        bench.core.answers.password = .failure(error)
        #expect(await !change.send(with: bench.session))
        #expect(change.problem == .init(text: text))
    }
}
