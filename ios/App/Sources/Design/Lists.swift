import SwiftUI

/// Rows from edge to edge.
struct PlainList<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        List {
            Group { content }.listRowBackground(Color.clear).listRowSeparatorTint(Palette.border)
        }
        .listStyle(.plain)
    }
}

/// Rows in cards.
struct CardList<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        List {
            Group { content }.listRowBackground(Palette.surface).listRowSeparatorTint(Palette.border)
        }
        .listStyle(.insetGrouped)
    }
}

/// The title of a part of a list.
struct ListHeading: View {
    let title: String
    init(_ title: String) { self.title = title }
    var body: some View { Heading(title).textCase(nil) }
}

/// Says what the settings below it apply to.
struct ScopeHeading: View {
    let title: String
    init(_ title: String) { self.title = title }

    var body: some View {
        Text(title).role(.small, weight: .medium).foregroundStyle(Palette.textSecondary).textCase(nil).accessibilityAddTraits(.isHeader)
    }
}

/// Explains the rows above it.
struct ListNote: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View { Text(text).role(.small).foregroundStyle(Palette.textSecondary).textCase(nil) }
}

/// In the place of a list: why there is nothing.
struct Message<Actions: View>: View {
    let title: String
    let icon: String
    var text: String?
    @ViewBuilder var actions: Actions

    var body: some View {
        // Large text can need more than the page. Also makes pulling down possible.
        GeometryReader { space in
            ScrollView {
                VStack(spacing: 24) {
                    VStack(spacing: 8) {
                        Image(systemName: icon).font(.system(size: 40)).foregroundStyle(Palette.textMuted).padding(.bottom, 8)
                            .accessibilityHidden(true)
                        Text(title).role(.title).foregroundStyle(Palette.text)
                        if let text { Text(text).role(.body).foregroundStyle(Palette.textSecondary) }
                    }
                    .accessibilityElement(children: .combine)
                    actions
                }
                .multilineTextAlignment(.center)
                .padding(32)
                .frame(maxWidth: .infinity, minHeight: space.size.height)
            }
        }
    }
}

extension Message where Actions == EmptyView {
    init(title: String, icon: String, text: String? = nil) { self.init(title: title, icon: icon, text: text) {} }
}

extension View {
    /// Stays above a list while the list scrolls.
    func pinnedAtTop(@ViewBuilder _ content: () -> some View) -> some View {
        safeAreaInset(edge: .top, spacing: 0) {
            content()
                .padding(.horizontal, 16).padding(.vertical, 10)
                .frame(maxWidth: .infinity)
                // Further up it would cover the large title, which iOS draws behind it.
                .background(Palette.canvas, ignoresSafeAreaEdges: [])
                // The list needs some room, too.
                .dynamicTypeSize(...DynamicTypeSize.accessibility2)
        }
    }
}
