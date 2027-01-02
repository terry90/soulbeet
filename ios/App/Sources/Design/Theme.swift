import SwiftUI

/// The background of the app. Both are dark, as on Soulbeet's website.
enum Theme: String, CaseIterable {
    case midnight, pureBlack

    var name: String {
        switch self {
        case .midnight: SettingsWord.midnight.text
        case .pureBlack: SettingsWord.pureBlack.text
        }
    }
}

extension EnvironmentValues {
    @Entry var theme = Theme.midnight
}

/// A color that is another one in Pure Black.
struct ThemeColor: ShapeStyle, Hashable {
    let midnight: Color
    let pureBlack: Color

    func resolve(in environment: EnvironmentValues) -> Color.Resolved {
        (environment.theme == .pureBlack ? pureBlack : midnight).resolve(in: environment)
    }
}

/// What every page starts from.
struct AppStyle: ViewModifier {
    @Environment(AppServices.self) private var services

    func body(content: Content) -> some View {
        content
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Palette.canvas)
            .role(.body)
            .foregroundStyle(Palette.text)
            .tint(Palette.green)
            .environment(\.theme, services.connection.settings.theme)
            .preferredColorScheme(.dark)
    }
}
