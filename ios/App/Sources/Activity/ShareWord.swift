import Foundation

/// What a notification about shared music says. The texts are those of the catalogs in `locales`, copied to
/// `<language>.lproj/Notifications.strings` and, where they count something, `Notifications.stringsdict`.
enum ShareWord: String, CaseIterable {
    case someone = "notifications.someone"
    case untitledSong = "notifications.untitled_track"
    case unknownArtist = "notifications.unknown_artist"
    case album = "notifications.album_fallback"
    case sharedAlbum = "notifications.share.album_title"
    case sharedSong = "notifications.share.track_title"
    case sharedSongs = "notifications.share.tracks_title"
    case andMore = "notifications.share.multi_body"

    /// With names in the places of `{name}`.
    func text(_ values: [String: String] = [:], count: Int? = nil, in bundle: Bundle, locale: Locale) -> String {
        var text = bundle.localizedString(forKey: rawValue, value: nil, table: "Notifications")
        if let count { text = String(format: text, locale: locale, count) }
        return values.reduce(text) { $0.replacing("{\($1.key)}", with: $1.value) }
    }
}
