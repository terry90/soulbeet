import AVKit
import SwiftUI

/// Opens Apple's list of speakers. Apps cannot show these speakers themselves. It lies unseen over a row.
struct RoutePicker: UIViewRepresentable {
    let label: String
    let value: String

    func makeUIView(context: Context) -> WholeRow {
        let view = WholeRow()
        view.tintColor = .clear
        view.activeTintColor = .clear
        view.prioritizesVideoDevices = false
        return view
    }

    func updateUIView(_ view: WholeRow, context: Context) {
        view.isAccessibilityElement = true
        view.accessibilityTraits = .button
        view.accessibilityLabel = label
        view.accessibilityValue = value
    }

    final class WholeRow: AVRoutePickerView {
        private var button: UIButton? { subviews.lazy.compactMap { $0 as? UIButton }.first }

        /// Its own button is as small as its icon.
        override func layoutSubviews() {
            super.layoutSubviews()
            button?.frame = bounds
        }

        override func accessibilityActivate() -> Bool {
            button?.sendActions(for: .touchUpInside)
            return button != nil
        }
    }
}
