import SoulbeetCore
import SwiftUI

struct GeneralSettings: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        @Bindable var settings = services.connection.settings
        let endless = services.endlessSettings
        CardList {
            Section {
                Switch(SettingsWord.keepVolume.text, isOn: $settings.keepsVolume)
                NavigationLink(value: SettingsPage.volume) {
                    Text(settings.balance.name).role(.small, weight: .medium).foregroundStyle(Palette.textSecondary)
                }
                .accessibilityLabel("\(SettingsWord.volumeMethod.text), \(settings.balance.name)")
            } header: {
                ScopeHeading(SettingsWord.thisDevice.text)
            }
            Section {
                Switch(
                    SettingsWord.keepPlaying.text, detail: SettingsWord.aboutKeepPlaying.text,
                    note: endless.note.map { SettingNote(text: $0.word.text, isProblem: $0.isProblem, hasSign: $0.isProblem) },
                    isOn: Binding { endless.now.enabled } set: { on in endless.change { $0.enabled = on } }
                )
                .disabled(!endless.canChange)
                if endless.canRetry {
                    RetryQueue().alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
                } else {
                    NavigationLink(SettingsPage.queue.title, value: SettingsPage.queue)
                }
                // The answers stand where the choices are.
                if endless.state == .conflict {
                    VStack(alignment: .leading, spacing: 10) {
                        Text(SettingsWord.variety.text)
                        ConflictAnswers()
                    }
                } else {
                    ChoiceRow(
                        title: SettingsWord.variety.text,
                        selection: Binding { endless.now.feel } set: { feel in endless.change { $0.feel = feel } },
                        options: [
                            (.tight, SettingsWord.familiar.text), (.balanced, SettingsWord.balanced.text),
                            (.adventurous, SettingsWord.adventurous.text),
                        ]
                    )
                    .disabled(!endless.canChange || !endless.now.enabled)
                }
            } header: {
                ScopeHeading(SettingsWord.yourAccount.text)
            }
            Section {
                // Older phones have only one look.
                if Look.supportsGlass {
                    ChoiceRow(title: SettingsWord.look.text, selection: $settings.lookChoice, options: Look.allCases.map { ($0, $0.name) })
                }
                ChoiceRow(title: SettingsWord.theme.text, selection: $settings.theme, options: Theme.allCases.map { ($0, $0.name) })
            } header: {
                ScopeHeading(SettingsWord.appearance.text)
            }
        }
        .pageTop(SettingsPage.general.title)
        .task(id: services.connection.isOnline) { await endless.load() }
    }
}

/// How the volume is kept consistent.
struct VolumeSettings: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        @Bindable var settings = services.connection.settings
        CardList {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    ChoiceRow(
                        title: SettingsWord.volumeMethod.text, selection: $settings.balance, options: Balance.allCases.map { ($0, $0.name) })
                    Text(settings.balance.detail).role(.small).foregroundStyle(Palette.textSecondary)
                }
            } header: {
                ScopeHeading(SettingsWord.thisDevice.text)
            }
        }
        .pageTop(SettingsPage.volume.title)
    }
}

/// When and how many songs are added, and which.
struct QueueSettings: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let endless = services.endlessSettings
        CardList {
            if let note = endless.note {
                Section {
                    VStack(alignment: .leading, spacing: 12) {
                        // Here nothing else tells that it needs an answer.
                        SettingNote(text: note.word.text, isProblem: note.isProblem || endless.state == .conflict, hasSign: note.isProblem)
                        if endless.state == .conflict { ConflictAnswers() } else if endless.canRetry { RetryQueue() }
                    }
                    .listRowBackground(Color.clear)
                } header: {
                    ScopeHeading(SettingsWord.yourAccount.text)
                }
            }
            Section {
                Group {
                    ChoiceRow(
                        title: SettingsWord.songsToAdd.text,
                        selection: Binding { endless.now.batchSize } set: { count in endless.change { $0.batchSize = count } },
                        options: (1...20).map { ($0, "\($0)") })
                    ChoiceRow(
                        title: SettingsWord.addWhenLeft.text,
                        selection: Binding { endless.now.triggerRemaining } set: { left in endless.change { $0.triggerRemaining = left } },
                        options: (1...10).map { ($0, "\($0)") })
                    Switch(
                        SettingsWord.previews.text, detail: SettingsWord.aboutPreviews.text,
                        isOn: Binding { endless.now.includeDiscovery } set: { on in endless.change { $0.includeDiscovery = on } })
                }
                .disabled(!endless.canChange)
            } header: {
                if endless.note == nil { ScopeHeading(SettingsWord.yourAccount.text) }
            }
        }
        .pageTop(SettingsPage.queue.title)
        .task(id: services.connection.isOnline) { await endless.load() }
    }
}

/// Whose choices count, after a change here and another one elsewhere.
private struct ConflictAnswers: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 8) { answers(width: nil) }
            VStack(spacing: 8) { answers(width: .infinity) }
        }
        .buttonStyle(OutlinedButton())
    }

    @ViewBuilder private func answers(width: CGFloat?) -> some View {
        let settings = services.endlessSettings
        Button { Task { await settings.settle(keepsMine: true) } } label: { Text(SettingsWord.keepMine.text).frame(maxWidth: width) }
        Button { Task { await settings.settle(keepsMine: false) } } label: { Text(SettingsWord.useAccount.text).frame(maxWidth: width) }
    }
}

private struct RetryQueue: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        Button(SettingsWord.retry.text) { Task { await services.endlessSettings.load(replay: true) } }.buttonStyle(OutlinedButton())
    }
}

extension EndlessSettings {
    var canChange: Bool { isKnown && state != .conflict }
    var canRetry: Bool { state == .failed || state == .unavailable && !isKnown }

    /// Why a choice is not the account's yet.
    var note: (word: SettingsWord, isProblem: Bool)? {
        switch state {
        case .conflict: (.queueConflict, false)
        case _ where isNotSaved: (.notSaved, true)
        case .offline: (.queueOffline, false)
        case .failed: (.queueFailed, true)
        case .unavailable where !isKnown: (.queueUnavailable, true)
        default: nil
        }
    }
}

extension Look {
    fileprivate var name: String {
        switch self {
        // Apple's name for it.
        case .glass: "Liquid Glass"
        case .classic: SettingsWord.classic.text
        }
    }
}
