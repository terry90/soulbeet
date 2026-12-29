import SoulbeetCore
import SwiftUI

/// The parts of Care with a page of their own.
enum CarePart: Hashable {
    case duplicates, quality, files, unmatched, missed

    var title: String {
        switch self {
        case .duplicates: "Duplicate Songs"
        case .quality: "Low Audio Quality"
        case .files: "Album & File Issues"
        case .unmatched: "Unmatched Songs"
        case .missed: "Nothing Found"
        }
    }
}

/// Keeps the library on the server tidy: missing covers and lyrics first, then what else a look through it finds.
struct CareScreen: View {
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator

    var body: some View {
        let care = services.care
        Group {
            if services.connection.isOnline || care.audit.known != nil {
                PlainList {
                    Group {
                        top
                        CareGapBox()
                        Heading("Other Library Issues").padding(.top, 8)
                    }
                    .listRowSeparator(.hidden)
                    row("Duplicate Songs", "square.on.square", care.duplicates.known.map { ($0.totalGroups, "group") }, care.duplicates.failure, .duplicates)
                    row("Low Audio Quality", "waveform", care.lowQuality.known.map { ($0.total, "song") }, care.lowQuality.failure, .quality)
                    row("Album & File Issues", "folder", audit { ($0.fileIssues, "issue") }, care.audit.failure, .files)
                    row("Unmatched Songs", "music.note", audit { ($0.missingMbids, "song") }, care.audit.failure, .unmatched)
                }
                .refreshable { await rescan() }
            } else {
                Message(title: "No Connection", icon: "wifi.slash", text: "Care needs a connection to your Soulbeet server.")
            }
        }
        // Again once there is a connection.
        .task(id: services.connection.isOnline) { if services.connection.isOnline { await care.follow() } }
    }

    private func rescan() async {
        // Not ended by the gesture, because it takes long on a large library.
        await Task { await services.care.scan() }.value
    }

    private var top: some View {
        let care = services.care
        return HStack(spacing: 12) {
            if care.folders.count > 1 {
                ActionMenu {
                    MenuChoices(
                        title: "Folder", selection: Binding { care.folder } set: { id in Task { await care.choose(folder: id) } },
                        options: [(nil, "All My Folders")] + care.folders.map { ($0.folderId, $0.name) })
                } label: {
                    HStack(spacing: 6) {
                        Text(care.folders.first { $0.folderId == care.folder }?.name ?? "All My Folders").lineLimit(1)
                        Image(systemName: "chevron.down").font(.system(size: 12, weight: .semibold))
                    }
                    .role(.body, weight: .semibold).foregroundStyle(Palette.text).frame(minHeight: 44).contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityLabel("Folder")
            }
            Spacer(minLength: 0)
            Button { Task { await care.scan() } } label: {
                HStack(spacing: 6) {
                    if care.isScanning { ProgressView().controlSize(.small) } else { Image(systemName: "arrow.clockwise") }
                    Text(care.isScanning ? "Scanning…" : "Scan Again")
                }
                .role(.small, weight: .semibold).foregroundStyle(Palette.textSecondary).frame(minHeight: 44).contentShape(.rect)
            }
            .buttonStyle(.plain).disabled(care.isScanning)
        }
    }

    private func audit(_ count: (CareAudit.Summary) -> (Int, String)) -> (Int, String)? { services.care.audit.known.map { count($0.summary) } }

    /// At 0 there is nothing to open.
    private func row(_ name: String, _ icon: String, _ found: (count: Int, word: String)?, _ failure: String?, _ part: CarePart) -> some View {
        let opens = (found?.count ?? 0) > 0
        return Button { navigator.open(.care(part)) } label: {
            HStack(spacing: 12) {
                Image(systemName: icon).font(.system(size: 18)).foregroundStyle(Palette.textSecondary).frame(width: 28).accessibilityHidden(true)
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 12) { title(name); Spacer(minLength: 0); count(found, failure) }
                    VStack(alignment: .leading, spacing: 2) { title(name); count(found, failure) }.frame(maxWidth: .infinity, alignment: .leading)
                }
                Image(systemName: "chevron.right").font(.system(size: 13, weight: .semibold)).foregroundStyle(Palette.textMuted)
                    .opacity(opens ? 1 : 0).accessibilityHidden(true)
            }
            .frame(minHeight: 48).contentShape(.rect)
        }
        .buttonStyle(.plain).disabled(!opens)
        .accessibilityElement(children: .combine)
    }

    private func title(_ name: String) -> some View { Text(name).role(.body, weight: .medium).foregroundStyle(Palette.text) }

    @ViewBuilder private func count(_ found: (count: Int, word: String)?, _ failure: String?) -> some View {
        if let found {
            Text(many(found.count, found.word)).role(.small).foregroundStyle(found.count == 0 ? Palette.textMuted : Palette.textSecondary)
        } else if failure != nil {
            Text("Couldn’t check").role(.small).foregroundStyle(Palette.gold)
        } else {
            ProgressView().controlSize(.small)
        }
    }
}

/// Finds and adds missing covers and lyrics.
private struct CareGapBox: View {
    @Environment(AppServices.self) private var services
    @Environment(Navigator.self) private var navigator
    @State private var replacement: ReplacementReview?

    var body: some View {
        let care = services.care
        let box = CareBox(
            gaps: care.gaps, wants: (care.wantsCovers, care.wantsLyrics), run: care.shownRun, failure: care.audit.failure)
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                if box.isGood { Image(systemName: "checkmark.circle.fill").foregroundStyle(Palette.green).accessibilityHidden(true) }
                Text(box.title).role(.title).lineLimit(nil).fixedSize(horizontal: false, vertical: true).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                ActionMenu {
                    Button("Replace Existing Files…", systemImage: "arrow.triangle.2.circlepath") {
                        replacement = ReplacementReview(
                            server: CareServer(services), folder: care.folder, onStarted: { care.began($0) }, onUnsure: { await care.askForRun() })
                    }
                    .disabled(care.isRunning || care.isStarting)
                } label: {
                    Image(systemName: "ellipsis").font(.system(size: 17)).foregroundStyle(Palette.textSecondary).frame(width: 44, height: 44)
                        .contentShape(.rect)
                }
                .buttonStyle(.plain).accessibilityLabel("More for covers and lyrics")
            }
            if care.gaps?.isNone != true, care.shownRun?.replacing != true {
                choice("Album Covers", care.gaps?.covers, "album", Bindable(care).choosesCovers)
                choice("Lyrics", care.gaps?.lyrics, "song", Bindable(care).choosesLyrics)
            }
            if let progress = box.progress { ProgressView(value: progress).tint(Palette.greenSolid) }
            if let refused = care.refused {
                Text(refused).role(.small).foregroundStyle(Palette.gold)
            } else if !box.note.isEmpty {
                Text(box.note).role(.small).foregroundStyle(box.isWarning ? Palette.gold : Palette.textSecondary)
            }
            if let act = box.act { button(act) }
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .card(corner: Corner.lg)
        .sheet(isPresented: Binding { replacement != nil } set: { if !$0 { replacement = nil } }) {
            if let replacement { ReplacementScreen(review: replacement) }
        }
    }

    private func choice(_ name: String, _ count: Int?, _ word: String, _ isOn: Binding<Bool>) -> some View {
        let isFree = (count ?? 0) > 0 && !services.care.isRunning && !services.care.isStarting
        return Button { isOn.wrappedValue.toggle() } label: {
            HStack(spacing: 12) {
                let isTicked = isOn.wrappedValue && count != 0
                Image(systemName: isTicked ? "checkmark.square.fill" : "square").font(.system(size: 20))
                    .foregroundStyle(isTicked ? Palette.green : Palette.textMuted).accessibilityHidden(true)
                Text(name).role(.body, weight: .medium).foregroundStyle(Palette.text)
                Spacer(minLength: 0)
                if let count { Text(many(count, word)).role(.small).foregroundStyle(count == 0 ? Palette.textMuted : Palette.textSecondary) }
            }
            .frame(minHeight: 44).contentShape(.rect).opacity(isFree ? 1 : 0.6)
        }
        .buttonStyle(.plain).disabled(!isFree)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isOn.wrappedValue ? .isSelected : [])
    }

    private func button(_ act: CareBox.Act) -> some View {
        let care = services.care
        let title =
            switch act {
            case .find(let title): care.isStarting ? "Starting…" : title
            case .stop: "Stop"
            case .songs: "See Songs"
            case .scan: care.isScanning ? "Scanning…" : "Try Again"
            }
        let canPress =
            switch act {
            case .find: care.gaps != nil && (care.wantsCovers || care.wantsLyrics) && !care.isStarting
            case .scan: !care.isScanning
            case .stop, .songs: true
            }
        return Button {
            switch act {
            case .find: Task { await care.start() }
            case .stop: Task { await care.stop() }
            case .songs: navigator.open(.care(.missed))
            case .scan: Task { await care.scan() }
            }
        } label: {
            Text(title).frame(maxWidth: .infinity)
        }
        .buttonStyle(FilledButton())
        .disabled(!canPress)
    }
}
