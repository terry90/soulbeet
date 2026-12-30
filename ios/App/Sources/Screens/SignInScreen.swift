import AuthenticationServices
import SwiftUI

/// The first page: which server, or a code that names it.
struct SignInScreen: View {
    let model: SignInModel
    @State private var address = ""
    @State private var isScanning = false

    var body: some View {
        NavigationStack {
            CardList {
                Section {
                    TextField("music.example.com", text: $address)
                        .textContentType(.URL)
                        .keyboardType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .submitLabel(.continue)
                        .onSubmit(choose)
                        .disabled(model.isWorking)
                        .accessibilityLabel("Server address")
                } header: {
                    ListHeading("Server address")
                }
                WorkButton(title: "Continue", isWorking: model.isWorking, action: choose).disabled(address.isEmpty)
                if model.server == nil { ErrorSection(model: model) }
                Section {
                    Button("Scan a Code", systemImage: "qrcode.viewfinder") { isScanning = true }
                        .disabled(model.isWorking)
                } footer: {
                    ListNote("On the Soulbeet website, open Settings and choose Link a Device.")
                }
            }
            .pageTop("Soulbeet", .first)
            .navigationDestination(isPresented: hasServer) { SignInForm(model: model) }
            .sheet(isPresented: $isScanning) {
                CodeScannerSheet { link in
                    isScanning = false
                    model.scanned(link)
                }
            }
        }
        .signInQuestions(model)
    }

    private var hasServer: Binding<Bool> {
        Binding { model.server != nil } set: { if !$0 { model.leaveServer() } }
    }

    private func choose() { Task { await model.choose(typed: address) } }
}

/// The second page: who.
struct SignInForm: View {
    @Bindable var model: SignInModel
    /// For a sheet. Without it, the page has a button to go back.
    var cancel: (() -> Void)?
    @Environment(\.webAuthenticationSession) private var browser
    @State private var password = ""
    @State private var code = ""
    @State private var isTypingCode = false
    @FocusState private var isInPassword: Bool

    var body: some View {
        CardList {
            if let name = model.browserName {
                Section {
                    Button("Continue with \(name)", systemImage: "person.badge.key") { signIn(.browser) }
                        .disabled(model.isWorking)
                }
            }
            Section {
                TextField("Username", text: $model.username)
                    .textContentType(.username)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.next)
                    .onSubmit { isInPassword = true }
                    .accessibilityLabel("Username")
                SecureField("Password", text: $password)
                    .textContentType(.password)
                    .focused($isInPassword)
                    .submitLabel(.go)
                    .onSubmit(signInWithPassword)
                    .accessibilityLabel("Password")
            }
            WorkButton(title: "Sign In", isWorking: model.isWorking, action: signInWithPassword)
                .disabled(model.username.isEmpty || password.isEmpty)
            ErrorSection(model: model)
            Section {
                Button("Use a Pairing Code", systemImage: "number") {
                    code = ""
                    isTypingCode = true
                }
                .disabled(model.isWorking)
            }
        }
        .pageTop(model.server?.url.host() ?? "Sign In", cancel == nil ? .pushed : .sheet) {
            if let cancel { Button("Cancel", action: cancel) }
        }
        .question("Pairing Code", isPresented: $isTypingCode) {
            TextField("K7P4-M9X2", text: $code)
                .textInputAutocapitalization(.characters)
                .autocorrectionDisabled()
        } actions: {
            Button("Cancel", role: .cancel) {}
            Button("Sign In") { signIn(.code(code)) }
        } message: {
            Text("On the Soulbeet website, open Settings and choose Link a Device.")
        }
    }

    private func signInWithPassword() {
        guard !model.username.isEmpty, !password.isEmpty else { return }
        signIn(.password(username: model.username, password: password))
    }

    private func signIn(_ way: SignInModel.Way) {
        // Not in onAppear: the page has no window yet then, and the browser cannot open without one.
        model.openBrowser = { try await browser.open($0) }
        Task { await model.signIn(way) }
    }
}

/// Signs in again to an ended session, or to another account.
struct SignInAgainSheet: View {
    let model: SignInModel
    let account: Account
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            SignInForm(model: model) { dismiss() }
        }
        .signInQuestions(model)
        .task { await model.prepare(for: account) }
        .onDisappear { model.leaveServer() }
    }
}

private struct ErrorSection: View {
    let model: SignInModel

    var body: some View {
        if let error = model.error {
            Section {
                Label(error, systemImage: "exclamationmark.triangle")
                    .foregroundStyle(Palette.red)
            }
        }
    }
}

/// Keeps its size while it works.
private struct WorkButton: View {
    let title: String
    let isWorking: Bool
    let action: () -> Void

    var body: some View {
        Section {
            Button(action: action) {
                Text(title).opacity(isWorking ? 0 : 1).frame(maxWidth: .infinity)
                    .overlay { if isWorking { ProgressView() } }
            }
            .buttonStyle(FilledButton())
            .disabled(isWorking)
            .listRowInsets(EdgeInsets())
            .listRowBackground(Color.clear)
        }
    }
}

extension View {
    fileprivate func signInQuestions(_ model: SignInModel) -> some View {
        question(
            model.question?.title ?? "",
            isPresented: Binding { model.question != nil } set: { if !$0 { model.question = nil } },
            presenting: model.question
        ) { question in
            Button("Cancel", role: .cancel) { Task { await model.cancel(question) } }
            Button(question.answer, role: question.isDestructive ? .destructive : nil) {
                Task { await model.confirm(question) }
            }
        } message: { question in
            Text(question.message)
        }
    }
}

extension SignInModel.Question {
    fileprivate var title: String {
        switch self {
        case .exposed: "Not Encrypted"
        case .scanned(let link): "Sign In to \(link.server.url.host() ?? "This Server")?"
        case .replace: "Replace the Library?"
        }
    }

    var message: String {
        switch self {
        case .exposed(_, .password):
            "Others on the network can read your password. Use an https address if you can."
        case .exposed:
            "Others on the network can read your sign-in. Use an https address if you can."
        case .scanned(let link):
            link.server.isExposed
                ? "This server is not encrypted. Others on the network can read what you send."
                : "The code is for this server."
        case .replace(let signedIn, let loss):
            "You are signing in as \(signedIn.account.username), which is another account. \(lossText(loss))"
        }
    }

    fileprivate var answer: String {
        switch self {
        case .exposed: "Sign In Anyway"
        case .scanned: "Sign In"
        case .replace: "Replace"
        }
    }

    fileprivate var isDestructive: Bool {
        if case .replace = self { true } else { false }
    }
}
