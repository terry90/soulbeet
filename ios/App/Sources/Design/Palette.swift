import SwiftUI

/// The colors of Soulbeet's Android app, and of its website in Pure Black. The app is always dark.
enum Palette {
    static let sunken = themed(Color(rgb: 0x0B0312), pureBlack: .black)
    static let canvas = themed(Color(rgb: 0x0F0518), pureBlack: .black)
    static let surfaceLow = themed(Color(rgb: 0x160A24), pureBlack: Color(rgb: 0x0C0614))
    static let surface = themed(Color(rgb: 0x1C0D2E), pureBlack: Color(rgb: 0x140922))
    static let surfaceHigh = Color(rgb: 0x26133D)
    static let surfaceHighest = Color(rgb: 0x321A4F)

    /// The panel at the bottom of the Classic look, without a cover to color it.
    static let panel = themed(Color(rgb: 0x1B102B), pureBlack: .black)
    static let tab = Color(rgb: 0xC5BDD7)
    static let openTab = Color(rgb: 0x9FFBDD)

    static let borderSubtle = themed(Color(rgb: 0xD8C2F5, opacity: 0.08), pureBlack: Color(rgb: 0xD8C2F5, opacity: 0.12))
    static let border = themed(Color(rgb: 0xD8C2F5, opacity: 0.14), pureBlack: Color(rgb: 0xD8C2F5, opacity: 0.2))
    static let borderStrong = Color(rgb: 0x4A2B6B)

    static let text = Color(rgb: 0xF6F2FB)
    static let textSecondary = Color(rgb: 0xB8AAC9)
    static let textMuted = Color(rgb: 0x9E8EB3)
    /// On a background in the color of a cover, where `textSecondary` can be too faint.
    static let textOnTint = Color(rgb: 0xEDE6F5)
    /// The artist below the title. The color of the cover shines through.
    static let dimmed = 0.7
    static let textDimmed = text.opacity(dimmed)

    static let pink = Color(rgb: 0xF472F4)
    static let pinkSurface = Color(rgb: 0xFF00FF, opacity: 0.12)
    static let green = Color(rgb: 0x33FFB0)
    static let greenSolid = Color(rgb: 0x00E58D)
    static let greenInk = Color(rgb: 0x081410)
    static let greenSurface = Color(rgb: 0x00FF9D, opacity: 0.12)
    static let gold = Color(rgb: 0xFFD166)
    static let goldSurface = Color(rgb: 0xFFD166, opacity: 0.13)
    static let red = Color(rgb: 0xFF668C)
    /// Behind the white signs of a swipe.
    static let swipeGreen = Color(rgb: 0x00A868)
    static let swipeRed = Color(rgb: 0xE5304F)
    static let redSurface = Color(rgb: 0xFF668C, opacity: 0.14)

    private static func themed(_ midnight: Color, pureBlack: Color) -> Color {
        Color(ThemeColor(midnight: midnight, pureBlack: pureBlack))
    }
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
