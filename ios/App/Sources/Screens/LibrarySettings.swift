import SwiftUI

struct LibrarySettings: View {
    @Environment(AppServices.self) private var services
    @State private var changes: [WaitingChange] = []

    var body: some View {
        let preferences = services.libraryPreferences
        let canRetry = preferences.isMissing && services.connection.isOnline
        CardList {
            Section {
                NavigationLink(value: SettingsPage.downloads) {
                    LabeledContent(SettingsPage.downloads.title, value: services.downloads.stats.map { sizeText($0.totalAudioBytes) } ?? "")
                }
                Switch(
                    SettingsWord.offlineOnly.text, detail: SettingsWord.aboutOfflineOnly.text,
                    isOn: Binding { services.connection.settings.isOfflineOnly } set: { services.sync.setOfflineOnly($0) })
            } header: {
                ScopeHeading(SettingsWord.thisDevice.text)
            }
            Section {
                AccountSwitch(
                    choice: .shares, title: SettingsWord.receiveShares.text, detail: SettingsWord.aboutReceiveShares.text,
                    offline: SettingsWord.sharesOffline.text
                )
                // Retry belongs to the words above it.
                .listRowSeparator(canRetry ? .hidden : .automatic, edges: .bottom)
                if canRetry {
                    RetryButton { await preferences.load() }.alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
                        .listRowSeparator(.hidden, edges: .top)
                }
                NavigationLink(SettingsWord.shareHistory.text) { SharedMusicHistory() }
            } header: {
                ScopeHeading(SettingsWord.yourAccount.text)
            }
            if preferences.isOn(.wordTiming) != nil {
                Section {
                    AccountSwitch(
                        choice: .wordTiming, title: SettingsWord.wordTiming.text, detail: SettingsWord.aboutWordTiming.text,
                        offline: SettingsWord.accountOffline.text)
                } header: {
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        ScopeHeading(SettingsWord.lyrics.text)
                        Spacer(minLength: 0)
                        ScopeHeading(SettingsWord.yourAccount.text)
                    }
                }
            }
            SyncSection(changes: changes, reload: loadChanges)
        }
        .pageTop(SettingsPage.library.title)
        .task(id: services.moment) { await loadChanges() }
        .task(id: services.connection.isOnline) { if services.connection.isOnline { await preferences.load() } }
    }

    private func loadChanges() async { changes = await services.waitingChanges() }
}

/// A choice of the account. Only the server can change it.
private struct AccountSwitch: View {
    let choice: LibraryPreferences.Choice
    let title: String
    let detail: String
    /// Why it cannot be changed without a connection.
    let offline: String
    @Environment(AppServices.self) private var services

    var body: some View {
        let preferences = services.libraryPreferences
        let isOn = preferences.isOn(choice)
        let isOnline = services.connection.isOnline
        Switch(
            title, detail: detail, note: note,
            isOn: Binding { isOn ?? false } set: { on in Task { await preferences.set(choice, on) } }
        )
        .disabled(!isOnline || isOn == nil || preferences.isMissing || preferences.saving != nil)
    }

    private var note: SettingNote? {
        let preferences = services.libraryPreferences
        return if !services.connection.isOnline {
            SettingNote(text: offline)
        } else if preferences.saving == choice {
            SettingNote(text: SettingsWord.saving.text)
        } else if preferences.isMissing {
            SettingNote(text: SettingsWord.choicesFailed.text, isProblem: true, hasSign: true)
        } else if preferences.notSaved == choice {
            SettingNote(text: SettingsWord.notSaved.text, isProblem: true, hasSign: true)
        } else if preferences.isOn(choice) == nil {
            SettingNote(text: SettingsWord.loadingChoice.text)
        } else {
            nil
        }
    }
}

/// What the server does not have yet, and when it was asked the last time.
private struct SyncSection: View {
    let changes: [WaitingChange]
    let reload: () async -> Void
    @Environment(AppServices.self) private var services

    var body: some View {
        let sync = services.sync
        let isOff = services.connection.settings.isOfflineOnly
        let failed = changes.count(where: \.hasFailed)
        Section {
            if !changes.isEmpty {
                NavigationLink {
                    WaitingChangesScreen(changes: changes, reload: reload)
                } label: {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(SettingsWord.pendingChanges.text)
                        SettingNote(
                            text: SettingsWord.pendingCount.text(["pending": "\(changes.count - failed)", "failed": "\(failed)"]),
                            isProblem: failed > 0)
                    }
                }
            }
            if let last = sync.lastSync {
                LabeledContent(
                    SettingsWord.lastSynced.text, value: last.formatted(.dateTime.hour().minute().locale(AppLanguage.shared.locale))
                )
                .listRowSeparator(isOff ? .automatic : .hidden, edges: .bottom)
            }
            // Nothing leaves the phone then.
            if !isOff {
                VStack(alignment: .leading, spacing: 12) {
                    if let problem { SettingNote(text: problem.text, isProblem: true, hasSign: true) }
                    Button {
                        Task {
                            await sync.syncNow()
                            await reload()
                        }
                    } label: {
                        Text(sync.status == .syncing ? SettingsWord.syncing.text : SettingsWord.refreshLibrary.text).frame(maxWidth: .infinity)
                    }
                    .buttonStyle(OutlinedButton()).disabled(sync.status == .syncing)
                }
                .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }.listRowSeparator(.hidden, edges: .top)
            }
        } header: {
            ScopeHeading(SettingsWord.librarySync.text)
        }
    }

    private var problem: SettingsWord? {
        switch services.sync.status {
        case .offline: .serverAway
        case .failed: .syncUnfinished
        case .idle, .syncing: nil
        }
    }
}
