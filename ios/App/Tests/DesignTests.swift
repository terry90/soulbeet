import CoreText
import SwiftUI
import Testing
import UIKit

@testable import Soulbeet

struct DesignTests {
    @Test(arguments: [
        (Look.glass, true, Look.glass), (.classic, true, .classic), (.glass, false, .classic), (.classic, false, .classic),
    ])
    func oldPhonesAreAlwaysClassic(choice: Look, supportsGlass: Bool, shown: Look) {
        #expect(Look.shown(choice: choice, supportsGlass: supportsGlass) == shown)
    }

    /// The same colors as on Soulbeet's website. Only the panel is black here.
    @Test(arguments: [
        (Palette.canvas, UInt32(0x0F0518), UInt32(0x000000)), (Palette.sunken, 0x0B0312, 0x000000),
        (Palette.surfaceLow, 0x160A24, 0x0C0614), (Palette.surface, 0x1C0D2E, 0x140922), (Palette.panel, 0x1B102B, 0x000000),
        (Palette.surfaceHigh, 0x26133D, 0x26133D), (Palette.text, 0xF6F2FB, 0xF6F2FB),
    ])
    func pureBlackChangesTheBackgrounds(color: Color, midnight: UInt32, black: UInt32) {
        for (theme, rgb) in [(Theme.midnight, midnight), (.pureBlack, black)] {
            var environment = EnvironmentValues()
            environment.theme = theme
            #expect(color.resolve(in: environment).description == Color(rgb: rgb).resolve(in: environment).description)
        }
    }

    /// All files of a family have the same name inside, so a wrong one would not be noticed otherwise.
    @Test func everyWeightIsItsOwnFont() {
        let widths = [UIFont.Weight.regular, .medium, .semibold, .bold].map { weight in
            ("1" as NSString).size(withAttributes: [.font: uiFont(.display, weight: weight, category: .large)]).width
        }
        #expect(widths == widths.sorted() && Set(widths).count == 4)
        #expect(uiFont(.body, category: .large).familyName == "Space Grotesk")
        #expect(uiFont(.mono, category: .large).familyName.hasPrefix("CommitMono"))
    }

    @Test func textGrowsWithTheSettingOfThePhone() {
        for role in TextRole.allCases {
            let normal = uiFont(role, category: .large).pointSize
            #expect(uiFont(role, category: .accessibilityExtraLarge).pointSize > normal)
            #expect(normal == role.size)
        }
    }

    @Test(arguments: ["অর্থহীন", "宇多田ヒカル", "Мумий Тролль"])
    func otherAlphabetsUseTheSystemFont(text: String) throws {
        for role in [TextRole.body, .mono] {
            let line = CTLineCreateWithAttributedString(
                NSAttributedString(string: text, attributes: [.font: uiFont(role, category: .large)]))
            let runs = try #require(CTLineGetGlyphRuns(line) as? [CTRun])
            #expect(!runs.isEmpty)
            for run in runs {
                var glyphs = [CGGlyph](repeating: 0, count: CTRunGetGlyphCount(run))
                CTRunGetGlyphs(run, CFRange(), &glyphs)
                // 0 is the box for a missing letter.
                #expect(!glyphs.contains(0))
            }
        }
    }
}
