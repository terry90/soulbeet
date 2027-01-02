import SwiftUI

/// Turns something on or off.
struct Switch: View {
    let title: String
    /// What it does, below the title.
    let detail: String?
    /// What matters more now. It stands in place of the detail, and stays readable while the switch is off limits.
    let note: SettingNote?
    /// It can delete something for good.
    let isRisky: Bool
    /// Only VoiceOver says the title. The words next to the switch have their own action.
    let hidesTitle: Bool
    @Binding var isOn: Bool
    @Environment(AppServices.self) private var services

    init(
        _ title: String, detail: String? = nil, note: SettingNote? = nil, isRisky: Bool = false, hidesTitle: Bool = false, isOn: Binding<Bool>
    ) {
        self.title = title
        self.detail = detail
        self.note = note
        self.isRisky = isRisky
        self.hidesTitle = hidesTitle
        _isOn = isOn
    }

    var body: some View {
        let toggle = Toggle(isOn: $isOn) {
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                if let note { note } else if let detail { SettingNote(text: detail) }
            }
        }
        if services.connection.settings.look == .classic {
            toggle.toggleStyle(ClassicSwitch(keepsWords: note != nil || isRisky, isRisky: isRisky, hidesWords: hidesTitle))
        } else if isRisky {
            toggle.tint(Palette.red)
        } else if hidesTitle {
            toggle.labelsHidden()
        } else {
            toggle
        }
    }
}

/// A sentence about a setting.
struct SettingNote: View {
    let text: String
    var isProblem = false
    var hasSign = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            if hasSign { Image(systemName: "exclamationmark.triangle").accessibilityHidden(true) }
            Text(text)
        }
        .role(.small).foregroundStyle(isProblem ? Palette.red : Palette.textSecondary)
    }
}

/// Android's switch: the knob grows when it is on.
private struct ClassicSwitch: ToggleStyle {
    let keepsWords: Bool
    let isRisky: Bool
    let hidesWords: Bool
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reducesMotion

    func makeBody(configuration: Configuration) -> some View {
        let isOn = configuration.isOn
        Button { configuration.isOn.toggle() } label: {
            HStack(spacing: 10) {
                if !hidesWords {
                    configuration.label.frame(maxWidth: .infinity, alignment: .leading).opacity(isEnabled || keepsWords ? 1 : 0.5)
                }
                Capsule().fill(isOn ? (isRisky ? Palette.red : Palette.greenSolid) : Palette.surfaceLow)
                    .strokeBorder(isOn ? .clear : Palette.textMuted, lineWidth: 2)
                    .frame(width: 52, height: 32)
                    .overlay {
                        Circle().fill(isOn ? Palette.greenInk : Palette.textMuted)
                            .frame(width: isOn ? 24 : 16, height: isOn ? 24 : 16).offset(x: isOn ? 10 : -10)
                    }
                    .animation(reducesMotion ? nil : .easeOut(duration: 0.15), value: isOn)
                    // The row stays as high as the others.
                    .padding(.vertical, -5)
                    .opacity(isEnabled ? 1 : 0.5)
            }
            .contentShape(.rect)
        }
        .buttonStyle(SwitchPress())
        .accessibilityRepresentation { Toggle(isOn: configuration.$isOn) { configuration.label }.toggleStyle(.switch) }
    }
}

private struct SwitchPress: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { configuration.label.opacity(configuration.isPressed ? 0.75 : 1) }
}

/// A row that shows what is chosen, and opens a menu with everything there is.
struct ChoiceRow<Value: Hashable>: View {
    let title: String
    @Binding var selection: Value
    let options: [(value: Value, name: String)]
    @Environment(AppServices.self) private var services
    @Environment(\.isEnabled) private var isEnabled
    @State private var opener = MenuOpener()

    var body: some View {
        if services.connection.settings.look == .classic {
            ActionMenu {
                ForEach(options, id: \.value) { option in
                    MenuChoice(title: option.name, isChosen: option.value == selection) { selection = option.value }
                }
            } label: {
                row {
                    HStack(spacing: 6) {
                        Text(name)
                        Image(systemName: "chevron.down").font(.system(size: 12, weight: .semibold)).accessibilityHidden(true)
                    }
                    .foregroundStyle(Palette.green)
                }
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
        } else {
            // A picker of iOS would show the chosen value in its own font.
            row {
                GlassMenu(
                    opener: opener, name: name, icon: "chevron.up.chevron.down", iconSize: 12, color: Palette.green,
                    choices: options.map { option in .init(title: option.name, isChosen: option.value == selection) { selection = option.value } })
            }
            .opacity(isEnabled ? 1 : 0.5)
            // The whole height of a row in a list.
            .opensMenu(opener, title: title, value: name, reach: 12)
        }
    }

    private var name: String { options.first { $0.value == selection }?.name ?? "" }

    private func row(@ViewBuilder chosen: () -> some View) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                Text(title).allowsHitTesting(false)
                Spacer(minLength: 0)
                chosen()
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(title).allowsHitTesting(false)
                chosen()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// Those of iOS have their own font otherwise. They stay the same size with larger text.
@MainActor private let segmentFont: Void = {
    let segments = UISegmentedControl.appearance()
    segments.setTitleTextAttributes([.font: uiFont(.small, weight: .medium, category: .large)], for: .normal)
    segments.setTitleTextAttributes([.font: uiFont(.small, weight: .semibold, category: .large)], for: .selected)
}()

/// A few choices side by side.
struct SegmentedChoice<Value: Hashable>: View {
    let title: String
    @Binding var selection: Value
    let options: [(value: Value, name: String)]
    @Environment(AppServices.self) private var services

    var body: some View {
        if services.connection.settings.look == .classic {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 2) { parts }.padding(3).background { frame(Capsule()) }
                VStack(spacing: 2) { parts }.padding(3).background { frame(RoundedRectangle(cornerRadius: 24)) }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(title)
        } else {
            let _ = segmentFont
            Picker(title, selection: $selection) { ForEach(options, id: \.value) { Text($0.name).tag($0.value) } }
                .pickerStyle(.segmented).labelsHidden()
        }
    }

    private func frame(_ shape: some InsettableShape) -> some View {
        shape.fill(Palette.surfaceLow).strokeBorder(Palette.border)
    }

    private var parts: some View {
        ForEach(options, id: \.value) { option in
            let isChosen = option.value == selection
            Button { selection = option.value } label: {
                Text(option.name).role(.small, weight: isChosen ? .semibold : .medium)
                    .foregroundStyle(isChosen ? Palette.text : Palette.textMuted)
                    .padding(.horizontal, 10).padding(.vertical, 6)
                    .frame(maxWidth: .infinity, minHeight: 38)
                    .background {
                        if isChosen { Capsule().fill(Palette.surfaceHighest).strokeBorder(Palette.borderStrong) }
                    }
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(isChosen ? .isSelected : [])
        }
    }
}

/// A few choices on a card, high enough for a finger and wide enough for large text.
struct CardChoice<Value: Hashable>: View {
    let title: String
    @Binding var selection: Value
    let options: [(value: Value, name: String, icon: String)]

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 0) { parts }
            VStack(spacing: 0) { parts }
        }
        .card()
        .accessibilityElement(children: .contain)
        .accessibilityLabel(title)
    }

    private var parts: some View {
        ForEach(options, id: \.value) { option in
            let isChosen = option.value == selection
            Button { selection = option.value } label: {
                HStack(spacing: 8) {
                    Image(systemName: option.icon).font(.system(size: 14))
                    Text(option.name).role(.small, weight: .semibold)
                }
                .foregroundStyle(isChosen ? Palette.text : Palette.textSecondary)
                .padding(.horizontal, 8)
                .frame(maxWidth: .infinity, minHeight: 40)
                .background(isChosen ? Palette.surfaceHighest : .clear, in: .rect(cornerRadius: Corner.sm))
                .padding(4).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(isChosen ? .isSelected : [])
        }
    }
}

/// From 0 to 1. The owner describes it for VoiceOver.
struct LevelSlider: View {
    @Binding var value: Double
    @Environment(AppServices.self) private var services

    var body: some View {
        if services.connection.settings.look == .classic {
            GeometryReader { space in
                let knob: CGFloat = 20
                let way = max(space.size.width - knob, 1)
                ZStack(alignment: .leading) {
                    Capsule().fill(Palette.surfaceHighest).frame(height: 4)
                    Capsule().fill(Palette.green).frame(width: way * value + knob / 2, height: 4)
                    Circle().fill(Palette.green).frame(width: knob, height: knob).offset(x: way * value)
                }
                .frame(maxHeight: .infinity)
                .contentShape(.rect)
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .onChanged { value = scrubTarget(at: $0.location.x - knob / 2, width: way, length: 1) })
            }
            .frame(height: 44)
        } else {
            Slider(value: $value, in: 0...1).tint(Palette.green)
        }
    }
}

/// Starts and ends changing a list, in the bar at the top. The list needs the same mode in its environment.
struct EditSwitch: View {
    @Binding var mode: EditMode
    @Environment(AppServices.self) private var services

    var body: some View {
        if services.connection.settings.look != .classic {
            EditButton()
        } else if mode.isEditing {
            // The check mark of iOS is black, for a filled circle.
            Button("Done", systemImage: "checkmark") { withAnimation { mode = .inactive } }
        } else {
            Button("Edit") { withAnimation { mode = .active } }
        }
    }
}
