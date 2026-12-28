import Foundation

/// The server passes on what its database holds: with or without a time, fractions and a zone.
func serverDate(_ text: String) -> Date? {
    var text = text.trimmingCharacters(in: .whitespaces).replacing(" ", with: "T").replacing(/\.\d+/, with: "")
    if !text.contains("T") { text += "T00:00:00" }
    if text.wholeMatch(of: /.*(Z|[+-]\d{2}:?\d{2})/) == nil { text += "Z" }
    return ISO8601DateFormatter().date(from: text)
}

/// "3 hours ago", and from a week on the day.
func ageText(_ text: String, now: Date = .now) -> String {
    guard let date = serverDate(text) else { return "" }
    if now.timeIntervalSince(date) < 60 { return "Just now" }
    if now.timeIntervalSince(date) > 7 * 86_400 { return date.formatted(date: .abbreviated, time: .omitted) }
    return date.formatted(.relative(presentation: .named))
}
