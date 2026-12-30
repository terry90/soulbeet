import SwiftUI

enum PageKind {
    /// The first page of a tab.
    case first
    case pushed
    case sheet
}

extension View {
    /// The title and buttons at the top of a page, in the look the user chose.
    func pageTop(_ title: String, _ kind: PageKind = .pushed, @ViewBuilder actions: @escaping () -> some View) -> some View {
        modifier(PageTop(title: title, kind: kind, actions: actions))
    }

    func pageTop(_ title: String, _ kind: PageKind = .pushed) -> some View { pageTop(title, kind) { EmptyView() } }

    /// Buttons that come later than the page, for example when an album was read.
    func pageActions(@ViewBuilder _ actions: @escaping () -> some View) -> some View {
        modifier(PageActions(actions: actions))
    }
}

private struct PageTop<Actions: View>: ViewModifier {
    let title: String
    let kind: PageKind
    @ViewBuilder let actions: () -> Actions
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @Environment(\.bottomRoom) private var room

    func body(content: Content) -> some View {
        let isClassic = services.connection.settings.look == .classic
        content
            .safeAreaPadding(.bottom, kind == .sheet ? 0 : room)
            .page()
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .navigationBarBackButtonHidden(isClassic && kind == .pushed)
            .toolbar {
                if kind == .first {
                    ToolbarItem(placement: .topBarLeading) { FirstPageTitle(title: title) }.withoutGlass()
                    ToolbarItem(placement: .principal) { Color.clear.frame(width: 1, height: 1).accessibilityHidden(true) }
                } else {
                    ToolbarItem(placement: .principal) { InlineTitle(title: title) }
                }
                if isClassic, kind == .pushed {
                    ToolbarItem(placement: .topBarLeading) {
                        Button("Back", systemImage: "chevron.backward") { dismiss() }.tint(Palette.text)
                    }
                    .withoutGlass()
                }
            }
            .pageActions(actions)
            .toolbarBackground(isClassic ? .visible : .automatic, for: .navigationBar)
            .toolbarBackground(Palette.canvas, for: .navigationBar)
            .overlay(alignment: .top) {
                if isClassic { Rectangle().fill(Palette.border).frame(height: 1).accessibilityHidden(true) }
            }
            .background { SwipeBack() }
            // It covers the button that stops one.
            .onAppear { if kind == .sheet { services.clips.leave() } }
    }
}

private struct PageActions<Actions: View>: ViewModifier {
    @ViewBuilder let actions: () -> Actions
    @Environment(AppServices.self) private var services

    func body(content: Content) -> some View {
        content.toolbar {
            let group = ToolbarItemGroup(placement: .topBarTrailing) { actions().tint(Palette.text) }
            if services.connection.settings.look == .classic { group.withoutGlass() } else { group }
        }
    }
}

private struct FirstPageTitle: View {
    let title: String

    var body: some View {
        HStack(spacing: 10) {
            Image(decorative: "Beet").resizable().scaledToFit().frame(width: 24, height: 24)
            Text(title).role(.titleLarge).foregroundStyle(Palette.text)
        }
        .fixedSize()
        // The bar has a fixed height.
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

/// iOS draws titles in its own font only.
private struct InlineTitle: View {
    let title: String

    var body: some View {
        Text(title).role(.title).foregroundStyle(Palette.text).lineLimit(1)
            // The bar has a fixed height.
            .dynamicTypeSize(...DynamicTypeSize.xxLarge)
            .accessibilityAddTraits(.isHeader)
    }
}

extension ToolbarContent {
    @ToolbarContentBuilder fileprivate func withoutGlass() -> some ToolbarContent {
        if #available(iOS 26, *) { sharedBackgroundVisibility(.hidden) } else { self }
    }
}

/// iOS turns swiping back off when its own back button is hidden. This turns it on again.
/// Every page has one, because the recognizer forgets a page that is gone.
private struct SwipeBack: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Finder { Finder() }
    func updateUIViewController(_ controller: Finder, context: Context) {}

    final class Finder: UIViewController, UIGestureRecognizerDelegate {
        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            navigationController?.interactivePopGestureRecognizer?.delegate = self
        }

        func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
            // Without a page to go back to, or during another change of pages, iOS would get stuck.
            guard let stack = navigationController else { return false }
            return stack.viewControllers.count > 1 && stack.transitionCoordinator == nil
        }

        /// The edge goes first. Otherwise a row with swipe actions takes the swipe.
        func gestureRecognizer(
            _ recognizer: UIGestureRecognizer, shouldBeRequiredToFailBy other: UIGestureRecognizer
        ) -> Bool { other is UIPanGestureRecognizer }
    }
}
