import SoulbeetCore
import SwiftUI

/// Finds lyrics for one song in LRCLIB.
struct LyricsSearchScreen: View {
    let search: LyricsSearch
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @FocusState private var isTyping: Bool

    var body: some View {
        NavigationStack {
            PlainList {
                Group {
                    VStack(alignment: .leading, spacing: 12) {
                        field("Title", Bindable(search).title)
                        field("Artist", Bindable(search).artist)
                        Button(action: start) {
                            HStack(spacing: 8) {
                                if search.state == .searching { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                                Text(search.state == .searching ? "Searching…" : "Search").frame(maxWidth: .infinity)
                            }
                        }
                        .buttonStyle(FilledButton())
                        .disabled(search.title.unlessBlank == nil)
                    }
                    .padding(.vertical, 4)
                    results
                }
                .listRowSeparator(.hidden)
            }
            .scrollDismissesKeyboard(.immediately)
            .pageTop("Search LRCLIB", .sheet) { Button("Close", systemImage: "xmark") { dismiss() } }
        }
        .task { if search.state == .idle { await search.search() } }
    }

    private func start() {
        isTyping = false
        Task { await search.search() }
    }

    private func field(_ name: String, _ text: Binding<String>) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(name).role(.small, weight: .semibold).foregroundStyle(Palette.textSecondary).accessibilityHidden(true)
            TextField(name, text: text, prompt: Text(name).foregroundStyle(Palette.textMuted))
                .role(.body).foregroundStyle(Palette.text)
                .autocorrectionDisabled()
                .submitLabel(.search).onSubmit(start)
                .focused($isTyping)
                .padding(.horizontal, 14).frame(minHeight: 48).card()
        }
    }

    @ViewBuilder private var results: some View {
        switch search.state {
        case .idle, .searching: EmptyView()
        case .nothing: NoticeCard(title: "Nothing Found", text: "Try a shorter title, or leave the artist empty.")
        case .failed(let text): NoticeCard(title: "Could Not Search", text: text, isAway: true)
        case .found(let list):
            Text("Your song is \(playingTime(search.song.durationSecs)) long. The lyrics you pick are saved only on this iPhone.")
                .role(.small).foregroundStyle(Palette.textSecondary)
            ForEach(list) { found in
                NavigationLink { LyricsPreview(found: found, song: search.song, done: { dismiss() }) } label: { row(found) }
                    .navigationLinkIndicatorVisibility(.hidden)
            }
        }
    }

    private func row(_ found: FoundLyrics) -> some View {
        let facts = [found.seconds.map { playingTime(Int64($0.rounded())) }, found.lyrics.isTimed ? "Synced" : "Text only"]
        return VStack(alignment: .leading, spacing: 3) {
            Text(found.title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
            Text([found.artist, found.album?.unlessBlank].compactMap(\.self).joined(separator: " · "))
                .role(.small).foregroundStyle(Palette.textSecondary)
            Text(facts.compactMap(\.self).joined(separator: " · "))
                .role(.small).foregroundStyle(found.lyrics.isTimed ? Palette.green : Palette.textMuted)
        }
        .multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(14).card().contentShape(.rect)
        .accessibilityElement(children: .combine)
    }
}

/// The words before they are picked.
struct LyricsPreview: View {
    let found: FoundLyrics
    let song: FfiTrack
    let done: () -> Void
    @Environment(AppServices.self) private var services
    @State private var failure: String?

    var body: some View {
        PlainLyrics(lyrics: found.lyrics)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(alignment: .leading, spacing: 10) {
                    if let failure { Text(failure).role(.small).foregroundStyle(Palette.red) }
                    Button(action: use) { Text("Use These Lyrics").frame(maxWidth: .infinity) }.buttonStyle(FilledButton())
                }
                .bottomBar()
            }
            .pageTop(found.title)
    }

    private func use() {
        do {
            try services.lyrics.use(found.text, for: song)
            done()
        } catch {
            failure = "Not saved. Your iPhone may be out of space."
        }
    }
}
