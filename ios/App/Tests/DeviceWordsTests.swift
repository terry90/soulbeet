import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

struct DeviceWordsTests {
    private let kitchen = FfiMoveEnd(deviceId: "kitchen", name: "Kitchen")
    private let office = FfiMoveEnd(deviceId: "office", name: "Office")

    private func move(
        from: FfiMoveEnd? = nil, to: FfiMoveEnd?, isPlaying: Bool = true, isMoving: Bool = true
    ) -> FfiDeviceMove {
        var move = newMove(id: "m", from: from, to: to, sent: .fake(["a"], seconds: 73, isPlaying: isPlaying), nowMs: 0)
        move.isMoving = isMoving
        return move
    }

    private func words(
        _ move: FfiDeviceMove? = nil, there: MusicPlace.There? = nil, hasMusic: Bool = true, isPlaying: Bool = false
    ) -> [String] {
        let place = musicPlace(move: move, there: there, ownName: "Den", hasMusic: hasMusic, isPlaying: isPlaying)
        return [place.line, place.detail]
    }

    @Test func whatADevicePlays() {
        #expect(deviceLine(.own(title: "Echo", playing: true), song: nil) == "Playing · Echo")
        #expect(deviceLine(.own(title: "Echo", playing: false), song: nil) == "Paused · Echo")
        #expect(deviceLine(.own(title: nil, playing: false), song: "Other") == "Paused · Its own queue")
        #expect(deviceLine(.same(playing: true), song: "Echo") == "Playing · Echo")
        #expect(deviceLine(.nothing, song: "Echo") == "Nothing playing")
    }

    @Test func hereAndThere() {
        #expect(words(isPlaying: true) == ["Playing on this iPhone", "Den"])
        #expect(words() == ["Paused on this iPhone", "Den"])
        #expect(words(hasMusic: false) == ["Nothing playing here", "Den"])
        #expect(words(there: .init(name: "Kitchen"), isPlaying: true) == ["Playing on Kitchen", "You control it from here"])
        #expect(words(there: .init(name: "Kitchen")) == ["Paused on Kitchen", "You control it from here"])
        #expect(words(there: .init(name: "Kitchen"), hasMusic: false)[0] == "Nothing playing on Kitchen")
        #expect(
            words(there: .init(name: "Kitchen", isAway: true), isPlaying: true)
                == ["Reconnecting to Kitchen…", "Soulbeet keeps trying."])
    }

    @Test func onASpeaker() {
        let there = MusicPlace.There(name: "Kitchen", isSpeaker: true)
        #expect(words(there: there, isPlaying: true) == ["Playing on Kitchen", "Over Google Cast"])
        let away = MusicPlace.There(name: "Kitchen", isAway: true, isSpeaker: true)
        #expect(words(there: away, isPlaying: true) == ["Reconnecting to Kitchen…", "It may still be playing."])
        #expect(connecting(to: "Kitchen").line == "Connecting to Kitchen…")
        #expect(connecting(to: "The Very Large Living Room Upstairs").line.count <= 38)
    }

    @Test func overAirPlayAndBluetooth() {
        for (kind, detail) in [(Speaker.Kind.airPlay, "Over AirPlay"), (.bluetooth, "Over Bluetooth"), (.car, "Over CarPlay")] {
            let there = MusicPlace.There(Speaker(name: "Kitchen", kind: kind))
            #expect(there != nil && words(there: there, isPlaying: true) == ["Playing on Kitchen", detail])
        }
        // Headphones with a cable belong to the iPhone.
        #expect(MusicPlace.There(Speaker(name: "Headphones", kind: .cable)) == nil)
    }

    @Test func onTheWay() {
        #expect(words(move(to: kitchen)) == ["Moving to Kitchen…", "Paused here for a moment"])
        #expect(words(move(to: kitchen, isPlaying: false)) == ["Moving to Kitchen…", "It stays paused"])
        #expect(words(move(from: office, to: kitchen)) == ["Moving to Kitchen…", "Paused on Office for a moment"])
        #expect(words(move(from: kitchen, to: nil)) == ["Moving here…", "Paused on Kitchen for a moment"])
    }

    @Test func withoutAnAnswer() {
        #expect(words(move(to: kitchen, isMoving: false)) == ["Kitchen did not answer", "Paused on this iPhone at 1:13"])
        #expect(
            words(move(from: office, to: kitchen, isMoving: false)) == ["Kitchen did not answer", "Paused on Office at 1:13"])
        #expect(words(move(from: kitchen, to: nil, isMoving: false)) == ["Kitchen did not answer", "The music did not arrive"])
    }

    @Test func aLongNameKeepsItsNumber() {
        #expect(shortName("Kitchen (2)") == "Kitchen (2)")
        #expect(shortName("The Very Long Name of a Living Room (12)") == "The Very Long Name… (12)")
        #expect(shortName("The Very Long Name of a Living Room").count == 24)
    }

    @Test func whatEachAnswerDoes() {
        #expect(
            answerTexts(to: kitchen, isHere: false, gives: "Echo", from: nil, isPlaying: true)
                == ["Moves there from this iPhone. Replaces “Echo” and its queue.", "Already there. This iPhone pauses and controls Kitchen."])
        #expect(
            answerTexts(to: kitchen, isHere: false, gives: nil, from: office, isPlaying: true)
                == ["Moves there from Office. Replaces the other queue.", "Already there. Office keeps playing without you."])
        #expect(
            answerTexts(to: kitchen, isHere: false, gives: "Echo", from: nil, isPlaying: false)[1]
                == "Already there. You control Kitchen from here.")
        #expect(
            answerTexts(to: FfiMoveEnd(deviceId: "me", name: ""), isHere: true, gives: "Echo", from: kitchen, isPlaying: true)
                == ["Moves here from Kitchen. Replaces “Echo” and its queue.", "Already here, paused. Kitchen keeps playing without you."])
    }
}
