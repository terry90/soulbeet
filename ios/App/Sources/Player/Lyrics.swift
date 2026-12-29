import Foundation

struct LyricsAnswer: Decodable, Sendable {
    struct Line: Decodable, Sendable {
        let startMs: Double?
        let text: String
    }

    let synced: Bool
    let offsetMs: Double?
    let lines: [Line]
}

/// The words of a song, with the same rules as Soulbeet's Android app.
struct Lyrics: Equatable, Sendable {
    struct Line: Equatable, Sendable {
        /// In seconds of the song.
        let start: Double?
        /// Empty where nobody sings.
        let text: String
    }

    let lines: [Line]
    var isTimed: Bool { lines.contains { $0.start != nil } }

    /// Nil when there are none.
    init?(_ answers: [LyricsAnswer]) {
        let filled = answers.filter { !$0.lines.isEmpty }
        guard let answer = filled.first(where: \.synced) ?? filled.first else { return nil }
        let offset = answer.offsetMs ?? 0
        let lines = answer.lines.compactMap { line -> Line? in
            let text = line.text.trimmingCharacters(in: .whitespacesAndNewlines)
            // The server adds the offset to the place of the music.
            if let start = line.startMs { return Line(start: (start - offset) / 1000, text: text) }
            return text.isEmpty ? nil : Line(start: nil, text: text)
        }
        let hasTimes = lines.contains { $0.start != nil }
        let read = !hasTimes && lines.contains { $0.text.contains(Self.time) } ? Self.lines(in: lines.map(\.text), offset: offset) : lines
        guard read.contains(where: { !$0.text.isEmpty }) else { return nil }
        self.lines = hasTimes ? read.sorted { $0.start ?? 0 < $1.start ?? 0 } : read
    }

    /// The text of a file with lyrics, with or without times inside.
    init?(text: String) {
        let lines = text.split(whereSeparator: \.isNewline)
        self.init([LyricsAnswer(synced: false, offsetMs: nil, lines: lines.map { .init(startMs: nil, text: String($0)) })])
    }

    private static var time: Regex<(Substring, Substring, Substring, Substring?)> { /\[(\d{1,3}):(\d{2})(?:[.:](\d{1,3}))?\]/ }
    private static var note: Regex<Substring> { /\[[a-zA-Z]{2,6}:.*\]/ }

    /// Lyrics can come with their times inside the text: "[00:10.50]Hello".
    private static func lines(in texts: [String], offset: Double) -> [Line] {
        var timed: [Line] = []
        var plain: [Line] = []
        for text in texts {
            let times = text.matches(of: time)
            if times.isEmpty {
                if text.wholeMatch(of: note) == nil { plain.append(Line(start: nil, text: text)) }
                continue
            }
            let words = text.replacing(time, with: "").trimmingCharacters(in: .whitespaces)
            guard !words.isEmpty else { continue }
            for time in times {
                let minutes = Double(time.output.1) ?? 0
                let seconds = Double(time.output.2) ?? 0
                let fraction = time.output.3.flatMap { Double("0.\($0)") } ?? 0
                timed.append(Line(start: minutes * 60 + seconds + fraction - offset / 1000, text: words))
            }
        }
        return timed.isEmpty ? plain : timed.sorted { $0.start ?? 0 < $1.start ?? 0 }
    }

    /// The line that is sung now. Nil before the first one.
    func current(at seconds: Double) -> Int? {
        lines.lastIndex { $0.start.map { $0 <= seconds } ?? false }
    }
}
