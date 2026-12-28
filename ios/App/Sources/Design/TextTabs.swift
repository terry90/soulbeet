import SwiftUI

/// Words in a row, with a line under the chosen one. As on Soulbeet's website.
struct TextTabs<Value: Hashable>: View {
    let tabs: [(value: Value, title: String)]
    @Binding var chosen: Value

    var body: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 24) {
                ForEach(tabs, id: \.value) { tab in
                    let isChosen = tab.value == chosen
                    Button { chosen = tab.value } label: {
                        Text(tab.title).role(.body, weight: isChosen ? .semibold : .medium)
                            .foregroundStyle(isChosen ? Palette.text : Palette.textSecondary)
                            .frame(minWidth: 28, minHeight: 44)
                            .overlay(alignment: .bottom) {
                                if isChosen { Capsule().fill(Palette.pink).frame(height: 2) }
                            }
                            .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(isChosen ? .isSelected : [])
                }
            }
        }
        .scrollIndicators(.hidden)
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
    }
}
