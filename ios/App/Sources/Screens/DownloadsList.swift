import SoulbeetCore
import SwiftUI

/// What loads onto this iPhone, in Activity.
struct DownloadsList: View {
    @Environment(AppServices.self) private var services
    @Environment(\.scenePhase) private var phase
    @State private var line = DownloadService.Line()
    /// Bytes that are here, by song.
    @State private var arrived: [String: Int64] = [:]

    /// Enough to see what comes next.
    private static let most = 50

    private struct Request: Equatable {
        let loading: [String]
        let collections: [FfiPinTarget: DownloadService.Progress]
        let moment: AppServices.Moment
    }
    private struct Watch: Equatable {
        let loading: [String]
        let isOnScreen: Bool
    }

    var body: some View {
        let downloads = services.downloads
        let loading = downloads.loading
        let ids = loading.map(\.id)
        Group {
            if loading.isEmpty, line.isEmpty {
                Message(
                    title: "Nothing Is Downloading", icon: "arrow.down.to.line",
                    text: "Songs on their way to your iPhone appear here with live progress.")
            } else {
                PlainList {
                    if let pause = downloads.pause {
                        PauseRows(pause: pause).role(.body).foregroundStyle(Palette.text).listRowSeparator(.hidden)
                    }
                    if !loading.isEmpty {
                        Section {
                            ForEach(loading) { LoadingRow(entry: $0, arrived: arrived[$0.id]) }
                        } header: {
                            ListHeading("Downloading")
                        }
                    }
                    if line.failedCount > 0 {
                        Section {
                            Button("Try Again") { line.failedTargets.forEach(services.download) }
                                .buttonStyle(.plain).role(.body, weight: .semibold).foregroundStyle(Palette.green)
                                .frame(minHeight: 44).contentShape(.rect)
                            rows(line.failed, of: line.failedCount, state: "Could not be downloaded", color: Palette.red)
                        } header: {
                            ListHeading("Failed")
                        }
                    }
                    if line.waitingCount > 0 {
                        Section {
                            rows(line.waiting, of: line.waitingCount, state: nil, color: Palette.textSecondary)
                        } header: {
                            ListHeading("Up Next")
                        }
                    }
                }
            }
        }
        .refreshable { await downloads.refresh() }
        .task(id: Request(loading: ids, collections: downloads.collections, moment: services.moment)) {
            let new = await downloads.line(most: Self.most)
            if !Task.isCancelled { line = new }
        }
        // Music can keep the app running in the background.
        .task(id: Watch(loading: ids, isOnScreen: phase != .background)) {
            arrived = arrived.filter { ids.contains($0.key) }
            while !ids.isEmpty, phase != .background, !Task.isCancelled {
                for (id, bytes) in await downloads.arrived() where ids.contains(id) { arrived[id] = max(bytes, arrived[id] ?? 0) }
                do { try await Task.sleep(for: .milliseconds(500)) } catch { return }
            }
        }
    }

    @ViewBuilder private func rows(_ songs: [FfiTrack], of count: Int, state: String?, color: Color) -> some View {
        ForEach(songs, id: \.id) { song in
            DownloadRow(song: song) { if let state { Text(state).role(.small).foregroundStyle(color) } }
        }
        if count > songs.count { ListNote("And \(count - songs.count) more").listRowSeparator(.hidden) }
    }
}

private struct LoadingRow: View {
    let entry: LoadingSong
    let arrived: Int64?

    var body: some View {
        DownloadRow(song: entry.song) {
            Text(loadingText(entry, arrived: arrived)).role(.mono).foregroundStyle(Palette.green)
            if let part = loadingPart(entry, arrived: arrived) {
                ProgressView(value: part).tint(Palette.green).padding(.top, 4).accessibilityHidden(true)
                    .animation(.linear(duration: 0.5), value: part)
            }
        }
    }
}

private struct DownloadRow<State: View>: View {
    let song: FfiTrack
    @ViewBuilder let state: State
    @Environment(\.dynamicTypeSize) private var textSize

    var body: some View {
        HStack(spacing: 12) {
            if !textSize.isAccessibilitySize { CoverView(id: song.coverArtId, side: 44) }
            VStack(alignment: .leading, spacing: 2) {
                Text(song.title).role(.body).foregroundStyle(Palette.text).lineLimit(2)
                Text(song.artistName).role(.small).foregroundStyle(Palette.textSecondary).lineLimit(1)
                state
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Why nothing loads, and what the user can do.
struct PauseRows: View {
    let pause: DownloadService.Pause
    @Environment(AppServices.self) private var services

    var body: some View {
        switch pause {
        case .offline:
            Label(
                services.connection.settings.isOfflineOnly
                    ? "Downloads continue when you turn off Offline Only."
                    : "Downloads continue when your server can be reached.", systemImage: "wifi.slash")
        case .needsWiFi:
            Label("Downloads wait for Wi-Fi.", systemImage: "wifi")
            Button("Use Mobile Data") { services.downloads.usesMobileData = true }
        case .limitReached: Label(SettingsWord.limitReached.text, systemImage: "internaldrive")
        case .phoneFull:
            Label("Your iPhone is almost full. Free up some space, then try again.", systemImage: "iphone.slash")
            Button("Try Again") { Task { await services.downloads.refresh() } }
        }
    }
}

func loadingText(_ entry: LoadingSong, arrived: Int64?) -> String {
    guard let arrived, arrived > 0 else { return "Starting" }
    let here = sizeText(UInt64(arrived))
    guard let size = entry.size, size > 0, arrived <= size else { return here }
    return "\(here) of \(entry.isConverted ? "about " : "")\(sizeText(UInt64(size)))"
}

/// Between 0 and 1. Nil when the size is unknown.
func loadingPart(_ entry: LoadingSong, arrived: Int64?) -> Double? {
    guard let size = entry.size, size > 0 else { return nil }
    return min(1, Double(arrived ?? 0) / Double(size))
}
