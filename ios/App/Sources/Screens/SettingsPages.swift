import SwiftUI

struct AboutPage: View {
    static let privacyPolicy = URL(string: "https://github.com/terry90/soulbeet/blob/master/ios/PRIVACY.md")!

    var body: some View {
        CardList {
            Section {
                LabeledContent(SettingsWord.version.text, value: version)
                Link(destination: Self.privacyPolicy) {
                    HStack(spacing: 8) {
                        Text(SettingsWord.privacyPolicy.text).frame(maxWidth: .infinity, alignment: .leading)
                        Image(systemName: "arrow.up.forward").font(.footnote.weight(.semibold)).foregroundStyle(Palette.textMuted)
                            .accessibilityHidden(true)
                    }
                    .foregroundStyle(Palette.text)
                }
                NavigationLink(SettingsWord.license.text) { LicenseScreen() }
            }
        }
        .pageTop(SettingsPage.about.title)
    }

    private var version: String {
        let info = Bundle.main.infoDictionary
        return "\(info?["CFBundleShortVersionString"] as? String ?? "") (\(info?["CFBundleVersion"] as? String ?? ""))"
    }
}

struct LicenseScreen: View {
    /// The app, what it is built on, and its fonts.
    static let parts = [part("Soulbeet for iPhone by Rizwan Ahsan", text("LICENSE"))] + notices + [
        part("Font: Space Grotesk", text("SpaceGrotesk-OFL.txt")), part("Font: Commit Mono", text("CommitMono-OFL.txt")),
    ]

    /// Each part of the file starts with its title. A row of = stands between two parts.
    private static var notices: [(title: String, text: String)] {
        text("NOTICE").split(separator: /\n=+\n/).map { notice in
            let lines = notice.split(separator: "\n", maxSplits: 1)
            return part(String(lines[0]), lines.count > 1 ? String(lines[1]) : "")
        }
    }

    /// The files break their lines for a wide screen. Only empty lines separate paragraphs.
    private static func part(_ title: String, _ text: String) -> (title: String, text: String) {
        let paragraphs = text.trimmingCharacters(in: .newlines).components(separatedBy: "\n\n")
        return (title, paragraphs.map { $0.replacing("\n", with: " ") }.joined(separator: "\n\n"))
    }

    private static func text(_ file: String) -> String {
        Bundle.main.url(forResource: file, withExtension: nil).flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? ""
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                ForEach(Self.parts, id: \.title) { part in
                    Heading(part.title)
                    Text(part.text).role(.small)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding()
        }
        .pageTop(SettingsWord.license.text)
    }
}
