import SwiftUI

/// How the bars and round buttons look. Everything else is the same in both.
enum Look: String, CaseIterable {
    /// Floating glass, as iOS draws it since version 26.
    case glass
    /// Solid bars, as Soulbeet has them on Android.
    case classic

    static func shown(choice: Look, supportsGlass: Bool) -> Look { supportsGlass ? choice : .classic }

    static var supportsGlass: Bool { if #available(iOS 26, *) { true } else { false } }
}
