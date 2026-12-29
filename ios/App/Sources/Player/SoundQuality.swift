import Foundation
import SoulbeetCore

/// How a file that loses nothing was made.
struct SoundDetails: Equatable, Sendable {
    let bits: Int
    /// In Hertz.
    let rate: Int
}

/// What plays, in a few letters.
struct SoundQuality: Equatable {
    let type: String
    /// Says something only about a file that lost something.
    let kbps: Int?
    let isLossless: Bool
    var details: SoundDetails?

    init?(type: String?, kbps: Int64?, isLossless: Bool) {
        // "raw" is a file of an unknown type.
        guard let type = type?.unlessBlank?.uppercased(), type != "RAW" else { return nil }
        self.type = type
        self.kbps = isLossless ? nil : kbps.flatMap { $0 > 0 ? Int($0) : nil }
        self.isLossless = isLossless
    }

    /// Another device does not say what it plays, only which song.
    init?(typeOf song: FfiTrack) { self.init(type: song.suffix, kbps: nil, isLossless: true) }

    /// The song as it comes from this address or file.
    init?(of song: FfiTrack, from source: FfiPlaybackSource) {
        let (type, kbps) =
            switch source {
            case .localFile(_, let type, let kbps), .streamUrl(_, let type, let kbps, _): (type, kbps)
            }
        let isOriginal = type.lowercased() == song.suffix?.lowercased()
        self.init(type: type, kbps: kbps.map(Int64.init) ?? (isOriginal ? song.bitRate : nil), isLossless: isOriginal && song.isLossless)
    }

    /// The song as it was asked for.
    init?(of song: FfiTrack, as profile: FfiAudioQualityProfile) {
        if case .customTranscode(let type, let kbps) = profile {
            self.init(type: type, kbps: Int64(kbps), isLossless: false)
        } else {
            self.init(type: song.suffix, kbps: song.bitRate, isLossless: song.isLossless)
        }
    }

    private var known: (bits: Int, kilohertz: String)? {
        guard isLossless, let details, details.bits > 0, details.rate > 0 else { return nil }
        let (whole, rest) = (details.rate / 1000, (details.rate % 1000 + 50) / 100)
        return (details.bits, rest == 0 ? "\(whole)" : "\(whole).\(rest)")
    }

    var text: String {
        if let known { return "\(type) \(known.bits)/\(known.kilohertz)" }
        return kbps.map { "\(type) \($0)" } ?? type
    }

    var spoken: String {
        if let known { return "\(type), \(known.bits) bit, \(known.kilohertz) kilohertz" }
        return kbps.map { "\(type), \($0) kilobits per second" } ?? type
    }
}
