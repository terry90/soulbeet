import SwiftUI

/// The pages of Settings. Android has the same ones, except About.
enum SettingsPage: CaseIterable {
    case general, library, discovery, account, advanced, about
    /// Inside My Library. Only a search leads straight to it.
    case downloads

    static let first = allCases.filter { $0 != .downloads }

    var title: String {
        switch self {
        case .general: SettingsWord.general.text
        case .library: SettingsWord.library.text
        case .discovery: SettingsWord.discovery.text
        case .account: SettingsWord.account.text
        case .advanced: SettingsWord.advanced.text
        case .about: SettingsWord.about.text
        case .downloads: SettingsWord.downloads.text
        }
    }

    /// What is inside. For a page inside another one, where it is.
    var summary: String {
        switch self {
        case .general: SettingsWord.aboutGeneral.text
        case .library: SettingsWord.aboutLibrary.text
        case .discovery: SettingsWord.aboutDiscovery.text
        case .account: SettingsWord.aboutAccount.text
        case .advanced: SettingsWord.aboutAdvanced.text
        case .about: SettingsWord.aboutAbout.text
        case .downloads: SettingsWord.library.text
        }
    }

    /// The names of the settings on it, as the page shows them.
    var settings: [String] {
        switch self {
        case .general:
            ["Wi-Fi Quality", "Mobile Data Quality", "Balance Volume", "Endless", "Music Variety"]
                + (Look.supportsGlass ? ["Look"] : []) + ["Theme"]
        case .library: ["Offline Only", "Last Synced", "Waiting Changes"]
        case .discovery: ["Discovery Mixes"]
        case .account: ["User", "Server", "Sign Out"]
        case .advanced: ["Songs to Add", "Add When Left", "Count Plays"]
        case .about: ["Version", "License"]
        case .downloads: ["Concurrent Downloads", "Download Favorites"]
        }
    }

    /// Other names people may look for.
    fileprivate var otherNames: [String] {
        switch self {
        case .general: ["ReplayGain"]
        case .account: ["Log Out"]
        case .advanced: ["Scrobble"]
        default: []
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
        case .downloads: "arrow.down.circle"
        }
    }
}

/// A page that a search found, with the setting that fits the words.
struct SettingsHit: Equatable {
    let page: SettingsPage
    var setting: String?
}

/// Without words, the first pages. Otherwise a page that leads to another one comes after it.
func settingsFound(by words: String) -> [SettingsHit] {
    guard let words = words.unlessBlank else { return SettingsPage.first.map { SettingsHit(page: $0) } }
    let fits = { (name: String) in name.localizedStandardContains(words) }
    return SettingsPage.allCases.reversed().compactMap { page in
        if let setting = page.settings.first(where: fits) { return SettingsHit(page: page, setting: setting) }
        return fits(page.title) || page != .downloads && fits(page.summary) || page.otherNames.contains(where: fits) ? SettingsHit(page: page) : nil
    }
}

struct SettingsScreen: View {
    let account: Account
    @State var words = ""
    @Environment(\.dismiss) private var dismiss
    @FocusState private var isTyping: Bool

    var body: some View {
        NavigationStack {
            CardList {
                let hits = settingsFound(by: words)
                ForEach(hits, id: \.page) { hit in
                    Section {
                        NavigationLink(value: hit.page) { SettingsRow(page: hit.page, detail: hit.setting ?? hit.page.summary) }
                    }
                }
                if hits.isEmpty {
                    Text(SettingsWord.nothingFound.text).role(.body).foregroundStyle(Palette.textSecondary)
                        .listRowBackground(Color.clear)
                }
            }
            .listSectionSpacing(10)
            // The field has its own room below.
            .contentMargins(.top, 2, for: .scrollContent)
            .scrollDismissesKeyboard(.immediately)
            .pinnedAtTop {
                let search = SettingsWord.search.text
                SearchField(title: search, prompt: search, clear: SettingsWord.clearSearch.text, words: $words, isTyping: $isTyping)
            }
            .pageTop(SettingsWord.settings.text, .sheet) { Button(SettingsWord.done.text) { dismiss() } }
            .navigationDestination(for: SettingsPage.self) { page in
                switch page {
                case .general: GeneralSettings()
                case .library: LibrarySettings()
                case .discovery: DiscoverySettings()
                case .account: AccountSettings(account: account)
                case .advanced: AdvancedSettings()
                case .about: AboutPage()
                case .downloads: DownloadSettings()
                }
            }
        }
    }
}

private struct SettingsRow: View {
    let page: SettingsPage
    let detail: String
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
                Text(detail).role(.small).foregroundStyle(Palette.textSecondary)
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }
}
