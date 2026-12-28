import SwiftUI

extension View {
    /// Asks something above the page. Cancel stands first. Without actions, there is an OK.
    func question(
        _ title: String, isPresented: Binding<Bool>, @ViewBuilder actions: @escaping () -> some View,
        @ViewBuilder message: @escaping () -> some View
    ) -> some View {
        question(title, isPresented: isPresented, field: { EmptyView() }, actions: actions, message: message)
    }

    /// With something to fill in.
    func question(
        _ title: String, isPresented: Binding<Bool>, @ViewBuilder field: @escaping () -> some View,
        @ViewBuilder actions: @escaping () -> some View, @ViewBuilder message: @escaping () -> some View
    ) -> some View {
        modifier(Asking(title: title, isPresented: isPresented, isList: false, field: field, actions: actions, message: message))
    }

    /// About `item`, while there is one.
    func question<Item>(
        _ title: String, isPresented: Binding<Bool>, presenting item: Item?, @ViewBuilder actions: @escaping (Item) -> some View,
        @ViewBuilder message: @escaping (Item) -> some View
    ) -> some View {
        question(title, isPresented: isPresented) { if let item { actions(item) } } message: { if let item { message(item) } }
    }

    /// Lets the user choose what to do. iOS shows it at its button and adds Cancel.
    func options(
        _ title: String, isPresented: Binding<Bool>, @ViewBuilder actions: @escaping () -> some View,
        @ViewBuilder message: @escaping () -> some View
    ) -> some View {
        modifier(
            Asking(title: title, isPresented: isPresented, isList: true, field: { EmptyView() }, actions: actions, message: message))
    }
}

private struct Asking<Field: View, Actions: View, Message: View>: ViewModifier {
    let title: String
    @Binding var isPresented: Bool
    let isList: Bool
    @ViewBuilder let field: () -> Field
    @ViewBuilder let actions: () -> Actions
    @ViewBuilder let message: () -> Message
    @Environment(AppServices.self) private var services

    func body(content: Content) -> some View {
        let isClassic = services.connection.settings.look == .classic
        content
            .alert(title, isPresented: isClassic || isList ? .constant(false) : $isPresented) {
                field()
                actions()
            } message: {
                message()
            }
            .confirmationDialog(
                title, isPresented: isClassic || !isList ? .constant(false) : $isPresented, titleVisibility: .visible, actions: actions,
                message: message
            )
            .floating(isPresented: isClassic ? $isPresented : .constant(false)) { _ in
                QuestionCard(title: title, hasField: Field.self != EmptyView.self) {
                    field()
                } actions: {
                    if isList { Button("Cancel", role: .cancel) {} }
                    if Actions.self == EmptyView.self { Button("OK") {} } else { actions() }
                } message: {
                    message()
                }
            }
    }
}

/// As the dialogs on Android.
private struct QuestionCard<Field: View, Actions: View, Message: View>: View {
    let title: String
    let hasField: Bool
    @ViewBuilder let field: Field
    @ViewBuilder let actions: Actions
    @ViewBuilder let message: Message
    @FocusState private var isTyping: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 24) {
            // Large text can need more than the screen.
            ViewThatFits(in: .vertical) {
                words
                ScrollView { words }
            }
            AnswerLayout { actions }
            .buttonStyle(AnswerStyle())
        }
        .padding(24)
        .frame(maxWidth: 400)
        .card(Palette.surfaceHigh, corner: 28)
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isModal)
        .padding(.horizontal, 28).padding(.vertical, 16)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background { Color.black.opacity(0.6).ignoresSafeArea().accessibilityHidden(true) }
        .onAppear { isTyping = hasField }
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(title).role(.title).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
            message.role(.body).foregroundStyle(Palette.textSecondary)
            if hasField {
                field.focused($isTyping).role(.body).foregroundStyle(Palette.text)
                    .padding(.horizontal, 14).frame(minHeight: 48).card(Palette.surfaceLow)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Side by side at the right. Without enough room below each other, equally wide, with Cancel at the end.
private struct AnswerLayout: Layout {
    private let gap: CGFloat = 8

    private func isRow(_ subviews: Subviews, in width: CGFloat) -> Bool {
        subviews.reduce(-gap) { $0 + $1.sizeThatFits(.unspecified).width + gap } <= width
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.replacingUnspecifiedDimensions().width
        if isRow(subviews, in: width) {
            return CGSize(width: width, height: subviews.map { $0.sizeThatFits(.unspecified).height }.max() ?? 0)
        }
        let heights = subviews.map { $0.sizeThatFits(ProposedViewSize(width: width, height: nil)).height }
        return CGSize(width: width, height: heights.reduce(-gap) { $0 + $1 + gap })
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        if isRow(subviews, in: bounds.width) {
            var x = bounds.maxX
            for answer in subviews.reversed() {
                let size = answer.sizeThatFits(.unspecified)
                x -= size.width
                answer.place(at: CGPoint(x: x, y: bounds.midY), anchor: .leading, proposal: ProposedViewSize(size))
                x -= gap
            }
        } else {
            var y = bounds.minY
            for answer in Array(subviews.dropFirst()) + subviews.prefix(1) {
                let height = answer.sizeThatFits(ProposedViewSize(width: bounds.width, height: nil)).height
                answer.place(at: CGPoint(x: bounds.minX, y: y), proposal: ProposedViewSize(width: bounds.width, height: height))
                y += height + gap
            }
        }
    }
}

/// Closes the question before it acts.
private struct AnswerStyle: PrimitiveButtonStyle {
    func makeBody(configuration: Configuration) -> some View { Answer(configuration: configuration) }
}

private struct Answer: View {
    let configuration: PrimitiveButtonStyleConfiguration
    @Environment(\.closeFloating) private var close

    var body: some View {
        let isCancel = configuration.role == .cancel
        let isDestructive = configuration.role == .destructive
        Button { close { configuration.trigger() } } label: {
            configuration.label.role(.body, weight: .semibold)
                .foregroundStyle(isCancel ? Palette.textSecondary : isDestructive ? Palette.sunken : Palette.greenInk)
                .multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, isCancel ? 14 : 20).padding(.vertical, 10)
                .frame(maxWidth: .infinity, minHeight: 44)
                .background(isCancel ? .clear : isDestructive ? Palette.red : Palette.greenSolid, in: .capsule)
                .contentShape(.rect)
        }
        .buttonStyle(PressedLighter())
    }
}

private struct PressedLighter: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View { configuration.label.opacity(configuration.isPressed ? 0.7 : 1) }
}
