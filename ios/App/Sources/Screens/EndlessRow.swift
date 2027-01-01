import SoulbeetCore
import SwiftUI

/// In the queue, between the listener's own songs and those of Endless.
struct EndlessRow: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let player = services.shown
        VStack(alignment: .leading, spacing: 10) {
            Switch("Endless", isOn: Binding { player.hasEndless } set: { player.setEndless($0) }).role(.title)
            if player.hasEndless {
                // Another device looks for its songs itself.
                if services.remote.device == nil { EndlessFeelChoice() }
                if let status { Text(status).role(.small).foregroundStyle(Palette.textSecondary) }
            } else {
                Text("Adds similar songs when the queue runs low.").role(.small).foregroundStyle(Palette.textSecondary)
            }
        }
        .padding(.vertical, 6)
    }

    private var status: String? {
        if services.shown.queue.repeatMode != .off { return "Paused while Repeat is on." }
        guard services.remote.device == nil else { return nil }
        if services.endless.isLooking { return "Finding songs…" }
        return services.endless.isOut ? "No similar songs found." : nil
    }
}

private struct EndlessFeelChoice: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let settings = services.endlessSettings
        SegmentedChoice(
            title: "Music Variety",
            selection: Binding { settings.now.feel } set: { feel in settings.change { $0.feel = feel } },
            options: FfiEndlessFeel.choices)
    }
}

/// For the whole account.
struct EndlessSection: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let settings = services.endlessSettings
        Section {
            Group {
                Switch("Endless", isOn: Binding { settings.now.enabled } set: { on in settings.change { $0.enabled = on } })
                if settings.now.enabled {
                    ChoiceRow(
                        title: "Music Variety",
                        selection: Binding { settings.now.feel } set: { feel in settings.change { $0.feel = feel } },
                        options: FfiEndlessFeel.choices)
                }
            }
            .disabled(!settings.isKnown)
            EndlessProblem()
        } header: {
            ListHeading("Endless")
        } footer: {
            ListNote("Adds similar songs when the queue runs low. For your whole account, on every device.")
        }
        .task(id: services.connection.isOnline) { await settings.load() }
    }
}

/// When and how many songs Endless adds. For the whole account, too.
struct EndlessAmounts: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let settings = services.endlessSettings
        Section {
            Group {
                ChoiceRow(
                    title: "Songs to Add",
                    selection: Binding { settings.now.batchSize } set: { count in settings.change { $0.batchSize = count } },
                    options: (1...20).map { ($0, "\($0)") })
                ChoiceRow(
                    title: "Add When Left",
                    selection: Binding { settings.now.triggerRemaining } set: { left in
                        settings.change { $0.triggerRemaining = left }
                    }, options: (1...10).map { ($0, "\($0)") })
            }
            .disabled(!settings.isKnown)
            EndlessProblem()
        } header: {
            ListHeading("Endless")
        } footer: {
            ListNote("How many similar songs to add, and how many are left in the queue by then. For your whole account, on every device.")
        }
        .task(id: services.connection.isOnline) { await settings.load() }
    }
}

/// Why a choice is not the account's yet, with a way out.
private struct EndlessProblem: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let settings = services.endlessSettings
        if settings.state == .conflict {
            Text("Changed on another device.").role(.small).foregroundStyle(Palette.gold)
            Button("Keep Mine") { Task { await settings.settle(keepsMine: true) } }
            Button("Use Account’s") { Task { await settings.settle(keepsMine: false) } }
        } else if let problem {
            Text(problem).role(.small).foregroundStyle(Palette.gold)
        }
    }

    private var problem: String? {
        let settings = services.endlessSettings
        if settings.isNotSaved { return "Not changed. Please try again." }
        switch settings.state {
        case .failed: return "Your account could not be reached. Changes are sent later."
        case .unavailable where !settings.isKnown: return "Your account could not be reached."
        default: return nil
        }
    }
}

extension FfiEndlessFeel {
    static let choices: [(value: FfiEndlessFeel, name: String)] = [
        (.tight, "Familiar"), (.balanced, "Balanced"), (.adventurous, "Adventurous"),
    ]
}

/// The songs that follow, as rows: the listener's own, the row of Endless, and the songs it added.
struct UpcomingRows {
    enum Row: Identifiable {
        case song(PlayQueue.Entry)
        case endless

        var id: UUID? { if case .song(let entry) = self { entry.id } else { nil } }
    }

    let own: [PlayQueue.Entry]
    let added: [PlayQueue.Entry]
    let all: [Row]

    init(_ upcoming: [PlayQueue.Entry], in queue: PlayQueue, hasEndless: Bool) {
        own = upcoming.filter { !queue.isEndless($0.id) }
        added = upcoming.filter { queue.isEndless($0.id) }
        all = own.map(Row.song) + (hasEndless || !added.isEmpty ? [.endless] : []) + added.map(Row.song)
    }

    /// Where songs move among those that follow. What lands above the row of Endless becomes the listener's own.
    func move(from source: IndexSet, to target: Int) -> (source: IndexSet, target: Int, claims: Bool) {
        let place = { [count = own.count] (row: Int) in row > count ? row - 1 : row }
        return (IndexSet(source.map(place)), place(target), target <= own.count)
    }
}
