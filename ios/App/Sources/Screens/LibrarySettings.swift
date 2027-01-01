import SoulbeetCore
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
                    VStack(alignment: .leading, spacing: 3) {
                        LabeledContent(SettingsPage.downloads.title, value: room)
                        if services.downloads.pause == .limitReached {
                            SettingNote(text: SettingsWord.limitReached.text, isProblem: true, hasSign: true)
                        }
                    }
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
            Section { OneStarSwitch() }.listRowBackground(Palette.surface.overlay(Palette.redSurface))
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

    /// What is used, and of how much when there is a limit.
    private var room: String {
        guard let used = services.downloads.stats?.totalAudioBytes else { return "" }
        let limit = services.connection.settings.musicLimit.map { AppSettings.maxBytes(limit: $0) }
        return [used, limit].compactMap { $0.map { sizeText($0, locale: AppLanguage.shared.locale) } }.joined(separator: " / ")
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
        Switch(
            title, detail: detail, note: note,
            isOn: Binding { isOn ?? false } set: { on in Task { await preferences.set(choice, on) } }
        )
        .disabled(!services.connection.isOnline || !preferences.canChange(choice))
    }

    private var note: SettingNote? {
        let preferences = services.libraryPreferences
        return if !services.connection.isOnline {
            SettingNote(text: offline)
        } else if preferences.isMissing {
            SettingNote(text: SettingsWord.choicesFailed.text, isProblem: true, hasSign: true)
        } else {
            preferences.progress(of: choice) ?? (preferences.isOn(choice) == nil ? SettingNote(text: SettingsWord.loadingChoice.text) : nil)
        }
    }
}

/// Lets one star delete songs for good. What that means is always there, on and off.
private struct OneStarSwitch: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let preferences = services.libraryPreferences
        let isOnline = services.connection.isOnline
        VStack(alignment: .leading, spacing: 8) {
            Switch(
                SettingsWord.oneStar.text, isRisky: true,
                isOn: Binding { preferences.isOn(.oneStar) ?? false } set: { on in Task { await preferences.set(.oneStar, on) } }
            )
            .disabled(!isOnline || !preferences.canChange(.oneStar))
            SettingNote(text: SettingsWord.aboutOneStar.text)
            if !isOnline {
                SettingNote(text: SettingsWord.oneStarOffline.text)
            } else if let note = preferences.progress(of: .oneStar) {
                note
            } else if preferences.isUnsure(.oneStar) {
                SettingNote(text: SettingsWord.oneStarUnsure.text, isProblem: true, hasSign: true)
                // Otherwise the switch above has the same button.
                if !preferences.isMissing { RetryButton { await preferences.load() }.padding(.top, 4) }
            } else if preferences.isOn(.oneStar) == nil {
                SettingNote(text: SettingsWord.checkingOneStar.text)
            } else {
                SettingNote(text: SettingsWord.oneStarKeeps.text)
            }
        }
    }
}

extension LibraryPreferences {
    fileprivate func canChange(_ choice: Choice) -> Bool { isOn(choice) != nil && !isMissing && saving == nil }

    /// How the last change goes.
    fileprivate func progress(of choice: Choice) -> SettingNote? {
        if saving == choice { return SettingNote(text: SettingsWord.saving.text) }
        return notSaved == choice ? SettingNote(text: SettingsWord.notSaved.text, isProblem: true, hasSign: true) : nil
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

struct DownloadSettings: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        @Bindable var settings = services.connection.settings
        let qualities = StreamQuality.allCases.map { ($0, $0.name) }
        CardList {
            Section {
                LimitRow()
                ChoiceRow(
                    title: SettingsWord.concurrentDownloads.text, selection: $settings.concurrentDownloads,
                    options: AppSettings.downloadChoices.map { ($0, "\($0)") })
            } header: {
                ScopeHeading(SettingsWord.thisDevice.text)
            }
            Section {
                ChoiceRow(title: SettingsWord.wifi.text, selection: $settings.wifiQuality, options: qualities)
                ChoiceRow(title: SettingsWord.mobileData.text, selection: $settings.mobileQuality, options: qualities)
            } header: {
                ScopeHeading(SettingsWord.playbackQuality.text)
            }
            Section {
                automatic(SettingsWord.favorites.text, .starred)
                automatic(SettingsWord.driveMix.text, .driveMix)
                automatic(SettingsWord.weeklyRadar.text, .weeklyRadar)
                automatic(SettingsWord.seasonalMixes.text, .seasonalMixes)
            } header: {
                ScopeHeading(SettingsWord.automaticDownloads.text)
            } footer: {
                ListNote(SettingsWord.onWiFiOnly.text)
            }
        }
        .pageTop(SettingsPage.downloads.title)
    }

    private func automatic(_ title: String, _ target: FfiPinTarget) -> some View {
        let downloads = services.downloads
        return Switch(
            title,
            note: downloads.notSaved == target ? SettingNote(text: SettingsWord.downloadsNotSaved.text, isProblem: true, hasSign: true) : nil,
            isOn: Binding { downloads.keeps(target) } set: { on in Task { await downloads.choose(target, on) } })
    }
}

/// How much room all downloads may take. Kept music is never deleted for it: a limit below that is refused.
private struct LimitRow: View {
    @Environment(AppServices.self) private var services
    @Environment(\.scenePhase) private var scene
    @State private var available: UInt64?
    /// The choice on its way to the core.
    @State private var wanted: Int??
    @State private var problem: SettingsWord?

    private struct Request: Equatable {
        let used: UInt64?
        /// The user may have made room in another app.
        let scene: ScenePhase
    }

    var body: some View {
        let stats = services.downloads.stats
        VStack(alignment: .leading, spacing: 3) {
            ChoiceRow(
                title: SettingsWord.limit.text,
                selection: Binding { wanted ?? services.connection.settings.musicLimit } set: { limit in Task { await choose(limit) } },
                options: [(nil, SettingsWord.noLimit.text)]
                    + AppSettings.limitChoices.map { ($0, sizeText(AppSettings.maxBytes(limit: $0), locale: AppLanguage.shared.locale)) }
            )
            // Otherwise the title is cut off at the largest sizes.
            .fixedSize(horizontal: false, vertical: true)
            if let problem {
                SettingNote(text: problem.text, isProblem: true, hasSign: true)
            } else if services.downloads.pause == .limitReached {
                SettingNote(text: SettingsWord.limitReached.text, isProblem: true, hasSign: true)
            }
            if let stats {
                SettingNote(text: roomText(used: stats.totalAudioBytes, songs: Int(stats.cachedTrackCount), available: available))
            }
        }
        .task(id: Request(used: stats?.totalAudioBytes, scene: scene)) { available = services.downloads.available }
    }

    private func choose(_ limit: Int?) async {
        guard wanted == nil, limit != services.connection.settings.musicLimit else { return problem = nil }
        wanted = .some(limit)
        problem = nil
        do {
            try await services.downloads.setLimit(limit)
        } catch FfiError.AudioStorageFull {
            problem = .limitTooLow
        } catch {
            problem = .downloadsNotSaved
        }
        wanted = nil
    }
}

func roomText(used: UInt64, songs: Int, available: UInt64?, locale: Locale = AppLanguage.shared.locale) -> String {
    let used = SettingsWord.storageUsed.text(["used": sizeText(used, locale: locale), "tracks": SettingsWord.tracks.text(count: songs)])
    return ([used] + (available.map { [SettingsWord.storageFree.text(["free": sizeText($0, locale: locale)])] } ?? [])).joined(separator: " · ")
}

extension StreamQuality {
    fileprivate var name: String { bitRate.map { "MP3, \($0) kbps" } ?? SettingsWord.original.text }
}
