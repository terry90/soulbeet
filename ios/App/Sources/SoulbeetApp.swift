import SwiftUI

@main
struct SoulbeetApp: App {
    @State private var services = AppServices()
    @Environment(\.scenePhase) private var phase

    init() { CoreStore.enterCachesFolder() }

    var body: some Scene {
        WindowGroup {
            // Unit tests run inside the app. They must not open the real library.
            if NSClassFromString("XCTestCase") == nil { content }
        }
        .onChange(of: phase, initial: true) {
            services.cast.isInFront = phase == .active
            services.screenChanged(isOnScreen: phase != .background)
        }
        .onChange(of: services.session.state) {
            services.sync.sessionChanged()
            services.devices.sessionChanged()
        }
    }

    private var content: some View {
        // Not a Group: that would start again with every other screen.
        ZStack {
            switch services.session.state {
            case .opening:
                ProgressView()
            case .signedOut:
                SignInScreen(model: services.signIn)
            case .signedIn(let account), .ended(let account):
                MainScreen(account: account)
            case .failed(let text):
                CannotOpenScreen(text: text)
            }
        }
        .appStyle()
        .environment(services)
        .task {
            services.connection.start()
            await services.session.start()
        }
    }
}

struct CannotOpenScreen: View {
    let text: String
    @Environment(AppServices.self) private var services
    @State private var isAskingToStartOver = false

    var body: some View {
        Message(title: "Could Not Open Your Library", icon: "exclamationmark.triangle", text: text + "\n\nNothing was deleted.") {
            VStack(spacing: 12) {
                Button("Try Again") { Task { await services.session.start() } }.buttonStyle(FilledButton())
                Button("Start Over", role: .destructive) { isAskingToStartOver = true }
                    .buttonStyle(.plain).foregroundStyle(Palette.red).frame(minHeight: 44)
            }
        }
        .question("Start Over?", isPresented: $isAskingToStartOver) {
            Button("Cancel", role: .cancel) {}
            // If this fails, the page above says why.
            Button("Delete and Start Over", role: .destructive) { try? services.session.startOver() }
        } message: {
            Text("This deletes the library, downloads and unsent changes on this iPhone. Your music on the server stays.")
        }
    }
}

extension View {
    /// What every page starts from.
    func appStyle() -> some View {
        frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Palette.canvas)
            .role(.body)
            .foregroundStyle(Palette.text)
            .tint(Palette.green)
            .preferredColorScheme(.dark)
    }
}
