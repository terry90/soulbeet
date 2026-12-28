import SwiftUI

private enum Scroll {
    static let wait = 2.0
    /// Points in a second.
    static let speed = 30.0
    /// Before the text begins again.
    static let gap: CGFloat = 48
    static let fade: CGFloat = 16
}

/// How far a text that is too long has moved to the left.
func scrollOffset(after seconds: Double, textWidth: CGFloat, room: CGFloat) -> CGFloat {
    guard textWidth > room, room > 0 else { return 0 }
    let way = Double(textWidth + Scroll.gap)
    let time = seconds.truncatingRemainder(dividingBy: Scroll.wait + way / Scroll.speed)
    return max(0, time - Scroll.wait) * Scroll.speed
}

/// Whether the first letter belongs to a script that is read from right to left.
func readsFromTheRight(_ text: String) -> Bool {
    guard let letter = text.unicodeScalars.first(where: { $0.properties.isAlphabetic }) else { return false }
    return (0x0590...0x08FF).contains(letter.value) || (0xFB1D...0xFEFC).contains(letter.value)
}

/// One line that scrolls when it is too long. With Reduce Motion, it takes two lines instead.
struct ScrollingText: View {
    let text: String
    let role: TextRole
    @Environment(\.accessibilityReduceMotion) private var reducesMotion

    init(_ text: String, role: TextRole) {
        self.text = text
        self.role = role
    }

    var body: some View {
        if reducesMotion {
            Text(text).role(role).lineLimit(2).frame(maxWidth: .infinity, alignment: .leading)
        } else {
            // Another text begins at its start.
            Line(text: text, role: role).id(text)
        }
    }

    private struct Line: View {
        let text: String
        let role: TextRole
        @State private var textWidth: CGFloat = 0
        @State private var room: CGFloat = 0
        @State private var start = Date.now

        var body: some View {
            let isLong = textWidth > room && room > 0
            Text(text).role(role).lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .opacity(isLong ? 0 : 1)
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { room = $0 }
                .background(alignment: .leading) {
                    whole.hidden().onGeometryChange(for: CGFloat.self) { $0.size.width } action: { textWidth = $0 }
                }
                .overlay(alignment: .leading) { if isLong { moving } }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(text)
        }

        private var whole: some View { Text(text).role(role).lineLimit(1).fixedSize() }

        private var moving: some View {
            let fromRight = readsFromTheRight(text)
            return TimelineView(.animation) { moment in
                let offset = scrollOffset(after: moment.date.timeIntervalSince(start), textWidth: textWidth, room: room)
                HStack(spacing: Scroll.gap) {
                    whole
                    whole
                }
                .offset(x: fromRight ? offset : -offset)
                .frame(width: room, alignment: .leading)
                .mask {
                    HStack(spacing: 0) {
                        // The first letter is whole while the text waits.
                        LinearGradient(colors: [.black.opacity(max(0, 1 - offset / Scroll.fade)), .black], startPoint: .leading, endPoint: .trailing)
                            .frame(width: Scroll.fade)
                        Color.black
                        LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing)
                            .frame(width: Scroll.fade)
                    }
                }
            }
            .environment(\.layoutDirection, fromRight ? .rightToLeft : .leftToRight)
        }
    }
}
