import SwiftUI

/// Puts a mood together and plays it.
struct MoodScreen: View {
    @Environment(AppServices.self) private var services
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        let moods = services.moods
        Group {
            if let lists = moods.lists {
                ScrollView { parts(lists, moods).padding(.horizontal, 16).padding(.vertical, 12) }
                    .safeAreaInset(edge: .bottom, spacing: 0) { bottom(moods) }
            } else if let problem = moods.problem {
                Message(title: "No Moods Now", icon: "slider.horizontal.3", text: problem) {
                    Button("Try Again") { Task { await moods.load() } }.buttonStyle(FilledButton())
                }
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .pageTop("Play a Mood") {
            if moods.filter != MoodFilter() { Button("Reset") { moods.reset() } }
        }
        .task(id: services.connection.isOnline) { await moods.load() }
    }

    private func parts(_ lists: MoodLists, _ moods: MoodStore) -> some View {
        VStack(alignment: .leading, spacing: 28) {
            if !lists.quick.isEmpty {
                part("Quick Moods") {
                    ForEach(lists.quick) { mood in
                        let isChosen = moods.filter == mood.filter
                        let sleeve = switch mood.id {
                        case "late_night_calm": "late_night"
                        case "upbeat_sunny": "sunny_day"
                        case "focus_instrumental": "focus"
                        default: mood.id
                        }
                        Button { moods.choose(mood) } label: {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(mood.title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                                Text(mood.subtitle).role(.small).foregroundStyle(Palette.textSecondary)
                            }
                            .multilineTextAlignment(.leading)
                            // Room for the disc. Large text needs the whole width.
                            .padding(textSize.isAccessibilitySize ? .bottom : .trailing, 44)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(14)
                            .background {
                                if let art = MixIllustration(slug: sleeve, active: isChosen, caption: .leading) {
                                    art.clipShape(.rect(cornerRadius: Corner.md))
                                }
                            }
                            .card()
                            .overlay {
                                if isChosen { RoundedRectangle(cornerRadius: Corner.md).strokeBorder(Palette.pink, lineWidth: 2) }
                            }
                            .contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(isChosen ? .isSelected : [])
                        .accessibilitySortPriority(1)
                        .overlay(alignment: textSize.isAccessibilitySize ? .bottomTrailing : .trailing) { disc(mood).padding(8) }
                        // The name comes before its button.
                        .accessibilityElement(children: .contain)
                    }
                }
            }
            if !lists.availableStyles.isEmpty {
                part("Style") {
                    chips(lists.availableStyles.map { ($0.label, $0.label) }, isChosen: moods.filter.styles.contains) {
                        moods.filter.toggle(style: $0)
                    }
                    if moods.filter.styles.count == MoodFilter.mostStyles { hint("At most \(MoodFilter.mostStyles) styles.") }
                }
            }
            if !lists.availableDecades.isEmpty {
                part("Era") {
                    chips(lists.availableDecades.compactMap { era in era.years.map { ($0, era.label) } }, isChosen: { moods.filter.years == $0 }) {
                        moods.filter.years = moods.filter.years == $0 ? nil : $0
                    }
                }
            }
            part("Songs") {
                chips(MoodFilter.Rotation.allCases.map { ($0, $0.name) }, isChosen: { moods.filter.rotation == $0 }) {
                    moods.filter.rotation = $0
                }
            }
            if lists.hasEnergy {
                part("Energy") {
                    range(
                        low: Binding { moods.filter.energyMin } set: { moods.filter.setEnergy(min: $0) },
                        high: Binding { moods.filter.energyMax } set: { moods.filter.setEnergy(max: $0) },
                        steps: Array(stride(from: 0, through: 100, by: 10)), unit: "%")
                }
                part("Pace") {
                    range(
                        low: Binding { moods.filter.paceMin } set: { moods.filter.setPace(min: $0) },
                        high: Binding { moods.filter.paceMax } set: { moods.filter.setPace(max: $0) },
                        steps: Array(stride(from: 30, through: 260, by: 10)), unit: " BPM")
                }
            }
            if lists.hasFeel {
                part("Feel") {
                    chips(Self.feels, isChosen: moods.filter.feels.contains) { moods.filter.toggle(feel: $0) }
                    if moods.filter.feels.count == MoodFilter.mostFeels { hint("At most \(MoodFilter.mostFeels) feels.") }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func disc(_ mood: MoodLists.Quick) -> some View {
        let sign = services.sign(of: mood)
        return Button { services.press(mood) } label: {
            PlayDisc(size: .item, sign: sign).frame(width: 44, height: 44).contentShape(.rect)
        }
        .buttonStyle(.plain)
        // What is in the player goes on without the server.
        .disabled(!services.connection.isOnline && !services.holds(mood))
        .accessibilityLabel("\(sign.word) \(mood.title)")
    }

    /// With the server's words for them.
    private static let feels = [
        ("acoustic", "Acoustic"), ("instrumental", "Instrumental"), ("vocals", "Vocals"), ("danceable", "Danceable"), ("chill", "Chill"),
        ("warm", "Warm"), ("upbeat", "Upbeat"), ("melancholic", "Melancholic"), ("moody", "Moody"), ("late_night", "Late Night"),
        ("party", "Party"), ("intimate", "Intimate"), ("high_energy", "High Energy"),
    ]

    private func part(_ title: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Heading(title)
            content()
        }
    }

    private func hint(_ text: String) -> some View { Text(text).role(.small).foregroundStyle(Palette.textMuted) }

    private func chips<Value: Hashable>(
        _ options: [(value: Value, name: String)], isChosen: @escaping (Value) -> Bool, toggle: @escaping (Value) -> Void
    ) -> some View {
        WrappingRow(spacing: 8, lineSpacing: 8) {
            ForEach(options, id: \.value) { option in
                let isOn = isChosen(option.value)
                Button { toggle(option.value) } label: {
                    Text(option.name).role(.small, weight: .medium)
                        .foregroundStyle(isOn ? Palette.greenInk : Palette.text)
                        .padding(.horizontal, 14).frame(minHeight: 44)
                        .background(isOn ? Palette.greenSolid : Palette.surfaceHigh, in: .capsule)
                        .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(isOn ? .isSelected : [])
            }
        }
    }

    private func range(low: Binding<Int?>, high: Binding<Int?>, steps: [Int], unit: String) -> some View {
        func options(_ chosen: Int?) -> [(value: Int?, name: String)] {
            // A quick mood can have a value between two steps.
            [(nil, "Any")] + Set(steps + [chosen].compactMap { $0 }).sorted().map { ($0, "\($0)\(unit)") }
        }
        return VStack(spacing: 0) {
            ChoiceRow(title: "At Least", selection: low, options: options(low.wrappedValue)).frame(minHeight: 48)
            ChoiceRow(title: "At Most", selection: high, options: options(high.wrappedValue)).frame(minHeight: 48)
        }
        .padding(.horizontal, 14)
        .card()
    }

    private func bottom(_ moods: MoodStore) -> some View {
        VStack(spacing: 10) {
            Text(moods.problem ?? moods.countText).role(.small)
                .foregroundStyle(moods.problem == nil ? Palette.textSecondary : Palette.gold)
                .multilineTextAlignment(.center)
            Button { Task { await moods.play() } } label: {
                PlayLabel(word: "Play", isLoading: moods.isStarting).frame(maxWidth: .infinity)
            }
            .buttonStyle(FilledButton(plays: true))
            // While it starts, a press does nothing anyway.
            .disabled(!moods.canPlay && !moods.isStarting)
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
        .background(Palette.canvas)
    }
}

extension MoodFilter.Rotation {
    var name: String {
        switch self {
        case .all: "Everything"
        case .favorites: "Favorites"
        case .unheard: "Unheard"
        case .rediscover: "Rediscover"
        }
    }
}

/// Opens the moods from Discover.
struct MoodCard: View {
    var body: some View {
        NavigationLink(value: Route.moods) {
            HStack(spacing: 14) {
                Image(systemName: "slider.horizontal.3").font(.system(size: 20, weight: .semibold)).foregroundStyle(Palette.green)
                    .frame(width: 44, height: 44).background(Palette.surfaceHighest, in: .rect(cornerRadius: Corner.sm))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text("Play a Mood").role(.body, weight: .semibold).foregroundStyle(Palette.text)
                    Text("Songs by style, era and more").role(.small).foregroundStyle(Palette.textSecondary)
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
                Image(systemName: "chevron.right").font(.system(size: 14, weight: .semibold)).foregroundStyle(Palette.textMuted)
                    .accessibilityHidden(true)
            }
            .padding(14).card().contentShape(.rect)
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 16)
    }
}
