import SwiftUI

/// A song whose details are open.
struct OpenedSong: Identifiable {
    let id: String
}

extension View {
    /// Shows a song's details. After a change, Care and the library look again.
    func songDetails(_ song: Binding<OpenedSong?>) -> some View { modifier(SongDetailsSheet(song: song)) }

    /// For the menus of songs. Only the page in front can show a sheet.
    func songDetails(isInFront: Bool = true) -> some View { modifier(DetailsFromMenus(isInFront: isInFront)) }
}

private struct DetailsFromMenus: ViewModifier {
    let isInFront: Bool
    @Environment(AppServices.self) private var services

    func body(content: Content) -> some View {
        content.songDetails(Binding { isInFront ? services.openedSong : nil } set: { if isInFront { services.openedSong = $0 } })
    }
}

private struct SongDetailsSheet: ViewModifier {
    @Binding var song: OpenedSong?
    @Environment(AppServices.self) private var services

    func body(content: Content) -> some View {
        content.sheet(item: $song) { [services] song in
            SongDetailsScreen(
                details: SongDetails(songID: song.id, server: CareServer(services)) {
                    Task {
                        async let sync: Void = services.sync.syncNow()
                        if services.care.hasLooked { await services.care.scan() }
                        await sync
                    }
                })
        }
    }
}

struct SongDetailsScreen: View {
    @State var details: SongDetails
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @State private var isAsking = false

    var body: some View {
        NavigationStack {
            CardList {
                if let song = details.song {
                    Section {
                        SegmentedChoice(
                            title: "What to do", selection: $details.tab,
                            options: [(.edit, "Edit Details"), (.match, "Find Better Match")])
                        .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
                    } footer: {
                        ListNote(details.whyReadOnly ?? "\(song.title) · \(song.artist)")
                    }
                    if details.tab == .edit { fields } else { matches(song) }
                    if song.canRelocate, details.canEdit {
                        Section {
                            Switch("Organize Files", isOn: $details.organizesFiles).tint(Palette.greenSolid)
                        } footer: {
                            ListNote("Moves the file to the folder that fits its new details.")
                        }
                    }
                } else if details.problem == nil {
                    ProgressView().frame(maxWidth: .infinity).listRowBackground(Color.clear)
                }
                if let problem = details.problem {
                    NoticeCard(title: problem, retry: details.song == nil ? { Task { await details.load() } } : nil, isAsking: details.isLoading)
                        .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
                }
            }
            .disabled(details.isSaving)
            .scrollDismissesKeyboard(.interactively)
            .safeAreaInset(edge: .bottom, spacing: 0) { if details.canEdit { bar } }
            .question(question, isPresented: $isAsking) {
                Button("Cancel", role: .cancel) {}
                Button("Save") { Task { if details.tab == .edit { await details.save() } else { await details.apply() } } }
            } message: {
                Text(warning)
            }
            .pageTop("Song Details", .sheet) { Button("Close", systemImage: "xmark") { dismiss() }.disabled(details.isSaving) }
        }
        .interactiveDismissDisabled(details.isSaving || details.hasChanges)
        .task { if details.song == nil { await details.load() } }
        .onChange(of: details.hasSaved) {
            guard $1 else { return }
            services.player.tell(details.savedText)
            dismiss()
        }
    }

    private var fields: some View {
        Section {
            ForEach(SongField.allCases, id: \.self) { field in
                VStack(alignment: .leading, spacing: 2) {
                    Text(field.name).role(.small).foregroundStyle(Palette.textSecondary).accessibilityHidden(true)
                    TextField(field.name, text: Binding { details.fields[field] ?? "" } set: { details.fields[field] = $0 }, prompt: Text(""))
                        .keyboardType(field.isNumber ? .numberPad : .default)
                        .autocorrectionDisabled()
                }
            }
            .disabled(!details.canEdit)
        } footer: {
            if let wrong = details.wrongNumber {
                Text(wrong).role(.small).foregroundStyle(Palette.red).textCase(nil)
            } else if details.canEdit {
                ListNote("A field that you leave empty stays as it was.")
            }
        }
    }

    @ViewBuilder private func matches(_ song: InspectedSong) -> some View {
        if details.canEdit {
            if song.albumId != nil {
                Section { Switch("Match the Whole Album", isOn: $details.isWholeAlbum).tint(Palette.greenSolid).disabled(details.isFinding) }
            }
            if details.isFinding {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Finding matches…").role(.small).foregroundStyle(Palette.textSecondary)
                }
                .listRowBackground(Color.clear)
            } else if let found = details.matches {
                Section {
                    if found.isEmpty {
                        Text("No matches found. You can edit the details by hand.").role(.small).foregroundStyle(Palette.textSecondary)
                    }
                    ForEach(found, id: \.id) { row($0) }
                }
            }
        }
    }

    private func row(_ match: SongMatch) -> some View {
        let isPicked = details.picked == match
        return Button { details.picked = match } label: {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: isPicked ? "largecircle.fill.circle" : "circle").font(.system(size: 20))
                    .foregroundStyle(isPicked ? Palette.greenSolid : Palette.textMuted).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(match.title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                    Text(match.facts.joined(separator: " · ")).role(.small).foregroundStyle(Palette.textSecondary)
                    if let closeness = match.closeness { Text(closeness).role(.small).foregroundStyle(Palette.green) }
                }
                Spacer(minLength: 0)
            }
            .multilineTextAlignment(.leading).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }

    private var looksFirst: Bool { details.tab == .match && details.picked == nil }

    private var bar: some View {
        Button { if looksFirst { Task { await details.findMatches() } } else { isAsking = true } } label: {
            HStack(spacing: 8) {
                if details.isBusy { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                Text(details.isSaving ? "Saving…" : looksFirst ? "Find Matches" : details.tab == .edit ? "Save Changes" : "Use This Match")
                    .frame(maxWidth: .infinity)
            }
        }
        .buttonStyle(FilledButton())
        .disabled(details.isBusy || details.tab == .edit && (!details.hasChanges || details.wrongNumber != nil))
        .bottomBar()
    }

    private var isOfAlbum: Bool { details.tab == .match && details.isWholeAlbum }
    private var question: String { isOfAlbum ? "Save Changes to the Album’s Files?" : "Save Changes to This File?" }
    private var warning: String {
        let base = "The details are written into the \(isOfAlbum ? "files" : "file") on your server."
        guard details.song?.visibleToOtherUsers == true else { return base }
        return base + " Other listeners share \(isOfAlbum ? "them" : "it"), so Soulbeet makes a separate copy for you first."
    }
}
