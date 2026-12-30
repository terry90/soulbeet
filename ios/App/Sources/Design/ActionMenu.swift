import SwiftUI

/// A button that opens a menu: the one of iOS, or a solid card as on Android.
struct ActionMenu<Entries: View, Label: View>: View {
    @ViewBuilder let entries: Entries
    @ViewBuilder let label: Label
    fileprivate var isInBar = false
    @Environment(AppServices.self) private var services
    @State private var isOpen = false

    var body: some View {
        if services.connection.settings.look == .classic {
            if isInBar { button.buttonStyle(BarButton()) } else { button }
        } else {
            Menu { entries } label: { label }
        }
    }

    private var button: some View {
        Button { isOpen = true } label: { label }
            .floating(isPresented: $isOpen) { FloatingMenu(button: $0) { entries } }
    }
}

/// iOS makes a button of its own from a plain one in a bar. Nothing can be attached to that.
private struct BarButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.labelStyle(.iconOnly).font(.system(size: 17, weight: .medium)).imageScale(.large)
            .foregroundStyle(Palette.text).frame(width: 44, height: 44).contentShape(.rect)
            .opacity(configuration.isPressed ? 0.5 : 1)
    }
}

extension ActionMenu where Label == SwiftUI.Label<Text, Image> {
    /// For the bar at the top.
    init(_ title: String, systemImage: String, @ViewBuilder entries: () -> Entries) {
        self.init(entries: entries) { SwiftUI.Label(title, systemImage: systemImage) }
        isInBar = true
    }
}

extension View {
    /// Opens a menu when the finger stays on this view.
    @ViewBuilder func holdMenu(@ViewBuilder _ entries: () -> some View) -> some View {
        modifier(HoldMenu(entries: entries()))
    }
}

private struct HoldMenu<Entries: View>: ViewModifier {
    let entries: Entries
    @Environment(AppServices.self) private var services
    @State private var isOpen = false

    func body(content: Content) -> some View {
        if services.connection.settings.look == .classic {
            content
                // Rows have empty parts.
                .contentShape(.rect)
                .gesture(HoldGesture { isOpen = true })
                .sensoryFeedback(.impact, trigger: isOpen) { $1 }
                .accessibilityAction(named: "More") { isOpen = true }
                .floating(isPresented: $isOpen) { FloatingMenu(button: $0) { entries } }
        } else {
            content.contextMenu { entries }
        }
    }
}

private struct HoldGesture: UIGestureRecognizerRepresentable {
    let action: () -> Void

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }

    func makeUIGestureRecognizer(context: Context) -> UILongPressGestureRecognizer {
        let recognizer = UILongPressGestureRecognizer()
        recognizer.delegate = context.coordinator
        return recognizer
    }

    func handleUIGestureRecognizerAction(_ recognizer: UILongPressGestureRecognizer, context: Context) {
        if recognizer.state == .began { action() }
    }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        /// The button below waits, or letting go would press it. Scrolling does not wait.
        func gestureRecognizer(
            _ recognizer: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer
        ) -> Bool { !(other is UIPanGestureRecognizer) }
    }
}

// MARK: Entries that iOS and Android draw differently

/// One of several, with a mark when it is the chosen one.
struct MenuChoice: View {
    enum Mark {
        case check, ascending, descending

        fileprivate var icon: String {
            switch self {
            case .check: "checkmark"
            case .ascending: "arrow.up"
            case .descending: "arrow.down"
            }
        }
        fileprivate var words: String {
            switch self {
            case .check: ""
            case .ascending: "Ascending"
            case .descending: "Descending"
            }
        }
    }

    private static let empty = UIGraphicsImageRenderer(size: CGSize(width: 20, height: 20)).image { _ in }

    let title: String
    var mark = Mark.check
    var detail: String?
    var icon: String?
    /// Stands below an entry with an icon, on the line of its title.
    var isNested = false
    let isChosen: Bool
    let choose: () -> Void
    @Environment(AppServices.self) private var services

    var body: some View {
        if services.connection.settings.look == .classic {
            Button(action: choose) {
                HStack(spacing: 12) {
                    if let icon {
                        Image(systemName: icon).font(.system(size: 17)).foregroundStyle(isChosen ? Palette.green : Palette.textSecondary)
                            .frame(width: 22)
                    }
                    VStack(alignment: .leading, spacing: 0) {
                        Text(title)
                        if let detail { Text(detail).role(.small).foregroundStyle(Palette.textSecondary) }
                    }
                    Spacer(minLength: 12)
                    Image(systemName: mark.icon).font(.system(size: 15, weight: .semibold)).foregroundStyle(Palette.green)
                        .opacity(isChosen ? 1 : 0).accessibilityHidden(true)
                }
                .padding(.leading, isNested ? 34 : 0)
            }
            .accessibilityAddTraits(isChosen ? .isSelected : [])
            .accessibilityValue(isChosen ? mark.words : "")
        } else if mark != .check {
            Button(action: choose) {
                Text(title)
                // The others get an empty picture, so that iOS lines up the names.
                if isChosen { Image(systemName: mark.icon) } else { Image(uiImage: Self.empty) }
            }
            .accessibilityAddTraits(isChosen ? .isSelected : [])
            .accessibilityValue(isChosen ? mark.words : "")
        } else {
            // A toggle, because it has the check mark.
            Toggle(isOn: Binding { isChosen } set: { _ in choose() }) {
                Text(title)
                if let detail { Text(detail) }
                if let icon { Image(systemName: icon) }
            }
        }
    }
}

/// A part of a menu that chooses one of several.
struct MenuChoices<Value: Hashable>: View {
    let title: String
    @Binding var selection: Value
    let options: [(value: Value, name: String)]
    /// Opens as a menu of its own, or in place, below this icon and the title.
    var icon: String?
    @Environment(AppServices.self) private var services
    @State private var isOpen = false

    var body: some View {
        if services.connection.settings.look != .classic {
            let picker = Picker(selection: $selection) {
                ForEach(options, id: \.value) { Text($0.name).tag($0.value) }
            } label: {
                if let icon { Label(title, systemImage: icon) } else { Text(title) }
            }
            if icon == nil { picker } else { picker.pickerStyle(.menu) }
        } else if let icon {
            Button { isOpen.toggle() } label: {
                HStack(spacing: 0) {
                    Label(title, systemImage: icon)
                    Spacer(minLength: 12)
                    Image(systemName: isOpen ? "chevron.up" : "chevron.down").font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(Palette.textSecondary).accessibilityHidden(true)
                }
            }
            .environment(\.staysOpen, true)
            .accessibilityValue(isOpen ? "Expanded" : "Collapsed")
            if isOpen { choices }
        } else {
            Section(title) { choices }
        }
    }

    private var choices: some View {
        ForEach(options, id: \.value) { option in
            MenuChoice(title: option.name, isNested: icon != nil, isChosen: option.value == selection) { selection = option.value }
        }
    }
}

// MARK: The card

/// Under its button, or above it when there is more room, inside the margins of the page.
func menuFrame(button: CGRect, size: CGSize, room: CGRect) -> CGRect {
    let (gap, margin): (CGFloat, CGFloat) = (4, 16)
    let below = room.maxY - margin - button.maxY - gap
    let above = button.minY - gap - room.minY
    let isBelow = size.height <= below || below >= above
    let height = max(0, min(size.height, isBelow ? below : above))
    let x = max(min(button.maxX, room.maxX - margin) - size.width, room.minX + margin)
    return CGRect(x: x, y: isBelow ? button.maxY + gap : button.minY - gap - height, width: size.width, height: height)
}

struct FloatingMenu<Entries: View>: View {
    let button: CGRect
    @ViewBuilder let entries: Entries
    @Environment(\.closeFloating) private var close
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        GeometryReader { space in
            let room = space.frame(in: .global)
            MenuLayout(
                button: button.offsetBy(dx: -room.minX, dy: -room.minY), widest: textSize.isAccessibilitySize ? .infinity : 280
            ) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) { parts }.padding(6)
                }
                .scrollBounceBehavior(.basedOnSize)
                .scrollIndicators(.automatic)
                // Near the top of the screen, iOS draws a scrolling view beyond its own edge.
                .clipShape(.rect(cornerRadius: Corner.md))
                .card(.clear)
                // Not on the card, or every word would have one.
                .background {
                    RoundedRectangle(cornerRadius: Corner.md).fill(Palette.surfaceHigh)
                        .shadow(color: .black.opacity(0.45), radius: 12, y: 4)
                }
                .accessibilityElement(children: .contain)
                .accessibilityAddTraits(.isModal)
            }
        }
        .background {
            Button { close() } label: { Color.clear.contentShape(.rect) }.buttonStyle(.plain).ignoresSafeArea()
                .accessibilityLabel("Close Menu")
        }
        .accessibilityAction(.escape) { close() }
        .buttonStyle(MenuEntryStyle())
    }

    /// A line between the sections, and their titles.
    private var parts: some View {
        Group(sections: entries) { sections in
            let shown = sections.filter { !$0.content.isEmpty }
            ForEach(shown) { section in
                if section.id != shown.first?.id {
                    Rectangle().fill(Palette.border).frame(height: 1).padding(.horizontal, 10).padding(.vertical, 6)
                }
                if !section.header.isEmpty {
                    section.header.role(.small, weight: .medium).foregroundStyle(Palette.textSecondary)
                        .padding(.horizontal, 10).padding(.top, 10).padding(.bottom, 4)
                        .accessibilityAddTraits(.isHeader)
                }
                section.content
            }
        }
    }
}

private struct MenuLayout: Layout {
    let button: CGRect
    let widest: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions()
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for card in subviews {
            let width = min(max(card.sizeThatFits(.unspecified).width, 208), widest, bounds.width - 32)
            let height = card.sizeThatFits(ProposedViewSize(width: width, height: nil)).height
            let frame = menuFrame(
                button: button.offsetBy(dx: bounds.minX, dy: bounds.minY), size: CGSize(width: width, height: height), room: bounds)
            card.place(at: frame.origin, proposal: ProposedViewSize(frame.size))
        }
    }
}

extension EnvironmentValues {
    /// The entry only opens or closes a part of its menu.
    @Entry fileprivate var staysOpen = false
}

/// Closes the menu before it acts.
private struct MenuEntryStyle: PrimitiveButtonStyle {
    func makeBody(configuration: Configuration) -> some View { MenuEntry(configuration: configuration) }
}

private struct MenuEntry: View {
    let configuration: PrimitiveButtonStyleConfiguration
    @Environment(\.closeFloating) private var close
    @Environment(\.staysOpen) private var staysOpen
    @Environment(\.isEnabled) private var isEnabled

    var body: some View {
        let isDestructive = configuration.role == .destructive
        Button {
            if staysOpen { configuration.trigger() } else { close { configuration.trigger() } }
        } label: {
            configuration.label
                .labelStyle(MenuLabelStyle(icon: isDestructive ? Palette.red : Palette.textSecondary))
                .role(.body).foregroundStyle(isDestructive ? Palette.red : Palette.text)
                .multilineTextAlignment(.leading).lineLimit(nil).fixedSize(horizontal: false, vertical: true)
                .opacity(isEnabled ? 1 : 0.5)
                .padding(.horizontal, 10).padding(.vertical, 8)
                .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
                .contentShape(.rect)
        }
        .buttonStyle(MenuPress())
    }
}

private struct MenuLabelStyle: LabelStyle {
    let icon: Color

    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 12) {
            configuration.icon.font(.system(size: 17)).foregroundStyle(icon).frame(width: 22)
            configuration.title
        }
    }
}

private struct MenuPress: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.background(configuration.isPressed ? Palette.surfaceHighest : .clear, in: .rect(cornerRadius: Corner.sm))
    }
}
