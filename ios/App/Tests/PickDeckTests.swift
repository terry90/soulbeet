import Testing

@testable import Soulbeet

/// The examples of Android's own test.
struct PickDeckTests {
    @Test func theCardStaysOnItsSongAndGoesOnFromItsPlace() {
        let all = ["a", "b", "c"]
        let second = ShownPick().follow(all).next(all)
        #expect(second == ShownPick(at: 1, id: "b"))
        #expect(second.follow(["b", "c"]) == ShownPick(at: 0, id: "b"))
        #expect(second.follow(["x", "a", "b", "c"]) == ShownPick(at: 2, id: "b"))
        let decided = second.follow(["a", "c"])
        #expect(decided == ShownPick(at: 1, id: "c", left: "b"))
        #expect(decided.follow(all) == ShownPick(at: 1, id: "b"))
        #expect(ShownPick(at: 1, id: "c").follow(["a"]) == ShownPick(at: 0, id: "a", left: "c"))
        #expect(ShownPick(at: 2, id: "c").next(all) == ShownPick(at: 0, id: "a"))
        #expect(second.follow([]).id == nil)
        #expect(ShownPick().next([]).id == nil)
    }

    @Test func followingTwiceChangesNothing() {
        let decided = ShownPick(at: 1, id: "b").follow(["a", "c"])
        #expect(decided.follow(["a", "c"]) == decided)
    }

    @Test(arguments: [
        (#"{"summary":"Because you starred Daft Punk"}"#, "Because you starred Daft Punk"),
        (#"{"score":1,"summary":"Fans of \"Air\" play it"}"#, #"Fans of "Air" play it"#),
        (#"{"signal":"french_electro"}"#, "FRENCH ELECTRO"), (#""A plain sentence""#, "A plain sentence"),
        ("A plain sentence", "A plain sentence"), ("  ", nil), (nil, nil), ("{}", nil), (#"{"summary":" "}"#, nil), ("{broken", nil),
    ] as [(String?, String?)])
    func saysWhyASongWasPicked(json: String?, text: String?) { #expect(pickReason(json) == text) }

    @Test(arguments: [
        ("balanced", nil, "Fresh Picks"), ("comfort", nil, "Comfort Zone"), (nil, "mix.rolling.deep-cuts", "Deep Cuts"),
        (nil, nil, "Fresh Picks"),
    ] as [(String?, String?, String)])
    func namesTheMixOfASong(profile: String?, mix: String?, name: String) {
        #expect(discoveryName(profile: profile, mix: mix) == name)
    }
}
