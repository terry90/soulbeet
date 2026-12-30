import SwiftUI
import Testing

@testable import Soulbeet

@MainActor
struct LoadedListTests {
    /// Without a size, the page would lose its background, and what is pinned at the top would sit in the middle.
    @Test func fillsThePageBeforeTheListIsRead() async throws {
        let stage = try await Stage()
        let list = Loaded(
            emptyText: "", emptyIcon: "", load: { try await Task.sleep(for: .seconds(60)) }, isEmpty: { _ in false }
        ) { Text("Read") }
        let page = UIHostingController(rootView: list.environment(stage.services))
        #expect(page.sizeThatFits(in: CGSize(width: 340, height: 600)) == CGSize(width: 340, height: 600))
    }
}
