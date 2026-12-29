import Foundation
import SoulbeetCore

/// Albums without a cover and songs without lyrics.
struct CareGaps: Equatable {
    let covers, lyrics: Int
    var isNone: Bool { covers == 0 && lyrics == 0 }
}

func careText(_ error: any Error) -> String {
    switch error {
    case SignInError.notOffered: "Update Soulbeet on your server to use Care here."
    case FfiError.Offline: "Care needs a connection to your Soulbeet server."
    case let refusal as ServerRefusal where refusal.code == "already_running": "Covers and lyrics are already being updated."
    case let refusal as ServerRefusal where refusal.code == "delete_path_unresolved": "This folder can’t be read right now."
    default: plainText(error)
    }
}

/// The box for missing covers and lyrics: every state has a title, a sentence and at most one button.
struct CareBox: Equatable {
    enum Act: Equatable { case find(String), stop, songs, scan }

    private(set) var title = "Missing Artwork & Lyrics"
    private(set) var note = ""
    private(set) var act: Act?
    private(set) var isGood = false
    private(set) var isWarning = false
    /// Between 0 and 1.
    private(set) var progress: Double?

    /// `wants` is what is chosen and not complete.
    init(gaps: CareGaps?, wants: (covers: Bool, lyrics: Bool), run: CareRun?, failure: String?) {
        if let run {
            if run.isOver { result(run, gaps, wants) } else { working(run) }
            return
        }
        if let failure {
            (note, act, isWarning) = (failure, .scan, true)
            return
        }
        if gaps?.isNone == true {
            (title, isGood) = ("Covers & Lyrics Are Complete", true)
            return
        }
        act = Self.find(wants)
        let count = (wants.covers ? gaps?.covers ?? 0 : 0) + (wants.lyrics ? gaps?.lyrics ?? 0 : 0)
        note =
            count > CareServer.runLimit
            ? "Soulbeet checks up to \(CareServer.runLimit) songs at a time and adds only what’s missing."
            : "Soulbeet looks online and adds only what’s missing."
    }

    private static func find(_ wants: (covers: Bool, lyrics: Bool)) -> Act { .find("Find & Add" + (wants == (true, false) ? " Covers" : wants == (false, true) ? " Lyrics" : "")) }

    private mutating func working(_ run: CareRun) {
        let isReplacing = run.replacing == true
        let what = run.artwork == run.lyrics ? "Covers & Lyrics" : run.artwork == true ? "Covers" : "Lyrics"
        title = "\(isReplacing ? "Replacing" : "Adding") \(what)"
        progress = run.total > 0 ? min(1, Double(run.processed) / Double(run.total)) : 0
        if run.state == "scanning" {
            note = "Updating your library…"
        } else if run.stopping == true {
            note = "Stopping…"
        } else {
            note = "\(run.processed) of \(many(run.total, isReplacing ? "file" : "song")) checked"
            act = .stop
        }
    }

    private mutating func result(_ run: CareRun, _ gaps: CareGaps?, _ wants: (covers: Bool, lyrics: Bool)) {
        let isReplacing = run.replacing == true
        let missed = CareGaps(covers: run.artworkNotFound ?? 0, lyrics: run.lyricsNotFound ?? 0)
        let (waiting, changed, better) = (run.waiting ?? 0, run.keptChanged ?? 0, run.keptBetter ?? 0)
        let isWhole = run.state == "completed"
        if isWhole {
            title = Self.done(run)
            isGood = run.artworkWritten + run.lyricsWritten > 0
        }
        if run.state == "cancelled" {
            (note, isWarning) = ("Stopped early. What was done so far stays.", true)
        } else if !isWhole {
            (note, isWarning) = ("This was interrupted. What was done so far stays.", true)
        } else if run.errors > 0, isReplacing {
            let kept = run.errors + changed
            (note, isWarning) = ("\(many(kept, "file")) couldn’t be replaced and \(kept == 1 ? "was" : "were") kept.", true)
        } else if run.errors > 0 {
            (note, isWarning) = ("\(many(run.errors, "song")) couldn’t be checked. Try again.", true)
        } else if changed > 0 {
            (note, isWarning) = ("\(many(changed, "file")) changed after your review and \(changed == 1 ? "was" : "were") kept.", true)
        } else if better > 0 {
            note = "No better version was found for \(many(better + missed.covers + missed.lyrics, "file"))."
        } else if waiting > 0 {
            note = "\(many(waiting, "song")) \(waiting == 1 ? "is" : "are") left to check."
        } else if !missed.isNone {
            note = Self.notFound(missed)
        } else if gaps?.isNone == true, !isReplacing {
            note = "Covers and lyrics are complete."
        }
        let hasMore =
            !isWhole || run.errors > 0 || waiting > 0 || ((gaps?.covers ?? 0) > 0 && (isReplacing || run.artwork != true))
            || ((gaps?.lyrics ?? 0) > 0 && (isReplacing || run.lyrics != true))
        if hasMore, let gaps, !gaps.isNone {
            act = Self.find(wants)
        } else if run.missed?.isEmpty == false {
            act = .songs
        }
    }

    private static func done(_ run: CareRun) -> String {
        let verb = run.replacing == true ? "Replaced" : "Added"
        let covers = run.artworkWritten > 0 ? many(run.artworkWritten, "Cover") : nil
        let lyrics = run.lyricsWritten > 0 ? "Lyrics for \(many(run.lyricsWritten, "Song"))" : nil
        let what = [covers, lyrics].compactMap(\.self)
        if what.isEmpty { return run.replacing == true ? "No Files Were Replaced" : "No New Covers or Lyrics" }
        return "\(verb) \(what.joined(separator: " and "))"
    }

    private static func notFound(_ missed: CareGaps) -> String {
        let covers = "covers were found for \(many(missed.covers, "album"))"
        if missed.lyrics == 0 { return "No \(covers)." }
        if missed.covers == 0 { return "No lyrics were found for \(many(missed.lyrics, "song"))." }
        return "No \(covers) and no lyrics for \(many(missed.lyrics, "song"))."
    }
}

/// "1 file", "2 files".
func many(_ count: Int, _ word: String, _ words: String? = nil) -> String { "\(count.formatted()) \(count == 1 ? word : words ?? word + "s")" }

/// What to say of the server's answer to an upgrade, and how the song is marked from then on.
func upgradeText(_ outcome: String) -> (status: String, text: String) {
    switch outcome {
    case "enqueued": ("queued", "The FLAC upgrade is queued.")
    case "already_scheduled": ("queued", "An upgrade is already queued for this song.")
    case "already_lossless": ("lossless", "This song is already lossless.")
    case "skipped_unmatched": ("needs_match", "Fix this song’s match first, so that the right version is found.")
    case "skipped_not_kept": ("discovery", "Keep this song in your library before upgrading it.")
    default: ("unavailable", "This song can’t be upgraded right now.")
    }
}

func upgradeLabel(_ status: String) -> String {
    switch status {
    case "queued", "pending", "scheduled": "Queued"
    case "in_progress", "running", "searching", "downloading", "importing": "Upgrading"
    case "completed", "done", "upgraded": "Upgraded"
    case "failed", "error": "Retry needed"
    case "skipped", "cancelled": "Skipped"
    case "lossless", "skipped_already_lossless": "Lossless"
    case "needs_match": "Needs match"
    case "discovery": "Discovery"
    default: "Unavailable"
    }
}
