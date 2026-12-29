import SwiftUI

/// Shows the speaker's volume for a moment, over every page and sheet.
@MainActor
final class VolumeNote {
    private var host: UIHostingController<VolumeBar>?
    private var leaving: Task<Void, Never>?

    func show(_ name: String, _ volume: Double) {
        guard let window = frontWindow() else { return }
        let bar = VolumeBar(name: name, volume: volume)
        let host = host ?? UIHostingController(rootView: bar)
        host.rootView = bar
        if self.host == nil {
            self.host = host
            host.safeAreaRegions = []
            host.view.backgroundColor = .clear
            host.view.isUserInteractionEnabled = false
            host.view.alpha = 0
        }
        let view = host.view!
        window.addSubview(view)
        let size = host.sizeThatFits(in: CGSize(width: min(window.bounds.width - 32, 360), height: .infinity))
        view.frame = CGRect(
            x: (window.bounds.width - size.width) / 2, y: window.safeAreaInsets.top + 4, width: size.width, height: size.height)
        UIView.animate(withDuration: 0.15) { view.alpha = 1 }
        leaving?.cancel()
        leaving = Task {
            do { try await Task.sleep(for: .seconds(1.5)) } catch { return }
            // Only the last press is read out.
            AccessibilityNotification.Announcement("\(name), \(volume.formatted(.percent.precision(.fractionLength(0))))").post()
            UIView.animate(withDuration: 0.3) { view.alpha = 0 } completion: { if $0 { view.removeFromSuperview() } }
        }
    }
}

struct VolumeBar: View {
    let name: String
    let volume: Double

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: volume == 0 ? "speaker.slash.fill" : "speaker.wave.2.fill")
                .font(.system(size: 16)).foregroundStyle(Palette.green).frame(width: 24)
            VStack(alignment: .leading, spacing: 6) {
                Text(name).role(.small, weight: .semibold).foregroundStyle(Palette.text).lineLimit(1)
                Capsule().fill(Palette.border).frame(height: 5)
                    .overlay(alignment: .leading) {
                        GeometryReader { room in Capsule().fill(Palette.green).frame(width: room.size.width * volume) }
                    }
            }
        }
        .padding(.horizontal, 18).padding(.vertical, 12)
        .frame(width: 260)
        .card(Palette.surfaceHigh, corner: 24)
        // Large text would cover the page.
        .dynamicTypeSize(...DynamicTypeSize.accessibility1)
        .animation(.easeOut(duration: 0.15), value: volume)
        .accessibilityHidden(true)
    }
}
