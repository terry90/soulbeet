import SwiftUI

/// Shows a code that signs the account in on another device.
struct LinkDeviceScreen: View {
    let username: String
    @Environment(AppServices.self) private var services

    var body: some View {
        let link = services.deviceLink
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                switch link.phase {
                case .creating, .live: CodeView(link: link, username: username)
                default: Outcome(link: link, username: username)
                }
                let title = if case .linked = link.phase { SettingsWord.linkAnother.text } else { SettingsWord.newCode.text }
                let button = Button { link.again() } label: { Text(title).frame(maxWidth: .infinity) }
                switch link.phase {
                case .creating, .live: button.buttonStyle(OutlinedButton())
                default: button.buttonStyle(FilledButton())
                }
            }
            .padding(16)
        }
        .pageTop(SettingsPage.link.title)
        .onAppear { link.open() }
        .onDisappear {
            link.close()
            UIApplication.shared.isIdleTimerDisabled = false
        }
        // Somebody is typing it on another device.
        .onChange(of: link.code != nil, initial: true) { UIApplication.shared.isIdleTimerDisabled = $1 }
        .onChange(of: link.phase) { if let news { AccessibilityNotification.Announcement(news).post() } }
        .onChange(of: link.secondsLeft) { old, now in
            if old > 30, now <= 30, now > 27, link.code != nil { AccessibilityNotification.Announcement(SettingsWord.expiresSoon.text).post() }
        }
    }

    private var news: String? {
        switch services.deviceLink.phase {
        case .creating: nil
        case .live: SettingsWord.codeReady.text
        case .linked: SettingsWord.linked.text
        case .expired: SettingsWord.codeExpired.text
        case .cancelled: SettingsWord.codeCancelled.text
        case .failed: SettingsWord.noCode.text
        }
    }
}

/// While the code is on its way, its place is already there.
private struct CodeView: View {
    let link: DeviceLink
    let username: String
    @State private var squares: CGImage?

    var body: some View {
        let code = link.code
        Text(withStrong(SettingsWord.linkHowTo.text(["username": username]))).role(.small).foregroundStyle(Palette.textSecondary)
        if let code {
            if code.isOpenHTTP { Warning(text: SettingsWord.openHTTP.text) }
            if isOnlyOnTheServer(code.server) { Warning(text: SettingsWord.onlyOnServer.text) }
        }
        ZStack {
            RoundedRectangle(cornerRadius: 14).fill(squares == nil ? Palette.surface : .white)
            if let squares {
                Image(decorative: squares, scale: 1).resizable().interpolation(.none).scaledToFit().padding(8)
                    .accessibilityElement().accessibilityLabel(SettingsWord.qrCode.text).accessibilityAddTraits(.isImage)
            } else {
                ProgressView().accessibilityLabel(SettingsWord.makingCode.text)
            }
        }
        .frame(width: 208, height: 208)
        .frame(maxWidth: .infinity)
        .onChange(of: code?.uri, initial: true) { squares = $1.flatMap(qrSquares) }
        Countdown(link: link).opacity(code == nil ? 0 : 1).accessibilityHidden(code == nil)
        CodeBox(code: code)
        (Text(SettingsWord.serverLabel.text) + Text(verbatim: " ") + Text(verbatim: code?.server ?? "").foregroundStyle(Palette.textSecondary))
            .role(.small).foregroundStyle(Palette.textMuted).opacity(code == nil ? 0 : 1).accessibilityHidden(code == nil)
    }
}

private struct Warning: View {
    let text: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: "exclamationmark.triangle").accessibilityHidden(true)
            Text(text).frame(maxWidth: .infinity, alignment: .leading)
        }
        .role(.small).foregroundStyle(Palette.gold).padding(12).background(Palette.goldSurface, in: .rect(cornerRadius: Corner.md))
    }
}

private struct Countdown: View {
    let link: DeviceLink

    var body: some View {
        let color = link.secondsLeft > 30 ? Palette.green : Palette.gold
        HStack(spacing: 12) {
            ZStack {
                Circle().stroke(Palette.border, lineWidth: 3)
                Circle().trim(from: 0, to: min(1, CGFloat(link.secondsLeft) / CGFloat(max(link.lasts, 1))))
                    .stroke(color, style: .init(lineWidth: 3, lineCap: .round)).rotationEffect(.degrees(-90))
            }
            // The line is drawn on both sides of the edge.
            .padding(1.5).frame(width: 36, height: 36).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(SettingsWord.timeLeft.text(["time": minutes(link.secondsLeft)])).role(.body, weight: .semibold).monospacedDigit().foregroundStyle(color)
                Text((link.isUnchecked ? SettingsWord.checkFailed : .waitingForDevice).text).role(.small).foregroundStyle(Palette.textSecondary)
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 0)
            if link.isUnchecked {
                Button(SettingsWord.checkAgain.text, systemImage: "arrow.clockwise") { link.checkAgain() }
                    .labelStyle(.iconOnly).buttonStyle(.plain).foregroundStyle(Palette.textSecondary)
                    .frame(width: 44, height: 44).contentShape(.rect).padding(.vertical, -4).disabled(link.isAsking)
            }
        }
    }
}

private struct CodeBox: View {
    let code: DeviceLink.Code?
    @State private var isCopied = false
    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("\(SettingsWord.typeCode.text) \(SettingsWord.codeRules.text)").role(.small).foregroundStyle(Palette.textSecondary)
            HStack(spacing: 8) {
                Text(verbatim: code?.typed ?? "0000-0000").font(.system(.title2, design: .monospaced, weight: .semibold))
                    .lineLimit(1).minimumScaleFactor(0.4).foregroundStyle(Palette.text).textSelection(.enabled).speechSpellsOutCharacters()
                    .frame(maxWidth: .infinity, alignment: .leading)
                Button(action: copy) {
                    let label = Label((isCopied ? SettingsWord.copied : .copy).text, systemImage: isCopied ? "checkmark" : "doc.on.doc")
                    // Large text needs the room for the code.
                    Group { if size.isAccessibilitySize { label.labelStyle(.iconOnly) } else { label } }
                        .role(.small, weight: .semibold).lineLimit(1).fixedSize()
                        .frame(minWidth: 44, minHeight: 44).contentShape(.rect)
                }
                .buttonStyle(.plain).foregroundStyle(isCopied ? Palette.green : Palette.textSecondary)
            }
            .opacity(code == nil ? 0 : 1).accessibilityHidden(code == nil)
            .padding(.horizontal, 14).padding(.vertical, 4).card()
        }
        .onChange(of: code) { isCopied = false }
        .task(id: isCopied) {
            guard isCopied, (try? await Task.sleep(for: .seconds(2))) != nil else { return }
            isCopied = false
        }
    }

    private func copy() {
        guard let code else { return }
        UIPasteboard.general.string = code.typed
        isCopied = true
    }
}

/// What became of a code.
private struct Outcome: View {
    let link: DeviceLink
    let username: String

    var body: some View {
        VStack(spacing: 12) {
            Image(systemName: look.icon).font(.system(size: 24, weight: .medium)).foregroundStyle(look.color)
                .frame(width: 56, height: 56).background(look.fill, in: .circle).accessibilityHidden(true)
            Text(look.title).role(.title).foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
            if case .linked(let device) = link.phase {
                Text(device?.unlessBlank.map { SettingsWord.connectedTo.text(["device": $0]) } ?? SettingsWord.connected.text)
                    .role(.body).foregroundStyle(Palette.text)
            }
            Text(withStrong(look.text)).role(.small).foregroundStyle(Palette.textSecondary)
        }
        .multilineTextAlignment(.center).frame(maxWidth: .infinity).padding(.vertical, 32)
    }

    private var look: (icon: String, color: Color, fill: Color, title: String, text: String) {
        let name = ["username": username]
        switch link.phase {
        case .linked: return ("checkmark", Palette.green, Palette.greenSurface, SettingsWord.linked.text, SettingsWord.aboutLinked.text(name))
        case .expired:
            let text = SettingsWord.aboutExpired.text(count: link.lasts).replacing("{username}", with: username)
            return ("clock", Palette.textSecondary, Palette.surfaceHigh, SettingsWord.codeExpired.text, text)
        case .failed(let failure):
            return ("exclamationmark.triangle", Palette.gold, Palette.goldSurface, SettingsWord.noCode.text, explain(failure))
        default: return ("xmark", Palette.textSecondary, Palette.surfaceHigh, SettingsWord.codeCancelled.text, SettingsWord.aboutCancelled.text(name))
        }
    }

    private func explain(_ failure: DeviceLink.Failure) -> String {
        switch failure {
        case .tooMany:
            link.secondsLeft > 0 ? SettingsWord.tooManyWait.text(["time": minutes(link.secondsLeft)]) : SettingsWord.tooMany.text
        case .choosePassword: SettingsWord.choosePassword.text
        case .other(let text): text
        }
    }
}

private func minutes(_ seconds: Int) -> String { Duration.seconds(seconds).formatted(.time(pattern: .minuteSecond)) }

/// The translations mark what stands out with `<strong>`.
private func withStrong(_ text: String) -> AttributedString {
    var result = AttributedString()
    for (index, part) in text.components(separatedBy: "<strong>").enumerated() {
        let pieces = index == 0 ? ["", part] : part.components(separatedBy: "</strong>")
        var strong = AttributedString(pieces[0])
        strong.foregroundColor = Palette.text
        result += strong + AttributedString(pieces.dropFirst().joined())
    }
    return result
}
