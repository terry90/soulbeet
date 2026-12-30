import SoulbeetCore
import SwiftUI

/// What the server downloads into the library, in Activity and over Home.
struct TransferList: View {
    @Environment(AppServices.self) private var services
    @State private var asksAbout: FfiTransferGroup?
    @State private var matching: Matching?

    private struct Matching: Identifiable {
        let title: String
        let picker: MatchPicker
        var id: String { picker.item }
    }

    private static let sections: [(FfiTransferSection, String)] = [
        (.needsSource, "Needs a source"), (.needsMatch, "Needs a match"), (.needsAttention, "Needs attention"),
        (.failed, "Failed"), (.inProgress, "In progress"), (.completed, "Completed"),
    ]

    var body: some View {
        let transfers = services.transfers
        let isOff = services.connection.settings.isOfflineOnly
        let isLive = transfers.snapshot?.freshness == .live
        Group {
            if transfers.hasGroups {
                PlainList {
                    if let note = isOff ? "Offline Only is on, so this list may be old." : isLive ? nil : waitingText {
                        ListNote(note).listRowSeparator(.hidden)
                    }
                    if let failure = transfers.failure {
                        Text(failure).foregroundStyle(Palette.red).listRowSeparator(.hidden)
                    }
                    ForEach(Self.sections, id: \.1) { section, title in
                        let groups = transfers.groups(in: section)
                        if !groups.isEmpty {
                            Section {
                                ForEach(groups, id: \.groupId) { row($0, isCurrent: isLive && !isOff) }
                            } header: {
                                header(title, clears: section == .completed && transfers.hasHistory)
                            }
                        }
                    }
                }
            } else if isOff {
                Message(title: "Offline Only Is On", icon: "wifi.slash", text: "Turn it off in Settings to see transfers.")
            } else if isLive {
                Message(
                    title: "No Active Transfers", icon: "arrow.down.circle",
                    text: "Downloads you start from Search appear here with live progress.")
            } else if case .unanswered? = transfers.snapshot?.freshness {
                Message(title: "Not Connected", icon: "wifi.exclamationmark", text: waitingText)
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity).accessibilityLabel("Checking transfers")
            }
        }
        .refreshable { await transfers.refresh() }
        .task { await transfers.refresh() }
        .sheet(item: $matching) { MatchScreen(title: $0.title, picker: $0.picker) }
        .options(
            "Stop \(asksAbout.map { stoppable($0).count } ?? 0) downloads?",
            isPresented: Binding { asksAbout != nil } set: { if !$0 { asksAbout = nil } }
        ) {
            if let group = asksAbout {
                Button("Stop Downloads", role: .destructive) { Task { await transfers.stop(group) } }
            }
        } message: {
            if let group = asksAbout { Text("Songs of “\(group.title)” that are finished stay.") }
        }
    }

    private var waitingText: String { "Waiting for the latest transfer list." }

    private func header(_ title: String, clears: Bool) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack {
                ListHeading(title)
                Spacer(minLength: 8)
                if clears { clearButton }
            }
            .fixedSize(horizontal: false, vertical: true)
            VStack(alignment: .leading, spacing: 0) {
                ListHeading(title)
                if clears { clearButton }
            }
        }
    }

    private var clearButton: some View {
        Button("Clear History") { Task { await services.transfers.clearHistory() } }
            .role(.small, weight: .semibold).foregroundStyle(Palette.green).textCase(nil).lineLimit(1)
            .frame(minHeight: 44)
            .accessibilityHint("The music stays in your library.")
    }

    private func row(_ group: FfiTransferGroup, isCurrent: Bool) -> some View {
        let stops = isCurrent && !stoppable(group).isEmpty
        let removes = !stops && !group.removable.isEmpty
        let steps = transferSteps(group)
        let first = steps.first.flatMap { isCurrent && !isHeld($0, in: group) ? $0 : nil }
        let open = first.flatMap { step in [.pickSource, .chooseMatch, .editTags].contains(step) ? { start(step, group) } : nil }
        return TransferRow(
            group: group, songs: services.transfers.songs(of: group), text: services.transfers.text(of: group),
            isBusy: services.transfers.isBusy(group), open: open
        ) {
            if !steps.isEmpty {
                ActionMenu {
                    ForEach(steps, id: \.self) { step in
                        Button(name(of: step), systemImage: icon(of: step)) { start(step, group) }
                            .disabled(!isCurrent || isHeld(step, in: group))
                    }
                    if stops { Button("Stop", systemImage: "stop.fill") { stop(group) } }
                    if removes { Button("Remove from List", systemImage: "xmark") { remove(group) } }
                } label: {
                    Label("More for \(group.title)", systemImage: "ellipsis").frame(width: 44, height: 44).contentShape(.rect)
                }
            } else if stops {
                Button("Stop", systemImage: "stop.fill") { stop(group) }
            } else if removes {
                Button("Remove from List", systemImage: "xmark") { remove(group) }
            }
        }
        .swipeActions {
            if stops {
                Button("Stop", role: .destructive) { stop(group) }.tint(Palette.red)
            } else if removes {
                Button("Remove") { remove(group) }.tint(Palette.surfaceHighest)
            }
        }
    }

    private func stop(_ group: FfiTransferGroup) {
        if stoppable(group).count > 1 { asksAbout = group } else { Task { await services.transfers.stop(group) } }
    }

    private func start(_ step: FfiTransferAction, _ group: FfiTransferGroup) {
        let transfers = services.transfers
        switch step {
        case .pickSource: if let waiting = group.waiting { services.requests.choose(waiting) }
        case .tryAgain where group.waiting != nil: if let waiting = group.waiting { services.requests.askAgain(waiting) }
        case .removeFromList: Task { await transfers.dismissWaiting(group) }
        case .chooseMatch, .editTags:
            if let item = group.keptItem { matching = Matching(title: group.title, picker: transfers.matches(of: item)) }
        case .tryAgain, .matchAgain: Task { await transfers.importKept(group, as: .auto) }
        case .currentTags: Task { await transfers.importKept(group, as: .asIs) }
        case .checkLibrary, .stopDownloads, .details, .discard: break
        }
    }

    private func name(of step: FfiTransferAction) -> String {
        switch step {
        case .pickSource: "Choose a Source"
        case .tryAgain: "Try Again"
        case .matchAgain: "Try Matching Again"
        case .currentTags: "Import with Current Tags"
        case .removeFromList: "Remove from List"
        default: "Choose a Match"
        }
    }

    private func icon(of step: FfiTransferAction) -> String {
        switch step {
        case .pickSource: "slider.horizontal.3"
        case .tryAgain, .matchAgain: "arrow.clockwise"
        case .currentTags: "tag"
        case .removeFromList: "xmark"
        default: "checklist"
        }
    }

    private func remove(_ group: FfiTransferGroup) { Task { await services.transfers.remove(group) } }
}

private struct TransferRow<Action: View>: View {
    let group: FfiTransferGroup
    let songs: Int
    let text: String
    let isBusy: Bool
    /// What a tap on the row does. Nil: nothing.
    let open: (() -> Void)?
    @ViewBuilder let action: Action

    var body: some View {
        HStack(spacing: 12) {
            if let open {
                Button(action: open) { words }.buttonStyle(.plain).disabled(isBusy)
            } else {
                words
            }
            if isBusy {
                ProgressView().frame(width: 44, height: 44)
            } else {
                action.labelStyle(.iconOnly).buttonStyle(.plain).font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(Palette.textSecondary).frame(minWidth: 44, minHeight: 44).contentShape(.rect)
            }
        }
        .padding(.vertical, 4)
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(group.title).role(.body, weight: .semibold).foregroundStyle(Palette.text).lineLimit(2)
            Text(group.isAlbum && songs > 0 ? "\(group.artist) · \(songCount(songs))" : group.artist)
                .role(.small).foregroundStyle(Palette.textSecondary).lineLimit(2)
            Text(text).role(.small).foregroundStyle(color)
            if group.section == .inProgress, (1..<100).contains(group.percent) {
                ProgressView(value: Double(group.percent), total: 100).tint(Palette.green).padding(.top, 4)
                    .accessibilityHidden(true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(.rect)
        .accessibilityElement(children: .combine)
    }

    private var color: Color {
        switch group.section {
        case .failed: Palette.red
        case .needsSource, .needsMatch, .needsAttention: Palette.gold
        case .completed: Palette.textSecondary
        case .inProgress: Palette.green
        }
    }
}
