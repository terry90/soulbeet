import Observation
import SoulbeetCore

/// The releases that a finished download can be.
@MainActor @Observable
final class MatchPicker {
    let item: String
    private(set) var choices: FfiMatchChoices?
    private(set) var failure: String?
    private(set) var isLoading = false
    private(set) var isSending = false
    /// The server keeps nothing of the download any more.
    private(set) var isGone = false
    var picked: FfiMatchCandidate?
    @ObservationIgnored private let core: () -> (any SessionCore)?

    init(item: String, core: @escaping () -> (any SessionCore)?) {
        self.item = item
        self.core = core
    }

    func load() async {
        guard !isLoading, !isSending else { return }
        failure = nil
        await find()
    }

    private func find() async {
        isLoading = true
        defer { isLoading = false }
        do {
            choices = try await connected().fetchImportChoices(item: item)
            picked = nil
        } catch {
            refuse(error)
        }
    }

    /// Whether the server took it.
    func importPicked() async -> Bool {
        guard !isSending, let picked, let choices else { return false }
        isSending = true
        failure = nil
        defer { isSending = false }
        do {
            try await connected().resolveImportChoice(
                item: item, choice: .candidate(dataSource: picked.dataSource, id: picked.id), job: choices.job)
            return true
        } catch {
            refuse(error)
            // The matches were those of another import.
            if case FfiError.TransferRefused(reason: .changed, gone: false) = error {
                let reason = failure
                self.choices = nil
                await find()
                failure = failure ?? reason
            }
            return false
        }
    }

    private func connected() throws -> any SessionCore {
        guard let core = core() else { throw FfiError.Offline(detail: "") }
        return core
    }

    private func refuse(_ error: any Error) {
        failure = plainText(error)
        if case FfiError.TransferRefused(_, gone: true) = error { isGone = true }
    }
}

/// What is known of a match.
func matchFacts(_ match: FfiMatchCandidate, _ kind: FfiMatchKind) -> [String] {
    let place = [match.year.map { "\($0)" }, match.country, match.disambig]
    var facts = [match.artist, kind == .track ? match.album : nil] + place
    if kind == .track, let seconds = match.lengthSecs { facts.append(playingTime(Int64(seconds))) }
    if kind == .album, let tracks = match.tracks {
        facts.append("\(tracks.matched) of \(tracks.total) " + (tracks.total == 1 ? "track matches" : "tracks match"))
        if tracks.extraFiles > 0 { facts.append(tracks.extraFiles == 1 ? "1 file left behind" : "\(tracks.extraFiles) files left behind") }
    }
    return facts.compactMap { $0?.unlessBlank }
}

/// What the app can do with a download that waits for its listener. The one that is suggested comes first.
func transferSteps(_ group: FfiTransferGroup) -> [FfiTransferAction] {
    let known: [FfiTransferAction] =
        if group.waiting != nil { [.pickSource, .tryAgain, .removeFromList] }
        else if group.keptItem != nil { [.chooseMatch, .editTags, .tryAgain, .matchAgain, .currentTags] }
        else { [] }
    let offered = ([group.main].compactMap { $0 } + group.menu).filter(known.contains)
    // Both open the page with the matches.
    return offered.first == .editTags ? offered.filter { $0 != .chooseMatch } : offered.filter { $0 != .editTags }
}

/// An old list could ask for something twice.
func isHeld(_ action: FfiTransferAction, in group: FfiTransferGroup) -> Bool { group.importSent || group.held.contains(action) }
