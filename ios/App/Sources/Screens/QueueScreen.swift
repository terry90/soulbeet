import SoulbeetCore
import SwiftUI

struct QueueScreen: View {
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @State var editMode = EditMode.inactive

    var body: some View {
        let player = services.shown
        let upcoming = player.upcoming
        let first = player.queue.entries.count - upcoming.count
        let earlier = player.earlier
        let isOwn = services.remote.device == nil
        let rows = UpcomingRows(
            upcoming, in: player.queue,
            hasEndless: player.queue.current != nil && (!isOwn || services.endlessSettings.isKnown))
        NavigationStack {
            PlainList {
                if let current = player.queue.current {
                    Section { row(current) } header: { ListHeading("Playing") }
                }
                if !rows.all.isEmpty {
                    Section {
                        ForEach(rows.all) { item in
                            switch item {
                            case .song(let entry): row(entry)
                            case .endless: EndlessRow().moveDisabled(true).deleteDisabled(true)
                            }
                        }
                        .onMove(
                            perform: player.canReorder
                                ? { source, target in
                                    let move = rows.move(from: source, to: target)
                                    player.move(
                                        fromOffsets: IndexSet(move.source.map { $0 + first }), toOffset: move.target + first,
                                        claims: move.claims)
                                } : nil
                        )
                        .onDelete { offsets in
                            for id in offsets.compactMap({ rows.all[$0].id }) { player.remove(id) }
                        }
                    } header: {
                        if !rows.own.isEmpty { ListHeading(player.isOrderKnown ? "Next" : "Next, Shuffled") }
                    } footer: {
                        if !player.isOrderKnown, let name = services.otherDeviceName {
                            ListNote("\(name) decides which of these comes next.")
                        }
                    }
                }
                if !earlier.isEmpty {
                    Section {
                        ForEach(earlier) { row($0) }
                            .onDelete { offsets in for id in offsets.map({ earlier[$0].id }) { player.remove(id) } }
                    } header: {
                        ListHeading("Earlier")
                    }
                }
            }
            .pageTop("Queue", .sheet) {
                EditSwitch(mode: $editMode)
                // Another device decides about its own queue.
                if player.canReorder, player.queue.current != nil {
                    ActionMenu("More", systemImage: "ellipsis") {
                        SaveQueueButton()
                        if player.hasEndless, !services.endless.isPaused {
                            Button("New Suggestions", systemImage: "arrow.clockwise") { services.endless.refresh() }
                                .disabled(services.endless.isLooking)
                        }
                        Button("Clear Next", systemImage: "text.badge.xmark") { services.player.clearNext() }.disabled(upcoming.isEmpty)
                    }
                }
                Button("Close", systemImage: "xmark") { dismiss() }
            }
            .environment(\.editMode, $editMode)
            .overlay(alignment: .bottom) { NoticeView(isInPlayer: true) }
        }
        .playlistForms { _ in }
        .onChange(of: services.player.cleared) { _, count in
            guard let count else { return }
            AccessibilityNotification.Announcement(clearedText(count) + " Undo is possible for 5 seconds.").post()
        }
    }

    @ViewBuilder private func row(_ entry: PlayQueue.Entry) -> some View {
        if let song = services.shown.songs[entry.songID], !services.library.hidden.contains(song.id) {
            let isCurrent = entry.id == services.shown.queue.current?.id
            let reason = services.shown.queue.reasons[entry.id] ?? ""
            SongRow(song: song, isCurrent: isCurrent, hasMenu: false, note: reason.isEmpty ? nil : reason) {
                services.shown.jump(to: entry.id)
            }
        }
    }
}

private struct SaveQueueButton: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        // New songs may be dropped tomorrow.
        let songs = services.player.queuedSongs.filter { services.edits.pick(for: $0) == nil }
        if !songs.isEmpty {
            Button("Save as Playlist…", systemImage: "text.badge.plus") {
                let day = Date.now.formatted(.dateTime.day().month(.wide))
                services.playlists.form = .save(SongsToAdd(songs: songs, name: "Queue, \(day)"))
            }
        }
    }
}
