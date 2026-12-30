import SwiftUI

private enum Scroll {
    /// At both ends.
    static let wait = 2.0
    /// Points in a second, on average.
    static let speed = 28.0
    static let fade: CGFloat = 16
}

/// How far a text that is too long has moved to the left. It goes to its end and back, with a soft start and stop.
func scrollOffset(after seconds: Double, textWidth: CGFloat, room: CGFloat) -> CGFloat {
    guard textWidth > room, room > 0 else { return 0 }
    let way = Double(textWidth - room)
    let glide = way / Scroll.speed
    let leg = Scroll.wait + glide
    let time = seconds.truncatingRemainder(dividingBy: 2 * leg)
    let part = min(max((time.truncatingRemainder(dividingBy: leg) - Scroll.wait) / glide, 0), 1)
    let moved = way * (1 - cos(.pi * part)) / 2
    return time < leg ? moved : way - moved
}

/// Whether the first letter belongs to a script that is read from right to left.
func readsFromTheRight(_ text: String) -> Bool {
    guard let letter = text.unicodeScalars.first(where: { $0.properties.isAlphabetic }) else { return false }
    return (0x0590...0x08FF).contains(letter.value) || (0xFB1D...0xFEFC).contains(letter.value)
}

/// One line that scrolls to its end and back when it is too long. With Reduce Motion, it takes two lines instead.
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

        /// Clear once as much text as the fade is wide lies beyond the edge.
        private func edge(hidden: CGFloat) -> Color { .black.opacity(max(0, 1 - hidden / Scroll.fade)) }

        private var moving: some View {
            let fromRight = readsFromTheRight(text)
            return TimelineView(.animation) { moment in
                let offset = scrollOffset(after: moment.date.timeIntervalSince(start), textWidth: textWidth, room: room)
                whole
                .offset(x: fromRight ? offset : -offset)
                .frame(width: room, alignment: .leading)
                .mask {
                    HStack(spacing: 0) {
                        // The first and the last letter are whole while the text waits there.
                        LinearGradient(colors: [edge(hidden: offset), .black], startPoint: .leading, endPoint: .trailing)
                            .frame(width: Scroll.fade)
                        Color.black
                        LinearGradient(colors: [.black, edge(hidden: textWidth - room - offset)], startPoint: .leading, endPoint: .trailing)
                            .frame(width: Scroll.fade)
                    }
                }
            }
            .environment(\.layoutDirection, fromRight ? .rightToLeft : .leftToRight)
        }
    }
}
