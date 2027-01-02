import SoulbeetCore
import SwiftUI

struct DiscoverySettings: View {
    @Environment(AppServices.self) private var services
    /// The profile of the mix whose page is open.
    @State private var opened: String?
    /// What the question is about.
    @State private var stopping: MixSettings.Part?

    var body: some View {
        let mixes = services.mixSettings
        CardList {
            Section {
                Switch(
                    SettingsWord.mixes.text, detail: SettingsWord.aboutMixes.text,
                    note: mixes.note.map { SettingNote(text: $0.word.text, isProblem: $0.isProblem, hasSign: $0.isProblem) },
                    isOn: choice(.all, mixes.now?.enabled)
                )
                .disabled(!mixes.canChange)
                // Refresh belongs to the words above it.
                .listRowSeparator(mixes.canRefresh ? .hidden : .automatic, edges: .bottom)
                if mixes.canRefresh {
                    RefreshButton().alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }.listRowSeparator(.hidden, edges: .top)
                }
                if let now = mixes.now {
                    ForEach(now.mixes, id: \.profile) { mix in
                        let isLast = now.enabled && mixes.last == mix.profile
                        MixSwitch(mix: mix, isLast: isLast, isOn: choice(.mix(mix.profile), mix.enabled), canTurn: mixes.canChange && now.enabled && !isLast) {
                            opened = mix.profile
                        }
                    }
                }
            } header: {
                ScopeHeading(SettingsWord.yourAccount.text)
            }
            if let now = mixes.now {
                Section {
                    Switch(SettingsWord.seasonal.text, detail: SettingsWord.aboutSeasonal.text, isOn: choice(.seasonal, now.seasonal))
                    Switch(
                        SettingsWord.skipLive.text, detail: SettingsWord.aboutSkipLive.text,
                        isOn: Binding { now.skipLive } set: { on in Task { await mixes.skipLive(on) } })
                }
                .disabled(!mixes.canChange)
            }
            Section {
                NavigationLink(SettingsPage.taste.title, value: SettingsPage.taste)
                NavigationLink(value: SettingsPage.history) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(SettingsPage.history.title)
                        SettingNote(text: services.discoveryPlays.summary(isOnline: services.connection.isOnline).text, isProblem: services.discoveryPlays.canRetry)
                    }
                }
            }
        }
        .pageTop(SettingsPage.discovery.title)
        .navigationDestination(item: $opened) { profile in
            if let mix = mixes.known?.mixes.first(where: { $0.profile == profile }) { MixPage(mix: mix) }
        }
        .question(SettingsWord.turnOff.text, isPresented: Binding { stopping != nil } set: { if !$0 { stopping = nil } }) {
            Button(SettingsWord.cancel.text, role: .cancel) {}
            Button(SettingsWord.turnOff.text, role: .destructive) { if let stopping { Task { await mixes.turn(stopping, on: false) } } }
        } message: {
            Text((stopping.map(mixes.stopped) ?? []).joined(separator: "\n") + "\n\n" + SettingsWord.aboutTurnOff.text)
        }
        .task(id: services.connection.isOnline) { await mixes.load() }
        .task(id: services.connection.isOnline) { await services.discoveryPlays.load() }
    }

    /// Turning off asks first.
    private func choice(_ part: MixSettings.Part, _ isOn: Bool?) -> Binding<Bool> {
        Binding { isOn ?? false } set: { on in if on { Task { await services.mixSettings.turn(part, on: true) } } else { stopping = part } }
    }
}

/// Whether plays of songs that the listener only tries out count.
struct HistorySettings: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let plays = services.discoveryPlays
        let isOnline = services.connection.isOnline
        let note = plays.note(isOnline: isOnline)
        CardList {
            Section {
                Switch(
                    SettingsWord.previews.text, detail: SettingsWord.aboutHistory.text,
                    note: note.map { SettingNote(text: $0.word.text, isProblem: $0.isProblem, hasSign: $0.isProblem) },
                    isOn: Binding { plays.isOn ?? false } set: { on in Task { try? await plays.set(on) } }
                )
                .disabled(plays.isOn == nil || plays.isSaving || note != nil)
                .listRowSeparator(.hidden)
                if isOnline, plays.canRetry { RetryButton { await plays.load() }.listRowSeparator(.hidden) }
            } header: {
                ScopeHeading(SettingsWord.yourAccount.text)
            } footer: {
                if plays.isOn != nil { ListNote(SettingsWord.historySharing.text) }
            }
        }
        .pageTop(SettingsPage.history.title)
        .task(id: isOnline) { await plays.load() }
    }
}

extension MixSettings {
    fileprivate var canRefresh: Bool { problem != nil && note?.word == problem }
}

private struct RefreshButton: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        Button { Task { await services.mixSettings.load() } } label: {
            Text(SettingsWord.refresh.text).frame(maxWidth: .infinity)
        }
        .buttonStyle(OutlinedButton())
    }
}

/// Leads to the page of a mix. Its switch works on its own.
private struct MixSwitch: View {
    let mix: FfiDiscoveryMix
    let isLast: Bool
    @Binding var isOn: Bool
    let canTurn: Bool
    let open: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            Button(action: open) {
                HStack(spacing: 8) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(mix.shownName()).role(.body).foregroundStyle(Palette.text)
                        SettingNote(text: mixText(mix))
                        if isLast { SettingNote(text: SettingsWord.lastMix.text) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    Image(systemName: "chevron.forward").font(.footnote.weight(.semibold)).foregroundStyle(Palette.textMuted)
                        .accessibilityHidden(true)
                }
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            Switch(mix.shownName(), hidesTitle: true, isOn: $isOn).disabled(!canTurn)
        }
    }
}

/// One mix. Nothing is sent before Save.
struct MixPage: View {
    @State var mix: FfiDiscoveryMix
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss

    init(mix: FfiDiscoveryMix) { _mix = State(initialValue: mix) }

    var body: some View {
        let mixes = services.mixSettings
        let saved = mixes.known?.mixes.first { $0.profile == mix.profile }
        CardList {
            Section {
                ChoiceRow(title: SettingsWord.songCount.text, selection: $mix.trackCount, options: Self.choices(MixSettings.counts, mix.trackCount))
                VStack(alignment: .leading, spacing: 6) {
                    let title = SettingsWord.playlistName.text
                    Text(title).role(.small).foregroundStyle(Palette.textSecondary).accessibilityHidden(true)
                    TextField(title, text: Binding { mix.shownName() } set: { if $0 != mix.shownName() { mix.name = $0 } }, prompt: Text(""))
                        .role(.body).foregroundStyle(Palette.text).submitLabel(.done)
                    if !mixes.canName(mix.name) { SettingNote(text: SettingsWord.badName.text, isProblem: true, hasSign: true) }
                }
                VStack(alignment: .leading, spacing: 8) {
                    ChoiceRow(title: SettingsWord.reviewDays.text, selection: $mix.days, options: Self.choices(MixSettings.days, mix.days))
                    if mixes.shortens(mix) { SettingNote(text: SettingsWord.shorterReview.text, isProblem: true, hasSign: true) }
                }
            } header: {
                ScopeHeading(SettingsWord.yourAccount.text)
            }
            Section {
                VStack(alignment: .leading, spacing: 12) {
                    if let note = mixes.note {
                        SettingNote(text: note.word.text, isProblem: note.isProblem, hasSign: note.isProblem).padding(.horizontal, 20)
                        if mixes.canRefresh { RefreshButton() }
                    }
                    Button { Task { if await mixes.save(mix) { dismiss() } } } label: {
                        HStack(spacing: 8) {
                            if mixes.isSaving { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                            Text(SettingsWord.save.text)
                        }
                        .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(FilledButton())
                    .disabled(!mixes.canChange || saved == mix || !mixes.canSave(mix))
                }
                .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
            }
        }
        .pageTop(saved?.shownName() ?? mix.shownName())
        .onChange(of: saved) { old, now in if let old, let now { mix = mix.joining(now, since: old) } }
    }

    /// Every number up to 10, then every fifth, and the one it has now.
    private static func choices(_ range: ClosedRange<Int>, _ now: UInt32) -> [(value: UInt32, name: String)] {
        range.filter { $0 <= 10 || $0.isMultiple(of: 5) || $0 == Int(now) }.map { (UInt32($0), "\($0)") }
    }
}
