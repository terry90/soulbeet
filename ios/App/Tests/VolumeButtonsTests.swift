import Testing

@testable import Soulbeet

/// Tells of every change, also of those the app makes, as iOS does.
@MainActor
final class FakePhoneVolume: PhoneVolume {
    var level: Float
    var onChange: ((Float) -> Void)?
    var isSessionTaken: () -> Bool = { false }
    private(set) var isWatched = false
    private(set) var sets: [Float] = []

    init(_ level: Float = 0.5) { self.level = level }
    func start() {
        isWatched = true
        onChange?(level)
    }
    func stop() { isWatched = false }
    func set(_ level: Float) {
        sets.append(level)
        change(to: level)
    }

    func change(to level: Float) {
        self.level = min(max(level, 0), 1)
        if isWatched { onChange?(self.level) }
    }
    func press(_ steps: Int) { change(to: level + Float(steps) / 16) }
}

@MainActor
struct VolumeButtonsTests {
    private func start(at level: Float = 0.5) -> (phone: FakePhoneVolume, buttons: VolumeButtons, presses: () -> [Int]) {
        let phone = FakePhoneVolume(level)
        let buttons = VolumeButtons(phone: phone)
        final class Box { var presses: [Int] = [] }
        let box = Box()
        buttons.onPress = { box.presses.append($0) }
        buttons.set(isOn: true)
        // Keeps the buttons as long as the test asks.
        return (phone, buttons, { withExtendedLifetime(buttons) { box.presses } })
    }

    @Test func passesPressesOnAndPutsTheVolumeBack() {
        let (phone, _, presses) = start()
        phone.press(1)
        phone.press(1)
        phone.press(-1)
        #expect(presses() == [1, 1, -1] && phone.level == 0.5)
    }

    /// While a button is held, several steps can arrive as one.
    @Test func countsStepsThatArriveTogether() {
        let (phone, _, presses) = start()
        phone.press(3)
        #expect(presses() == [3] && phone.level == 0.5)
    }

    /// At the end of its range, iOS reports no more presses.
    @Test(arguments: [Float(0), 1]) func worksAtBothEnds(level: Float) {
        let (phone, buttons, presses) = start(at: level)
        #expect(presses().isEmpty)
        for _ in 0..<5 { phone.press(1) }
        for _ in 0..<5 { phone.press(-1) }
        #expect(presses() == [1, 1, 1, 1, 1, -1, -1, -1, -1, -1])
        buttons.set(isOn: false)
        #expect(phone.level == level)
    }

    /// Headphones bring their own volume.
    @Test func aJumpIsNoPress() {
        let (phone, buttons, presses) = start(at: 0.8)
        phone.change(to: 0.3)
        #expect(presses().isEmpty && phone.level == 0.3)
        phone.press(1)
        #expect(presses() == [1] && phone.level == 0.3)
        buttons.set(isOn: false)
        #expect(phone.level == 0.3)
    }

    @Test func leavesThePhoneAloneWhenItIsOff() {
        let (phone, buttons, presses) = start()
        buttons.set(isOn: false)
        phone.press(1)
        #expect(presses().isEmpty && phone.level == 0.5625 && !phone.isWatched && phone.sets.isEmpty)
        buttons.set(isOn: true)
        phone.press(1)
        #expect(presses() == [1] && phone.level == 0.5625)
    }
}
