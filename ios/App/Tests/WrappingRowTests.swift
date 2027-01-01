import SwiftUI
import Testing

@testable import Soulbeet

@MainActor
struct WrappingRowTests {
    /// Widths like these do not add up exactly. What fits while measuring must not wrap afterwards, over what comes below.
    @Test func whatFitsStaysInOneLine() async throws {
        var places: [Int: CGFloat] = [:]
        let widths = (0..<60).map { 70.1 + CGFloat($0) / 3 }
        let page = VStack(spacing: 0) {
            ForEach(widths.indices, id: \.self) { row in
                WrappingRow(spacing: 14.1, lineSpacing: 6) {
                    Color.clear.frame(width: widths[row], height: 4)
                    Color.clear.frame(width: 91.7 - widths[row] / 7, height: 4)
                        .onGeometryChange(for: CGFloat.self) { $0.bounds(of: .named(row))?.minY ?? 0 } action: { places[row] = -$0 }
                }
                .coordinateSpace(.named(row))
            }
        }
        let scene = try #require(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIHostingController(rootView: page)
        window.isHidden = false
        for _ in 0..<100 where places.count < widths.count { try await Task.sleep(for: .milliseconds(20)) }
        #expect(places.count == widths.count && places.values.allSatisfy { abs($0) < 1 }, "\(places.filter { abs($0.value) >= 1 })")
    }
}
