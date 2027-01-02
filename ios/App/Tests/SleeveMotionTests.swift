import SwiftUI
import Testing

@testable import Soulbeet

struct SleeveMotionTests {
    @Test func dailyIdentitySurvivesServerNotation() {
        for number in 1...6 {
            #expect(plainSlug("mix.taste_island.core.\(number)") == "taste_island_core_\(number)")
        }
        #expect(plainSlug("mix.taste_island.specialty.kids") == "taste_island_specialty_kids")
    }

    @Test @MainActor func aliasesUseTheSameCoverAndMotion() {
        for (alias, name) in [
            ("mix.rolling.adventurous", "deep_cuts"), ("drive-mix", "drive"), ("focus_flow", "focus"),
            ("mix.taste_island.core.4", "taste_island_core_4"),
        ] {
            #expect(MixIllustration(slug: alias, active: true)?.name == name)
        }
        #expect(MixIllustration(slug: "mix.custom.focus", active: true) == nil)
        #expect(MixIllustration(slug: "no_such_mix", active: true) == nil)
    }

    @Test @MainActor func motionMatchesBundledArt() async {
        let moods = ["late_night", "sunny_day", "focus", "deep_cuts", "drive", "rainy_day"]
        for name in moods + (1...6).map({ "taste_island_core_\($0)" }) {
            #expect(UIImage(named: "sleeve_\(name).jpg") != nil)
            let layers = await SleeveLayer.load(name)
            #expect(!layers.isEmpty, "\(name) has no motion")
        }
    }
}
