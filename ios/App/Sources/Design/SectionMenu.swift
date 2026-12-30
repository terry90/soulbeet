import SwiftUI

protocol MenuSection: CaseIterable, Hashable where AllCases: RandomAccessCollection {
    var title: String { get }
    var icon: String { get }
}

/// Chooses which part of a page is shown.
struct SectionMenu<Section: MenuSection>: View {
    @Binding var section: Section
    /// What is going on in a part, in a few words.
    var note: (Section) -> String? = { _ in nil }
    @Environment(AppServices.self) private var services
    @State private var opener = MenuOpener()

    var body: some View {
        if services.connection.settings.look == .classic {
            ActionMenu {
                ForEach(Array(Section.allCases), id: \.self) { item in
                    MenuChoice(title: item.title, detail: note(item), icon: item.icon, isChosen: item == section) { section = item }
                }
            } label: {
                card { Image(systemName: "chevron.down").font(.system(size: 14, weight: .semibold)).foregroundStyle(Palette.textSecondary) }
                    .card().contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityElement()
            .accessibilityLabel("Section").accessibilityValue(section.title).accessibilityAddTraits(.isButton)
        } else {
            card {
                GlassMenu(
                    opener: opener, icon: "chevron.down", iconSize: 14, color: Palette.textSecondary,
                    choices: Section.allCases.map { item in
                        .init(title: item.title, detail: note(item), icon: item.icon, isChosen: item == section) { section = item }
                    })
            }
            .opensMenu(opener, title: "Section", value: section.title)
            // Below what is touched.
            .card()
        }
    }

    private func card(@ViewBuilder arrow: () -> some View) -> some View {
        HStack(spacing: 12) {
            Image(systemName: section.icon).font(.system(size: 18)).foregroundStyle(Palette.green).frame(width: 22).allowsHitTesting(false)
            Text(section.title).role(.title).foregroundStyle(Palette.text).allowsHitTesting(false)
            Spacer(minLength: 8)
            arrow()
        }
        .padding(.horizontal, 16).padding(.vertical, 8)
        .frame(minHeight: 56)
    }
}

/// Opens the menu of a small button from anywhere in its row.
@MainActor final class MenuOpener {
    fileprivate weak var button: UIButton?
    func open() { button?.performPrimaryAction() }
}

/// What is chosen, as a button of iOS that turns into the menu and back. It is no larger than the words and the arrow:
/// iOS draws everything in the button into the glass, so a whole row would be bent with it.
struct GlassMenu: UIViewRepresentable {
    struct Choice {
        let title: String
        var detail: String?
        var icon: String?
        let isChosen: Bool
        let choose: () -> Void
    }

    let opener: MenuOpener
    var name: String?
    let icon: String
    let iconSize: CGFloat
    let color: Color
    let choices: [Choice]

    func makeUIView(context: Context) -> UIButton {
        let button = UIButton(type: .system)
        button.showsMenuAsPrimaryAction = true
        button.setContentHuggingPriority(.required, for: .horizontal)
        button.setContentHuggingPriority(.required, for: .vertical)
        // The row says it all.
        button.isAccessibilityElement = false
        return button
    }

    func updateUIView(_ button: UIButton, context: Context) {
        opener.button = button
        var look = UIButton.Configuration.plain()
        look.contentInsets = .zero
        look.baseForegroundColor = UIColor(color)
        look.image = UIImage(systemName: icon, withConfiguration: UIImage.SymbolConfiguration(pointSize: iconSize, weight: .semibold))
        look.imagePlacement = .trailing
        look.imagePadding = 6
        if let name {
            let font = uiFont(.body, category: UIContentSizeCategory(context.environment.dynamicTypeSize))
            look.attributedTitle = AttributedString(name, attributes: AttributeContainer([.font: font]))
        }
        button.configuration = look
        button.isEnabled = context.environment.isEnabled
        button.menu = UIMenu(
            options: .singleSelection,
            children: choices.map { choice in
                UIAction(
                    title: choice.title, subtitle: choice.detail, image: choice.icon.flatMap { UIImage(systemName: $0) },
                    state: choice.isChosen ? .on : .off
                ) { _ in choice.choose() }
            })
    }
}

extension View {
    /// A tap next to the button opens its menu too. For VoiceOver, the row is one button.
    func opensMenu(_ opener: MenuOpener, title: String, value: String, reach: CGFloat = 0) -> some View {
        accessibilityHidden(true).background {
            Color.clear.contentShape(.rect).onTapGesture { opener.open() }
                .accessibilityElement().accessibilityLabel(title).accessibilityValue(value)
                .accessibilityAddTraits(.isButton).accessibilityAction { opener.open() }
                .padding(.vertical, -reach)
        }
    }
}
