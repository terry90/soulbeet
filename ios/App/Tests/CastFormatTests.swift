import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

struct CastFormatTests {
    private let mp3 = FfiAudioQualityProfile.customTranscode(format: "mp3", maxBitRate: 320)

    @Test(arguments: [("mp3", "audio/mpeg"), ("FLAC", "audio/flac"), ("wav", "audio/wav"), ("m4a", "audio/mp4"), ("aac", "audio/mp4")])
    func playsAsItIs(suffix: String, type: String) {
        let format = castFormat(for: .fake("a").on(suffix))
        #expect(format.profile == .losslessFlac && format.contentType == type)
    }

    @Test(arguments: ["aiff", "opus", "ogg", "wma", ""])
    func convertsTheRest(suffix: String) {
        let format = castFormat(for: .fake("a").on(suffix))
        #expect(format.profile == mp3 && format.contentType == "audio/mpeg")
    }

    @Test func appleLosslessIsConverted() {
        #expect(castFormat(for: .fake("a").on("m4a", isLossless: true)).profile == mp3)
        #expect(castFormat(for: .fake("a").on("flac", isLossless: true)).profile == .losslessFlac)
    }

    @Test func aConvertedSongIsMP3WhateverItsFile() throws {
        let raw = try #require(URL(string: "https://example.com/rest/stream?id=1&format=raw"))
        let converted = try #require(URL(string: "https://example.com/rest/stream?id=1&format=mp3&maxBitRate=320"))
        #expect(castContentType(.fake("a").on("flac"), stream: raw) == "audio/flac")
        #expect(castContentType(.fake("a").on("flac"), stream: converted) == "audio/mpeg")
    }

    @Test func theCoverComesFromTheSameServer() throws {
        let stream = try #require(URL(string: "https://example.com/m/rest/stream?u=a&t=b&s=c&id=1&format=mp3&maxBitRate=320"))
        let cover = try #require(castCover(from: stream, id: "al-1"))
        #expect(cover.absoluteString == "https://example.com/m/rest/getCoverArt?u=a&t=b&s=c&id=al-1&size=600")
        #expect(castCover(from: stream, id: nil) == nil)
        #expect(castCover(from: try #require(URL(string: "https://example.com/x")), id: "1") == nil)
    }

    @Test func aServerThatKnowsOnlyCookiesCannotBeHeardThere() throws {
        #expect(canLeaveTheIPhone(try #require(URL(string: "https://example.com/rest/stream?u=a&t=b&s=c"))))
        #expect(!canLeaveTheIPhone(try #require(URL(string: "https://example.com/rest/stream?u=a&t=&s="))))
        #expect(!canLeaveTheIPhone(try #require(URL(string: "https://example.com/rest/stream?u=a"))))
    }
}
