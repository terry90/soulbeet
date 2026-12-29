import CoreText
import SwiftUI

/// The text sizes of Soulbeet's Android app.
enum TextRole: CaseIterable {
    case display, titleLarge, title, body, small, tab, mono, monoSmall

    /// At the standard text size of the phone.
    var size: CGFloat {
        switch self {
        case .display: 32
        case .titleLarge: 24
        case .title: 18
        case .body: 15
        case .small: 13
        case .tab, .mono: 12
        case .monoSmall: 11
        }
    }

    var weight: UIFont.Weight {
        switch self {
        case .display, .titleLarge: .bold
        case .title, .monoSmall: .semibold
        case .body, .tab, .mono: .medium
        case .small: .regular
        }
    }

    var isMono: Bool { self == .mono || self == .monoSmall }

    /// The style of iOS it grows like.
    fileprivate var style: UIFont.TextStyle {
        switch self {
        case .display: .largeTitle
        case .titleLarge: .title2
        case .title: .headline
        case .body: .body
        case .small: .footnote
        case .tab, .mono: .caption1
        case .monoSmall: .caption2
        }
    }

    fileprivate var tracking: CGFloat {
        switch self {
        case .display: -0.8
        case .titleLarge: -0.48
        case .title: -0.27
        case .body, .small, .tab: 0
        case .mono: 0.24
        case .monoSmall: 0.55
        }
    }
}

func uiFont(_ role: TextRole, weight: UIFont.Weight? = nil, category: UIContentSizeCategory) -> UIFont {
    let size = UIFontMetrics(forTextStyle: role.style)
        .scaledValue(for: role.size, compatibleWith: UITraitCollection(preferredContentSizeCategory: category))
    let file = FontFile(weight: weight ?? role.weight, isMono: role.isMono)
    guard let descriptor = FontFile.descriptors[file] else {
        return .systemFont(ofSize: size, weight: weight ?? role.weight)
    }
    return CTFontCreateWithFontDescriptor(descriptor, size, nil) as UIFont
}

private enum FontFile: String, CaseIterable {
    case regular = "space_grotesk_regular"
    case medium = "space_grotesk_medium"
    case semibold = "space_grotesk_semibold"
    case bold = "space_grotesk_bold"
    case monoRegular = "commit_mono_regular"
    case monoMedium = "commit_mono_medium"
    case monoSemibold = "commit_mono_semibold"

    init(weight: UIFont.Weight, isMono: Bool) {
        self =
            switch weight.rawValue {
            case ..<UIFont.Weight.medium.rawValue: isMono ? .monoRegular : .regular
            case ..<UIFont.Weight.semibold.rawValue: isMono ? .monoMedium : .medium
            case ..<UIFont.Weight.bold.rawValue: isMono ? .monoSemibold : .semibold
            default: isMono ? .monoSemibold : .bold
            }
    }

    /// From the files themselves: all weights of a family have the same name inside, so asking by name finds any of them.
    /// Safe to share: descriptors never change.
    nonisolated(unsafe) static let descriptors = Dictionary(
        uniqueKeysWithValues: allCases.compactMap { file -> (FontFile, CTFontDescriptor)? in
            guard let url = Bundle.main.url(forResource: file.rawValue, withExtension: "ttf"),
                let data = try? Data(contentsOf: url),
                let found = CTFontManagerCreateFontDescriptorsFromData(data as CFData) as? [CTFontDescriptor],
                let descriptor = found.first
            else { return nil }
            return (file, descriptor)
        })
}

extension View {
    /// Text in one of Soulbeet's fonts. Grows with the text size of the phone.
    func role(_ role: TextRole, weight: UIFont.Weight? = nil) -> some View {
        modifier(RoleModifier(role: role, weight: weight))
    }
}

private struct RoleModifier: ViewModifier {
    let role: TextRole
    let weight: UIFont.Weight?
    @Environment(\.dynamicTypeSize) private var size
    @Environment(\.legibilityWeight) private var legibility

    func body(content: Content) -> some View {
        content
            .font(Font(uiFont(role, weight: chosen, category: UIContentSizeCategory(size))))
            .tracking(role.tracking)
    }

    /// One step heavier with Bold Text.
    private var chosen: UIFont.Weight {
        let weight = weight ?? role.weight
        guard legibility == .bold else { return weight }
        return weight == .regular ? .semibold : .bold
    }
}
