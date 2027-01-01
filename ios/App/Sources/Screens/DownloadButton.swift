import SoulbeetCore
import SwiftUI

/// Downloads an album, playlist or song, shows how far it is, and removes it again.
struct DownloadButton: View {
    let target: FfiPinTarget
    let name: String
    @Environment(AppServices.self) private var services
    @State private var isAsking = false

    var body: some View {
        let progress = services.downloads.collections[target]
        Button { if progress == nil { services.download(target) } else { isAsking = true } } label: {
            icon(progress).frame(minWidth: 22, minHeight: 22)
        }
        .accessibilityLabel(progress == nil ? "Download" : "Download of \(name)")
        .accessibilityValue(progress.map(progressText) ?? "")
        .options(name, isPresented: $isAsking) {
            if case .incomplete = progress { Button("Try Again") { services.download(target) } }
            Button(progress == .complete ? "Remove Download" : "Stop and Remove Download", role: .destructive) {
                services.removeDownload(target)
            }
        } message: {
            Text(progress.map(progressText) ?? "")
        }
    }

    @ViewBuilder private func icon(_ progress: DownloadService.Progress?) -> some View {
        switch progress {
        case nil: Image(systemName: "arrow.down.circle")
        case .waiting: Image(systemName: "arrow.down.circle.dotted")
        case .loading(let done, let all): ProgressRing(part: Double(done) / Double(max(all, 1)))
        case .incomplete: Image(systemName: "exclamationmark.circle").foregroundStyle(Palette.gold)
        case .complete: Image(systemName: "checkmark.circle.fill").foregroundStyle(Palette.green)
        }
    }
}

private struct ProgressRing: View {
    let part: Double
    @ScaledMetric private var side: CGFloat = 20

    var body: some View {
        ZStack {
            Circle().stroke(Palette.borderStrong, lineWidth: 3)
            // Never quite empty, so that it looks busy from the start.
            Arc(part: max(part, 0.04), width: 3)
        }
        .frame(width: side, height: side)
        .animation(.default, value: part)
    }
}

func progressText(_ progress: DownloadService.Progress) -> String {
    switch progress {
    case .waiting(let missing): "Waiting, \(songCount(missing)) left"
    case .loading(let done, let all): "\(done) of \(songCount(all)) downloaded"
    case .incomplete(let missing): "\(songCount(missing)) could not be downloaded"
    case .complete: "Downloaded"
    }
}

/// As in the iPhone's own settings, where a GB has 1,000 MB.
func sizeText(_ bytes: UInt64, locale: Locale = .autoupdatingCurrent) -> String {
    // The style below says "Zero kB".
    if bytes == 0 {
        return Measurement(value: 0, unit: UnitInformationStorage.megabytes).formatted(.measurement(width: .abbreviated, usage: .asProvided).locale(locale))
    }
    let style = ByteCountFormatStyle(style: .file, allowedUnits: [.mb, .gb], spellsOutZero: false, locale: locale)
    return Int64(clamping: bytes).formatted(style)
}
