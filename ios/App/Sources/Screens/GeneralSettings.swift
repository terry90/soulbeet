import SoulbeetCore
import SwiftUI

struct GeneralSettings: View {
    @Environment(AppServices.self) private var services
    @Environment(\.scenePhase) private var phase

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
                // Retry belongs to the words above it.
                .listRowSeparator(endless.canRetry ? .hidden : .automatic, edges: .bottom)
                if endless.canRetry {
                    RetryButton { await endless.load(replay: true) }.alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }.listRowSeparator(.hidden, edges: .top)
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
                ChoiceRow(
                    title: SettingsWord.language.text,
                    selection: Binding { AppLanguage.shared.choice } set: { AppLanguage.shared.choice = $0 },
                    options: [(nil, SettingsWord.languageAuto.text)] + AppLanguage.choices.map { ($0.code, $0.name) })
                // Older phones have only one look.
                if Look.supportsGlass {
                    ChoiceRow(title: SettingsWord.look.text, selection: $settings.lookChoice, options: Look.allCases.map { ($0, $0.name) })
                }
                ChoiceRow(title: SettingsWord.theme.text, selection: $settings.theme, options: Theme.allCases.map { ($0, $0.name) })
            } header: {
                ScopeHeading(SettingsWord.appearance.text)
            }
            Section {
                Switch(
                    SettingsWord.alerts.text, detail: (services.alerts.needsPermission ? SettingsWord.alertsBlocked : .aboutAlerts).text,
                    isOn: Binding { services.alerts.isOn } set: { on in Task { await services.alerts.turn(on: on) } })
                if services.alerts.needsPermission {
                    PhoneSettingsButton()
                }
            }
        }
        .pageTop(SettingsPage.general.title)
        .task(id: services.connection.isOnline) { await endless.load() }
        // Also on the way back from the settings of iOS.
        .task(id: phase) { await services.alerts.checkPermission() }
    }
}

/// Leads to what only iOS can allow.
struct PhoneSettingsButton: View {
    @Environment(\.openURL) private var openURL

    var body: some View {
        Button {
            if let page = URL(string: UIApplication.openSettingsURLString) { openURL(page) }
        } label: {
            HStack(spacing: 8) {
                Text(SettingsWord.openPhoneSettings.text).frame(maxWidth: .infinity, alignment: .leading)
                Image(systemName: "chevron.forward").font(.footnote.weight(.semibold)).foregroundStyle(Palette.textMuted)
                    .accessibilityHidden(true)
            }
        }
    }
}

/// How the volume is kept consistent.
struct VolumeSettings: View {
    @Environment(AppServices.self) private var services
    @State private var isAskingToRestore = false

    var body: some View {
        @Bindable var settings = services.connection.settings
        CardList {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    ChoiceRow(
                        title: SettingsWord.volumeMethod.text, selection: $settings.balance, options: Balance.allCases.map { ($0, $0.name) })
                    Text(settings.balance.detail).role(.small).foregroundStyle(Palette.textSecondary)
                }
                AdjustmentSlider(decibels: $settings.volumeAdjustment).disabled(settings.balance == .off)
            } header: {
                ScopeHeading(SettingsWord.thisDevice.text)
            }
            if !settings.hasUsualVolume {
                RestoreButton(isAsking: $isAskingToRestore)
            }
        }
        .pageTop(SettingsPage.volume.title)
        .question(SettingsWord.askRestore.text, isPresented: $isAskingToRestore) {
            Button(SettingsWord.cancel.text, role: .cancel) {}
            Button(SettingsWord.save.text) { settings.restoreVolume() }
        } message: {
            Text("\(SettingsWord.volumeMethod.text) · \(Balance.automatic.name)\n\(SettingsWord.adjustment.text) · 0 dB")
        }
    }
}

/// In steps of half a decibel.
private struct AdjustmentSlider: View {
    @Binding var decibels: Double
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let range = AppSettings.adjustments
        let width = range.upperBound - range.lowerBound
        VStack(alignment: .leading, spacing: 4) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) {
                    Text(SettingsWord.adjustment.text)
                    Spacer(minLength: 0)
                    value
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text(SettingsWord.adjustment.text)
                    value
                }
            }
            LevelSlider(
                value: Binding { (decibels - range.lowerBound) / width } set: { place in
                    let chosen = ((range.lowerBound + place * width) * 2).rounded() / 2
                    if chosen != decibels { decibels = chosen }
                })
        }
        .opacity(isEnabled ? 1 : 0.5)
        // The slider itself would read out a percentage.
        .accessibilityElement()
        .accessibilityLabel(SettingsWord.adjustment.text)
        .accessibilityValue(decibelText(decibels))
        .accessibilityAdjustableAction { direction in
            guard isEnabled else { return }
            decibels = min(max(decibels + (direction == .increment ? 0.5 : -0.5), range.lowerBound), range.upperBound)
        }
    }

    private var value: some View {
        Text(decibelText(decibels)).role(.small).monospacedDigit().foregroundStyle(Palette.textSecondary)
    }
}

func decibelText(_ decibels: Double) -> String {
    "\(decibels.formatted(.number.precision(.fractionLength(1)).sign(strategy: .always(includingZero: true)))) dB"
}

/// When and how many songs are added, and which.
struct QueueSettings: View {
    @Environment(AppServices.self) private var services
    @State var isAskingToRestore = false

    var body: some View {
        let endless = services.endlessSettings
        CardList {
            if let note = endless.note {
                Section {
                    VStack(alignment: .leading, spacing: 12) {
                        // Here nothing else tells that it needs an answer.
                        SettingNote(text: note.word.text, isProblem: note.isProblem || endless.state == .conflict, hasSign: note.isProblem)
                        if endless.state == .conflict { ConflictAnswers() } else if endless.canRetry { RetryButton { await endless.load(replay: true) } }
                    }
                    .listRowBackground(Color.clear)
                } header: {
                    ScopeHeading(SettingsWord.yourAccount.text)
                }
            }
            if endless.isLoading {
                Section { SettingNote(text: SettingsWord.loadingChoice.text).listRowBackground(Color.clear) } header: {
                    ScopeHeading(SettingsWord.yourAccount.text)
                }
            } else if !endless.isMissing {
                Section {
                    Group {
                        ChoiceRow(
                            title: SettingsWord.songsToAdd.text,
                            selection: Binding { endless.now.batchSize } set: { count in endless.change { $0.batchSize = count } },
                            options: (1...20).map { ($0, "\($0)") })
                        ChoiceRow(
                            title: SettingsWord.addWhenLeft.text,
                            selection: Binding { endless.now.triggerRemaining } set: { left in
                                endless.change { $0.triggerRemaining = left }
                            },
                            options: (1...10).map { ($0, "\($0)") })
                        Switch(
                            SettingsWord.previews.text, detail: SettingsWord.aboutPreviews.text,
                            isOn: Binding { endless.now.includeDiscovery } set: { on in endless.change { $0.includeDiscovery = on } })
                    }
                    .disabled(!endless.canChange)
                } header: {
                    if endless.note == nil { ScopeHeading(SettingsWord.yourAccount.text) }
                }
                if !endless.hasUsualTiming {
                    RestoreButton(isAsking: $isAskingToRestore).disabled(!endless.canChange)
                }
            }
        }
        .pageTop(SettingsPage.queue.title)
        .question(SettingsWord.askRestoreQueue.text, isPresented: $isAskingToRestore) {
            Button(SettingsWord.cancel.text, role: .cancel) {}
            Button(SettingsWord.save.text) { endless.restoreTiming() }
        } message: {
            Text(
                "\(SettingsWord.songsToAdd.text) · \(EndlessSettings.usualBatch)\n\(SettingsWord.addWhenLeft.text) · \(EndlessSettings.usualRemaining)")
        }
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

/// Below settings that are not as at first.
private struct RestoreButton: View {
    @Binding var isAsking: Bool
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        Button(SettingsWord.restore.text) { isAsking = true }
            .foregroundStyle(isEnabled ? Palette.green : Palette.textMuted).frame(maxWidth: .infinity)
    }
}

/// Below the words that say what did not work.
struct RetryButton: View {
    let action: () async -> Void

    var body: some View {
        Button { Task { await action() } } label: {
            Text(SettingsWord.retry.text).frame(maxWidth: .infinity)
        }
        .buttonStyle(OutlinedButton())
    }
}

extension EndlessSettings {
    var canChange: Bool { isKnown && state != .conflict }
    var canRetry: Bool { state == .failed || isMissing }
    /// The account's choices did not load, and there is no copy of them.
    var isMissing: Bool { state == .unavailable && !isKnown }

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
