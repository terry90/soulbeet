import SwiftUI

/// Nothing for none, and never wider than two signs.
func countText(_ count: Int) -> String? { count <= 0 ? nil : count > 9 ? "9+" : "\(count)" }

/// The number at the corner of a button.
struct CountBadge: View {
    let count: Int

    var body: some View {
        if let text = countText(count) {
            Text(text).font(.system(size: 11, weight: .bold)).monospacedDigit()
                .foregroundStyle(Palette.greenInk)
                .padding(.horizontal, 4)
                .frame(minWidth: 17, minHeight: 17)
                .background(Palette.greenSolid, in: .capsule)
                .accessibilityHidden(true)
        }
    }
}

/// An icon at the top of a page, with a number.
struct CountedIcon: View {
    let icon: String
    var count = 0

    var body: some View {
        // The bar has a fixed height, so the icon does not grow with the text.
        // The number stays inside the glass around the buttons. A wider one covers no more of the icon.
        Image(systemName: icon).font(.system(size: 18))
            .overlay(alignment: .topTrailing) {
                CountBadge(count: count).fixedSize().alignmentGuide(.trailing) { $0[.leading] + 8 }.offset(y: -5)
            }
            .frame(minWidth: 44, minHeight: 44).contentShape(.rect)
    }
}
