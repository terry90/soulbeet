import SwiftUI

struct AdvancedSettings: View {
    @Environment(AppServices.self) private var services
    @State private var playsError: String?

    var body: some View {
        let plays = services.discoveryPlays
        CardList {
            Section {
                NavigationLink(value: SettingsPage.volume) {
                    LabeledContent(SettingsPage.volume.title, value: services.connection.settings.balance.name)
                }
                NavigationLink(SettingsPage.queue.title, value: SettingsPage.queue)
            }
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
