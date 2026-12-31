import Foundation
import SoulbeetCore

/// What went wrong, without the core's own text: it can hold a stream address with credentials.
func plainText(_ error: any Error) -> String {
    switch error {
    case let error as SignInError: plainText(error)
    case let error as FfiError: plainText(error)
    case let error as ServerRefusal: plainText(error)
    case LrclibError.busy(let seconds?): "LRCLIB is busy. Try again in \(duration(seconds))."
    case LrclibError.busy: "LRCLIB is busy. Wait a while, then try again."
    case is LrclibError: "LRCLIB could not be reached. Try again later."
    case let error as URLError:
        SignInWord.unreachable.text(["code": "\(error.errorCode)"])
    default:
        SignInWord.unknown.text(["code": "\((error as NSError).code)", "source": (error as NSError).domain])
    }
}

private func plainText(_ error: SignInError) -> String {
    switch error {
    case .badAddress: SignInWord.badAddress.text
    case .wrongPassword: SignInWord.wrongPassword.text
    case .mustChangePassword: SignInWord.defaultPassword.text
    case .noMusicServer: SignInWord.noMusicServer.text
    case .notSoulbeet: SignInWord.notSoulbeet.text
    case .notOffered: SignInWord.notOffered.text
    case .sessionEnded: SignInWord.sessionEnded.text
    case .codeNotAccepted: SignInWord.codeNotAccepted.text
    case .browser("denied"): SignInWord.browserRefused.text
    case .browser("not_registered"): SignInWord.browserNotLinked.text
    case .browser("disabled"): SignInWord.noBrowserSignIn.text
    case .browser("password_change_required"): plainText(.mustChangePassword)
    case .browser: SignInWord.browserStopped.text
    case .otherServer(let name): SignInWord.otherServer.text(["server": name])
    case .wait(nil): SignInWord.waitAWhile.text
    case .wait(let seconds?):
        // The same steps as `duration`.
        seconds < 100 ? SignInWord.waitSeconds.text(count: max(seconds, 1)) : SignInWord.waitMinutes.text(count: (seconds + 59) / 60)
    case .server(let status): SignInWord.server.text(["code": "\(status)"])
    }
}

private func duration(_ seconds: Int) -> String {
    if seconds <= 1 { return "1 second" }
    return seconds < 100 ? "\(seconds) seconds" : "\((seconds + 59) / 60) minutes"
}

private func plainText(_ reason: FfiTransferRefusal) -> String {
    switch reason {
    case .movedOn: "This download may already be finished, or handled on another device."
    case .changed: "This download changed in the meantime. Choose again."
    case .filesGone: "The downloaded files are gone or have changed. Download the music again."
    case .matchUnusable: "That release does not fit. Choose another match."
    case .linkUnusable: "That link does not fit. A track needs a MusicBrainz recording, an album a release."
    case .inputUnusable: "Check what you entered and try again."
    case .sourceGone: "This source is no longer available. Search again."
    case .other: "It did not work. Try again."
    }
}

private func plainText(_ error: FfiError) -> String {
    switch error {
    case .Http: SignInWord.connection.text
    case .WebSocket: "The live connection failed."
    case .Offline: "This needs a connection, or the song is not downloaded."
    case .ServerHttp(let status, _): SignInWord.server.text(["code": "\(status)"])
    case .Subsonic(let code, _): SignInWord.navidrome.text(["code": "\(code)"])
    case .Database, .Migration: SignInWord.database.text
    case .Io: SignInWord.file.text
    case .AudioStorageFull: "There is not enough space for downloads."
    case .TransferRefused(let reason, _): plainText(reason)
    default: "Soulbeet's core reported \(Mirror(reflecting: error).children.first?.label ?? "an error")."
    }
}
