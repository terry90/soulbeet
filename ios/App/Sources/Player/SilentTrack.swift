import AVFoundation
import Observation

/// Sound that nobody hears.
@MainActor
protocol Silence: AnyObject {
    var isPlaying: Bool { get }
    /// iOS started its sound again, and everything before is gone.
    var onReset: () -> Void { get set }
    /// False when iOS does not allow it, for example during a call.
    func play() -> Bool
    func pause()
    func end(keepsSession: Bool)
}

/// iOS shows its media controls only for an app that plays sound on the iPhone, and puts others to sleep.
/// So this plays while the music comes from a speaker or another device.
@MainActor
@Observable
final class SilentTrack {
    enum Need { case none, paused, playing }

    /// Then iOS keeps the app awake.
    private(set) var isPlaying = false
    /// Nothing else may change the audio session meanwhile.
    @ObservationIgnored private(set) var ownsSession = false

    @ObservationIgnored private var need = Need.none
    @ObservationIgnored private let silence: any Silence
    @ObservationIgnored private let isPlayingHere: () -> Bool

    init(silence: any Silence, isPlayingHere: @escaping () -> Bool = { false }) {
        self.silence = silence
        self.isPlayingHere = isPlayingHere
        silence.onReset = { [weak self] in self?.look() }
    }

    func set(_ new: Need) {
        guard new != need else { return }
        need = new
        switch new {
        case .playing: start()
        case .paused:
            if isPlaying { silence.pause() }
            isPlaying = false
        case .none:
            if ownsSession { silence.end(keepsSession: isPlayingHere()) }
            isPlaying = false
            ownsSession = false
        }
    }

    private func start() {
        isPlaying = silence.play()
        ownsSession = isPlaying
    }

    /// A call, or another app that plays something.
    func interrupted(_ info: [AnyHashable: Any]) {
        switch interruptionAction(info, wasPlaying: true) {
        case .pause:
            isPlaying = false
            ownsSession = false
        case .resume: cameToFront()
        case .nothing: break
        }
    }

    /// Call when nothing else plays on the iPhone.
    func cameToFront() { if need == .playing, !isPlaying { start() } }

    /// Call when iOS may have stopped it.
    func look() { if isPlaying, !silence.isPlaying { start() } }
}

final class SystemSilence: Silence {
    var onReset: () -> Void = {}
    var isPlaying: Bool { player?.isPlaying ?? false }

    private var player: AVAudioPlayer?
    private var watch: (any NSObjectProtocol)?

    init() {
        watch = NotificationCenter.default.addObserver(
            forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.player = nil
                self?.onReset()
            }
        }
    }

    func play() -> Bool {
        let audio = AVAudioSession.sharedInstance()
        do {
            // The same as for music, because iOS shows no controls for sound that mixes with others.
            try audio.setCategory(.playback, mode: .default, policy: .longFormAudio)
            try audio.setActive(true)
            let player = try player ?? AVAudioPlayer(data: Self.second)
            player.numberOfLoops = -1
            self.player = player
            return player.play()
        } catch {
            return false
        }
    }

    func pause() { player?.pause() }

    func end(keepsSession: Bool) {
        player?.stop()
        player = nil
        if !keepsSession { try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation) }
    }

    /// One second of zeros as a WAV file.
    private static let second: Data = {
        let rate: UInt32 = 8000
        let size = rate * 2
        var file = Data()
        func add(_ text: String) { file += Data(text.utf8) }
        func add(_ number: some FixedWidthInteger) { withUnsafeBytes(of: number.littleEndian) { file.append(contentsOf: $0) } }
        add("RIFF")
        add(36 + size)
        add("WAVEfmt ")
        add(UInt32(16))
        add(UInt16(1))  // plain samples
        add(UInt16(1))  // one channel
        add(rate)
        add(size)
        add(UInt16(2))
        add(UInt16(16))
        add("data")
        add(size)
        return file + Data(count: Int(size))
    }()
}
