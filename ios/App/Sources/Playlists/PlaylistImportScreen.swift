import SoulbeetCore
import SwiftUI
import UniformTypeIdentifiers

/// Brings a playlist from Spotify, YouTube Music and others into the library.
struct PlaylistImportScreen: View {
    let opens: (Route) -> Void
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @Environment(\.dismiss) private var dismiss
    @FocusState private var isTyping: Bool

    var body: some View {
        let importer = services.importer
        NavigationStack {
            PlainList {
                Group {
                    if let result = importer.result {
                        done(result)
                    } else if let preview = importer.preview {
                        review(preview)
                    } else {
                        link
                    }
                }
                .listRowSeparator(.hidden)
            }
            .scrollDismissesKeyboard(.interactively)
            .pageTop("Import Playlist", .sheet) { Button("Close", systemImage: "xmark") { dismiss() } }
        }
        // An import goes on without the page, but its answer would be lost.
        .interactiveDismissDisabled(importer.isBusy || importer.isUnsure)
        .onDisappear { importer.close() }
    }

    // MARK: The link

    @ViewBuilder private var link: some View {
        let importer = services.importer
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                field("Playlist link", Bindable(importer).link)
                    .keyboardType(.URL).textInputAutocapitalization(.never).textContentType(.URL)
                    .submitLabel(.go).onSubmit(look)
                PasteButton(supportedContentTypes: [.url, .plainText]) { paste($0) }
                    .labelStyle(.iconOnly).buttonBorderShape(.capsule).tint(Palette.greenSolid)
            }
            .disabled(importer.isBusy)
            Text("Paste a link from Spotify, YouTube Music, Deezer or ListenBrainz. Only public playlists can be imported.")
                .role(.small).foregroundStyle(Palette.textSecondary)
            problem
            mainButton(importer.isBusy ? "Checking Your Library…" : "Preview", action: look).disabled(importer.link.unlessBlank == nil)
            if importer.isBusy {
                Text("A long playlist can take a few minutes.").role(.small).foregroundStyle(Palette.textSecondary)
            }
        }
        .padding(.vertical, 4)
    }

    private func look() {
        isTyping = false
        Task { await services.importer.look() }
    }

    private func paste(_ items: [NSItemProvider]) {
        guard let item = items.first else { return }
        Task {
            let text = try? await item.loadItem(forTypeIdentifier: (item.hasItemConformingToTypeIdentifier(UTType.url.identifier) ? UTType.url : .plainText).identifier)
            if let text = (text as? URL)?.absoluteString ?? text as? String ?? (text as? Data).map({ String(decoding: $0, as: UTF8.self) }) {
                services.importer.link = text
            }
        }
    }

    // MARK: The songs

    @ViewBuilder private func review(_ preview: ImportPreview) -> some View {
        let importer = services.importer
        let isFixed = importer.isBusy || importer.isUnsure
        VStack(alignment: .leading, spacing: 12) {
            Text("Name").role(.small, weight: .semibold).foregroundStyle(Palette.textSecondary).accessibilityHidden(true)
            field("Name", Bindable(importer).name).disabled(isFixed)
            Text([preview.service, songCount(preview.tracks.count)].compactMap(\.self).joined(separator: " · "))
                .role(.small).foregroundStyle(Palette.textSecondary)
            if preview.truncatedNote != nil {
                NoticeCard(title: "Not All Songs", text: "This service gives only the first \(songCount(preview.tracks.count)) of a long playlist.")
            }
            if importer.isUnsure {
                NoticeCard(
                    title: "No Answer", text: "The import may have started. Trying again never imports twice.", isAway: true)
            }
            problem
            mainButton(
                importer.isBusy ? "Importing…" : importer.isUnsure ? "Try Again" : "Import \(titled(importer.chosen.count))"
            ) { Task { await importer.start() } }
                .disabled(!importer.canStart)
            if !importer.summary.isEmpty { Text(importer.summary).role(.small).foregroundStyle(Palette.textSecondary) }
            HStack {
                let hasAll = importer.chosen.count == preview.tracks.count
                Button(hasAll ? "Clear Selection" : "Select All") {
                    importer.chosen = hasAll ? [] : Set(preview.tracks.map(\.index))
                }
                Spacer()
                Button("Another Link") { importer.backToLink() }
            }
            .buttonStyle(.borderless).role(.small, weight: .semibold).foregroundStyle(Palette.green)
            .disabled(isFixed)
        }
        .padding(.vertical, 4)
        ForEach(preview.tracks, id: \.index) { track in
            let isChosen = importer.chosen.contains(track.index)
            Button { importer.chosen.formSymmetricDifference([track.index]) } label: { row(track, isChosen: isChosen) }
                .buttonStyle(.plain).disabled(isFixed)
                .accessibilityAddTraits(isChosen ? .isSelected : [])
        }
    }

    private func row(_ track: ImportTrack, isChosen: Bool) -> some View {
        let (text, color): (String, Color) =
            switch track.match {
            case .owned: ("In your library", Palette.green)
            case .similar(let label): (label.map { "Close match: \($0)" } ?? "Close match", Palette.gold)
            case .missing: ("Will be downloaded", Palette.textMuted)
            case .unchecked: ("Could not check", Palette.gold)
            }
        return HStack(spacing: 12) {
            Image(systemName: isChosen ? "checkmark.circle.fill" : "circle").font(.system(size: 22))
                .foregroundStyle(isChosen ? Palette.green : Palette.textMuted).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(track.title).role(.body).foregroundStyle(Palette.text)
                Text(track.artist).role(.small).foregroundStyle(Palette.textSecondary)
                Text(text).role(.small).foregroundStyle(color)
            }
            Spacer(minLength: 0)
        }
        .frame(minHeight: 44).contentShape(.rect)
        .accessibilityElement(children: .combine)
    }

    // MARK: The result

    @ViewBuilder private func done(_ result: ImportResult) -> some View {
        let importer = services.importer
        VStack(alignment: .leading, spacing: 12) {
            Text(result.playlistName).role(.titleLarge).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
            let counts = [
                (result.alreadyInLibrary, "in your library"), (result.queuedForDownload, "waiting to download"), (result.alreadyRunning, "downloading"),
            ].filter { $0.0 > 0 }
            Text(counts.isEmpty ? "No songs could start." : counts.map { "\($0.0) \($0.1)" }.joined(separator: " · "))
                .role(.body).foregroundStyle(Palette.textSecondary)
            mainButton("Open Playlist") {
                dismiss()
                opens(.playlist(id: result.playlistId, name: result.playlistName))
            }
            if result.queuedForDownload + result.alreadyRunning > 0 {
                Button("View Activity") {
                    dismiss()
                    navigator.showTransfers()
                }
                .buttonStyle(.borderless).role(.body, weight: .semibold).foregroundStyle(Palette.green)
                .frame(maxWidth: .infinity, minHeight: 44)
            }
        }
        .padding(.vertical, 4)
        let refused = importer.refused
        if !refused.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                Heading("\(titled(refused.count)) Could Not Start")
                problem
                if importer.canRetry {
                    mainButton(importer.isBusy ? "Trying Again…" : "Try Again") { Task { await importer.retry() } }.disabled(importer.isBusy)
                }
            }
            ForEach(Array(refused.enumerated()), id: \.offset) { _, song in
                VStack(alignment: .leading, spacing: 2) {
                    Text(song.track.title).role(.body).foregroundStyle(Palette.text)
                    Text(song.track.artist).role(.small).foregroundStyle(Palette.textSecondary)
                    Text(song.reason).role(.small).foregroundStyle(Palette.gold)
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    // MARK: Parts

    /// For headings and buttons.
    private func titled(_ count: Int) -> String { songCount(count).capitalized }

    @ViewBuilder private var problem: some View {
        if let problem = services.importer.problem { Text(problem).role(.small).foregroundStyle(Palette.red) }
    }

    private func mainButton(_ title: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 8) {
                if services.importer.isBusy { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                Text(title).frame(maxWidth: .infinity)
            }
        }
        .buttonStyle(FilledButton())
    }

    private func field(_ name: String, _ text: Binding<String>) -> some View {
        TextField(name, text: text, prompt: Text(name).foregroundStyle(Palette.textMuted))
            .role(.body).foregroundStyle(Palette.text)
            .autocorrectionDisabled().focused($isTyping)
            .padding(.horizontal, 14).frame(minHeight: 48).card()
    }
}
