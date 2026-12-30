import AVFoundation
import Observation
import UIKit

/// Where the sound of this iPhone comes out, when that is not its own speaker.
struct Speaker: Equatable {
    enum Kind {
        case airPlay, bluetooth, cable, car

        var words: String {
            switch self {
            case .airPlay: "AirPlay"
            case .bluetooth: "Bluetooth"
            case .cable: "Headphones"
            case .car: "CarPlay"
            }
        }
    }

    let name: String
    let kind: Kind
}

func speaker(_ outputs: [(type: AVAudioSession.Port, name: String)]) -> Speaker? {
    for output in outputs {
        let kind: Speaker.Kind? =
            switch output.type {
            case .airPlay: .airPlay
            case .bluetoothA2DP, .bluetoothLE, .bluetoothHFP: .bluetooth
            case .headphones, .usbAudio, .lineOut, .HDMI: .cable
            case .carAudio: .car
            default: nil
            }
        if let kind {
            let name = output.name.trimmingCharacters(in: .whitespacesAndNewlines)
            return Speaker(name: name.isEmpty ? kind.words : name, kind: kind)
        }
    }
    return nil
}

/// Follows what the listener chose in Apple's list, or connected.
@MainActor
@Observable
final class AudioRoute {
    private(set) var speaker: Speaker?
    @ObservationIgnored private let outputs: @MainActor () -> [(type: AVAudioSession.Port, name: String)]
    @ObservationIgnored private var watches: [any NSObjectProtocol] = []

    init(
        outputs: @escaping @MainActor () -> [(type: AVAudioSession.Port, name: String)] = {
            AVAudioSession.sharedInstance().currentRoute.outputs.map { ($0.portType, $0.portName) }
        }, again: Duration = .seconds(1)
    ) {
        self.outputs = outputs
        look()
        // The second one because a change can be missed while the app sleeps.
        for name in [AVAudioSession.routeChangeNotification, UIApplication.didBecomeActiveNotification] {
            watches.append(
                NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                    MainActor.assumeIsolated { self?.look() }
                    // iOS can tell about a change before it knows the new name.
                    Task { @MainActor in
                        try await Task.sleep(for: again)
                        self?.look()
                    }
                })
        }
    }

    private func look() {
        let new = Soulbeet.speaker(outputs())
        if new != speaker { speaker = new }
    }
}
