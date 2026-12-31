import SoulbeetCore
import SwiftUI

/// Over every page, when a source has to be chosen.
struct DownloadOptionsSheet: View {
    let picks: SourcePicks
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            DownloadOptions(picks: picks)
                .pageTop(picks.view?.otherSource == nil ? "Choose a Source" : "Choose Another Source", .sheet) {
                    Button("Done") { dismiss() }
                }
        }
    }
}

/// The sources a search found, the songs to take from them, and one bar that sends them.
struct DownloadOptions<Head: View>: View {
    let picks: SourcePicks
    /// Stands above the sources and scrolls with them.
    @ViewBuilder var head: Head
    @State private var showsUnavailable = false
    @Environment(\.scenePhase) private var phase

    var body: some View {
        let view = picks.view
        PlainList {
            head.listRowSeparator(.hidden)
            if let view { rows(view) }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            if let view, view.otherSource != nil || !view.isEmpty { PickBar(picks: picks, view: view) }
        }
        .onAppear { picks.setSeen(true) }
        .onDisappear { picks.setSeen(false) }
        .onChange(of: phase) { if phase != .inactive { picks.setSeen(phase == .active) } }
    }

    @ViewBuilder private func rows(_ view: FfiPickView) -> some View {
        Group {
            top(view)
            ForEach(view.cards, id: \.key) { card in
                if card.startsLossy { note("Lossy, from \(card.service)") }
                SourceCard(card: card, picks: picks, isSending: view.sending)
            }
            ending(view)
            if !view.earlier.isEmpty {
                note("Previous matches")
                ForEach(view.earlier, id: \.key) { SourceCard(card: $0, picks: nil, isSending: false).opacity(0.5) }
            }
            bottom(view)
        }
        .listRowSeparator(.hidden)
    }

    @ViewBuilder private func top(_ view: FfiPickView) -> some View {
        if let missing = view.otherSource {
            Text(forSongs(missing)).role(.body, weight: .semibold).foregroundStyle(Palette.text)
        } else {
            if let about { Text(about).role(.body).foregroundStyle(Palette.textSecondary) }
            if view.noAnswer == nil { sourcesRow(view) }
            if showsUnavailable, !view.searching { unavailable(view) }
        }
    }

    @ViewBuilder private func ending(_ view: FfiPickView) -> some View {
        let isOther = view.otherSource != nil
        if let words = endingWords(view) {
            NoticeCard(title: words.title, text: words.text, isAway: view.noAnswer != nil, retry: isOther ? nil : { searchAgain() })
        }
        if isOther, view.noAnswer == nil {
            if view.searching { searching } else { unavailable(view) }
        }
    }

    private func endingWords(_ view: FfiPickView) -> (title: String, text: String?)? {
        if let why = view.noAnswer { return view.searching ? nil : noAnswerWords(view, why) }
        return view.nothingFound ? nothingFoundWords(view) : nil
    }

    @ViewBuilder private func bottom(_ view: FfiPickView) -> some View {
        let isOther = view.otherSource != nil
        if view.leftOut == .lossy, !view.searching, view.noAnswer == nil, isOther || !view.nothingFound {
            note(leftOutText(view) ?? "")
        }
        if !isOther, !view.searching, !view.isEmpty {
            Button(action: searchAgain) {
                Label("Search Again", systemImage: "arrow.clockwise").role(.body, weight: .semibold).foregroundStyle(Palette.green)
                    .frame(maxWidth: .infinity, minHeight: 44).contentShape(.rect)
            }
            .buttonStyle(.plain).disabled(!picks.isOpen(.searchAgain, in: view))
        }
    }

    /// What is looked for. Direct search shows its words above.
    private var about: String? {
        switch picks.target {
        case .song(let title, let artist, _, _, _, _, _, _), .album(_, let title, let artist):
            [title, artist].compactMap(\.unlessBlank).joined(separator: " · ")
        case .words, nil: nil
        }
    }

    private func searchAgain() { picks.press(.searchAgain, heldFor: .zero) }

    private func note(_ text: String) -> some View { Text(text).role(.small).foregroundStyle(Palette.textSecondary) }

    private var searching: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            Text("Searching sources…").role(.small).foregroundStyle(Palette.textSecondary)
        }
        .accessibilityElement(children: .combine)
    }

    private func sourcesRow(_ view: FfiPickView) -> some View {
        WrappingRow(spacing: 12) {
            HStack(spacing: 8) {
                if view.searching { ProgressView().controlSize(.small) }
                if view.searching, view.sources == 0 {
                    Text("Searching sources…")
                } else if view.unavailable.isEmpty || view.searching {
                    Text(sourcesLine(view))
                } else {
                    Button { showsUnavailable.toggle() } label: {
                        HStack(spacing: 4) {
                            Text(sourcesLine(view)).multilineTextAlignment(.leading)
                            Image(systemName: showsUnavailable ? "chevron.up" : "chevron.down").font(.system(size: 11, weight: .semibold))
                        }
                        .contentShape(.rect)
                    }
                    .buttonStyle(.plain)
                }
            }
            .role(.small).foregroundStyle(Palette.textSecondary).frame(minHeight: 44)
            if view.sources > 0 { filters(view) }
        }
    }

    private func filters(_ view: FfiPickView) -> some View {
        ActionMenu {
            MenuChoices(
                title: "Sort", selection: Binding { view.sort } set: { picks.handle?.setSort(sort: $0) },
                options: [FfiPickSort.bestMatch, .fastest, .mostTracks, .freeSlot, .lossless].map { ($0, sortName($0)) })
            if view.services.count > 1 {
                MenuChoices(
                    title: "Service", selection: Binding { view.service } set: { picks.handle?.setService(service: $0) },
                    options: [(nil, "All Services")] + view.services.map { ($0.id, "\($0.name) (\($0.sources))") })
            }
        } label: {
            HStack(spacing: 6) {
                Image(systemName: "line.3.horizontal.decrease").font(.system(size: 13, weight: .semibold))
                Text(sortName(view.sort)).role(.small, weight: .semibold)
            }
            .foregroundStyle(view.activeFilters > 0 ? Palette.pink : Palette.text)
            .padding(.horizontal, 12).frame(minHeight: 36).card(corner: Corner.sm)
            .frame(minHeight: 44).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(view.activeFilters > 0 ? "Filters, \(view.activeFilters) active" : "Filters")
        .accessibilityValue(sortName(view.sort))
    }

    @ViewBuilder private func unavailable(_ view: FfiPickView) -> some View {
        ForEach(view.unavailable, id: \.id) { service in
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(service.name).role(.body).foregroundStyle(Palette.text)
                    Text("Did not answer").role(.small).foregroundStyle(Palette.gold)
                }
                Spacer(minLength: 0)
                Button { picks.handle?.askAgain(service: service.id) } label: {
                    Text("Try Again").role(.small, weight: .semibold).foregroundStyle(Palette.green)
                        .frame(minHeight: 44).contentShape(.rect)
                }
                .buttonStyle(.plain).disabled(!picks.isOpen(.searchAgain, in: view))
                .accessibilityLabel("Try \(service.name) again")
            }
        }
    }
}

extension DownloadOptions where Head == EmptyView {
    init(picks: SourcePicks) { self.init(picks: picks) { EmptyView() } }
}

extension FfiPickView {
    /// The search is over and there is no source to choose from.
    var isEmpty: Bool { nothingFound || noAnswer != nil && !searching }
}

/// One source and its songs.
private struct SourceCard: View {
    let card: FfiPickCard
    /// Nil: it is from an earlier search, and nothing can be taken from it.
    let picks: SourcePicks?
    let isSending: Bool

    var body: some View {
        VStack(spacing: 0) {
            if let picks {
                Button { picks.handle?.toggleCard(card: card.key) } label: { head }
                    .buttonStyle(.plain)
                    .accessibilityElement(children: .combine)
                    .accessibilityValue(card.open ? "Expanded" : "Collapsed")
            } else {
                head
            }
            if card.open, let picks {
                Divider().overlay(Palette.border)
                all(picks)
                ForEach(card.songs, id: \.key) { song($0, picks) }
                if let page = card.page.flatMap(pictureURL) {
                    Link("Source Page", destination: page).role(.small, weight: .semibold).foregroundStyle(Palette.green)
                        .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).padding(.horizontal, 14)
                }
            }
        }
        .card()
    }

    private var head: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                WrappingRow(spacing: 8, lineSpacing: 4) {
                    Text(cardTitle(card)).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                    if card.best { Tag(text: "Best match", color: Palette.pink, fill: Palette.surfaceHighest) }
                }
                Text([card.artist?.unlessBlank, card.service.unlessBlank].compactMap { $0 }.joined(separator: " · "))
                    .role(.small).foregroundStyle(Palette.textSecondary)
                // A number never leaves its unit.
                Text(sourceFacts(card).map { $0.replacing(" ", with: "\u{A0}") }.joined(separator: " · ")).role(.small).foregroundStyle(Palette.text)
                if let credit = card.credit?.unlessBlank { Text(credit).role(.small).foregroundStyle(Palette.textMuted) }
            }
            Spacer(minLength: 0)
            if picks != nil {
                Image(systemName: card.open ? "chevron.up" : "chevron.down").font(.system(size: 14, weight: .semibold))
                    .foregroundStyle(Palette.textSecondary).padding(.top, 4).accessibilityHidden(true)
            }
        }
        .multilineTextAlignment(.leading)
        .padding(14).contentShape(.rect)
    }

    @ViewBuilder private func all(_ picks: SourcePicks) -> some View {
        if card.all == .noBox {
            Text(trackCount(card.tracks)).role(.small).foregroundStyle(Palette.textSecondary)
                .frame(maxWidth: .infinity, minHeight: 40, alignment: .leading).padding(.horizontal, 14)
        } else {
            let icon = switch card.all {
            case .all: "checkmark.square.fill"
            case .some: "minus.square.fill"
            case .none, .noBox: "square"
            }
            tick("Select all", icon: icon, isOn: card.all == .all) { picks.handle?.toggleAll(card: card.key) }
        }
        Divider().overlay(Palette.border)
    }

    @ViewBuilder private func song(_ song: FfiPickSong, _ picks: SourcePicks) -> some View {
        if let answer = songAnswer(song.state) {
            let isOnItsWay = [.sending, .queued, .alreadyDownloading].contains(song.state)
            VStack(alignment: .leading, spacing: 2) {
                Text(song.title).role(.small).foregroundStyle(Palette.text)
                Text(answer).role(.small).foregroundStyle(isOnItsWay ? Palette.textSecondary : Palette.gold)
            }
            .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading).padding(.leading, 46).padding(.trailing, 14)
            .accessibilityElement(children: .combine)
        } else {
            let isTicked = song.state == .ticked
            tick(song.title, icon: isTicked ? "checkmark.square.fill" : "square", isOn: isTicked) {
                picks.handle?.toggleSong(song: song.key)
            }
        }
    }

    private func tick(_ title: String, icon: String, isOn: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: icon).font(.system(size: 20)).foregroundStyle(icon == "square" ? Palette.textMuted : Palette.greenSolid)
                    .accessibilityHidden(true)
                Text(title).role(.small).foregroundStyle(Palette.text).multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 14).padding(.vertical, 6).frame(minHeight: 48).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(isSending)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

/// Always in sight: what came of it, and the one thing to do next.
private struct PickBar: View {
    let picks: SourcePicks
    let view: FfiPickView

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            words
            WrappingRow(spacing: 10, lineSpacing: 10) { buttons }
        }
        .bottomBar()
    }

    @ViewBuilder private var words: some View {
        let held = picks.whyHeld()
        switch view.bar {
        case .result(let result):
            VStack(alignment: .leading, spacing: 2) {
                Text(resultHeading(result)).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                    .accessibilityAddTraits(.isHeader)
                let isHeld = result.retry > 0 || result.otherSource > 0
                reason([resultReasons(result), isHeld ? held : nil].compactMap { $0?.unlessBlank }.joined(separator: " "))
            }
        case .choose(_, let services, let nameServices, let folderMissing):
            if folderMissing, !view.isEmpty {
                reason("Choose a music folder on the Soulbeet website before downloading.")
            } else if let held {
                reason(held)
            } else if nameServices, !view.isEmpty {
                reason(services.joined(separator: ", "))
            }
        }
    }

    @ViewBuilder private func reason(_ text: String) -> some View {
        if !text.isEmpty { Text(text).role(.small).foregroundStyle(Palette.textSecondary) }
    }

    @ViewBuilder private var buttons: some View {
        switch view.bar {
        case .result(let result):
            if result.retry > 0 { button("Retry \(result.retry)", .retry, isBusy: view.sending) }
            if result.otherSource > 0 { button("Choose Another Source", .otherSource, isMain: result.retry == 0) }
            if result.transfers { button("View Transfers", .viewTransfers, isMain: result.retry == 0 && result.otherSource == 0) }
        case .choose(let songs, _, _, _):
            if view.isEmpty {
                button("Search Again", .searchAgain)
            } else {
                button(songs == 0 ? "Download" : "Download (\(songs))", .download, isBusy: view.sending)
            }
            if view.otherSource != nil { button("Cancel", .cancel, isMain: false) }
        }
    }

    private func button(_ title: String, _ action: FfiPickAction, isMain: Bool = true, isBusy: Bool = false) -> some View {
        PressButton(
            title: isBusy ? "Starting…" : title, isMain: isMain, isBusy: isBusy, isOpen: picks.isOpen(action, in: view)
        ) { picks.press(action, heldFor: $0) }
    }
}

/// Tells how long it was held down, and of every press, also while it does nothing.
private struct PressButton: View {
    let title: String
    let isMain: Bool
    let isBusy: Bool
    let isOpen: Bool
    let press: (Duration) -> Void
    @State private var since: ContinuousClock.Instant?

    var body: some View {
        Button {
            press(since.map { $0.duration(to: .now) } ?? .zero)
            since = nil
        } label: {
            HStack(spacing: 8) {
                if isBusy { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                Text(title)
            }
        }
        .buttonStyle(Style(isMain: isMain, isLit: isOpen || isBusy, since: $since))
        .accessibilityHint(isOpen || isBusy ? "" : "Not possible now")
    }

    private struct Style: ButtonStyle {
        let isMain: Bool
        let isLit: Bool
        @Binding var since: ContinuousClock.Instant?

        func makeBody(configuration: Configuration) -> some View {
            configuration.label
                .role(.body, weight: .semibold)
                .foregroundStyle(!isLit ? Palette.textMuted : isMain ? Palette.greenInk : Palette.text)
                .padding(.horizontal, 20).padding(.vertical, 12).frame(minHeight: 48)
                .background(isMain && isLit ? Palette.greenSolid : Palette.surfaceHigh, in: .capsule)
                .opacity(configuration.isPressed ? 0.8 : 1)
                .contentShape(.rect)
                .onChange(of: configuration.isPressed) { if configuration.isPressed { since = .now } }
        }
    }
}
