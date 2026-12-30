import Foundation
import Testing

@testable import Soulbeet

struct MemberControlsTests {
    @Test func seekUsesTheDisplayedDurationAndNeverPassesTheEnd() {
        #expect(memberSeek(0.5, duration: 123_456) == 61_728)
        #expect(memberSeek(-0.2, duration: 30_000) == 0)
        #expect(memberSeek(1.2, duration: 30_000) == 30_000)
        #expect(memberSeek(1, duration: .max) == .max)
        #expect(memberSeek(1.nextDown, duration: .max) < .max)
        #expect(memberSeek(0.5, duration: 0) == 0)
    }

    @Test func disclosureAndControlLabelsAreBundled() {
        for key in ["member.share", "member.help", "member.remove", "player.seek_aria", "player.volume_aria"] {
            #expect(memberText(key) != key)
        }
    }
}
