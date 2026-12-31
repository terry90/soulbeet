import AuthenticationServices
import SwiftUI

private let whereTheCodeIs = "On the Soulbeet website, open Settings > Account and choose Link a Device."

/// The first page: a code from another device, or which server.
struct SignInScreen: View {
    let model: SignInModel
    @State private var address = ""
    @State private var linking: LinkSheet.Way?
    @FocusState private var isInAddress: Bool

    var body: some View {
        NavigationStack {
            SignInPage(error: shownError, isAtItsEnd: isInAddress) {
                welcome
                SignInCard("Link from Another Device") {
                    Text(whereTheCodeIs).role(.small).foregroundStyle(Palette.textSecondary)
                    Button { link(.scan) } label: { WideLabel("Scan QR Code", icon: "qrcode.viewfinder") }
                        .buttonStyle(FilledButton())
                    Button { link(.type) } label: { WideLabel("Enter Pairing Code", icon: "keyboard") }
                        .buttonStyle(OutlinedButton())
                }
                .disabled(model.isWorking)
                SignInCard("Sign in with Server Address") {
                    AddressField(address: $address, isLast: true, submit: choose).focused($isInAddress).disabled(model.isWorking)
                    WorkButton(title: "Continue", isWorking: model.isWorking, action: choose).disabled(address.isEmpty)
                    ErrorNote(error: shownError)
                }
            }
            .page()
            .toolbar(.hidden, for: .navigationBar)
            .navigationDestination(isPresented: hasServer) { SignInForm(model: model) }
            .sheet(item: $linking, onDismiss: model.leaveServer) { way in
                LinkSheet(model: model, address: $address, way: way) { link in
                    linking = nil
                    model.scanned(link)
                }
            }
        }
        .signInQuestions(model, isInFront: linking == nil)
    }

    private var welcome: some View {
        VStack(alignment: .leading, spacing: 8) {
            Image(decorative: "Beet").resizable().scaledToFit().frame(width: 64, height: 64).padding(.bottom, 4)
            Text("Welcome to Soulbeet").role(.display).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
            Text("Connect to your home music server to play your songs and save favorites for offline listening.")
                .role(.small).foregroundStyle(Palette.textSecondary)
        }
        .padding(.top, 16).padding(.bottom, 4)
    }

    /// The other pages show their own.
    private var shownError: String? { model.server == nil && linking == nil ? model.error : nil }

    private var hasServer: Binding<Bool> {
        Binding { model.server != nil } set: { if !$0 { model.leaveServer() } }
    }

    private func link(_ way: LinkSheet.Way) {
        // What went wrong here has nothing to do with the code.
        model.leaveServer()
        linking = way
    }

    private func choose() {
        guard !address.isEmpty else { return }
        Task { await model.choose(typed: address) }
    }
}

/// Signs in with a code from another device: scanned, or typed together with the server address.
struct LinkSheet: View {
    enum Way: Identifiable {
        case scan, type
        var id: Self { self }
    }

    let model: SignInModel
    @Binding var address: String
    let way: Way
    let onLink: (PairingLink) -> Void
    @State private var isTyping = false
    /// Stays on after going back to the scanner, because a question can still come.
    @State private var hasTyped = false
    @State private var code = ""
    @FocusState private var isInCode: Bool
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            switch way {
            case .scan:
                CodeScannerPage(enterCode: enterCode, onLink: onLink)
                    .navigationDestination(isPresented: $isTyping) { typing(.pushed) }
            case .type: typing(.sheet)
            }
        }
        .interactiveDismissDisabled(model.isWorking)
        .signInQuestions(model, isInFront: way == .type || hasTyped)
    }

    private func typing(_ kind: PageKind) -> some View {
        SignInPage(error: model.error) {
            SignInCard {
                Text(whereTheCodeIs).role(.small).foregroundStyle(Palette.textSecondary)
                // The fields say their names themselves.
                Heading("Server Address").padding(.top, 4).accessibilityHidden(true)
                AddressField(address: $address, isLast: false) { isInCode = true }
                Heading("Pairing Code").padding(.top, 4).accessibilityHidden(true)
                TextField("", text: $code, prompt: hint("K7P4-M9X2"))
                    .textInputAutocapitalization(.characters)
                    .autocorrectionDisabled()
                    .focused($isInCode)
                    .submitLabel(.go)
                    .onSubmit(link)
                    .accessibilityLabel("Pairing Code")
                    .fieldBox()
                WorkButton(title: "Link Device", isWorking: model.isWorking, action: link)
                    .disabled(address.isEmpty || code.isEmpty)
                ErrorNote(error: model.error)
            }
            .disabled(model.isWorking)
        }
        .pageTop("Link This iPhone", kind) { Button("Cancel") { dismiss() }.disabled(model.isWorking) }
    }

    private func enterCode() {
        hasTyped = true
        isTyping = true
    }

    private func link() {
        guard !address.isEmpty, !code.isEmpty else { return }
        Task { await model.link(address: address, code: code) }
    }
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
        SignInPage(error: model.error) {
            if let name = model.browserName {
                Button { signIn(.browser) } label: { WideLabel("Continue with \(name)", icon: "person.badge.key") }
                    .buttonStyle(OutlinedButton())
                    .disabled(model.isWorking)
            }
            // Otherwise the first page has it.
            if cancel != nil {
                Button {
                    code = ""
                    isTypingCode = true
                } label: {
                    WideLabel("Enter Pairing Code", icon: "keyboard")
                }
                .buttonStyle(OutlinedButton())
                .disabled(model.isWorking)
            }
            SignInCard("Sign in with Password") {
                TextField("", text: $model.username, prompt: hint("Username"))
                    .textContentType(.username)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.next)
                    .onSubmit { isInPassword = true }
                    .accessibilityLabel("Username")
                    .fieldBox()
                PasswordField(password: $password, isFocused: $isInPassword, submit: signInWithPassword)
                WorkButton(title: "Sign In", isWorking: model.isWorking, action: signInWithPassword)
                    .disabled(model.username.isEmpty || password.isEmpty)
                ErrorNote(error: model.error)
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
            Text(whereTheCodeIs)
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

// MARK: Parts

/// Cards below each other. An error stands at the end, so nothing moves, and the page scrolls there.
private struct SignInPage<Content: View>: View {
    private static var end: String { "end" }
    let error: String?
    /// Typing in the last card: its button stays above the keyboard too.
    var isAtItsEnd = false
    @ViewBuilder let content: Content

    var body: some View {
        ScrollViewReader { page in
            ScrollView {
                VStack(alignment: .leading, spacing: 20) { content }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(16)
                    .id(Self.end)
            }
            .scrollBounceBehavior(.basedOnSize)
            .scrollDismissesKeyboard(.interactively)
            .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardDidShowNotification)) { _ in
                if isAtItsEnd { withAnimation { page.scrollTo(Self.end, anchor: .bottom) } }
            }
            .onChange(of: error) {
                guard let error else { return }
                AccessibilityNotification.Announcement(error).post()
                withAnimation { page.scrollTo(ErrorNote.id, anchor: .bottom) }
            }
        }
    }
}

private struct SignInCard<Content: View>: View {
    let title: String?
    @ViewBuilder let content: Content

    init(_ title: String? = nil, @ViewBuilder content: () -> Content) {
        self.title = title
        self.content = content()
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let title { Heading(title) }
            content
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(corner: Corner.lg)
    }
}

private struct ErrorNote: View {
    static let id = "error"
    let error: String?

    var body: some View {
        if let error {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: "exclamationmark.triangle").accessibilityHidden(true)
                Text(error).fixedSize(horizontal: false, vertical: true)
            }
            .role(.small).foregroundStyle(Palette.red)
            .id(Self.id)
        }
    }
}

/// An icon and a few words in the middle of a button as wide as its card.
private struct WideLabel: View {
    let title: String
    let icon: String

    init(_ title: String, icon: String) {
        self.title = title
        self.icon = icon
    }

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: icon).accessibilityHidden(true)
            Text(title)
        }
        .frame(maxWidth: .infinity)
    }
}

private struct AddressField: View {
    @Binding var address: String
    let isLast: Bool
    let submit: () -> Void

    var body: some View {
        TextField("", text: $address, prompt: hint("music.example.com"))
            .textContentType(.URL)
            .keyboardType(.URL)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .submitLabel(isLast ? .continue : .next)
            .onSubmit(submit)
            .accessibilityLabel("Server Address")
            .fieldBox()
    }
}

private struct PasswordField: View {
    @Binding var password: String
    let isFocused: FocusState<Bool>.Binding
    let submit: () -> Void
    @State private var isShown = false

    var body: some View {
        HStack(spacing: 0) {
            Group {
                if isShown {
                    TextField("", text: $password, prompt: hint("Password"))
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                } else {
                    SecureField("", text: $password, prompt: hint("Password"))
                }
            }
            .textContentType(.password)
            .focused(isFocused)
            .submitLabel(.go)
            .onSubmit(submit)
            .accessibilityLabel("Password")
            Button(isShown ? "Hide Password" : "Show Password", systemImage: isShown ? "eye.slash" : "eye") {
                let wasTyping = isFocused.wrappedValue
                isShown.toggle()
                // The other field is a new one.
                if wasTyping { Task { isFocused.wrappedValue = true } }
            }
            .labelStyle(.iconOnly)
            // Larger, it would not fit in the field.
            .font(.system(size: 17))
            .buttonStyle(.plain)
            .foregroundStyle(Palette.textMuted)
            .frame(width: 44, height: 44)
            .contentShape(.rect)
            // As large as a finger, without making the field larger.
            .padding(.trailing, -10).padding(.vertical, -8)
        }
        .fieldBox()
    }
}

private func hint(_ text: String) -> Text { Text(text).foregroundStyle(Palette.textMuted) }

extension View {
    fileprivate func fieldBox() -> some View {
        role(.body).foregroundStyle(Palette.text)
            .padding(.horizontal, 14).padding(.vertical, 8).frame(minHeight: 48).card(Palette.surfaceLow)
    }
}

/// Keeps its size while it works.
private struct WorkButton: View {
    let title: String
    let isWorking: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title).opacity(isWorking ? 0 : 1).frame(maxWidth: .infinity)
                .overlay { if isWorking { ProgressView() } }
        }
        .buttonStyle(FilledButton())
        .disabled(isWorking)
    }
}

extension View {
    /// Only the page in front can ask.
    fileprivate func signInQuestions(_ model: SignInModel, isInFront: Bool = true) -> some View {
        question(
            model.question?.title ?? "",
            isPresented: Binding { isInFront && model.question != nil } set: { if !$0, isInFront { model.question = nil } },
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
