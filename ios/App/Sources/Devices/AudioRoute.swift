import AVFoundation
import Observation

/// Where the sound of this iPhone comes out, when that is not its own speaker.
struct Speaker: Equatable {
    enum Kind { case airPlay, bluetooth, cable, car }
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
        if let kind { return Speaker(name: output.name, kind: kind) }
    }
    return nil
}

/// Follows what the listener chose in Apple's list, or connected.
@MainActor
@Observable
final class AudioRoute {
    private(set) var speaker: Speaker?
    @ObservationIgnored private var watch: (any NSObjectProtocol)?

    init() {
        look()
        watch = NotificationCenter.default.addObserver(
            forName: AVAudioSession.routeChangeNotification, object: nil, queue: .main
        ) { [weak self] _ in MainActor.assumeIsolated { self?.look() } }
    }

    private func look() {
        let new = Soulbeet.speaker(AVAudioSession.sharedInstance().currentRoute.outputs.map { ($0.portType, $0.portName) })
        if new != speaker { speaker = new }
    }
}
