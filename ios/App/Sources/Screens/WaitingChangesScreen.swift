import SwiftUI

struct WaitingChangesScreen: View {
    let changes: [WaitingChange]
    let reload: () async -> Void
    @Environment(AppServices.self) private var services
    @State private var titles: [String: String] = [:]
    @State private var isTrying = false

    var body: some View {
        CardList {
            Section {
                ForEach(changes) { change in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(titles[change.songID] ?? "Song not in your library")
                        Text(change.text).role(.small).foregroundStyle(Palette.textSecondary)
                        if change.hasFailed {
                            SettingNote(text: SettingsWord.failed.text, isProblem: true, hasSign: true)
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            } footer: {
                if !changes.isEmpty { ListNote(SettingsWord.aboutPendingChanges.text) }
            }
            if changes.contains(where: \.hasFailed) {
                Button(SettingsWord.retry.text) { Task { await tryAgain() } }.disabled(isTrying)
            }
        }
        .overlay {
            if changes.isEmpty { Message(title: SettingsWord.pendingChanges.text, icon: "checkmark.circle", text: SettingsWord.nothingPending.text) }
        }
        .pageTop(SettingsWord.pendingChanges.text)
        .task(id: changes) {
            let songs = (try? await services.library.songs(ids: changes.map(\.songID))) ?? []
            titles = Dictionary(songs.map { ($0.id, $0.title) }) { first, _ in first }
        }
    }

    private func tryAgain() async {
        isTrying = true
        defer { isTrying = false }
        await services.retryChanges()
        await reload()
    }
}
