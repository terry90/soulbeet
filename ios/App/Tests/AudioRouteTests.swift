import AVFoundation
import Testing
import UIKit

@testable import Soulbeet

struct AudioRouteTests {
    @Test(arguments: [
        (AVAudioSession.Port.airPlay, Speaker.Kind.airPlay), (.bluetoothA2DP, .bluetooth), (.bluetoothLE, .bluetooth),
        (.bluetoothHFP, .bluetooth), (.headphones, .cable), (.usbAudio, .cable), (.carAudio, .car),
    ])
    func namesTheSpeaker(type: AVAudioSession.Port, kind: Speaker.Kind) {
        #expect(speaker([(type, "Living Room")]) == Speaker(name: "Living Room", kind: kind))
    }

    @Test func itsOwnSpeakerIsNone() {
        #expect(speaker([(.builtInSpeaker, "Speaker")]) == nil && speaker([]) == nil)
    }

    @Test func aSpeakerWithoutANameGetsOne() {
        #expect(speaker([(.airPlay, " ")])?.name == "AirPlay" && speaker([(.bluetoothA2DP, "")])?.name == "Bluetooth")
    }

    /// iOS can tell about a change before it knows the new name.
    @Test @MainActor func looksAgainAfterAChange() async throws {
        let phone = FakeOutputs()
        let route = AudioRoute(outputs: { phone.now }, again: .milliseconds(50))
        #expect(route.speaker == nil)
        NotificationCenter.default.post(name: AVAudioSession.routeChangeNotification, object: nil)
        phone.now = [(.airPlay, "Kitchen")]
        for _ in 0..<100 where route.speaker == nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(route.speaker == Speaker(name: "Kitchen", kind: .airPlay))
        phone.now = [(.builtInSpeaker, "Speaker")]
        NotificationCenter.default.post(name: UIApplication.didBecomeActiveNotification, object: nil)
        for _ in 0..<100 where route.speaker != nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(route.speaker == nil)
    }
}

/// What iOS says about where the sound goes.
@MainActor
final class FakeOutputs {
    var now: [(type: AVAudioSession.Port, name: String)] = []
}

@MainActor
struct RoutePickerTests {
    /// Its own button is as small as an icon. The list itself does not open in the simulator.
    @Test func theWholeRowPressesApplesButton() {
        let row = RoutePicker.WholeRow(frame: CGRect(x: 0, y: 0, width: 340, height: 64))
        row.layoutIfNeeded()
        for x in [5.0, 170, 335] { #expect(row.hitTest(CGPoint(x: x, y: 32), with: nil) is UIButton, "\(x)") }
        #expect(row.accessibilityActivate())
    }
}
