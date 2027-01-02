import SoulbeetCore
import SwiftUI

/// Over Home.
struct NotificationsScreen: View {
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @State private var path: [String]
    private let opened: ShareAlerts.OpenedShare?

    /// With the music of a tapped alert in front.
    init(opened: ShareAlerts.OpenedShare? = nil) {
        self.opened = opened
        _path = State(initialValue: opened.map { [$0.batchID] } ?? [])
    }

    var body: some View {
        let inbox = services.inbox
        let isOff = services.connection.settings.isOfflineOnly
        NavigationStack(path: $path) {
            Group {
                if !inbox.items.isEmpty {
                    PlainList {
                        if isOff {
                            ListNote("Offline Only is on, so this list may be old.").listRowSeparator(.hidden)
                        } else if let failure = inbox.failure {
                            Text(failure).foregroundStyle(Palette.red).listRowSeparator(.hidden)
                        }
                        ForEach(inbox.items, id: \.id) { row($0, isOff: isOff) }
                    }
                } else if isOff {
                    Message(title: "Offline Only Is On", icon: "wifi.slash", text: "Turn it off in Settings to see notifications.")
                } else if let failure = inbox.failure {
                    Message(title: "Could Not Load Your Notifications", icon: "exclamationmark.triangle", text: failure) {
                        Button("Try Again") { Task { await inbox.refresh() } }.buttonStyle(FilledButton())
                    }
                } else if inbox.isLoaded {
                    Message(
                        title: "All Caught Up", icon: "bell",
                        text: "Songs and albums shared with you will show up here.")
                } else {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
            .refreshable { await inbox.refresh() }
            .pageTop("Notifications", .sheet) {
                if inbox.unread > 0, !isOff {
                    Button("Mark All Read", systemImage: "checkmark") { Task { await inbox.markAllRead() } }
                }
                Button("Close", systemImage: "xmark") { dismiss() }
            }
            .navigationDestination(for: String.self) { batch in SharedMusicScreen(batchID: batch) { dismiss() } }
        }
        .task {
            await inbox.refresh()
            if let opened { await inbox.markRead(opened.id) }
        }
    }

    private func row(_ item: FfiUserNotification, isOff: Bool) -> some View {
        let words = notificationText(item)
        let isUnread = item.readAt == nil
        return Button {
            Task { await services.inbox.markRead(item.id) }
            if let batch = item.sharePayload?.batchId { path = [batch] }
        } label: {
            HStack(spacing: 12) {
                CoverView(id: item.sharePayload?.coverArtId, side: 48, icon: "bell")
                VStack(alignment: .leading, spacing: 3) {
                    Text(words.title).role(.body, weight: isUnread ? .semibold : .medium).foregroundStyle(Palette.text)
                    Text(words.detail).role(.small).foregroundStyle(Palette.textSecondary)
                    Text(ageText(item.createdAt)).role(.small).foregroundStyle(Palette.textMuted)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if isUnread { Circle().fill(Palette.green).frame(width: 9, height: 9).accessibilityLabel("Unread") }
            }
            .padding(.vertical, 4)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .swipeActions {
            if !isOff {
                Button("Dismiss") { Task { await services.inbox.dismiss(item.id) } }.tint(Palette.surfaceHighest)
            }
        }
    }
}
