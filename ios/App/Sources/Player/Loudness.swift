import Foundation
import SoulbeetCore

/// Keeps songs at a similar loudness, with what their files say about it.
enum Balance: String, CaseIterable {
    case off, song, album
    /// By album while an album plays in its order.
    case automatic

    var name: String {
        switch self {
        case .off: SettingsWord.off.text
        case .song: SettingsWord.bySong.text
        case .album: SettingsWord.byAlbum.text
        case .automatic: SettingsWord.automatic.text
        }
    }

    /// What it does.
    var detail: String {
        switch self {
        case .off: SettingsWord.aboutOff.text
        case .song: SettingsWord.aboutBySong.text
        case .album: SettingsWord.aboutByAlbum.text
        case .automatic: SettingsWord.aboutAutomatic.text
        }
    }
}

/// How loud a song plays, up to 1. The adjustment is in decibels. A player cannot make a song louder than its file, so quiet ones stay as they are.
func volume(of song: FfiTrack, _ balance: Balance, adjustment: Double = 0, isAlbum: Bool) -> Float {
    let (own, whole) = (song.rgTrackGain.flatMap(usable), song.rgAlbumGain.flatMap(usable))
    let gain: Float? =
        switch balance {
        case .off: nil
        case .song: own ?? whole
        case .album: whole ?? own
        case .automatic: isAlbum ? whole ?? own : own ?? whole
        }
    // In decibels.
    return gain.map { min(1, max(0.05, pow(10, ($0 + Float(adjustment)) / 20))) } ?? 1
}

private func usable(_ gain: Float) -> Float? { gain.isFinite ? gain : nil }
