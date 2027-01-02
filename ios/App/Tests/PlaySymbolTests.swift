import SwiftUI
import Testing

@testable import Soulbeet

/// The player loads for a moment each time it goes on. The button must not blink then.
@MainActor
struct PlaySymbolTests {
    @Observable final class Player {
        var isPlaying = false
        var isLoading = false
        var sign: PlayDisc.Sign { isLoading ? .loading : isPlaying ? .pause : .play }
    }

    private struct Page: View {
        let player: Player
        var body: some View { PlayDisc(size: .player, sign: player.sign) }
    }

    private let player = Player()
    private let window: UIWindow

    init() throws {
        window = UIWindow(windowScene: try #require(UIApplication.shared.connectedScenes.first as? UIWindowScene))
        window.rootViewController = UIHostingController(rootView: Page(player: player))
        window.isHidden = false
        window.layoutIfNeeded()
    }

    private var hasSpinner: Bool {
        func all(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(all) }
        return all(window).contains { $0 is UIActivityIndicatorView }
    }

    /// A menu shows nothing but a picture, in its own color.
    @Test func theCloudIsAPictureForAMenu() {
        let cloud = CloudPlay.forMenu
        #expect(cloud.renderingMode == .alwaysTemplate && (16...28).contains(cloud.size.width), "\(cloud.size)")
    }

    @Test func noSpinnerForAShortWait() async throws {
        defer { window.isHidden = true }
        try await Task.sleep(for: .milliseconds(100))
        let start = ContinuousClock.now
        (player.isPlaying, player.isLoading) = (true, true)
        for _ in 0..<4 {
            try await Task.sleep(for: .milliseconds(40))
            let isTooSoon = hasSpinner
            // On a slow Mac the short wait can become a long one, and then the spinner is right.
            if start.duration(to: .now) < .milliseconds(500) { #expect(!isTooSoon) }
        }
        player.isLoading = false
        try await Task.sleep(for: .milliseconds(700))
        #expect(!hasSpinner)
    }

    @Test func aSpinnerForALongWait() async throws {
        defer { window.isHidden = true }
        (player.isPlaying, player.isLoading) = (true, true)
        try await Task.sleep(for: .milliseconds(1200))
        #expect(hasSpinner)
        player.isLoading = false
        try await Task.sleep(for: .milliseconds(700))
        #expect(!hasSpinner)
    }
}
