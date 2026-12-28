import SoulbeetCore
import SwiftUI

/// The page of one part of Care.
struct CarePage: View {
    let part: CarePart

    var body: some View {
        Group {
            switch part {
            case .duplicates: DuplicateList()
            case .quality: QualityList()
            case .files: FileIssues()
            case .unmatched: UnmatchedSongs()
            case .missed: MissedSongs()
            }
        }
        .pageTop(part.title)
    }
}

/// Two lines about a song, album or file, and what is said or done about it.
struct CareRow<End: View>: View {
    let title: String
    let detail: [String]
    @ViewBuilder var end: End

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                texts.frame(minWidth: 130, alignment: .leading)
                Spacer(minLength: 0)
                end.fixedSize()
            }
            VStack(alignment: .leading, spacing: 8) { texts; end }.frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(minHeight: 48)
    }

    private var texts: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).role(.body).foregroundStyle(Palette.text)
            Text(detail.compactMap(\.unlessBlank).joined(separator: " · ")).role(.small).foregroundStyle(Palette.textSecondary)
        }
        .accessibilityElement(children: .combine)
    }
}

/// A small button at the end of a row.
struct SmallButton: View {
    let title: String
    var isWorking = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 6) {
                if isWorking { ProgressView().controlSize(.mini) }
                Text(title).role(.small, weight: .semibold)
            }
            .foregroundStyle(Palette.green)
            .padding(.horizontal, 14).frame(minHeight: 36)
            .background(Palette.surfaceHigh, in: .capsule)
            .frame(minHeight: 44).contentShape(.rect)
        }
        .buttonStyle(.plain).disabled(isWorking)
    }
}

/// The server names only the first ones.
struct CutNote: View {
    let shown, total: Int

    var body: some View {
        if shown < total {
            Text("Showing the first \(shown.formatted()) of \(total.formatted()).").role(.small).foregroundStyle(Palette.textSecondary)
                .listRowSeparator(.hidden)
        }
    }
}

@MainActor private func about(_ text: String) -> some View {
    Text(text).role(.small).foregroundStyle(Palette.textSecondary).listRowSeparator(.hidden)
}

// MARK: Low audio quality

private struct QualityList: View {
    @Environment(AppServices.self) private var services
    @State private var list: UpgradeList?
    @State private var opened: OpenedSong?

    var body: some View {
        PlainList {
            about("Soulbeet looks for a FLAC version in the background and replaces the song when it finds one.")
            if let list {
                TextTabs(
                    tabs: QualityFilter.allCases.map { ($0, $0.title) },
                    chosen: Binding(get: { list.filter }, set: { (filter: QualityFilter) -> Void in Task { await list.show(filter) } }))
                    .listRowSeparator(.hidden)
                ForEach(list.songs) { song in
                    CareRow(title: song.title, detail: [song.artist, "\(song.format.uppercased()) \(song.bitrateKbps) kbps"]) { end(song, list) }
                        .onAppear { Task { await list.more(after: song) } }
                }
                if list.isLoading {
                    ProgressView().frame(maxWidth: .infinity).listRowSeparator(.hidden)
                } else if let failure = list.failure {
                    NoticeCard(title: "Couldn’t Check", text: failure, isAway: true, retry: { Task { await list.load() } })
                        .listRowSeparator(.hidden)
                } else if list.songs.isEmpty {
                    about("No songs match this filter.")
                }
            }
        }
        .songDetails($opened)
        .task {
            guard list == nil else { return }
            let new = UpgradeList(server: services.care.server, folder: services.care.folder) { [player = services.player] in player.tell($0) }
            list = new
            await new.load()
        }
    }

    @ViewBuilder private func end(_ song: LowQualitySong, _ list: UpgradeList) -> some View {
        if let status = list.status(of: song) {
            Text(upgradeLabel(status)).role(.small).foregroundStyle(Palette.textSecondary)
        } else if song.archivalEligible {
            SmallButton(title: "Upgrade to FLAC", isWorking: list.isAsking(song)) { Task { await list.upgrade(song) } }
                .accessibilityLabel("Upgrade \(song.title) to FLAC")
        } else if !song.hasMusicbrainzMatch, song.isOwnFolder {
            SmallButton(title: "Fix Match First") { opened = OpenedSong(id: song.id) }.accessibilityLabel("Fix the match of \(song.title)")
        }
    }
}

// MARK: Lists of a look through the library

private struct FileIssues: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        if let audit = services.care.audit.known {
            PlainList {
                if !audit.splitAlbums.isEmpty {
                    part("Split Albums", "Albums whose songs are in more than one folder.")
                    CutNote(shown: audit.splitAlbums.count, total: audit.summary.splitAlbums)
                    ForEach(Array(audit.splitAlbums.enumerated()), id: \.offset) { _, album in
                        CareRow(title: album.album, detail: [album.artist, album.folderNames.joined(separator: ", ")]) {
                            Text(songCount(album.trackCount)).role(.small).foregroundStyle(Palette.textSecondary)
                        }
                    }
                }
                if !audit.untrackedOnDisk.isEmpty {
                    part("Unindexed Files", "Files in your folders that are not in your library yet.")
                    CutNote(shown: audit.untrackedOnDisk.count, total: audit.summary.untrackedOnDisk)
                    ForEach(Array(audit.untrackedOnDisk.enumerated()), id: \.offset) { _, file in
                        CareRow(title: file.filename, detail: [file.folderName, file.relativePath]) { mark("Not indexed") }
                    }
                }
                if !audit.missingInNavidrome.isEmpty {
                    part("Missing Files", "Songs in your library whose file is gone.")
                    CutNote(shown: audit.missingInNavidrome.count, total: audit.summary.missingInNavidrome)
                    ForEach(audit.missingInNavidrome) { song in
                        CareRow(title: song.title, detail: [song.artist, song.album]) { mark("File missing") }
                    }
                }
                about("These are only listed here. Change the files on your server, then scan again.")
            }
        }
    }

    private func mark(_ text: String) -> some View { Text(text).role(.small).foregroundStyle(Palette.gold) }

    private func part(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Heading(title)
            Text(text).role(.small).foregroundStyle(Palette.textSecondary)
        }
        .padding(.top, 8).listRowSeparator(.hidden)
    }
}

private struct UnmatchedSongs: View {
    @Environment(AppServices.self) private var services
    @State private var opened: OpenedSong?

    var body: some View {
        if let audit = services.care.audit.known {
            PlainList {
                about("These songs have no match in MusicBrainz yet. A match leads to better covers, lyrics and FLAC upgrades.")
                CutNote(shown: audit.missingMbids.count, total: audit.summary.missingMbids)
                ForEach(audit.missingMbids) { song in
                    CareRow(title: song.title, detail: [song.artist, song.album]) {
                        SmallButton(title: "Fix Match") { opened = OpenedSong(id: song.id) }.accessibilityLabel("Fix the match of \(song.title)")
                    }
                }
            }
            .songDetails($opened)
        }
    }
}

/// What a search for covers and lyrics did not find.
private struct MissedSongs: View {
    @Environment(AppServices.self) private var services
    /// Stays while another search runs.
    @State private var missed: [CareRun.Miss] = []

    var body: some View {
        let covers = missed.filter { $0.artworkStatus == "not_found" }
        let lyrics = missed.filter { $0.lyricsStatus == "not_found" }
        let failed = missed.filter { $0.artworkStatus != "not_found" && $0.lyricsStatus != "not_found" }
        PlainList {
            part("Album Covers", covers) { ($0.album, [$0.artist]) }
            part("Lyrics", lyrics) { ($0.title, [$0.artist]) }
            part("Couldn’t Check", failed) { ($0.title, [$0.artist, $0.album]) }
        }
        .onAppear { if missed.isEmpty { missed = services.care.run?.missed ?? [] } }
    }

    @ViewBuilder private func part(
        _ title: String, _ songs: [CareRun.Miss], _ text: @escaping (CareRun.Miss) -> (String, [String])
    ) -> some View {
        if !songs.isEmpty {
            Heading(title).padding(.top, 8).listRowSeparator(.hidden)
            ForEach(Array(songs.enumerated()), id: \.offset) { _, song in CareRow(title: text(song).0, detail: text(song).1) {} }
        }
    }
}
