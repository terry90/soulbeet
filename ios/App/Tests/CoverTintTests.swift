import Foundation
import Testing

@testable import Soulbeet

/// The examples of Soulbeet's Android app.
struct CoverTintTests {
    @Test(arguments: [0xFF00_0000, 0xFF88_8888, 0xFFFF_FFFF] as [UInt32])
    func plainCoversKeepTheirShade(shade: UInt32) {
        #expect(mainColor(of: Array(repeating: shade, count: 32)) == RGB(shade))
    }

    @Test func clearPixelsDoNotCount() {
        var pixels = [UInt32](repeating: 0x00FF_0000, count: 64)
        #expect(mainColor(of: pixels) == nil)
        pixels[0] = 0xFF00_00FF
        #expect(mainColor(of: pixels) == RGB(0xFF00_00FF))
    }

    @Test(arguments: [0xFFFF_B133, 0xFF00_FFFF] as [UInt32])
    func vividDetailsStandOut(detail: UInt32) {
        let pixels = (0..<100).map { $0 < 10 ? detail : 0xFF00_0000 }
        #expect(mainColor(of: pixels) == RGB(detail))
    }

    @Test func textStaysReadableOnEveryCover() {
        let grays = stride(from: UInt32(0), through: 255, by: 5).map { RGB($0 << 16 | $0 << 8 | $0) }
        for cover in grays + [RGB(0xFFFF_FF00), RGB(0xFF00_FF00), RGB(0xFF00_FFFF)] {
            for stop in panelColors(tint: cover) {
                #expect(contrast(RGB(0xFFED_E6F5), stop) >= 4.5)
            }
            // The artist is dimmer, and never at the top, where the first color is.
            for stop in panelColors(tint: cover).dropFirst() {
                #expect(contrast(RGB(0xFFF6_F2FB).over(stop, strength: Palette.dimmed), stop) >= 7)
            }
        }
    }

    private func contrast(_ a: RGB, _ b: RGB) -> Double {
        let (low, high) = (min(a.luminance, b.luminance), max(a.luminance, b.luminance))
        return (high + 0.05) / (low + 0.05)
    }

    /// A tap meant for Next must not drop the song that came instead.
    @Test(arguments: [(0.1, true), (0.49, true), (0.5, false), (3, false)])
    func dropWaitsAMoment(seconds: Double, ignored: Bool) {
        let shown = Date.now
        #expect(isTooSoonToDrop(shownAt: shown, now: shown + seconds) == ignored)
    }
}
