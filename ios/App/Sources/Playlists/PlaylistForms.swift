import SoulbeetCore
import SwiftUI

/// What the user is asked about a playlist.
enum PlaylistForm: Identifiable {
    case new
    case edit(FfiPlaylist)
    /// Songs look for a playlist.
    case choose(SongsToAdd)
    /// They become a playlist with their name, unless the user changes it.
    case save(SongsToAdd)
    /// From another service.
    case bring

    var id: String {
        switch self {
        case .new: "new"
        case .edit(let playlist): "edit \(playlist.id)"
        case .choose: "choose"
        case .save: "save"
        case .bring: "bring"
        }
    }
}

extension View {
    /// Shows the forms for playlists. `opens` gets a new playlist.
    func playlistForms(isInFront: Bool = true, opens: @escaping (Route) -> Void) -> some View {
        modifier(PlaylistForms(isInFront: isInFront, opens: opens))
    }
}

private struct PlaylistForms: ViewModifier {
    let isInFront: Bool
    let opens: (Route) -> Void
    @Environment(AppServices.self) private var services

    func body(content: Content) -> some View {
        @Bindable var playlists = services.playlists
        content
            .sheet(item: Binding { isInFront ? playlists.form : nil } set: { if isInFront { playlists.form = $0 } }) { form in
                switch form {
                case .new: PlaylistDetails(playlist: nil, opens: opens)
                case .edit(let playlist): PlaylistDetails(playlist: playlist, opens: opens)
                case .choose(let songs): PlaylistPicker(adding: songs)
                case .save(let songs): PlaylistDetails(playlist: nil, adding: songs, name: songs.name, opens: opens)
                case .bring: PlaylistImportScreen(opens: opens)
                }
            }
            .question(
                "Delete “\(playlists.doomed?.name ?? "")”?",
                isPresented: Binding { isInFront && playlists.doomed != nil } set: { if !$0, isInFront { playlists.doomed = nil } },
                presenting: playlists.doomed
            ) { playlist in
                Button("Cancel", role: .cancel) {}
                Button("Delete Playlist", role: .destructive) { services.delete(playlist) }
            } message: { _ in
                Text("The songs stay in your library.")
            }
    }
}

/// Makes a playlist, or changes the name and the description of one and who sees it.
struct PlaylistDetails: View {
    let playlist: FfiPlaylist?
    /// They go into the new playlist.
    let adding: SongsToAdd?
    /// A page of the picker, not a sheet of its own.
    private let isPage: Bool
    let done: () -> Void
    let opens: (Route) -> Void
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @State private var comment: String
    @State private var isPublic = false
    /// What the server says of the playlist. Nil until it answers.
    @State private var wasPublic: Bool?
    @State private var hasNoAnswer = false
    @FocusState private var isNaming: Bool

    init(
        playlist: FfiPlaylist?, adding: SongsToAdd? = nil, name: String? = nil, done: @escaping () -> Void = {},
        opens: @escaping (Route) -> Void
    ) {
        self.playlist = playlist
        self.adding = adding
        isPage = adding != nil && name == nil
        self.done = done
        self.opens = opens
        _name = State(initialValue: playlist?.name ?? name ?? "")
        _comment = State(initialValue: playlist?.comment ?? "")
    }

    var body: some View {
        if isPage {
            form.pageTop("New Playlist")
        } else {
            NavigationStack {
                form.pageTop(playlist == nil ? "New Playlist" : "Edit Playlist", .sheet) {
                    Button("Close", systemImage: "xmark") { dismiss() }
                }
            }
        }
    }

    private var form: some View {
        let playlists = services.playlists
        return CardList {
            Section {
                TextField("Name", text: $name, prompt: prompt("Name")).focused($isNaming).submitLabel(.done)
                TextField("Description", text: $comment, prompt: prompt("Description (optional)"), axis: .vertical).lineLimit(1...5)
            } footer: {
                if let problem { ListNote(problem) }
            }
            Section {
                if isUnknown, hasNoAnswer {
                    LabeledContent("Public Playlist") {
                        Button("Try Again") { Task { await look() } }.buttonStyle(.plain).foregroundStyle(Palette.green)
                    }
                } else {
                    Switch("Public Playlist", isOn: $isPublic).tint(Palette.greenSolid).disabled(isUnknown)
                }
            } footer: {
                ListNote(
                    isUnknown && hasNoAnswer
                        ? "Could not check whether this playlist is public." : "Visible to other listeners on your music server.")
            }
            Section {
                Button(action: save) {
                    HStack(spacing: 8) {
                        if playlists.isSending { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                        Text(playlist == nil ? "Create" : "Save").frame(maxWidth: .infinity)
                    }
                }
                .buttonStyle(FilledButton())
                .disabled(!playlists.isUsable(name: name) || !playlists.isUsable(comment: comment) || playlists.isSending)
                .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
            } footer: {
                if let failure = playlists.failure { Text(failure).role(.small).foregroundStyle(Palette.red).textCase(nil) }
            }
        }
        .scrollDismissesKeyboard(.interactively)
        .interactiveDismissDisabled(playlists.isSending)
        .onAppear {
            playlists.failure = nil
            isNaming = playlist == nil
            show()
        }
        .task { await look() }
    }

    private var isUnknown: Bool { playlist != nil && wasPublic == nil }

    /// Shows what is known at once. The answer corrects it, but not what the user chose meanwhile.
    private func look() async {
        guard playlist != nil else { return }
        hasNoAnswer = false
        let answered = await services.playlists.lookUpVisibility()
        show()
        hasNoAnswer = !answered || isUnknown
    }

    private func show() {
        guard let playlist, let known = services.playlists.isPublic(playlist) else { return }
        if isPublic == wasPublic ?? isPublic { isPublic = known }
        wasPublic = known
    }

    private var problem: String? {
        if name.unlessBlank != nil, !services.playlists.isUsable(name: name) { return "The name is too long." }
        return services.playlists.isUsable(comment: comment) ? nil : "The description is too long."
    }

    private func prompt(_ text: String) -> Text { Text(text).foregroundStyle(Palette.textMuted) }

    private func save() {
        isNaming = false
        Task {
            if let playlist {
                if await services.playlists.change(
                    playlist, name: name, comment: comment, isPublic: wasPublic == nil || wasPublic == isPublic ? nil : isPublic)
                { dismiss() }
            } else if let made = await services.playlists.create(
                name: name, comment: comment, isPublic: isPublic, songIDs: adding?.ids ?? [])
            {
                if isPage { done() } else { dismiss() }
                guard adding == nil else { return services.player.tell(isPage ? "Added to \(made.name)." : "Saved as \(made.name).") }
                opens(.playlist(id: made.id, name: made.name))
            }
        }
    }
}

/// Edit and Delete, for the menu of a playlist. Nothing for one that belongs to Soulbeet or to somebody else.
struct PlaylistActions: View {
    let playlist: FfiPlaylist?
    @Environment(AppServices.self) private var services

    var body: some View {
        if let playlist, services.playlists.canEdit(playlist) {
            Section {
                Button("Edit Playlist", systemImage: "pencil") { services.playlists.form = .edit(playlist) }
                Button("Delete Playlist", systemImage: "trash", role: .destructive) { services.playlists.doomed = playlist }
            }
        }
    }
}
