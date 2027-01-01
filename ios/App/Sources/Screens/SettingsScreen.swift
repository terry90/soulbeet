import SwiftUI

/// The pages of Settings. Android has the same ones, except About.
enum SettingsPage: CaseIterable {
    case general, library, discovery, account, advanced, about

    var title: String {
        switch self {
        case .general: "General"
        case .library: "My Library"
        case .discovery: "Discovery"
        case .account: "Account"
        case .advanced: "Advanced"
        case .about: "About"
        }
    }

    /// What is inside.
    var summary: String {
        switch self {
        case .general: "Playback and appearance"
        case .library: "Downloads, sharing and sync"
        case .discovery: "Mixes and new songs"
        case .account: "Server and sign-out"
        case .advanced: "Queue and listening history"
        case .about: "Version and license"
        }
    }

    var icon: String {
        switch self {
        case .general: "slider.horizontal.3"
        case .library: "music.note.list"
        case .discovery: "safari"
        case .account: "person.crop.circle"
        case .advanced: "gearshape"
        case .about: "info.circle"
        }
    }
}

struct SettingsScreen: View {
    let account: Account
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @State private var hasRefusedChanges = false

    var body: some View {
        NavigationStack {
            CardList {
                ForEach(SettingsPage.allCases, id: \.self) { page in
                    Section { NavigationLink(value: page) { row(page) } }
                }
            }
            .listSectionSpacing(10)
            .pageTop("Settings", .sheet) { Button("Done") { dismiss() } }
            .navigationDestination(for: SettingsPage.self) { page in
                switch page {
                case .general: GeneralSettings()
                case .library: LibrarySettings()
                case .discovery: DiscoverySettings()
                case .account: AccountSettings(account: account)
                case .advanced: AdvancedSettings()
                case .about: AboutPage()
                }
            }
        }
        .task(id: services.moment) { hasRefusedChanges = await services.waitingChanges().contains(where: \.hasFailed) }
    }

    @ViewBuilder private func row(_ page: SettingsPage) -> some View {
        if page == .library, hasRefusedChanges {
            SettingsRow(page: page, detail: "Some changes were not accepted yet.", isProblem: true)
        } else {
            SettingsRow(page: page, detail: page.summary)
        }
    }
}

private struct SettingsRow: View {
    let page: SettingsPage
    let detail: String
    var isProblem = false
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        HStack(spacing: 14) {
            // Large text needs the room.
            if !size.isAccessibilitySize {
                Image(systemName: page.icon).font(.system(size: 20)).foregroundStyle(Palette.textSecondary).frame(width: 28)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(page.title).role(.body).foregroundStyle(Palette.text)
                Text(detail).role(.small).foregroundStyle(isProblem ? Palette.gold : Palette.textSecondary)
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }
}
