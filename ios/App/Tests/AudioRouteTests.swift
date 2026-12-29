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
