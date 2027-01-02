import SwiftUI

struct UpgradesList: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        ServerList(section: .upgrades) {
            LoadedSection(.upgrades, title: "Archival FLAC Upgrades", list: services.activity.upgrades, empty: "No upgrades yet.") { item in
                ServerRow(title: item.title, detail: upgradeDetail(item), state: upgradeText(item.status), color: color(item.status))
            } footer: {
                ListNote("When you keep a song or add it to your favorites, the server can replace a compressed copy with a lossless one.")
                    .listRowSeparator(.hidden)
            }
        }
    }

    private func color(_ status: Upgrade.Status) -> Color {
        switch status {
        case .queued, .searching, .downloading: Palette.green
        case .failed: Palette.red
        case .completed, .alreadyLossless, .other: Palette.textSecondary
        }
    }
}

struct HistoryList: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        ServerList(section: .history) {
            SharedMusic()
            LoadedSection(.history, title: "Deleted songs", list: services.activity.deletions, empty: "No deletion history yet.") { item in
                ServerRow(title: item.title, detail: item.artist, state: deletionText(item), time: item.createdAt)
            }
        }
    }
}

/// What was shared with others, and what they shared.
struct SharedMusicHistory: View {
    var body: some View { ServerList(section: .history) { SharedMusic() }.pageTop(SettingsWord.shareHistory.text) }
}

private struct SharedMusic: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let activity = services.activity
        LoadedSection(.history, title: "Shared music", list: activity.shares, empty: emptyText) { item in
            ServerRow(
                title: item.title, detail: [item.artist, item.album].filter { !$0.isEmpty }.joined(separator: " · "),
                state: shareText(item, userID: userID), time: item.createdAt)
        } top: {
            SegmentedChoice(
                title: "Direction", selection: direction, options: ShareDirection.allCases.map { ($0, $0.title) }
            )
            .listRowSeparator(.hidden)
        } footer: {
            if activity.hasMoreShares {
                Button("Load More") { Task { await activity.loadMoreShares() } }
                    .role(.body, weight: .semibold).foregroundStyle(Palette.green).disabled(activity.isLoadingMore)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .accessibilityLabel("Load More Shared Music").listRowSeparator(.hidden)
            }
        }
    }

    private var direction: Binding<ShareDirection> {
        Binding { services.activity.direction } set: { new in Task { await services.activity.show(new) } }
    }

    private var emptyText: String {
        switch services.activity.direction {
        case .all: "No shared tracks yet."
        case .incoming: "No tracks have been shared with you yet."
        case .outgoing: "You have not shared any tracks yet."
        }
    }

    private var userID: String {
        switch services.session.state {
        case .signedIn(let account), .ended(let account): account.userID
        default: ""
        }
    }
}

/// Loads when it is opened, and again while the server works on something in it.
struct ServerList<Content: View>: View {
    let section: ActivitySection
    @ViewBuilder let content: Content
    @Environment(AppServices.self) private var services
    @Environment(\.scenePhase) private var phase

    private struct Request: Equatable {
        let isOnline: Bool
        let isOnScreen: Bool
    }

    var body: some View {
        let isOff = services.connection.settings.isOfflineOnly
        Group {
            if isOff {
                Message(
                    title: "Offline Only Is On", icon: "wifi.slash", text: "Turn it off in Settings to see \(section.title.lowercased()).")
            } else {
                PlainList { content }
            }
        }
        .refreshable { await services.activity.load(section) }
        // Music can keep the app running in the background.
        .task(id: Request(isOnline: services.connection.isOnline, isOnScreen: phase != .background)) {
            guard phase != .background, !services.connection.settings.isOfflineOnly else { return }
            await services.activity.load(section)
            // An import can start while the page is open.
            while true {
                do { try await Task.sleep(for: .seconds(10)) } catch { return }
                if services.activity.isWorking(section) { await services.activity.load(section) }
            }
        }
    }
}

struct LoadedSection<Item: Identifiable & Sendable, Line: View, Top: View, Footer: View>: View {
    let section: ActivitySection
    let title: String
    let list: ServerRows<Item>
    let empty: String
    let row: (Item) -> Line
    let top: Top
    let footer: Footer
    @Environment(AppServices.self) private var services

    init(
        _ section: ActivitySection, title: String, list: ServerRows<Item>, empty: String,
        @ViewBuilder row: @escaping (Item) -> Line, @ViewBuilder top: () -> Top = { EmptyView() },
        @ViewBuilder footer: () -> Footer = { EmptyView() }
    ) {
        self.section = section
        self.title = title
        self.list = list
        self.empty = empty
        self.row = row
        self.top = top()
        self.footer = footer()
    }

    var body: some View {
        Section {
            top
            if let failure = list.failure {
                VStack(alignment: .leading, spacing: 4) {
                    Text(failure).role(.body).foregroundStyle(Palette.red)
                    Button("Try Again") { Task { await services.activity.load(section) } }
                        .buttonStyle(.plain).role(.body, weight: .semibold).foregroundStyle(Palette.green).frame(minHeight: 44)
                }
                .listRowSeparator(.hidden)
            }
            if let rows = list.rows {
                if rows.isEmpty, list.failure == nil { ListNote(empty).listRowSeparator(.hidden) }
                ForEach(rows) { row($0) }
            } else if list.failure == nil {
                ProgressView().frame(maxWidth: .infinity).listRowSeparator(.hidden)
            }
            footer
        } header: {
            ListHeading(title)
        }
    }
}

struct ServerRow: View {
    let title: String
    let detail: String
    let state: String
    var time = ""
    var color = Palette.textSecondary
    var progress: Double?
    /// Why something that was asked of it did not work.
    var problem: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(title).role(.body, weight: .semibold).foregroundStyle(Palette.text).lineLimit(2)
            if !detail.isEmpty { Text(detail).role(.small).foregroundStyle(Palette.textSecondary) }
            let line = [state, ageText(time)].filter { !$0.isEmpty }.joined(separator: " · ")
            if !line.isEmpty { Text(line).role(.small).foregroundStyle(color) }
            if let problem { Text(problem).role(.small).foregroundStyle(Palette.red) }
            if let progress { ProgressView(value: progress).tint(Palette.green).padding(.top, 4).accessibilityHidden(true) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.vertical, 4)
        .accessibilityElement(children: .combine)
    }
}
