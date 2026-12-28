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
        "The server could not be reached (error \(error.errorCode)). Check the address and the connection."
    default:
        "Something went wrong (error \((error as NSError).code), \((error as NSError).domain))."
    }
}

private func plainText(_ error: SignInError) -> String {
    switch error {
    case .badAddress: "This is not a usable server address."
    case .wrongPassword: "The username or password is wrong."
    case .mustChangePassword: "Change the default password on the Soulbeet website first."
    case .noMusicServer: "This account has no Navidrome linked. Link it on the Soulbeet website first."
    case .notSoulbeet: "The address answered, but not like a Soulbeet server."
    case .notOffered: "Your server does not offer this yet."
    case .sessionEnded: "Your session has ended. Sign in again."
    case .codeNotAccepted: "This code has expired or was already used. Get a new one on the Soulbeet website."
    case .browser("denied"): "The sign-in was refused or cancelled in the browser."
    case .browser("not_registered"):
        "This browser sign-in is not linked to a Soulbeet account. Sign in on the website with your password and link it in Settings."
    case .browser("disabled"): "This server has no browser sign-in."
    case .browser("password_change_required"): plainText(.mustChangePassword)
    case .browser: "The browser sign-in did not finish. Try again."
    case .otherServer(let name):
        "This address leads to \(name), so nothing was sent there. If you trust it, enter that address instead."
    case .wait(nil): "Too many attempts. Wait a while, then try again."
    case .wait(let seconds?): "Too many attempts. Try again in \(duration(seconds))."
    case .server(let status): "The server answered with error \(status)."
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
    case .Http: "The connection to the server failed."
    case .WebSocket: "The live connection failed."
    case .Offline: "This needs a connection, or the song is not downloaded."
    case .ServerHttp(let status, _): "The server answered with error \(status)."
    case .Subsonic(let code, _): "Navidrome answered with error \(code)."
    case .Database, .Migration: "The database on the phone could not be used."
    case .Io: "A file on the phone could not be read or written."
    case .AudioStorageFull: "There is not enough space for downloads."
    case .TransferRefused(let reason, _): plainText(reason)
    default: "Soulbeet's core reported \(Mirror(reflecting: error).children.first?.label ?? "an error")."
    }
}
