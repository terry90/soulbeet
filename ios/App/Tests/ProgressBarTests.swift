import Testing

@testable import Soulbeet

struct ProgressBarTests {
    @Test func followsTheFinger() {
        #expect(scrubTarget(at: 150, width: 300, length: 200) == 100)
    }

    @Test func staysInsideTheSong() {
        #expect(scrubTarget(at: -20, width: 300, length: 200) == 0)
        #expect(scrubTarget(at: 320, width: 300, length: 200) == 200)
        #expect(scrubTarget(at: 10, width: 0, length: 200) == 0)
    }

    @Test func countsSongs() {
        #expect(songCount(1) == "1 song" && songCount(0) == "0 songs" && songCount(5) == "5 songs")
    }
}
