import SoulbeetCore

/// Sorts the mixes of the server like Soulbeet's Android app. Every playlist with songs is in one place only,
/// except that `topMoments` are the first of the `moments`.
struct MixSections: Equatable {
    var seasonal: FfiPlaylist?
    var moments: [FfiPlaylist] = []
    /// At most three.
    var topMoments: [FfiPlaylist] = []
    var dailyMixes: [FfiPlaylist] = []
    var specialtyMixes: [FfiPlaylist] = []
    var rolling: [FfiPlaylist] = []
    var forgottenGems: FfiPlaylist?
    var freshArrivals: FfiPlaylist?
    var decades: [FfiPlaylist] = []
    /// The playlists of the user, and mixes that belong nowhere else.
    var others: [FfiPlaylist] = []

    init(_ playlists: [FfiPlaylist] = []) {
        for playlist in playlists {
            guard let slug = playlist.slug.map(plainSlug), !slug.isEmpty else { others.append(playlist); continue }
            guard playlist.songCount > 0 else { continue }
            switch kind(playlist) {
            case .specialty: specialtyMixes.append(playlist)
            case .daily: dailyMixes.append(playlist)
            case .seasonal where seasonal == nil: seasonal = playlist
            case .rolling: rolling.append(playlist)
            case .moment where slug == "forgotten_gems" && forgottenGems == nil: forgottenGems = playlist
            case .moment where slug == "fresh_arrivals" && freshArrivals == nil: freshArrivals = playlist
            case .moment where slug.hasPrefix("decade_"):
                // Fewer songs are not worth a card.
                if playlist.songCount >= 10 { decades.append(playlist) } else { others.append(playlist) }
            case .moment: moments.append(playlist)
            case .seasonal: others.append(playlist)
            }
        }
        dailyMixes = dailyMixes.sorted(by: number)
        rolling = rolling.sorted(by: rollingPlace)
        decades = decades.sorted(by: decadeStart)
        topMoments = firstThree(moments)
    }
}

private enum MixKind { case seasonal, moment, rolling, daily, specialty }

private func kind(_ mix: FfiPlaylist) -> MixKind {
    let slug = plainSlug(mix.slug ?? "")
    if slug.hasPrefix("taste_island_specialty") { return .specialty }
    if slug.hasPrefix("taste_island") { return .daily }
    return switch mix.kind.lowercased() {
    case "seasonal": .seasonal
    // The server says rolling, the shared core says discovery.
    case "rolling", "discovery": .rolling
    default: .moment
    }
}

func isSeasonal(_ mix: FfiPlaylist) -> Bool { kind(mix) == .seasonal }

/// The server writes the same mix as `rainy_day`, `rainy-day` or `mix.moment.rainy_day`.
func plainSlug(_ slug: String) -> String {
    var slug = slug.trimmingCharacters(in: .whitespacesAndNewlines).lowercased().replacingOccurrences(of: "-", with: "_")
    if slug.hasPrefix("mix.taste_island.") {
        return String(slug.dropFirst(4)).replacingOccurrences(of: ".", with: "_")
    }
    let parts = slug.split(separator: ".", maxSplits: 2)
    if parts.count == 3, parts[0] == "mix" { slug = String(parts[2]) }
    return slug
}

/// "1990s" for `decade_90s`.
func decadeName(_ slug: String) -> String {
    let name = plainSlug(slug).replacingOccurrences(of: "decade_", with: "")
    return name.count == 3 ? "19" + name : name
}

/// What the user wrote about a playlist. The server marks its mixes there, too. As in Soulbeet's Android app.
func shownComment(_ comment: String?) -> String? {
    guard let text = comment?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else { return nil }
    let mark = /soulbeet:contextual:[a-z0-9_-]+( offline_priority)?|(auto-managed by )?(soulbeet|soulful) discovery \((conservative|balanced|adventurous)\)/
    return text.wholeMatch(of: mark.ignoresCase()) == nil ? text : nil
}

/// A word for the kind of a mix. Nil for a playlist of the user.
func mixTag(_ mix: FfiPlaylist) -> String? {
    guard let slug = mix.slug.map(plainSlug), !slug.isEmpty else { return nil }
    switch kind(mix) {
    case .specialty: return "SPECIALTY"
    case .daily: return "DAILY MIX"
    case .seasonal: return "SEASONAL"
    case .rolling: return "ROLLING"
    case .moment: break
    }
    return switch slug {
    case _ where slug.hasPrefix("decade_"): decadeName(slug).uppercased()
    case "forgotten_gems": "VAULT"
    case "fresh_arrivals": "NEW"
    case "friday_night": "WEEKEND"
    case "sunday_morning": "SUNDAY"
    default: "MOMENT"
    }
}

/// Driving, the weather and the time of day first.
private func firstThree(_ moments: [FfiPlaylist]) -> [FfiPlaylist] {
    guard moments.count > 3 else { return moments }
    func group(_ mix: FfiPlaylist) -> Int {
        switch plainSlug(mix.slug ?? "") {
        case "drive", "drive_mix": 0
        case "rainy_day", "snow_day", "storm_night", "sunny_day": 1
        default: 2
        }
    }
    let first = (0...2).compactMap { place in moments.first { group($0) == place } }
    return Array((first + moments.filter { mix in !first.contains { $0.id == mix.id } }).prefix(3))
}

private func rollingPlace(_ mix: FfiPlaylist) -> Int {
    switch plainSlug(mix.slug ?? "") {
    case "balanced", "weekly_radar": 0
    case "conservative", "comfort": 1
    case "adventurous", "deep_cuts": 2
    default: 3
    }
}

private func number(_ mix: FfiPlaylist) -> Int { Int(plainSlug(mix.slug ?? "").split(separator: "_").last ?? "") ?? .max }
private func decadeStart(_ mix: FfiPlaylist) -> Int { Int(decadeName(mix.slug ?? "").dropLast()) ?? .max }

extension Array {
    /// Those with the same place keep their order.
    fileprivate func sorted(by place: (Element) -> Int) -> [Element] {
        enumerated().sorted { (place($0.element), $0.offset) < (place($1.element), $1.offset) }.map(\.element)
    }
}
