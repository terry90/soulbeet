import SoulbeetCore

// The words of Soulbeet for choosing the source of a download.

private func text(_ count: UInt32, _ one: String, _ several: String) -> String { count == 1 ? one : several }

/// Files that somebody shares by themselves come without the name of an album.
func cardTitle(_ card: FfiPickCard) -> String {
    card.title.unlessBlank ?? (card.songs.count == 1 ? card.songs[0].title.unlessBlank : nil) ?? trackCount(card.tracks)
}

func trackCount(_ tracks: UInt32) -> String { text(tracks, "1 track", "\(tracks) tracks") }

func sortName(_ sort: FfiPickSort) -> String {
    switch sort {
    case .bestMatch: "Recommended"
    case .fastest: "Fastest"
    case .mostTracks: "Most Tracks"
    case .freeSlot: "Free Slot"
    case .lossless: "Lossless"
    }
}

/// How many sources there are, and which service did not answer.
func sourcesLine(_ view: FfiPickView) -> String {
    let sources = text(view.sources, "1 source", "\(view.sources) sources")
    switch view.unavailable.count {
    case 0: return sources
    case 1: return sources + " · \(view.unavailable[0].name) is unavailable"
    default: return sources + " · \(view.unavailable.count) services are unavailable"
    }
}

/// The songs another source is looked for.
func forSongs(_ missing: FfiPickMissing) -> String {
    "For " + (missing.title ?? text(missing.songs, "1 song", "\(missing.songs) songs"))
}

func nothingFoundWords(_ view: FfiPickView) -> (title: String, text: String?) {
    guard let missing = view.otherSource else { return ("No results found", leftOutText(view)) }
    let others = missing.othersQueued
    return (
        missing.songs == 1 ? "No other source has this song" : "No other source has these songs",
        others == 0 ? nil : text(others, "The other song is queued.", "The other \(others) songs are queued.")
    )
}

/// For a page where nobody could say whether there are sources.
func noAnswerWords(_ view: FfiPickView, _ why: FfiPickNoAnswer) -> (title: String, text: String) {
    let title = switch why {
    case .noneOn: "No source is switched on"
    case .noneFits: "No source can do this search"
    case .timedOut: "Sources took too long"
    case .failed: "Couldn’t reach the sources"
    }
    return (title, leftOutText(view) ?? "Try again, or come back later.")
}

func leftOutText(_ view: FfiPickView) -> String? {
    switch view.leftOut {
    case .lossy: "Your download quality choice on the Soulbeet website hides sources that only offer standard quality."
    case .noDirectSearch: "No enabled download source supports direct search."
    case .noneOn: "An admin can switch one on in the server’s settings."
    case nil: nil
    }
}

/// What a source has: the songs, when some are missing, the quality, the size, the speed and how soon it begins.
func sourceFacts(_ card: FfiPickCard) -> [String] {
    var facts: [String] = []
    if let expected = card.expected, card.tracks < expected { facts.append("\(card.tracks)/\(trackCount(expected))") }
    if let quality = card.quality.unlessBlank { facts.append(quality) }
    if card.bytes > 0 { facts.append(sizeText(card.bytes)) }
    if let speed = card.speed, speed > 0 { facts.append(sizeText(speed) + "/s") }
    if card.freeSlot == true {
        facts.append("Free slot")
    } else if let queue = card.queue, queue > 0 {
        facts.append("Queue: \(queue)")
    }
    return facts
}

/// What became of a song. Nil while it can be ticked.
func songAnswer(_ state: FfiPickSongState) -> String? {
    switch state {
    case .open, .ticked: nil
    case .sending: "Starting…"
    case .queued: "Queued"
    case .alreadyDownloading: "Already downloading"
    case .notConfirmed: "Couldn’t confirm"
    case .notShared: "Not shared"
    case .busy: "Busy"
    case .notSent: "Not sent"
    }
}

func resultHeading(_ result: FfiPickResult) -> String {
    let songs = result.songs
    let queued = result.queued == 0 ? "" : "\(result.queued) queued, "
    return switch result.heading {
    case .nothingQueued: "Nothing was queued"
    case .needsSource: queued + text(songs, "1 needs a source", "\(songs) need a source")
    case .notSent: queued + "\(songs) not sent"
    case .notConfirmed: queued + "\(songs) not confirmed"
    }
}

func resultReasons(_ result: FfiPickResult, withWait: Bool = true) -> String {
    result.reasons.flatMap { reason in
        [reasonText(reason), withWait ? reason.wait.map(waitText) : nil].compactMap { $0 }
    }.joined(separator: " ")
}

private func reasonText(_ reason: FfiPickReason) -> String {
    let (title, songs) = (reason.title, reason.songs)
    /// Its words end with a dot already.
    func other(_ message: String) -> String { (title ?? text(songs, "1 song", "\(songs) songs")) + ": " + message }
    switch reason.why {
    case .notShared:
        return title.map { "\($0) is no longer shared." }
            ?? text(songs, "1 song is no longer shared.", "These \(songs) songs are no longer shared.")
    case .busy:
        return title.map { "The source of \($0) is busy." }
            ?? text(songs, "The source of 1 song is busy.", "The source of these \(songs) songs is busy.")
    case .mayBeOnItsWay:
        if songs > 1, title == nil {
            return "These \(songs) songs may be on their way. Check Transfers before you send them again."
        }
        return (title ?? "1 song") + " may be on its way. Check Transfers before you send it again."
    case .neverArrived:
        if songs > 1, title == nil { return "These \(songs) songs did not reach the server. You can send them again." }
        return (title ?? "1 song") + " did not reach the server. You can send it again."
    case .otherListener: return text(ofCode: "already_in_flight_other_user") ?? ""
    case .problem(let problem): return other(problemText(problem))
    case .code(let code): return other(text(ofCode: code) ?? text(ofCode: "enqueue_failed") ?? "")
    }
}

private func waitText(_ seconds: UInt32) -> String {
    if seconds <= 90 { return "Try again in " + text(seconds, "1 second.", "\(seconds) seconds.") }
    return "Try again in \((seconds + 59) / 60) minutes."
}

/// For a message, once everything is on its way.
func queuedText(_ done: FfiPickQueued) -> String {
    let running = done.alreadyRunning == 0
        ? nil : text(done.alreadyRunning, "Track is already downloading.", "\(done.alreadyRunning) tracks are already downloading.")
    guard done.queued > 0 else { return running ?? "" }
    let what = if done.queued > 1, let album = done.album { "“\(album)” (\(trackCount(done.queued)))" } else { trackCount(done.queued) }
    let detail = running ?? (done.services.count > 1 ? "Sources: \(done.services.joined(separator: ", "))." : nil)
    return ["Queued \(what) for download.", detail].compactMap { $0 }.joined(separator: " ")
}
