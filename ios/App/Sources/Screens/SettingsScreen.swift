import SwiftUI

struct SettingsScreen: View {
    let account: Account
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @State private var changes: [WaitingChange] = []
    @State private var favorites = 0
    @State private var playsError: String?
    @State private var isLeaving = false
    @State private var loss: Loss?
    @State private var isAskingToLeave = false
    @State private var error: String?

    var body: some View {
        NavigationStack {
            CardList {
                Section {
                    LabeledContent("User", value: account.username)
                    LabeledContent("Server", value: account.server.host() ?? "")
                    if let last = services.sync.lastSync {
                        LabeledContent("Last Synced", value: last.formatted(.dateTime.hour().minute()))
                    }
                } header: {
                    ListHeading("Account")
                }
                downloads
                playback
                EndlessSection()
                appearance
                discovery
                if !changes.isEmpty {
                    Section {
                        NavigationLink {
                            WaitingChangesScreen(changes: changes, reload: loadChanges)
                        } label: {
                            LabeledContent("Waiting Changes", value: changes.count.formatted())
                        }
                    }
                }
                Section {
                    LabeledContent("Version", value: version)
                    NavigationLink("License") { LicenseScreen() }
                } header: {
                    ListHeading("About")
                }
                Section {
                    Button("Sign Out", role: .destructive) { Task { await askToLeave() } }.foregroundStyle(Palette.red).disabled(isLeaving)
                }
            }
            .pageTop("Settings", .sheet) { Button("Done") { dismiss() } }
        }
        .task(id: services.moment) {
            await loadChanges()
            favorites = (try? await services.library.favorites().count) ?? 0
        }
        .question("Sign Out?", isPresented: $isAskingToLeave) {
            Button("Cancel", role: .cancel) {}
            Button("Sign Out", role: .destructive) { Task { await leave() } }
        } message: {
            Text(lossText(loss))
        }
        .question("Could Not Sign Out", isPresented: Binding { error != nil } set: { if !$0 { error = nil } }) {
        } message: {
            Text(error ?? "")
        }
    }

    private var downloads: some View {
        Section {
            StorageRow()
            ChoiceRow(
                title: "Concurrent Downloads",
                selection: Binding { services.connection.settings.concurrentDownloads } set: {
                    services.connection.settings.concurrentDownloads = $0
                }, options: AppSettings.downloadChoices.map { ($0, "\($0)") })
            Switch(
                "Download Favorites",
                isOn: Binding { services.downloads.keepsFavorites } set: { services.setKeepsFavorites($0) })
        } header: {
            ListHeading("Downloads")
        } footer: {
            ListNote(
                favorites == 0
                    ? "Downloads songs as you add them to your favorites. On Wi-Fi only."
                    : "Downloads your \(favorites == 1 ? "favorite" : "\(favorites) favorites") now, and new ones as you add them. On Wi-Fi only.")
        }
    }

    private var playback: some View {
        Section {
            qualityPicker("Wi-Fi Quality", \.wifiQuality)
            qualityPicker("Mobile Data Quality", \.mobileQuality)
            ChoiceRow(
                title: "Balance Volume",
                selection: Binding { services.connection.settings.balance } set: { services.connection.settings.balance = $0 },
                options: Balance.allCases.map { ($0, $0.name) })
            Switch(
                "Offline Only",
                isOn: Binding { services.connection.settings.isOfflineOnly } set: { services.sync.setOfflineOnly($0) })
        } header: {
            ListHeading("Playback")
        } footer: {
            ListNote("Balance Volume makes loud songs quieter. Offline Only plays downloaded music.")
        }
    }

    private func qualityPicker(_ title: String, _ setting: ReferenceWritableKeyPath<AppSettings, StreamQuality>) -> some View {
        let settings = services.connection.settings
        return ChoiceRow(
            title: title, selection: Binding { settings[keyPath: setting] } set: { settings[keyPath: setting] = $0 },
            options: StreamQuality.allCases.map { ($0, $0.name) })
    }

    /// Older phones have only one look.
    @ViewBuilder private var appearance: some View {
        if Look.supportsGlass {
            Section {
                ChoiceRow(
                    title: "Look",
                    selection: Binding { services.connection.settings.lookChoice } set: {
                        services.connection.settings.lookChoice = $0
                    }, options: Look.allCases.map { ($0, $0.name) })
            } header: {
                ListHeading("Appearance")
            } footer: {
                ListNote("Classic looks like Soulbeet on Android.")
            }
        }
    }

    private var discovery: some View {
        let plays = services.discoveryPlays
        return Section {
            MixSettingsRows()
            Switch("Count Plays", isOn: Binding { plays.isOn ?? false } set: { countPlays($0) })
                .disabled(plays.isOn == nil || plays.isSaving || !services.connection.isOnline)
            if let playsError { Text(playsError).role(.small).foregroundStyle(Palette.gold) }
        } header: {
            ListHeading("Discovery")
        } footer: {
            ListNote("For your whole account, on every device.")
        }
        .task(id: services.connection.isOnline) {
            async let mixes: Void = services.mixSettings.load()
            await plays.load()
            await mixes
        }
    }

    private var version: String {
        let info = Bundle.main.infoDictionary
        return "\(info?["CFBundleShortVersionString"] as? String ?? "") (\(info?["CFBundleVersion"] as? String ?? ""))"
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

    private func loadChanges() async { changes = await services.waitingChanges() }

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
