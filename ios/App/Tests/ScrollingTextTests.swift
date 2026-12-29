import SwiftUI
import Testing

@testable import Soulbeet

struct ScrollingTextTests {
    @Test func waitsScrollsAndBeginsAgain() {
        func offset(_ seconds: Double) -> CGFloat { scrollOffset(after: seconds, textWidth: 252, room: 200) }
        #expect(offset(0) == 0 && offset(2) == 0)
        #expect(offset(3) == 30)
        // 252 and 48 points take 10 seconds. Then it waits again.
        #expect(offset(12) == 0 && offset(13.9) == 0 && offset(15) == 30)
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
