import SwiftUI

/// What this iPhone downloads, then what the server does, in the order of Soulbeet's website.
enum ActivitySection: String, MenuSection {
    case downloads, transfers, imports, upgrades, history

    var title: String { rawValue.capitalized }

    var icon: String {
        switch self {
        case .downloads: "arrow.down.to.line"
        case .transfers: "arrow.down.circle"
        case .imports: "square.and.arrow.down"
        case .upgrades: "arrow.up.circle"
        case .history: "clock"
        }
    }
}

struct ActivityScreen: View {
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator

    var body: some View {
        Group {
            switch navigator.activity {
            case .downloads: DownloadsList()
            case .transfers: TransferList()
            case .imports: ImportsList()
            case .upgrades: UpgradesList()
            case .history: HistoryList()
            }
        }
        .pinnedAtTop { SectionMenu(section: Bindable(navigator).activity, note: note) }
        .pageTop("Activity", .first)
    }

    /// Tells the parts of the number on the tab apart.
    private func note(_ section: ActivitySection) -> String? {
        switch section {
        case .downloads: services.downloads.remaining > 0 ? "\(services.downloads.remaining) on the way" : nil
        case .transfers: services.transfers.note
        case .imports, .upgrades, .history: nil
        }
    }
}
