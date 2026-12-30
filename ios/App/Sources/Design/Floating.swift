import SwiftUI

/// Closes what floats. What comes after must wait, because iOS shows no page while another one goes.
struct CloseFloating {
    fileprivate var action: (@MainActor (@escaping @MainActor () -> Void) -> Void)?

    @MainActor func callAsFunction(then: @escaping @MainActor () -> Void = {}) {
        if let action { action(then) } else { then() }
    }
}

extension EnvironmentValues {
    @Entry var closeFloating = CloseFloating()
}

extension View {
    /// Shows something above everything else on the screen. It gets the place of this view in the window.
    func floating(isPresented: Binding<Bool>, @ViewBuilder content: @escaping (CGRect) -> some View) -> some View {
        background { FloatingAnchor(isPresented: isPresented, content: content).accessibilityHidden(true) }
    }
}

private struct FloatingAnchor<Content: View>: UIViewRepresentable {
    @Binding var isPresented: Bool
    @ViewBuilder let content: (CGRect) -> Content

    func makeCoordinator() -> FloatingHost { FloatingHost() }

    func makeUIView(context: Context) -> Anchor {
        let anchor = Anchor()
        anchor.isUserInteractionEnabled = false
        anchor.onWindow = { [weak host = context.coordinator] in host?.update() }
        context.coordinator.anchor = anchor
        return anchor
    }

    func updateUIView(_ anchor: Anchor, context: Context) {
        let host = context.coordinator
        let (services, navigator) = (context.environment[AppServices.self], context.environment[Navigator.self])
        let (size, theme) = (context.environment.dynamicTypeSize, context.environment.theme)
        host.isPresented = $isPresented
        host.content = { [weak host] place in
            AnyView(
                content(place)
                    .environment(services).environment(navigator)
                    .environment(\.closeFloating, CloseFloating { host?.close(then: $0) })
                    .environment(\.dynamicTypeSize, size).environment(\.theme, theme)
                    .role(.body).foregroundStyle(Palette.text).tint(Palette.green).preferredColorScheme(.dark))
        }
        host.update()
    }

    static func dismantleUIView(_ anchor: Anchor, coordinator: FloatingHost) { coordinator.leave() }

    final class Anchor: UIView {
        var onWindow: () -> Void = {}

        override func didMoveToWindow() {
            super.didMoveToWindow()
            if window != nil { onWindow() }
        }
    }
}

@MainActor
private final class FloatingHost {
    weak var anchor: UIView?
    var isPresented: Binding<Bool>?
    var content: ((CGRect) -> AnyView)?
    private var page: UIHostingController<AnyView>?
    private var place = CGRect.zero
    private var isClosing = false
    /// The owner may need a moment to notice the answer. It must not be asked twice.
    private var isAnswered = false

    func update() {
        guard isPresented?.wrappedValue == true else {
            isAnswered = false
            if page != nil, !isClosing { close {} }
            return
        }
        if let page {
            if !isClosing, let content { page.rootView = content(place) }
        } else if !isAnswered {
            // Not in the middle of an update of the page.
            Task { show() }
        }
    }

    private func show() {
        guard page == nil, !isAnswered, isPresented?.wrappedValue == true, let content, let anchor, let window = anchor.window,
            var top = window.rootViewController
        else { return }
        while let next = top.presentedViewController { top = next }
        if top.isBeingDismissed || top.isBeingPresented, let change = top.transitionCoordinator {
            change.animate(alongsideTransition: nil) { [weak self] _ in Task { self?.show() } }
            return
        }
        place = anchor.convert(anchor.bounds, to: nil)
        let page = UIHostingController(rootView: content(place))
        page.modalPresentationStyle = .overFullScreen
        page.view.backgroundColor = .clear
        page.view.alpha = 0
        self.page = page
        top.present(page, animated: false) { UIView.animate(withDuration: 0.14) { page.view.alpha = 1 } }
    }

    func close(then: @escaping @MainActor () -> Void) {
        guard let page, !isClosing else { return }
        isClosing = true
        UIView.animate(withDuration: 0.12) {
            page.view.alpha = 0
        } completion: { _ in
            page.dismiss(animated: false) { [self] in
                self.page = nil
                isClosing = false
                isPresented?.wrappedValue = false
                isAnswered = isPresented?.wrappedValue == true
                then()
            }
        }
    }

    /// The page it belongs to is gone.
    func leave() {
        guard !isClosing else { return }
        page?.dismiss(animated: false)
        page = nil
    }
}
