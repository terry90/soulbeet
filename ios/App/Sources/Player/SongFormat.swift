import SoulbeetCore

/// The core calls the original file "losslessFlac", whatever its type. Never ask for Opus: iOS may not play it.
func songFormat(for song: FfiTrack, quality: StreamQuality) -> FfiAudioQualityProfile {
    guard playsDirectly(suffix: song.suffix) else { return mp3Fallback(quality) }
    guard let most = quality.bitRate else { return .losslessFlac }
    let isLarge = song.isLossless || (song.bitRate ?? 0) > Int64(most)
    return isLarge ? mp3Fallback(quality) : .losslessFlac
}

func mp3Fallback(_ quality: StreamQuality) -> FfiAudioQualityProfile {
    .customTranscode(format: "mp3", maxBitRate: quality.bitRate ?? 320)
}
