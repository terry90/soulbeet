import Foundation
import SoulbeetCore
import Testing

@testable import Soulbeet

struct PlainTextTests {
    /// The core's own messages can hold a stream address, which contains credentials.
    @Test func holdsNothingFromTheCore() {
        let secret = "error for url (https://music.example.com/rest/stream?t=secret)"
        for error: FfiError in [
            .Http(detail: secret), .ServerHttp(status: 500, body: secret), .Io(detail: secret),
            .Database(detail: secret), .Internal(detail: secret), .Subsonic(code: 40, detail: secret),
        ] {
            let text = plainText(error)
            #expect(!text.isEmpty && !text.contains("secret") && !text.contains("example.com"), "\(text)")
        }
        #expect(plainText(FfiError.ServerHttp(status: 500, body: secret)).contains("500"))
    }

    /// Pages in other languages show these too, so each one has to be in the catalogs.
    @Test func saysItInTheCatalogsWords() {
        for error: FfiError in [.Offline(detail: ""), .Http(detail: ""), .WebSocket(detail: "")] {
            #expect(plainText(error) == "Could not reach the server. Check your connection.")
        }
        #expect(plainText(FfiError.AudioStorageFull) == "Download paused. Remove saved music or raise the storage limit in Settings.")
        #expect(plainText(FfiError.Internal(detail: "")) == "Something went wrong. Try again.")
    }

    @Test func explainsEverySignInError() {
        let errors: [SignInError] = [
            .badAddress, .wrongPassword, .mustChangePassword, .noMusicServer, .notSoulbeet, .sessionEnded,
            .codeNotAccepted, .browser("denied"), .browser("not_registered"), .browser("disabled"),
            .browser("expired"), .otherServer("other.example.com"), .wait(nil), .wait(42), .server(502),
        ]
        let texts = errors.map(plainText)
        #expect(Set(texts).count == errors.count)
        #expect(texts.allSatisfy { $0.hasSuffix(".") })
        #expect(plainText(SignInError.otherServer("other.example.com")).contains("other.example.com"))
        #expect(plainText(SignInError.browser("password_change_required")) == plainText(SignInError.mustChangePassword))
    }

    /// The server's code arrives through the browser, so it is not shown.
    @Test func hidesUnknownBrowserCodes() {
        #expect(plainText(SignInError.browser("<b>odd</b>")) == plainText(SignInError.browser("expired")))
    }

    @Test(arguments: [(1, "1 second."), (42, "42 seconds."), (100, "2 minutes."), (3600, "60 minutes.")])
    func saysHowLongToWait(seconds: Int, ending: String) {
        #expect(plainText(SignInError.wait(seconds)).hasSuffix(ending))
    }

    @Test func saysWhenTheServerCannotBeReached() {
        #expect(
            plainText(URLError(.cannotConnectToHost))
                == "The server could not be reached (error -1004). Check the address and the connection.")
    }
}
