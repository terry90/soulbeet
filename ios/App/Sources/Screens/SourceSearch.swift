import SoulbeetCore
import SwiftUI

/// Finds files in the download services by a text. It shares its words with Search.
struct DirectSearchScreen: View {
    @Environment(AppServices.self) private var services
    @Environment(\.dynamicTypeSize) private var textSize
    @FocusState private var isTyping: Bool

    var body: some View {
        let direct = services.direct
        DownloadOptions(picks: direct.picks) {
            VStack(alignment: .leading, spacing: 12) {
                field
                scopes(direct)
                boxes(direct)
                Text(direct.scope == .folders ? Self.folderHint : Self.fileHint).role(.small).foregroundStyle(Palette.textMuted)
                FolderNote()
                if direct.picks.view == nil {
                    if let held = services.requests.whyHeld {
                        NoticeCard(title: "Can’t Search Now", text: held, isAway: true)
                    } else {
                        NoticeCard(
                            title: "Search your sources directly",
                            text: "Type an artist, album, song or file name above, then choose what to look for.")
                    }
                }
            }
        }
        .pageTop("Direct Search")
        .catalogPage(songs: [])
        .task(id: services.moment) { await direct.lookForServices() }
        .onAppear { if services.catalog.words.unlessBlank == nil { isTyping = true } }
    }

    private static let folderHint = "Multi-file folder picks queue as an album import. Unmatched releases pause in Activity until you choose a match or import them with their current tags."
    private static let fileHint = "Queues selected files as individual tracks. Unmatched files pause in Activity until you choose a match or import them with their current tags."

    private func search() {
        isTyping = false
        guard services.requests.whyHeld == nil else { return }
        services.direct.search(services.catalog.words)
    }

    private var field: some View {
        let words = Bindable(services.catalog).words
        let isSearching = services.direct.picks.view?.searching == true
        return HStack(spacing: 0) {
            TextField(
                "Search sources directly by artist, album, track, or filename", text: words,
                prompt: Text("Artist, album, track, or filename").foregroundStyle(Palette.textMuted)
            )
            .role(.body).foregroundStyle(Palette.text)
            .autocorrectionDisabled().textInputAutocapitalization(.never)
            .submitLabel(.search).onSubmit(search)
            .focused($isTyping)
            .accessibilityAddTraits(.isSearchField)
            .padding(.leading, 14).frame(minHeight: 48)
            .contentShape(.rect).onTapGesture { isTyping = true }
            if !words.wrappedValue.isEmpty {
                Button {
                    words.wrappedValue = ""
                    services.direct.search("")
                    isTyping = true
                } label: {
                    Image(systemName: "xmark.circle.fill").font(.system(size: 17)).foregroundStyle(Palette.textSecondary)
                        .frame(width: 44, height: 44).contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityLabel("Clear")
            }
            Button(action: search) {
                ZStack {
                    if isSearching { ProgressView().tint(Palette.greenInk) } else {
                        Image(systemName: "magnifyingglass").font(.system(size: 17, weight: .semibold)).foregroundStyle(Palette.greenInk)
                    }
                }
                .frame(width: 44, height: 40).background(Palette.greenSolid, in: .rect(cornerRadius: Corner.sm))
                .padding(4).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Search sources").accessibilityValue(isSearching ? "Loading" : "")
        }
        .card()
    }

    private func scopes(_ direct: DirectSearch) -> some View {
        let parts = [(FfiDirectScope.folders, "Folders / Albums", "folder"), (.files, "Files / Tracks", "music.note")]
        let layout = textSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 0)) : AnyLayout(HStackLayout(spacing: 0))
        return layout {
            ForEach(parts, id: \.1) { scope, title, icon in
                let isChosen = direct.scope == scope
                Button { direct.scope = scope } label: {
                    HStack(spacing: 8) {
                        Image(systemName: icon).font(.system(size: 14))
                        Text(title).role(.small, weight: .semibold)
                    }
                    .foregroundStyle(isChosen ? Palette.text : Palette.textSecondary)
                    .frame(maxWidth: .infinity, minHeight: 40)
                    .background(isChosen ? Palette.surfaceHighest : .clear, in: .rect(cornerRadius: Corner.sm))
                    .padding(4).contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(isChosen ? .isSelected : [])
            }
        }
        .card()
    }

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
        if direct.hasNoneTicked {
            Text("Select at least one source to search.").role(.small).foregroundStyle(Palette.red)
        }
    }

    private static let slowHint = "Direct Connect searches run one at a time, about 20 to 30 seconds each."
}
