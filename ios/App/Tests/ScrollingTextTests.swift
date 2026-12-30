import SwiftUI
import Testing

@testable import Soulbeet

struct ScrollingTextTests {
    @Test func scrollsToTheEndAndBack() {
        // 140 points at 28 a second are 5 seconds each way, with 2 seconds of rest at both ends.
        func offset(_ seconds: Double) -> CGFloat { scrollOffset(after: seconds, textWidth: 340, room: 200) }
        #expect(offset(0) == 0 && offset(2) == 0)
        #expect(abs(offset(4.5) - 70) < 0.01)
        #expect(offset(7) == 140 && offset(8.9) == 140)
        #expect(abs(offset(11.5) - 70) < 0.01)
        #expect(offset(14) == 0 && offset(15.9) == 0)
        #expect(abs(offset(18.5) - 70) < 0.01)
        // It starts and stops softly.
        #expect(offset(2.5) < 7 && offset(6.5) > 133)
        #expect(abs((offset(10) + offset(13)) - 140) < 0.01)
    }

    @Test func textThatFitsStaysStill() {
        #expect(scrollOffset(after: 5, textWidth: 200, room: 200) == 0)
        #expect(scrollOffset(after: 5, textWidth: 0, room: 0) == 0)
    }

    @Test func knowsWhereTheTextBegins() {
        #expect(readsFromTheRight("أغنية") && readsFromTheRight("1. שיר"))
        #expect(!readsFromTheRight("Echo (أغنية)") && !readsFromTheRight("夜明け") && !readsFromTheRight("123"))
    }

    @Test func theCoverIsSmallerWhilePaused() {
        #expect(coverScale(isActive: true, reducesMotion: false) == 1)
        #expect(coverScale(isActive: false, reducesMotion: false) == 0.73)
        #expect(coverScale(isActive: false, reducesMotion: true) == 1)
    }
}
