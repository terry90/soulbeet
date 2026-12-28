import SoulbeetCore
import Testing

@testable import Soulbeet

private let mp3High = FfiAudioQualityProfile.customTranscode(format: "mp3", maxBitRate: 320)
private let mp3Low = FfiAudioQualityProfile.customTranscode(format: "mp3", maxBitRate: 192)

struct SongFormatTests {
    @Test(arguments: [
        (FfiTrack.fake("flac", suffix: "flac", bitRate: 900, isLossless: true), FfiAudioQualityProfile.losslessFlac, mp3Low),
        (.fake("320", bitRate: 320), .losslessFlac, mp3Low),
        (.fake("192", bitRate: 192), .losslessFlac, .losslessFlac),
        (.fake("aac", suffix: "m4a", bitRate: nil), .losslessFlac, .losslessFlac),
        (.fake("alac", suffix: "m4a", bitRate: nil, isLossless: true), .losslessFlac, mp3Low),
        (.fake("wav", suffix: "WAV", bitRate: 1411), .losslessFlac, mp3Low),
        (.fake("opus", suffix: "opus", bitRate: 128), mp3High, mp3Low),
        (.fake("ogg", suffix: "ogg", bitRate: 500), mp3High, mp3Low),
        (.fake("unknown", suffix: nil, bitRate: nil), mp3High, mp3Low),
    ])
    func choosesAFormat(song: FfiTrack, original: FfiAudioQualityProfile, medium: FfiAudioQualityProfile) {
        #expect(songFormat(for: song, quality: .original) == original)
        #expect(songFormat(for: song, quality: .medium) == medium)
    }

    @Test func fallsBackToMP3() {
        #expect(mp3Fallback(.medium) == mp3Low)
        #expect(mp3Fallback(.original) == mp3High)
    }

    @Test(arguments: [(StreamQuality.original, nil), (.high, 320), (.medium, 192), (.low, 128)] as [(StreamQuality, UInt32?)])
    func followsTheSetting(quality: StreamQuality, rate: UInt32?) {
        func format(_ song: FfiTrack) -> FfiAudioQualityProfile { songFormat(for: song, quality: quality) }
        let expected = rate.map { FfiAudioQualityProfile.customTranscode(format: "mp3", maxBitRate: $0) }
        #expect(format(.fake("flac", suffix: "flac", bitRate: 900, isLossless: true)) == expected ?? .losslessFlac)
        #expect(format(.fake("opus", suffix: "opus", bitRate: 128)) == expected ?? mp3High)
        #expect(format(.fake("small", bitRate: 128)) == .losslessFlac)
    }
}
