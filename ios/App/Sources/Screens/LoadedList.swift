import SwiftUI

enum ListState: Equatable {
    case syncing, empty, offline, ready

    static func of(isEmpty: Bool, hasSynced: Bool, status: SyncService.Status) -> ListState {
        guard isEmpty else { return .ready }
        guard !hasSynced else { return .empty }
        return switch status {
        case .idle, .syncing: .syncing
        case .offline, .failed: .offline
        }
    }
}

/// Loads something from the library, loads it again after every sync, change and new order, and says why there is nothing.
struct Loaded<Value, Content: View>: View {
    let emptyText: String
    let emptyIcon: String
    var order: ListOrder?
    let load: () async throws -> Value
    let isEmpty: (Value) -> Bool
    @ViewBuilder let content: (Value) -> Content

    @Environment(AppServices.self) private var services
    @State private var value: Value?
    @State private var error: String?

    private struct Request: Equatable {
        let moment: AppServices.Moment
        let order: ListOrder?
    }

    var body: some View {
        ZStack {
            if let value, !isEmpty(value) {
                content(value)
            } else if let error {
                Message(title: "Could Not Read Your Library", icon: "exclamationmark.triangle", text: error)
            } else if value != nil {
                NothingHere(text: emptyText, icon: emptyIcon)
            } else {
                // Keeps the size of the page until there is something to show.
                Color.clear
            }
        }
        .refreshable { await services.sync.syncNow() }
        .task(id: Request(moment: services.moment, order: order)) {
            do {
                let new = try await load()
                guard !Task.isCancelled else { return }
                value = new
                error = nil
            } catch {
                self.error = plainText(error)
            }
        }
    }
}

/// Why a list is empty.
struct NothingHere<Actions: View>: View {
    let text: String
    let icon: String
    var explanation: String?
    @ViewBuilder var actions: Actions
    @Environment(AppServices.self) private var services

    var body: some View {
        switch ListState.of(isEmpty: true, hasSynced: services.hasSynced, status: services.sync.status) {
        case .syncing:
            VStack(spacing: 12) {
                ProgressView()
                Text("Getting your library").role(.body).foregroundStyle(Palette.textSecondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .offline:
            Message(
                title: "Not on Your iPhone Yet", icon: "wifi.slash",
                text: "Your library appears here once the server can be reached.")
        case .empty, .ready:
            Message(title: text, icon: icon, text: explanation) { actions }
        }
    }
}

extension NothingHere where Actions == EmptyView {
    init(text: String, icon: String, explanation: String? = nil) {
        self.init(text: text, icon: icon, explanation: explanation) {}
    }
}
