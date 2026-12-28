import SwiftUI

/// The colors of Soulbeet's Android app. The app is always dark.
enum Palette {
    static let sunken = Color(rgb: 0x0B0312)
    static let canvas = Color(rgb: 0x0F0518)
    static let surfaceLow = Color(rgb: 0x160A24)
    static let surface = Color(rgb: 0x1C0D2E)
    static let surfaceHigh = Color(rgb: 0x26133D)
    static let surfaceHighest = Color(rgb: 0x321A4F)

    /// The panel at the bottom of the Classic look, without a cover to color it.
    static let panel = Color(rgb: 0x1B102B)
    static let tab = Color(rgb: 0xC5BDD7)
    static let openTab = Color(rgb: 0x9FFBDD)

    static let borderSubtle = Color(rgb: 0xD8C2F5, opacity: 0.08)
    static let border = Color(rgb: 0xD8C2F5, opacity: 0.14)
    static let borderStrong = Color(rgb: 0x4A2B6B)

    static let text = Color(rgb: 0xF6F2FB)
    static let textSecondary = Color(rgb: 0xB8AAC9)
    static let textMuted = Color(rgb: 0x9E8EB3)
    /// On a background in the color of a cover, where `textSecondary` can be too faint.
    static let textOnTint = Color(rgb: 0xEDE6F5)

    static let pink = Color(rgb: 0xF472F4)
    static let pinkSurface = Color(rgb: 0xFF00FF, opacity: 0.12)
    static let green = Color(rgb: 0x33FFB0)
    static let greenSolid = Color(rgb: 0x00E58D)
    static let greenInk = Color(rgb: 0x081410)
    static let greenSurface = Color(rgb: 0x00FF9D, opacity: 0.12)
    static let gold = Color(rgb: 0xFFD166)
    static let goldSurface = Color(rgb: 0xFFD166, opacity: 0.13)
    static let red = Color(rgb: 0xFF668C)
    static let redSurface = Color(rgb: 0xFF668C, opacity: 0.14)
}

enum Corner {
    static let xs: CGFloat = 6
    static let sm: CGFloat = 8
    static let md: CGFloat = 12
    static let lg: CGFloat = 16
}

extension Color {
    init(rgb: UInt32, opacity: Double = 1) {
        self.init(
            .sRGB, red: Double(rgb >> 16 & 0xFF) / 255, green: Double(rgb >> 8 & 0xFF) / 255,
            blue: Double(rgb & 0xFF) / 255, opacity: opacity)
    }
}
