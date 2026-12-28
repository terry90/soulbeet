import Foundation
import Testing

@testable import Soulbeet

struct CastMessageTests {
    private let ping = CastMessage(.heartbeat, #"{"type":"PING"}"#)

    /// The bytes a real speaker answered.
    @Test func isWrittenAsASpeakerReadsIt() {
        let name = "urn:x-cast:com.google.cast.tp.heartbeat"
        var body = Data([0x08, 0, 0x12, 15]) + Data("sender-soulbeet".utf8)
        body += Data([0x1a, 10]) + Data("receiver-0".utf8)
        body += Data([0x22, UInt8(name.utf8.count)]) + Data(name.utf8)
        body += Data([0x28, 0, 0x32, 15]) + Data(#"{"type":"PING"}"#.utf8)
        #expect(ping.frame == Data([0, 0, 0, UInt8(body.count)]) + body)
    }

    @Test func aLongTextHasALongerLength() throws {
        let text = String(repeating: "ü", count: 150)
        let frame = CastMessage(.media, text).frame
        #expect(frame.range(of: Data([0x32, 0xac, 0x02])) != nil)
        var reader = CastReader()
        #expect(try reader.add(frame).first?.json == text)
    }

    @Test func piecesBecomeMessages() throws {
        var reader = CastReader()
        let frame = ping.frame
        #expect(try reader.add(frame.prefix(3)).isEmpty && reader.add(frame.dropFirst(3).prefix(20)).isEmpty)
        #expect(try reader.add(frame.dropFirst(23)) == [ping])
        #expect(try reader.add(frame + frame + frame.prefix(9)) == [ping, ping])
        #expect(try reader.add(frame.dropFirst(9)) == [ping])
    }

    @Test func unknownFieldsAreSkipped() throws {
        let frame = ping.frame
        let extra = Data([0x40, 0x96, 0x01, 0x4a, 2, 1, 2, 0x55, 1, 2, 3, 4, 0x59, 1, 2, 3, 4, 5, 6, 7, 8])
        var reader = CastReader()
        let length = UInt8(frame.count - 4 + extra.count)
        #expect(try reader.add(Data([0, 0, 0, length]) + frame.dropFirst(4) + extra) == [ping])
    }

    @Test func nonsenseEndsTheLine() {
        var reader = CastReader()
        #expect(throws: CastError.tooLong) { try reader.add(Data([0, 1, 0, 1])) }
        reader = CastReader()
        // Says 100 bytes of text and has two.
        #expect(throws: CastError.unreadable) { try reader.add(Data([0, 0, 0, 4, 0x12, 100, 1, 2])) }
        reader = CastReader()
        #expect(throws: CastError.unreadable) { try reader.add(Data([0, 0, 0, 2, 0x08, 0])) }
    }

    /// It can hold the key of the music server.
    @Test func neverShowsItsText() {
        let message = CastMessage(.media, "secret")
        #expect(!"\(message)".contains("secret") && !String(reflecting: message).contains("secret"))
        #expect(!String(describing: [message]).contains("secret"))
        var dumped = ""
        dump([message], to: &dumped)
        #expect(!dumped.contains("secret"))
    }
}
