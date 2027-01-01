import SwiftUI

struct AccountSettings: View {
    let account: Account
    @Environment(AppServices.self) private var services
    @State private var isLeaving = false
    @State private var loss: Loss?
    @State private var isAskingToLeave = false
    @State private var error: String?

    var body: some View {
        CardList {
            Section {
                LabeledContent(SettingsWord.user.text, value: account.username)
                LabeledContent(SettingsWord.server.text, value: account.server.host() ?? "")
            }
            let isOfflineOnly = services.connection.settings.isOfflineOnly
            Section {
                if !isOfflineOnly { NavigationLink(SettingsPage.password.title, value: SettingsPage.password) }
                NavigationLink(value: SettingsPage.link) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(SettingsPage.link.title)
                        SettingNote(text: isOfflineOnly ? SettingsWord.accountOffline.text : SettingsWord.aboutLinkDevice.text(["username": account.username]))
                    }
                }
                .disabled(isOfflineOnly)
            }
            Section {
                Button(SettingsWord.disconnect.text, role: .destructive) { Task { await askToLeave() } }
                    .foregroundStyle(Palette.red).disabled(isLeaving)
            }
        }
        .pageTop(SettingsPage.account.title)
        .question(SettingsWord.disconnectQuestion.text, isPresented: $isAskingToLeave) {
            Button(SignInWord.cancel.text, role: .cancel) {}
            Button(SettingsWord.disconnectNow.text, role: .destructive) { Task { await leave() } }
        } message: {
            Text(lossText(loss))
        }
        .question(SettingsWord.disconnect.text, isPresented: Binding { error != nil } set: { if !$0 { error = nil } }) {
        } message: {
            Text(SettingsWord.signOutFailed.text(["error": error ?? ""]))
        }
    }

    private func askToLeave() async {
        isLeaving = true
        defer { isLeaving = false }
        // A drop that can still be undone counts too.
        await services.edits.sendDrop()
        loss = await services.session.whatWouldBeLost()
        if loss?.isNothing == true { await leave() } else { isAskingToLeave = true }
    }

    private func leave() async {
        do { try await services.session.signOut() } catch { self.error = plainText(error) }
    }
}
