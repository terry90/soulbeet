import SwiftUI

struct PasswordScreen: View {
    @State var change = PasswordChange()
    @Environment(AppServices.self) private var services
    @State var isShown = false
    @FocusState private var typing: PasswordChange.Field?

    var body: some View {
        CardList {
            Section { SettingNote(text: SettingsWord.aboutChangePassword.text).listRowBackground(Color.clear) }
            Section {
                field(.current, SettingsWord.currentPassword.text, $change.current)
                field(.new, SettingsWord.newPassword.text, $change.new)
                field(.again, SettingsWord.confirmPassword.text, $change.again)
            }
            .disabled(change.isWorking)
            Section {
                VStack(alignment: .leading, spacing: 12) {
                    Button(action: send) {
                        HStack(spacing: 8) {
                            if change.isWorking { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                            Text(SettingsWord.updatePassword.text)
                        }
                        .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(FilledButton())
                    .disabled(change.isWorking)
                    if let problem = change.problem, problem.field == nil {
                        SettingNote(text: problem.text, isProblem: true, hasSign: true).padding(.horizontal, 20)
                    } else if change.isDone {
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Image(systemName: "checkmark").accessibilityHidden(true)
                            Text(SettingsWord.passwordUpdated.text)
                        }
                        .role(.small).foregroundStyle(Palette.green).padding(.horizontal, 20)
                    }
                }
                .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
            }
        }
        .scrollDismissesKeyboard(.interactively)
        .pageTop(SettingsPage.password.title)
    }

    private func field(_ field: PasswordChange.Field, _ title: String, _ text: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).role(.small).foregroundStyle(Palette.textSecondary).accessibilityHidden(true)
            HStack(spacing: 0) {
                SecretInput(text: text, isShown: isShown)
                    .role(.body).foregroundStyle(Palette.text)
                    .textContentType(field == .current ? .password : .newPassword)
                    .focused($typing, equals: field)
                    .submitLabel(field == .again ? .go : .next)
                    .onSubmit { if field == .again { send() } else { typing = field == .current ? .new : .again } }
                    .accessibilityLabel(title)
                // One for all three.
                if field == .current {
                    EyeButton((isShown ? SettingsWord.hidePasswords : .showPasswords).text, isShown: isShown) {
                        let field = typing
                        isShown.toggle()
                        // The other field is a new one.
                        if let field { Task { typing = field } }
                    }
                    .padding(.trailing, -14)
                }
            }
            if let problem = change.problem, problem.field == field { SettingNote(text: problem.text, isProblem: true, hasSign: true) }
        }
    }

    private func send() {
        Task {
            guard await change.send(with: services.session) else {
                if let field = change.problem?.field { typing = field }
                if let problem = change.problem { AccessibilityNotification.Announcement(problem.text).post() }
                return
            }
            typing = nil
            AccessibilityNotification.Announcement(SettingsWord.passwordUpdated.text).post()
            // The music server can have a new password too.
            services.sync.syncSoon()
        }
    }
}
