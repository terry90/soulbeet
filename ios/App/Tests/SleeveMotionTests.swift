import SwiftUI
import Testing

@testable import Soulbeet

struct SleeveMotionTests {
    @Test @MainActor func motionMatchesBundledArt() async {
        let moods = ["late_night", "sunny_day", "focus", "deep_cuts", "drive", "rainy_day"]
        for name in moods + (1...6).map({ "taste_island_core_\($0)" }) {
            #expect(UIImage(named: "sleeve_\(name).jpg") != nil)
            let layers = await SleeveLayer.load(name)
            #expect(!layers.isEmpty, "\(name) has no motion")
        }
    }
}
