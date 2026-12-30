import SoulbeetCore
import SwiftUI

/// Imports of files on the server and of playlists: start one, and deal with what went wrong.
struct ImportsList: View {
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @State private var isStarting = false
    @State private var opened: LibraryImport?
    @State private var detailed: PlaylistImport?

    var body: some View {
        let activity = services.activity
        ServerList(section: .imports) {
            LoadedSection(.imports, title: "Library imports", list: activity.imports, empty: "No library imports yet.") { item in
                Button { opened = item } label: {
                    HStack(spacing: 12) {
                        ImportRow(item: item)
                        Image(systemName: "chevron.right").font(.system(size: 13, weight: .semibold)).foregroundStyle(Palette.textMuted)
                            .accessibilityHidden(true)
                    }
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
            }
            LoadedSection(.imports, title: "Playlist imports", list: songs, empty: "No playlist imports yet.") { song in
                row(song)
            } footer: {
                if activity.playlistHistory > 0 { clearButton }
            }
        }
        .pageActions {
            if !services.connection.settings.isOfflineOnly {
                ActionMenu("New Import", systemImage: "plus") {
                    Button("Import Music Files", systemImage: "folder") { isStarting = true }
                    Button("Import a Playlist", systemImage: "music.note.list") { services.playlists.form = .bring }
                }
            }
        }
        .sheet(isPresented: $isStarting) { NewImportScreen(new: services.imports.newImport(userID: userID)) }
        .sheet(item: $opened) { ImportScreen(opened: $0) }
        .sheet(item: $detailed) { PlaylistSongScreen(song: $0) }
    }

    /// Those that need something first.
    private var songs: ServerRows<PlaylistImport> {
        ServerRows(rows: services.activity.playlistSongs, failure: services.activity.playlistImports.failure)
    }

    private var userID: String? { if case .signedIn(let account) = services.session.state { account.userID } else { nil } }

    private var clearButton: some View {
        let imports = services.imports
        return VStack(alignment: .leading, spacing: 4) {
            Button("Clear History") { Task { await imports.clearHistory() } }
                .buttonStyle(.plain).role(.body, weight: .semibold).foregroundStyle(Palette.green)
                .frame(maxWidth: .infinity, minHeight: 44)
                .disabled(imports.busy.contains(ImportActions.history))
                .accessibilityHint("The music stays in your library.")
            if let failure = imports.failures[ImportActions.history] { Text(failure).role(.small).foregroundStyle(Palette.red) }
        }
        .listRowSeparator(.hidden)
    }

    private func row(_ song: PlaylistImport) -> some View {
        let imports = services.imports
        return HStack(spacing: 12) {
            ServerRow(
                title: song.title, detail: song.artist, state: playlistImportText(song), color: color(song.state),
                problem: imports.failures[song.id])
            if imports.busy.contains(song.id) {
                ProgressView().frame(width: 44, height: 44)
            } else if hasMenu(song) {
                ActionMenu { menu(song) } label: {
                    Label("More for \(song.title)", systemImage: "ellipsis").labelStyle(.iconOnly)
                        .font(.system(size: 16, weight: .semibold)).foregroundStyle(Palette.textSecondary)
                        .frame(width: 44, height: 44).contentShape(.rect)
                }
                .buttonStyle(.plain)
            }
        }
    }

    private func hasMenu(_ song: PlaylistImport) -> Bool { [.failed, .cancelled, .needsSource, .needsMatch].contains(song.state) }

    @ViewBuilder private func menu(_ song: PlaylistImport) -> some View {
        let imports = services.imports
        switch song.state {
        case .needsSource:
            ForEach(song.candidates ?? [], id: \.self) { source in
                Button([source.label, source.quality].compactMap(\.unlessBlank).joined(separator: " · "), systemImage: "arrow.down.circle") {
                    Task { await imports.choose(source, for: song) }
                }
            }
            Button("Skip", systemImage: "forward.end") { Task { await imports.choose(nil, for: song) } }
        case .needsMatch:
            // Its download is there, too, with the page for choosing.
            Button("Choose in Transfers", systemImage: "checklist") { navigator.activity = .transfers }
        default:
            Button("Try Again", systemImage: "arrow.clockwise") { Task { await imports.tryAgain(song) } }
        }
        Button("Details", systemImage: "info.circle") { detailed = song }
        if song.state == .failed {
            Button("Remove from List", systemImage: "xmark") { Task { await imports.remove(song) } }
        }
    }

    private func color(_ state: PlaylistImport.State) -> Color {
        switch state {
        case .queued, .searching, .downloading, .importing, .indexing: Palette.green
        case .needsSource, .needsMatch: Palette.gold
        case .failed: Palette.red
        case .done, .cancelled, .dismissed, .other: Palette.textSecondary
        }
    }
}

private struct ImportRow: View {
    let item: LibraryImport

    var body: some View {
        let isDone = Double(item.completedUnits) / Double(max(1, item.totalUnits))
        ServerRow(
            title: item.sourcePath.name, detail: importCounts(item), state: importText(item), time: item.createdAt,
            color: color, progress: item.status == .running && item.totalUnits > 0 ? min(1, isDone) : nil)
    }

    private var color: Color {
        switch item.status {
        case .queued, .running: Palette.green
        case .paused: Palette.gold
        case .failed: Palette.red
        case .completed, .cancelled, .other: Palette.textSecondary
        }
    }
}

/// One import of files: how far it is, and each song that could not be added.
struct ImportScreen: View {
    let opened: LibraryImport
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @State private var asksToCancel = false

    /// The newest that is known.
    private var item: LibraryImport { services.activity.imports.rows?.first { $0.id == opened.id } ?? opened }

    var body: some View {
        let item = item
        let imports = services.imports
        let songs = imports.songs[item.id] ?? ServerRows()
        NavigationStack {
            PlainList {
                VStack(alignment: .leading, spacing: 14) {
                    ImportRow(item: item)
                    if item.status == .failed {
                        NoticeCard(title: "The Import Stopped", text: item.error?.unlessBlank)
                    }
                    if let failure = imports.failures[item.id] { Text(failure).role(.small).foregroundStyle(Palette.red) }
                    controls(item)
                }
                .listRowSeparator(.hidden)
                if item.needsListener > 0 || songs.rows?.isEmpty == false {
                    list(.failed, "Failed", songs)
                    list(.needsMatch, "Needs a match", songs)
                    status(songs)
                }
                Section {
                    Fact("Mode", item.mode.title)
                    Fact("Songs and albums", item.totalUnits.formatted())
                    Fact("Files", item.totalFiles.formatted())
                } header: {
                    ListHeading("Details")
                }
            }
            .pageTop("Import", .sheet) { Button("Close", systemImage: "xmark") { dismiss() } }
        }
        .task(id: item.needsListener) { if item.needsListener > 0 { await imports.loadSongs(of: item) } }
        .question("Cancel Remaining Import?", isPresented: $asksToCancel) {
            Button("Cancel Remaining Import", role: .destructive) { Task { await imports.control(item, .cancel) } }
            Button("Keep Importing", role: .cancel) {}
        } message: {
            Text("The server finishes what it is working on, then stops. What is already imported stays, and no files are deleted.")
        }
    }

    @ViewBuilder private func controls(_ item: LibraryImport) -> some View {
        if [.queued, .running, .paused].contains(item.status) {
            let imports = services.imports
            let isPaused = item.status == .paused
            VStack(spacing: 8) {
                Button {
                    Task { await imports.control(item, isPaused ? .resume : .pause) }
                } label: {
                    Label(isPaused ? "Resume" : "Pause", systemImage: isPaused ? "play.fill" : "pause.fill").frame(maxWidth: .infinity)
                }
                .buttonStyle(FilledButton())
                Button("Cancel Remaining Import…") { asksToCancel = true }
                    .buttonStyle(.plain).role(.body, weight: .semibold).foregroundStyle(Palette.red)
                    .frame(maxWidth: .infinity, minHeight: 44)
            }
            .disabled(imports.busy.contains(item.id))
        }
    }

    @ViewBuilder private func list(_ status: ImportSong.Status, _ title: String, _ songs: ServerRows<ImportSong>) -> some View {
        let some = songs.rows?.filter { $0.status == status } ?? []
        if !some.isEmpty {
            Section {
                ForEach(some) { row($0) }
                if some.count >= ImportServer.mostSongs {
                    ListNote("These are the first \(ImportServer.mostSongs). The next ones follow when these are done.").listRowSeparator(.hidden)
                }
            } header: {
                ListHeading(title)
            } footer: {
                if status == .needsMatch, item.mode != .registerAsIs {
                    ListNote("To choose a match yourself, open Activity on the Soulbeet website.").listRowSeparator(.hidden)
                }
            }
        }
    }

    @ViewBuilder private func status(_ songs: ServerRows<ImportSong>) -> some View {
        if let failure = songs.failure {
            NoticeCard(title: failure, isAway: true, retry: { Task { await services.imports.loadSongs(of: item) } }).listRowSeparator(.hidden)
        } else if songs.rows == nil {
            ProgressView().frame(maxWidth: .infinity).listRowSeparator(.hidden)
        }
    }

    private func row(_ song: ImportSong) -> some View {
        let imports = services.imports
        return HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(song.displayName).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                Text(importReason(song)).role(.small).foregroundStyle(song.status == .failed ? Palette.red : Palette.gold)
                Text(place(of: song)).role(.small).foregroundStyle(Palette.textSecondary)
                if let said = song.failure?.message.unlessBlank {
                    Text("The server says: \(said)").role(.small).foregroundStyle(Palette.textMuted)
                }
                if let failure = imports.failures[song.id] { Text(failure).role(.small).foregroundStyle(Palette.red) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityElement(children: .combine)
            if imports.busy.contains(song.id) {
                ProgressView().frame(width: 44, height: 44)
            } else {
                ActionMenu {
                    ForEach(importSteps(song, in: item.mode), id: \.self) { step in
                        Button(name(of: step, song), systemImage: icon(of: step)) { Task { await imports.take(step, for: song, of: item) } }
                    }
                } label: {
                    Label("More for \(song.displayName)", systemImage: "ellipsis").labelStyle(.iconOnly)
                        .font(.system(size: 16, weight: .semibold)).foregroundStyle(Palette.textSecondary)
                        .frame(width: 44, height: 44).contentShape(.rect)
                }
                .buttonStyle(.plain)
            }
        }
        .padding(.vertical, 4)
    }

    private func place(of song: ImportSong) -> String {
        let place = item.sourcePath.inside(song.sourcePath)
        return song.isAlbumDir ? "\(place) · \(song.fileCount) \(song.fileCount == 1 ? "file" : "files")" : place
    }

    private func name(of step: ImportStep, _ song: ImportSong) -> String {
        switch step {
        case .tryAgain: song.status == .needsMatch && item.mode != .registerAsIs ? "Try Matching Again" : "Try Again"
        case .currentTags: "Import with Current Tags"
        case .remove: "Remove from List"
        }
    }

    private func icon(of step: ImportStep) -> String {
        switch step {
        case .tryAgain: "arrow.clockwise"
        case .currentTags: "tag"
        case .remove: "xmark"
        }
    }
}

/// A name and what belongs to it. Under each other in large text.
private struct Fact: View {
    let name: String
    let value: String

    init(_ name: String, _ value: String) {
        self.name = name
        self.value = value
    }

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                label
                Spacer(minLength: 0)
                text
            }
            VStack(alignment: .leading, spacing: 2) {
                label
                text
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private var label: some View { Text(name).role(.body).foregroundStyle(Palette.textSecondary) }
    private var text: some View { Text(value.isEmpty ? "Not known" : value).role(.body).foregroundStyle(Palette.text) }
}

/// What the server recorded about a song of a playlist.
struct PlaylistSongScreen: View {
    let song: PlaylistImport
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @State private var record: FfiDiagnosis?
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            PlainList {
                ServerRow(
                    title: song.title, detail: song.artist, state: playlistImportText(song),
                    color: song.state == .failed ? Palette.red : Palette.textSecondary
                )
                .listRowSeparator(.hidden)
                if let record { facts(record) }
                if let problem {
                    NoticeCard(title: "No Details", text: problem, isAway: true, retry: { Task { await load() } }).listRowSeparator(.hidden)
                } else if record == nil {
                    ProgressView().frame(maxWidth: .infinity).listRowSeparator(.hidden)
                }
            }
            .pageTop("Details", .sheet) { Button("Close", systemImage: "xmark") { dismiss() } }
        }
        .task { await load() }
    }

    private func load() async {
        problem = nil
        do {
            guard let core = services.session.core else { throw FfiError.Offline(detail: "") }
            record = try await core.jobDiagnosis(jobId: song.jobId)
        } catch {
            problem = plainText(error)
        }
    }

    @ViewBuilder private func facts(_ record: FfiDiagnosis) -> some View {
        if let failure = record.failure {
            Section {
                Fact("What to do", advice(failure.advice))
                if let said = failure.said.unlessBlank { words(said) }
                if let action = failure.action?.unlessBlank { Fact("On the server", action) }
            } header: {
                ListHeading("Why it failed")
            }
        }
        if let search = record.search {
            Section {
                Fact("Searched for", search.query)
                Fact("Answers", search.responses.formatted())
                Fact("Files", search.files.formatted())
            } header: {
                ListHeading("Search")
            }
        }
        if !record.attempts.isEmpty {
            Section {
                ForEach(Array(record.attempts.enumerated()), id: \.offset) { _, attempt in
                    VStack(alignment: .leading, spacing: 3) {
                        Text(attempt.source?.unlessBlank ?? "Unknown source").role(.body).foregroundStyle(Palette.text)
                        Text([attempt.service, attempt.outcome.capitalized].compactMap { $0?.unlessBlank }.joined(separator: " · "))
                            .role(.small).foregroundStyle(Palette.textSecondary)
                        if let said = attempt.said?.unlessBlank { Text(said).role(.small).foregroundStyle(Palette.textMuted) }
                    }
                    .accessibilityElement(children: .combine)
                }
            } header: {
                ListHeading("Tried sources")
            }
        }
        if record.failure == nil, record.search == nil, record.attempts.isEmpty {
            ListNote("The server recorded nothing more about this song.").listRowSeparator(.hidden)
        }
    }

    private func words(_ text: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text("The server says").role(.body).foregroundStyle(Palette.textSecondary)
            Text(text).role(.body).foregroundStyle(Palette.text)
        }
        .accessibilityElement(children: .combine)
    }

    private func advice(_ advice: FfiRetryAdvice) -> String {
        switch advice {
        case .sameSourceLater: "Try again later"
        case .otherSource: "Try another source"
        case .otherQuery: "Try another search"
        case .needsDecision: "Needs your choice"
        case .needsUser: "Needs a change on the server"
        case .notRetryable: "Trying again does not help"
        case .perItem: "Check each song"
        }
    }
}

/// Looks through a folder on the server, then imports it.
struct NewImportScreen: View {
    @State var new: NewImport
    @Environment(\.dismiss) private var dismiss
    @FocusState private var isTyping: Bool

    var body: some View {
        NavigationStack {
            PlainList {
                Group {
                    Text("Adds music files that are already on your server to your library.")
                        .role(.body).foregroundStyle(Palette.textSecondary)
                    folder
                    found
                    if new.scan != nil {
                        ListHeading("Import mode")
                        // As one row, because the list puts much space between its rows.
                        VStack(spacing: 10) { ForEach(ImportMode.all, id: \.self) { row($0) } }
                    }
                }
                .listRowSeparator(.hidden)
            }
            .scrollDismissesKeyboard(.interactively)
            .safeAreaInset(edge: .bottom, spacing: 0) { if new.scan != nil { bar } }
            .pageTop("Import Music Files", .sheet) { Button("Close", systemImage: "xmark") { dismiss() } }
        }
        .interactiveDismissDisabled(new.isStarting)
        .task { await new.look() }
    }

    @ViewBuilder private var folder: some View {
        SegmentedChoice(
            title: "Folder", selection: $new.usesOtherFolder, options: [(false, "My Library"), (true, "Another Folder")]
        )
        .disabled(new.isBusy)
        .onChange(of: new.usesOtherFolder) { if !new.usesOtherFolder { Task { await new.look() } } }
        if new.usesOtherFolder {
            VStack(alignment: .leading, spacing: 12) {
                TextField("Folder on the server", text: $new.path, prompt: Text("/music/new").foregroundStyle(Palette.textMuted))
                    .role(.body).foregroundStyle(Palette.text).autocorrectionDisabled().textInputAutocapitalization(.never)
                    .keyboardType(.URL).submitLabel(.go).focused($isTyping).onSubmit(scan)
                    .padding(.horizontal, 14).frame(minHeight: 48).card()
                    .disabled(new.isBusy)
                Text("The folder must be inside a music folder your server's administrator approved.")
                    .role(.small).foregroundStyle(Palette.textSecondary)
                if new.scan == nil, !new.isScanning, new.problem == nil {
                    Button { scan() } label: { Text("Look for Music").frame(maxWidth: .infinity) }
                        .buttonStyle(FilledButton()).disabled(!new.canScan)
                }
            }
        }
    }

    private func scan() {
        isTyping = false
        Task { await new.scan() }
    }

    @ViewBuilder private var found: some View {
        if new.isScanning {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Looking for new music…").role(.body).foregroundStyle(Palette.textSecondary)
            }
        } else if let problem = new.problem {
            NoticeCard(title: problem, retry: new.scan == nil && new.canScan ? { scan() } : nil)
        }
        if let summary = new.summary { NoticeCard(title: summary) }
    }

    private func row(_ mode: ImportMode) -> some View {
        let isChosen = new.mode == mode
        let isOff = new.isFromOutside && mode != .tagAndOrganize
        return Button { new.mode = mode } label: {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: isChosen ? "largecircle.fill.circle" : "circle").font(.system(size: 20))
                    .foregroundStyle(isChosen ? Palette.greenSolid : Palette.textMuted).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 3) {
                    Text(mode.title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                    if new.isRecommended(mode) { Text("Recommended").role(.small).foregroundStyle(Palette.green) }
                    Text(mode.text).role(.small).foregroundStyle(Palette.textSecondary)
                }
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
            }
            .multilineTextAlignment(.leading)
            .padding(14).card(isChosen ? Palette.surfaceHigh : Palette.surface).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(isOff || new.isBusy).opacity(isOff ? 0.5 : 1)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }

    private var bar: some View {
        VStack(alignment: .leading, spacing: 10) {
            if new.movesFiles {
                Text("Moving files can reset their play counts and ratings in Navidrome. Tag in Place keeps them.")
                    .role(.small).foregroundStyle(Palette.gold)
            } else if new.isFromOutside {
                Text("The files are copied into your library. The other folder stays as it is.")
                    .role(.small).foregroundStyle(Palette.textSecondary)
            }
            Button {
                Task { if await new.start() { dismiss() } }
            } label: {
                HStack(spacing: 8) {
                    if new.isStarting { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                    Text(new.isStarting ? "Starting…" : new.mode == .enrichInPlace ? "Start Enriching" : "Start Import").frame(maxWidth: .infinity)
                }
            }
            .buttonStyle(FilledButton())
            .disabled(!new.canStart)
        }
        .bottomBar()
    }
}
