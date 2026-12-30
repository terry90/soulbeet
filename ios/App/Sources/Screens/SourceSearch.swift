import SoulbeetCore
import SwiftUI

/// Finds files in the download services by a text. The field is on the page around it.
struct SourceSearch: View {
    let search: () -> Void
    @Environment(AppServices.self) private var services

    private struct Request: Equatable {
        let moment: AppServices.Moment
        let isHeld: Bool
    }

    var body: some View {
        let direct = services.direct
        let held = services.requests.whyHeld
        DownloadOptions(picks: direct.picks) {
            VStack(alignment: .leading, spacing: 12) {
                if let held {
                    NoticeCard(title: "Can’t Search Now", text: held, isAway: true)
                } else if direct.hasNoServices {
                    NoticeCard(title: "No Sources to Search", text: "Turn on a download source on the Soulbeet website first.")
                } else {
                    form(direct)
                }
            }
        }
        .task(id: Request(moment: services.moment, isHeld: held != nil)) { await direct.lookForServices() }
    }

    @ViewBuilder private func form(_ direct: DirectSearch) -> some View {
        CardChoice(
            title: "Look For", selection: Bindable(direct).scope,
            options: [(.folders, "Folders / Albums", "folder"), (.files, "Files / Tracks", "music.note")])
        boxes(direct)
        Text(direct.scope == .folders ? Self.folderHint : Self.fileHint).role(.small).foregroundStyle(Palette.textMuted)
        FolderNote()
        let isSearching = direct.picks.view?.searching == true
        Button(action: search) {
            HStack(spacing: 8) {
                if isSearching { ProgressView().tint(Palette.greenInk) } else { Image(systemName: "magnifyingglass") }
                Text("Search Sources")
            }
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(FilledButton())
        .disabled(direct.words.unlessBlank == nil)
        .accessibilityValue(isSearching ? "Loading" : "")
        if direct.hasNoneTicked {
            Text("Select at least one source to search.").role(.small).foregroundStyle(Palette.red)
        }
    }

    private static let folderHint = "Multi-file folder picks queue as an album import. Unmatched releases pause in Activity until you choose a match or import them with their current tags."
    private static let fileHint = "Queues selected files as individual tracks. Unmatched files pause in Activity until you choose a match or import them with their current tags."
    private static let slowHint = "Direct Connect searches run one at a time, about 20 to 30 seconds each."

    @ViewBuilder private func boxes(_ direct: DirectSearch) -> some View {
        let known = direct.services ?? []
        if !known.isEmpty {
            WrappingRow(spacing: 8, lineSpacing: 8) {
                ForEach(known, id: \.id) { service in
                    let isTicked = !direct.unticked.contains(service.id)
                    Button {
                        if isTicked { direct.unticked.insert(service.id) } else { direct.unticked.remove(service.id) }
                    } label: {
                        HStack(spacing: 8) {
                            Image(systemName: isTicked ? "checkmark.square.fill" : "square").font(.system(size: 18))
                                .foregroundStyle(isTicked ? Palette.greenSolid : Palette.textMuted)
                            Text(service.name).role(.small, weight: .medium).foregroundStyle(isTicked ? Palette.text : Palette.textSecondary)
                        }
                        .padding(.horizontal, 12).frame(minHeight: 44).card(corner: Corner.sm).contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                    .accessibilityAddTraits(isTicked ? .isSelected : [])
                }
            }
        }
        if known.contains(where: \.isSlow) {
            Text(Self.slowHint).role(.small).foregroundStyle(Palette.textMuted)
        }
    }
}
