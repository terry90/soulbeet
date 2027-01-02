import SoulbeetCore
import Testing

@testable import Soulbeet

struct MixSectionsTests {
    /// The example of Android's own test.
    @Test func sortsMixesLikeAndroid() {
        let sections = MixSections([
            .mix("winter_holiday", kind: "seasonal"), .mix("morning"), .mix("focus"), .mix("rainy_day"), .mix("drive"),
            .mix("evening_unwind"), .mix("forgotten_gems"), .mix("fresh_arrivals"), .mix("decade_80s", songs: 9),
            .mix("decade_90s", songs: 10), .mix("decade_2000s", songs: 47), .mix("taste_island_core_2"),
            .mix("taste_island_core_1"), .mix("taste_island_specialty_kids"), .mix("adventurous", kind: "discovery"),
            .mix("conservative", kind: "rolling"), .mix("balanced", kind: "discovery"), .own("Road Trip"),
        ])
        #expect(sections.seasonal?.slug == "winter_holiday")
        #expect(sections.moments.map(\.slug) == ["morning", "focus", "rainy_day", "drive", "evening_unwind"])
        #expect(sections.topMoments.map(\.slug) == ["drive", "rainy_day", "morning"])
        #expect(sections.dailyMixes.map(\.slug) == ["taste_island_core_1", "taste_island_core_2"])
        #expect(sections.specialtyMixes.map(\.slug) == ["taste_island_specialty_kids"])
        #expect(sections.rolling.map(\.slug) == ["balanced", "conservative", "adventurous"])
        #expect(sections.forgottenGems != nil && sections.freshArrivals != nil)
        #expect(sections.decades.map(\.slug) == ["decade_90s", "decade_2000s"])
        // Nothing is lost: a decade with few songs is still a playlist.
        #expect(sections.others.map(\.name) == ["decade_80s", "Road Trip"])
    }

    @Test func leavesOutEmptyMixes() {
        let sections = MixSections([.mix("winter_holiday", kind: "seasonal", songs: 0), .mix("drive", songs: 0)])
        #expect(sections.seasonal == nil && sections.moments.isEmpty && sections.others.isEmpty)
        // One that the user made stays.
        #expect(MixSections([.own("Empty", songs: 0)]).others.count == 1)
    }

    @Test func readsEveryWayOfWritingASlug() {
        let sections = MixSections([.mix("mix.moment.Rainy-Day"), .mix("mix.seasonal.halloween", kind: "seasonal")])
        #expect(sections.moments.count == 1 && sections.seasonal != nil)
        #expect(sections.seasonal.map(isSeasonal) == true && !sections.moments.contains(where: isSeasonal))
        #expect(mixStyle("mix.moment.Rainy-Day") == mixStyle("rainy_day"))
        #expect(mixStyle("rainy_day") != mixStyle("something_new"))
    }

    @Test(arguments: [
        ("decade_90s", "moment", "1990S"), ("decade_2000s", "moment", "2000S"), ("decade_60s", "moment", "1960S"),
        ("forgotten_gems", "moment", "VAULT"), ("fresh_arrivals", "moment", "NEW"), ("friday_night", "moment", "WEEKEND"),
        ("sunday_morning", "moment", "SUNDAY"), ("winter_holiday", "seasonal", "SEASONAL"),
        ("balanced", "discovery", "ROLLING"), ("late_night", "moment", "MOMENT"),
        ("taste_island_core_1", "moment", "DAILY MIX"), ("taste_island_specialty_kids", "moment", "SPECIALTY"),
    ])
    func namesTheKind(slug: String, kind: String, tag: String) {
        #expect(mixTag(.mix(slug, kind: kind)) == tag)
    }

    @Test(arguments: [
        "soulbeet:contextual:drive offline_priority", "soulbeet:contextual:rainy_day", "Soulbeet discovery (Adventurous)",
        "Auto-managed by Soulbeet discovery (Balanced)", "Auto-managed by Soulful discovery (Conservative)", " ",
    ])
    func theNoteOfTheServerIsNotShown(note: String) { #expect(shownComment(note) == nil) }

    @Test(arguments: ["For the road", "soulbeet:contextual:drive and more", "My soulbeet discovery (balanced)"])
    func aCommentOfTheUserIsShown(text: String) { #expect(shownComment(" \(text) ") == text) }

    @Test func ownPlaylistsHaveNoTag() { #expect(mixTag(.own("Road Trip")) == nil) }
}
