import SoulbeetCore
import SwiftUI

/// In Settings: the switch for all mixes of new songs, and a row for each.
struct MixSettingsRows: View {
    @Environment(AppServices.self) private var services
    @State private var isAskingToStart = false

    var body: some View {
        let mixes = services.mixSettings
        if mixes.isOffered {
            Switch(
                "Discovery Mixes",
                isOn: Binding { mixes.known?.enabled ?? false } set: { on in
                    // The server then downloads songs by itself.
                    if on { isAskingToStart = true } else { Task { _ = await mixes.setOn(false) } }
                }
            )
            .disabled(!mixes.canChange)
            .question("Turn On Discovery Mixes?", isPresented: $isAskingToStart) {
                Button("Cancel", role: .cancel) {}
                Button("Turn On") { Task { _ = await mixes.setOn(true) } }
            } message: {
                Text("Your server then looks for new songs and downloads them by itself.")
            }
            if let known = mixes.known, known.enabled {
                ForEach(known.mixes, id: \.profile) { mix in
                    NavigationLink { MixPage(mix: mix) } label: {
                        VStack(alignment: .leading, spacing: 3) {
                            Text(mix.name).role(.body).foregroundStyle(Palette.text)
                            Text(mixText(mix)).role(.small).foregroundStyle(Palette.textSecondary)
                        }
                    }
                }
                if known.playlistRepairNeeded {
                    Text("A playlist of these mixes needs a repair. You can start it on Soulbeet’s website.")
                        .role(.small).foregroundStyle(Palette.gold)
                }
            }
            if let problem = mixes.problem { Text(problem).role(.small).foregroundStyle(Palette.gold) }
        }
    }
}

/// One mix. Nothing is sent before Save.
struct MixPage: View {
    @State var mix: FfiDiscoveryMix
    @State private var risks: [MixSettings.Risk] = []
    @State private var isAsking = false
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss

    init(mix: FfiDiscoveryMix) { _mix = State(initialValue: mix) }

    var body: some View {
        let mixes = services.mixSettings
        let saved = mixes.known?.mixes.first { $0.profile == mix.profile }
        CardList {
            Section {
                Switch("On", isOn: $mix.enabled)
                VStack(alignment: .leading, spacing: 6) {
                    Text("Name").role(.small, weight: .semibold).foregroundStyle(Palette.textSecondary).accessibilityHidden(true)
                    TextField("Name", text: $mix.name, prompt: Text("Name").foregroundStyle(Palette.textMuted))
                        .role(.body).foregroundStyle(Palette.text).submitLabel(.done)
                }
                ChoiceRow(title: "Songs", selection: $mix.trackCount, options: Self.choices(MixSettings.counts, mix.trackCount))
                ChoiceRow(title: "Days to Decide", selection: $mix.days, options: Self.choices(MixSettings.days, mix.days))
            } footer: {
                ListNote("A song you have not kept by then can be deleted. For your whole account, on every device.")
            }
            Section {
                Button {
                    risks = mixes.risks(of: mix)
                    if risks.isEmpty || mixes.objection(to: mix) != nil { save() } else { isAsking = true }
                } label: {
                    HStack(spacing: 8) {
                        if mixes.isSaving { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                        Text("Save").frame(maxWidth: .infinity)
                    }
                }
                .buttonStyle(FilledButton())
                .disabled(!mixes.canChange || saved == mix)
                .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
            } footer: {
                if let problem = mixes.problem { Text(problem).role(.small).foregroundStyle(Palette.gold).textCase(nil) }
            }
        }
        .pageTop(saved?.name ?? mix.name)
        .onChange(of: saved) { old, now in if let old, let now { mix = mix.joining(now, since: old) } }
        .question("Save Changes?", isPresented: $isAsking) {
            Button("Cancel", role: .cancel) {}
            Button("Save", role: .destructive) { save() }
        } message: {
            Text(riskText(risks))
        }
    }

    private func save() { Task { if await services.mixSettings.save(mix) { dismiss() } } }

    /// Every number up to 10, then every fifth, and the one it has now.
    private static func choices(_ range: ClosedRange<Int>, _ now: UInt32) -> [(value: UInt32, name: String)] {
        range.filter { $0 <= 10 || $0.isMultiple(of: 5) || $0 == Int(now) }.map { (UInt32($0), "\($0)") }
    }
}

func riskText(_ risks: [MixSettings.Risk]) -> String {
    risks.map {
        switch $0 {
        case .fewerDays: "New songs you have not kept can be deleted sooner, even while this mix is off."
        case .turnsOff: "Turning off this mix removes its playlist. Its songs stay for now, but those you have not kept can still be deleted later."
        }
    }.joined(separator: " ")
}
