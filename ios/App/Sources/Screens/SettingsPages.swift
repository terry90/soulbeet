import SwiftUI

struct GeneralSettings: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        @Bindable var settings = services.connection.settings
        CardList {
            Section {
                ChoiceRow(title: "Wi-Fi Quality", selection: $settings.wifiQuality, options: StreamQuality.allCases.map { ($0, $0.name) })
                ChoiceRow(
                    title: "Mobile Data Quality", selection: $settings.mobileQuality, options: StreamQuality.allCases.map { ($0, $0.name) })
                ChoiceRow(title: "Balance Volume", selection: $settings.balance, options: Balance.allCases.map { ($0, $0.name) })
            } header: {
                ListHeading("Playback")
            } footer: {
                ListNote("Balance Volume makes loud songs quieter.")
            }
            EndlessSection()
            Section {
                // Older phones have only one look.
                if Look.supportsGlass {
                    ChoiceRow(title: "Look", selection: $settings.lookChoice, options: Look.allCases.map { ($0, $0.name) })
                }
                ChoiceRow(title: "Theme", selection: $settings.theme, options: Theme.allCases.map { ($0, $0.name) })
            } header: {
                ListHeading("Appearance")
            }
        }
        .pageTop(SettingsPage.general.title)
    }
}

struct LibrarySettings: View {
    @Environment(AppServices.self) private var services
    @State private var changes: [WaitingChange] = []

    var body: some View {
        CardList {
            Section {
                Switch(
                    "Offline Only",
                    isOn: Binding { services.connection.settings.isOfflineOnly } set: { services.sync.setOfflineOnly($0) })
            } footer: {
                ListNote("Offline Only plays downloaded music.")
            }
            Section {
                NavigationLink { DownloadSettings() } label: {
                    LabeledContent("Downloads", value: services.downloads.stats.map { sizeText($0.totalAudioBytes) } ?? "")
                }
            }
            if let last = services.sync.lastSync {
                Section { LabeledContent("Last Synced", value: last.formatted(.dateTime.hour().minute())) }
            }
            if !changes.isEmpty {
                Section {
                    NavigationLink {
                        WaitingChangesScreen(changes: changes, reload: loadChanges)
                    } label: {
                        LabeledContent("Waiting Changes", value: changes.count.formatted())
                    }
                }
            }
        }
        .pageTop(SettingsPage.library.title)
        .task(id: services.moment) { await loadChanges() }
    }

    private func loadChanges() async { changes = await services.waitingChanges() }
}

struct DownloadSettings: View {
    @Environment(AppServices.self) private var services
    @State private var favorites = 0

    var body: some View {
        @Bindable var settings = services.connection.settings
        CardList {
            Section {
                StorageRow()
                ChoiceRow(
                    title: "Concurrent Downloads", selection: $settings.concurrentDownloads,
                    options: AppSettings.downloadChoices.map { ($0, "\($0)") })
                Switch(
                    "Download Favorites",
                    isOn: Binding { services.downloads.keepsFavorites } set: { services.setKeepsFavorites($0) })
            } footer: {
                ListNote(
                    favorites == 0
                        ? "Downloads songs as you add them to your favorites. On Wi-Fi only."
                        : "Downloads your \(favorites == 1 ? "favorite" : "\(favorites) favorites") now, and new ones as you add them. On Wi-Fi only.")
            }
        }
        .pageTop(SettingsPage.downloads.title)
        .task(id: services.moment) { favorites = (try? await services.library.favorites().count) ?? 0 }
    }
}

struct DiscoverySettings: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let isOffered = services.mixSettings.isOffered
        CardList {
            if isOffered { Section { MixSettingsRows() } footer: { ListNote("For your whole account, on every device.") } }
        }
        .overlay {
            if !isOffered {
                Message(title: "No Discovery Mixes", icon: "safari", text: "Your server needs an update before it can make them.")
            }
        }
        .pageTop(SettingsPage.discovery.title)
        .task(id: services.connection.isOnline) { await services.mixSettings.load() }
    }
}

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
                LabeledContent("User", value: account.username)
                LabeledContent("Server", value: account.server.host() ?? "")
            }
            Section {
                Button("Sign Out", role: .destructive) { Task { await askToLeave() } }.foregroundStyle(Palette.red).disabled(isLeaving)
            }
        }
        .pageTop(SettingsPage.account.title)
        .question(SignInWord.signOutTitle.text, isPresented: $isAskingToLeave) {
            Button(SignInWord.cancel.text, role: .cancel) {}
            Button(SignInWord.signOut.text, role: .destructive) { Task { await leave() } }
        } message: {
            Text(lossText(loss))
        }
        .question("Could Not Sign Out", isPresented: Binding { error != nil } set: { if !$0 { error = nil } }) {
        } message: {
            Text(error ?? "")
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

struct AdvancedSettings: View {
    @Environment(AppServices.self) private var services
    @State private var playsError: String?

    var body: some View {
        let plays = services.discoveryPlays
        CardList {
            EndlessAmounts()
            Section {
                Switch("Count Plays", isOn: Binding { plays.isOn ?? false } set: { countPlays($0) })
                    .disabled(plays.isOn == nil || plays.isSaving || !services.connection.isOnline)
                if let playsError { Text(playsError).role(.small).foregroundStyle(Palette.gold) }
            } header: {
                ListHeading("Listening History")
            } footer: {
                ListNote("Counts Discovery songs, even if you drop them later. For your whole account, on every device.")
            }
        }
        .pageTop(SettingsPage.advanced.title)
        .task(id: services.connection.isOnline) { await plays.load() }
    }

    private func countPlays(_ on: Bool) {
        playsError = nil
        Task {
            do {
                try await services.discoveryPlays.set(on)
            } catch {
                playsError = "Not changed. \(plainText(error))"
            }
        }
    }
}

struct AboutPage: View {
    var body: some View {
        CardList {
            Section {
                LabeledContent("Version", value: version)
                NavigationLink("License") { LicenseScreen() }
            }
        }
        .pageTop(SettingsPage.about.title)
    }

    private var version: String {
        let info = Bundle.main.infoDictionary
        return "\(info?["CFBundleShortVersionString"] as? String ?? "") (\(info?["CFBundleVersion"] as? String ?? ""))"
    }
}

extension StreamQuality {
    fileprivate var name: String { bitRate.map { "MP3, \($0) kbps" } ?? "Original" }
}

extension Look {
    fileprivate var name: String {
        switch self {
        case .glass: "Liquid Glass"
        case .classic: "Classic"
        }
    }
}

struct LicenseScreen: View {
    /// The app, what it is built on, and its fonts.
    static let parts = [part("Soulbeet for iPhone by Rizwan Ahsan", text("LICENSE"))] + notices + [
        part("Font: Space Grotesk", text("SpaceGrotesk-OFL.txt")), part("Font: Commit Mono", text("CommitMono-OFL.txt")),
    ]

    /// Each part of the file starts with its title. A row of = stands between two parts.
    private static var notices: [(title: String, text: String)] {
        text("NOTICE").split(separator: /\n=+\n/).map { notice in
            let lines = notice.split(separator: "\n", maxSplits: 1)
            return part(String(lines[0]), lines.count > 1 ? String(lines[1]) : "")
        }
    }

    /// The files break their lines for a wide screen. Only empty lines separate paragraphs.
    private static func part(_ title: String, _ text: String) -> (title: String, text: String) {
        let paragraphs = text.trimmingCharacters(in: .newlines).components(separatedBy: "\n\n")
        return (title, paragraphs.map { $0.replacing("\n", with: " ") }.joined(separator: "\n\n"))
    }

    private static func text(_ file: String) -> String {
        Bundle.main.url(forResource: file, withExtension: nil).flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? ""
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                ForEach(Self.parts, id: \.title) { part in
                    Heading(part.title)
                    Text(part.text).role(.small)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding()
        }
        .pageTop("License")
    }
}
