import AVFoundation
import MediaPlayer
import UIKit

/// The iPhone's own volume, between 0 and 1.
@MainActor
protocol PhoneVolume: AnyObject {
    var level: Float { get }
    /// Tells the level soon after `start`, and then of every change, also after `set`.
    var onChange: ((Float) -> Void)? { get set }
    /// The audio session belongs to the silent track, which iOS shows as music.
    var isSessionTaken: () -> Bool { get set }
    func start()
    func stop()
    func set(_ level: Float)
}

/// The iPhone's volume buttons, for a speaker. iOS tells an app only that the iPhone's volume changed.
/// So each change counts as presses, and the volume is put back at once.
@MainActor
final class VolumeButtons {
    /// How many steps up, or down when it is negative.
    var onPress: (Int) -> Void = { _ in }

    private let phone: any PhoneVolume
    private var isOn = false
    /// The iPhone told its level.
    private var isReady = false
    /// The user's own volume, which returns at the end.
    private var own: Float = 0
    /// Where it stays meanwhile. Not at an end, where iOS tells of no more presses.
    private var rest: Float = 0
    private var last: Float = 0
    private var isPuttingBack = false

    private static let step: Float = 1 / 16
    /// Nobody presses that fast. Headphones that were connected bring their own volume.
    private static let jump: Float = 0.25

    init(phone: any PhoneVolume) {
        self.phone = phone
        phone.onChange = { [weak self] in self?.changed(to: $0) }
    }

    func set(isOn new: Bool) {
        guard new != isOn else { return }
        isOn = new
        if new {
            isReady = false
            phone.start()
        } else {
            if isReady, abs(phone.level - own) > 0.001 { phone.set(own) }
            phone.stop()
        }
    }

    private func settle(at level: Float) {
        own = level
        rest = min(max(level, 2 * Self.step), 1 - 2 * Self.step)
        last = level
        isPuttingBack = false
        if rest != level { putBack() }
    }

    private func putBack() {
        isPuttingBack = true
        phone.set(rest)
    }

    private func changed(to level: Float) {
        guard isOn else { return }
        guard isReady else {
            isReady = true
            return settle(at: level)
        }
        let change = level - last
        last = level
        if isPuttingBack, abs(level - rest) < 0.01 { return isPuttingBack = false }
        guard abs(change) > 0.001 else { return }
        guard abs(change) < Self.jump else { return settle(at: level) }
        let steps = max(1, Int((abs(change) / Self.step).rounded()))
        onPress(change > 0 ? steps : -steps)
        putBack()
    }
}

/// Only Apple's own slider can set the volume. While it is in the window, iOS does not draw the volume itself.
final class SystemVolume: PhoneVolume {
    var onChange: ((Float) -> Void)?
    var isSessionTaken: () -> Bool = { false }
    var level: Float { audio.outputVolume }

    private let audio = AVAudioSession.sharedInstance()
    private lazy var view: MPVolumeView = {
        let view = MPVolumeView(frame: CGRect(x: -1000, y: -1000, width: 200, height: 40))
        view.accessibilityElementsHidden = true
        view.isUserInteractionEnabled = false
        return view
    }()
    private var watching: Task<Void, Never>?
    private var leaving: Task<Void, Never>?

    func start() {
        leaving?.cancel()
        frontWindow()?.addSubview(view)
        // Without a session, iOS tells of no change. This kind does not stop the music of other apps.
        if !isSessionTaken() {
            try? audio.setCategory(.ambient)
            try? audio.setActive(true)
        }
        // Looks by itself: the simulator changes the volume, but tells nobody.
        watching?.cancel()
        watching = Task { [weak self] in
            // At first, the volume can be an old one, and the slider does nothing yet.
            try? await Task.sleep(for: .milliseconds(300))
            var last: Float?
            while !Task.isCancelled, let self {
                let level = level
                if level != last { onChange?(level) }
                last = level
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    func stop() {
        watching?.cancel()
        // Not when the music plays here again.
        if audio.category == .ambient { try? audio.setActive(false, options: .notifyOthersOnDeactivation) }
        leaving?.cancel()
        leaving = Task { [view] in
            // The last change is still on its way.
            do { try await Task.sleep(for: .milliseconds(500)) } catch { return }
            view.removeFromSuperview()
        }
    }

    func set(_ level: Float) {
        view.subviews.lazy.compactMap { $0 as? UISlider }.first?.value = level
    }
}

/// Where the user looks.
@MainActor
func frontWindow() -> UIWindow? {
    let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
    let scene = scenes.first { $0.activationState == .foregroundActive } ?? scenes.first
    return scene?.keyWindow ?? scene?.windows.first
}
