import CoreImage.CIFilterBuiltins
import Foundation
import Observation
import SoulbeetCore

/// Codes that sign the account in on another device. Only one is open at a time, and none once the page is closed.
@MainActor
@Observable
final class DeviceLink {
    struct Code: Equatable {
        let id: String
        /// What the QR code holds.
        let uri: String
        let typed: String
        let server: String
        /// Over the internet without encryption.
        let isOpenHTTP: Bool
    }

    enum Failure: Equatable {
        case tooMany, choosePassword
        case other(String)
    }

    enum Phase: Equatable {
        case creating
        case live(Code)
        /// With the name of the device, if the server knows it.
        case linked(String?)
        case expired, cancelled
        case failed(Failure)
    }

    private(set) var phase = Phase.creating
    /// Until the code ends, or until the next one may be made.
    private(set) var secondsLeft = 0
    /// How long a code works.
    private(set) var lasts = 90
    /// The server has not said for a while how the code is.
    private(set) var isUnchecked = false
    private(set) var isAsking = false

    @ObservationIgnored private let reader: ServerReader
    @ObservationIgnored private let writer: ServerWriter
    @ObservationIgnored private let now: () -> ContinuousClock.Instant
    @ObservationIgnored private let tick: Duration
    @ObservationIgnored private var isOpen = false
    /// Grows with every code. What belongs to an older one is of no interest.
    @ObservationIgnored private var turn = 0
    /// A code whose end the server has not told yet.
    @ObservationIgnored private var openID: String?
    @ObservationIgnored private var end: ContinuousClock.Instant
    @ObservationIgnored private var heard: ContinuousClock.Instant
    @ObservationIgnored private var misses = 0
    @ObservationIgnored private var tapped: ContinuousClock.Instant?

    /// The clock also runs while the iPhone sleeps, and nobody can set it.
    init(
        reader: ServerReader, writer: ServerWriter, now: @escaping () -> ContinuousClock.Instant = { .now }, tick: Duration = .milliseconds(250)
    ) {
        self.reader = reader
        self.writer = writer
        self.now = now
        self.tick = tick
        end = now()
        heard = now()
    }

    var code: Code? { if case .live(let code) = phase { code } else { nil } }

    func open() {
        guard !isOpen else { return }
        isOpen = true
        start()
    }

    func close() {
        isOpen = false
        leave()
        phase = .creating
    }

    /// Makes another code.
    func again() {
        let time = now()
        if let tapped, time - tapped < .milliseconds(500) { return }
        tapped = time
        start()
    }

    func checkAgain() {
        if openID != nil, !isAsking { ask() }
    }

    private func start() {
        leave()
        phase = .creating
        let mine = turn
        // Goes on when the page closes, because only its answer tells which code to end.
        Task { await make(mine) }
    }

    private func leave() {
        turn += 1
        if let openID { revoke(openID) }
        openID = nil
        (misses, isUnchecked, isAsking, secondsLeft) = (0, false, false, 0)
    }

    private func revoke(_ id: String) {
        Task { _ = try? await writer.post(Nothing.self, "api/auth/pairing/revoke", ["pairing_id": id]) }
    }

    // MARK: Making a code

    private struct Made: Decodable {
        let pairingId, serverUrl, qrUri, manualCode: String
        let ttlSecs: Int
        let isCleartextPublicHttp: Bool
    }

    private func make(_ mine: Int) async {
        guard turn == mine else { return }
        let sent = now()
        do {
            let made = try await writer.post(Made.self, "api/auth/pairing/create", [String: String]())
            guard turn == mine else { return revoke(made.pairingId) }
            openID = made.pairingId
            lasts = made.ttlSecs
            endAfter(made.ttlSecs, since: sent)
            heard = now()
            phase = .live(
                Code(id: made.pairingId, uri: made.qrUri, typed: made.manualCode, server: made.serverUrl, isOpenHTTP: made.isCleartextPublicHttp))
        } catch {
            guard turn == mine else { return }
            end = now()
            switch error {
            case SignInError.wait(let seconds):
                // Without a number, it is the time in which the server counts codes.
                end += .seconds(seconds ?? 60)
                phase = .failed(.tooMany)
            case let refusal as ServerRefusal where refusal.status == 403: phase = .failed(.choosePassword)
            case FfiError.Offline: phase = .failed(.other(SettingsWord.accountOffline.text))
            default: phase = .failed(.other(plainText(error)))
            }
        }
        countDown()
        while turn == mine, openID != nil || secondsLeft > 0 {
            try? await Task.sleep(for: tick)
            guard turn == mine else { return }
            countDown()
            if openID != nil, !isAsking, now() - heard >= .seconds(2) { ask() }
        }
    }

    /// The server counts whole seconds, so a code can end almost one sooner.
    private func endAfter(_ seconds: Int, since start: ContinuousClock.Instant) { end = start + .seconds(max(seconds - 1, 0)) }

    private func countDown() {
        let left = max(0, Int(((end - now()) / .seconds(1)).rounded(.up)))
        if secondsLeft != left { secondsLeft = left }
        guard left == 0, code != nil else { return }
        finish(.expired)
        if !isAsking { ask() }
    }

    // MARK: What became of it

    private struct Status: Decodable {
        enum State: String, Decodable { case pending, redeemed, expired, revoked }
        let state: State
        let redeemedDeviceName: String?
        let expiresInSecs: Int?
    }

    private func ask() {
        guard let id = openID else { return }
        let (mine, sent) = (turn, now())
        isAsking = true
        Task {
            let answer: Result<Status, any Error>
            do {
                answer = .success(try await reader.read(Status.self, "api/auth/pairing/status", ["id": id], patience: 5))
            } catch {
                answer = .failure(error)
            }
            guard turn == mine else { return }
            heard = now()
            isAsking = false
            take(answer, sent: sent)
        }
    }

    private func take(_ answer: Result<Status, any Error>, sent: ContinuousClock.Instant) {
        let hasExpired = phase == .expired
        switch answer {
        case .success(let status):
            (misses, isUnchecked) = (0, false)
            switch status.state {
            case .redeemed: settle(.linked(status.redeemedDeviceName))
            case .expired: settle(.expired)
            case .revoked: settle(hasExpired ? .expired : .cancelled)
            case .pending:
                // Nobody sees it any more.
                if hasExpired { return leaveExpired() }
                if let seconds = status.expiresInSecs, sent + .seconds(max(seconds - 1, 0)) < end { endAfter(seconds, since: sent) }
            }
        case .failure(SignInError.notOffered), .failure(SignInError.server(409)): settle(hasExpired ? .expired : .cancelled)
        case .failure(SignInError.sessionEnded): settle(.failed(.other(plainText(SignInError.sessionEnded))))
        case .failure:
            misses += 1
            // One lost answer or two are not worth a word.
            guard misses > 2 else { return }
            if hasExpired { leaveExpired() } else { isUnchecked = true }
        }
    }

    private func leaveExpired() {
        if let openID { revoke(openID) }
        openID = nil
    }

    private func settle(_ phase: Phase) {
        openID = nil
        finish(phase)
    }

    private func finish(_ phase: Phase) {
        self.phase = phase
        (misses, isUnchecked) = (0, false)
        end = now()
        secondsLeft = 0
    }
}

/// An address that leads other devices to themselves.
func isOnlyOnTheServer(_ address: String) -> Bool {
    guard let host = URL(string: address)?.host()?.lowercased() else { return false }
    return host == "localhost" || host.hasSuffix(".localhost") || host.hasPrefix("127.") || host.trimmingCharacters(in: ["[", "]"]) == "::1"
}

/// A QR code with one pixel for each of its squares.
func qrSquares(_ text: String) -> CGImage? {
    let filter = CIFilter.qrCodeGenerator()
    filter.message = Data(text.utf8)
    filter.correctionLevel = "M"
    return filter.outputImage.flatMap { CIContext().createCGImage($0, from: $0.extent) }
}
