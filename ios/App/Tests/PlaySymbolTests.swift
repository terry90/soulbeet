import SwiftUI
import Testing

@testable import Soulbeet

/// The player loads for a moment each time it goes on. The button must not blink then.
@MainActor
struct PlaySymbolTests {
    @Observable final class Player {
        var sign = PlayDisc.Sign.play
    }

    private struct Page: View {
        let player: Player
        var body: some View { PlayDisc(size: .player, sign: player.sign) }
    }

    private struct Word: View {
        let player: Player
        var body: some View {
            Button {} label: { PlayLabel(word: "Play", isLoading: player.sign == .loading) }.buttonStyle(FilledButton(plays: true))
        }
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
        player.sign = .loading
        for _ in 0..<4 {
            try await Task.sleep(for: .milliseconds(40))
            let isTooSoon = hasSpinner
            // On a slow Mac the short wait can become a long one, and then the spinner is right.
            if start.duration(to: .now) < .milliseconds(500) { #expect(!isTooSoon) }
        }
        player.sign = .pause
        try await Task.sleep(for: .milliseconds(700))
        #expect(!hasSpinner)
    }

    @Test(arguments: [PlayDisc.Sign.loading, .starting])
    func aSpinnerForALongWait(sign: PlayDisc.Sign) async throws {
        defer { window.isHidden = true }
        player.sign = sign
        try await Task.sleep(for: .milliseconds(1200))
        #expect(hasSpinner)
        player.sign = .pause
        try await Task.sleep(for: .milliseconds(700))
        #expect(!hasSpinner)
    }

    /// Nothing can be paused before the player has the songs.
    @Test func whatStartsStillShowsPlay() throws {
        func drawn(_ sign: PlayDisc.Sign) throws -> Data {
            try #require(ImageRenderer(content: PlayDisc(size: .player, sign: sign)).uiImage?.pngData())
        }
        let (starting, play, loading) = (try drawn(.starting), try drawn(.play), try drawn(.loading))
        #expect(starting == play && starting != loading)
        #expect(PlayDisc.Sign.starting.word == "Play")
    }

    /// The spinner takes the place of the sign.
    @Test(arguments: [DynamicTypeSize.large, .accessibility5])
    func theWordStaysWhileItLoads(size: DynamicTypeSize) async throws {
        defer { window.isHidden = true }
        let page = UIHostingController(rootView: Word(player: player).environment(\.dynamicTypeSize, size))
        window.rootViewController = page
        window.layoutIfNeeded()
        let room = CGSize(width: 340, height: 600)
        let before = page.sizeThatFits(in: room)
        player.sign = .loading
        try await Task.sleep(for: .milliseconds(1200))
        #expect(hasSpinner)
        #expect(page.sizeThatFits(in: room) == before)
    }
}
