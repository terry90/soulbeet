import SoulbeetCore
import SwiftUI

/// Where the music plays, and every other place to listen. Over the player.
struct DevicesScreen: View {
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @Environment(\.accessibilityReduceMotion) private var reducesMotion
    /// Devices that leave stay until the page closes, so that no row moves under a finger.
    @State private var seen: [FfiConnectDevice] = []
    @State private var isRenaming = false
    @State private var newName = ""

    var body: some View {
        let place = services.place
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    card(place)
                    SpeakerRows()
                    DevicesHeading(services.shown.queue.current == nil ? "Control another device" : "Move the music to")
                        .padding(.bottom, 8)
                    VStack(spacing: 0) {
                        ownRow
                        ForEach(seen, id: \.deviceId) { device in
                            Rectangle().fill(Palette.border).frame(height: 1).padding(.leading, 72)
                            row(device)
                        }
                    }
                    .card()
                    if phase == .active, services.connection.isOnline, services.devices.reach == .connected,
                        case .signedIn(let account) = services.session.state
                    {
                        MemberControls { nobody }.id(account)
                    } else {
                        nobody
                    }
                }
                .padding(16)
                .animation(reducesMotion ? nil : .snappy(duration: 0.25), value: services.mover.question)
            }
            .pageTop("Devices", .sheet) { Button("Close", systemImage: "xmark") { dismiss() } }
        }
        .overlay(alignment: .bottom) { NoticeView(isInPlayer: true) }
        .onChange(of: services.devices.devices, initial: true) { meet() }
        .onChange(of: place.line) { AccessibilityNotification.Announcement("\(place.line). \(place.detail)").post() }
        .onAppear { services.cast.finder.start() }
        .onDisappear {
            services.mover.closeQuestion()
            services.cast.finder.stop()
        }
        .question("Rename This iPhone", isPresented: $isRenaming) {
            TextField("Name", text: $newName)
        } actions: {
            Button("Cancel", role: .cancel) {}
            Button("Save") { rename() }
        } message: {
            Text("Your other devices show this name.")
        }
    }

    private func meet() {
        let now = services.devices.devices
        seen = seen.map { old in now.first { $0.deviceId == old.deviceId } ?? old }
        seen += now.filter { new in !seen.contains { $0.deviceId == new.deviceId } }
    }

    private func rename() {
        do {
            try services.devices.rename(newName)
            services.player.tell("This iPhone is now called \(services.devices.ownName).")
        } catch {
            services.player.tell("A device needs a name.")
        }
    }

    // MARK: Where it plays

    private func card(_ place: MusicPlace) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if let song = services.shown.currentSong {
                HStack(spacing: 12) {
                    CoverView(id: song.coverArtId, side: 56)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(song.title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
                        Text(song.artistName).role(.small).foregroundStyle(Palette.textSecondary)
                    }
                    .lineLimit(1)
                }
                .padding(16)
                .accessibilityElement(children: .combine)
                Rectangle().fill(Palette.border).frame(height: 1)
            }
            HStack(spacing: 12) {
                DeviceTile(icon: icon(place), color: place.tone == .playing ? Palette.green : place.tone == .warning ? Palette.gold : Palette.textSecondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text(place.line).role(.body, weight: .semibold)
                        .foregroundStyle(place.tone == .playing ? Palette.green : Palette.text)
                    Text(place.detail).role(.small).foregroundStyle(Palette.textSecondary)
                }
                .fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 0)
                if place.isMoving { ProgressView() }
            }
            .padding(16)
            .accessibilityElement(children: .combine)
            if let open = services.mover.open, !open.isMoving {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 12) { decisions(open) }
                    VStack(spacing: 12) { decisions(open) }
                }
                .padding([.horizontal, .bottom], 16)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .card()
    }

    private func icon(_ place: MusicPlace) -> String {
        if place.tone == .warning { return "exclamationmark.triangle" }
        if place.isSpeaker { return "hifispeaker" }
        return deviceIcon(place.device.flatMap { id in seen.first { $0.deviceId == id }?.platform ?? .web })
    }

    @ViewBuilder private func decisions(_ open: FfiDeviceMove) -> some View {
        let stay = open.from.map { "Play on \(shortName($0.name))" } ?? "Play Here"
        Button { services.mover.stay() } label: { Label(stay, systemImage: "play.fill").frame(maxWidth: .infinity) }
            .buttonStyle(FilledButton(plays: true))
        Button { services.mover.moveAgain() } label: { Text("Try Again").frame(maxWidth: .infinity) }.buttonStyle(QuietButton())
    }

    // MARK: Rows

    /// Where the music goes right now.
    private var target: String? {
        guard let open = services.mover.open, open.isMoving else { return nil }
        return open.to?.deviceId ?? services.devices.ownID
    }

    private var ownRow: some View {
        let id = services.devices.ownID
        let isControlling = services.remote.device != nil
        let isHere = !isControlling && services.cast.speaker == nil
        var own = services.devices.ownMusic()
        own.movedAway = isMovedAway(own: own, listed: services.devices.ownListed)
        let line = !isControlling ? services.devices.ownName : deviceLine(musicThere(held: own, movingSong: nil), song: nil)
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                rowButton(id: id, name: "This iPhone", line: line, icon: "iphone", isChosen: isHere) {
                    // Without control, the other music comes with the menu of its device.
                    if isControlling { services.mover.move(to: id) } else if !isHere { services.cast.moveBack() }
                }
                menu("This iPhone") {
                    Button("Rename This iPhone", systemImage: "pencil") {
                        newName = services.devices.ownName
                        isRenaming = true
                    }
                    if let device = services.remote.device { stopControlling(device.name) }
                }
            }
            if let question = services.mover.question, question.device.deviceId == id { choices(question, isHere: true) }
        }
    }

    private func row(_ device: FfiConnectDevice) -> some View {
        let id = device.deviceId
        let name = services.devices.name(of: id)
        let isConnected = services.devices.reach == .connected
        let isThere = services.devices.devices.contains { $0.deviceId == id }
        let isControlled = services.remote.device?.deviceId == id
        let line =
            isConnected && !isThere
            ? "No longer online" : deviceLine(musicThere(held: device.snapshot, movingSong: nil), song: nil)
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                rowButton(id: id, name: name, line: line, icon: deviceIcon(device.platform), isChosen: isControlled) {
                    if !isControlled { services.mover.move(to: id) }
                }
                menu(name) {
                    if isControlled {
                        stopControlling(name)
                    } else {
                        Button("Control Without Moving Music", systemImage: "slider.horizontal.3") {
                            services.mover.forget()
                            services.remote.control(id)
                        }
                        if services.playingElsewhere?.deviceId == id {
                            Button("Move Its Music Here", systemImage: "iphone.and.arrow.forward.inward") {
                                services.mover.move(to: services.devices.ownID)
                            }
                        }
                    }
                }
            }
            if let question = services.mover.question, question.device.deviceId == id { choices(question, isHere: false) }
        }
        .opacity(isThere ? 1 : 0.4)
        .disabled(!isThere)
    }

    private func rowButton(
        id: String, name: String, line: String, icon: String, isChosen: Bool, _ action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                DeviceTile(icon: icon, color: isChosen ? Palette.green : Palette.textSecondary)
                DeviceText(name: name, line: line)
                if target == id {
                    ProgressView()
                } else if isChosen {
                    Image(systemName: "checkmark").font(.system(size: 16, weight: .semibold)).foregroundStyle(Palette.green)
                        .accessibilityHidden(true)
                }
            }
            .padding(.leading, 16).padding(.vertical, 10)
            .frame(minHeight: 64)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(target != nil)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }

    private func menu(_ name: String, @ViewBuilder _ actions: () -> some View) -> some View {
        ActionMenu(entries: actions) {
            Image(systemName: "ellipsis").font(.system(size: 17)).foregroundStyle(Palette.textSecondary)
                .frame(width: 52, height: 48).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(target != nil)
        .accessibilityLabel("More for \(name)")
    }

    private func stopControlling(_ name: String) -> some View {
        Button("Stop Controlling \(shortName(name))", systemImage: "xmark.circle") { services.remote.stopControlling() }
    }

    // MARK: The question

    /// Both have music. Nothing is replaced before the listener says which one should play.
    private func choices(_ question: MusicMover.Question, isHere: Bool) -> some View {
        let shown = services.shown
        let other = isHere ? services.playingElsewhere : nil
        let from = services.remote.device ?? other.map { FfiMoveEnd(deviceId: $0.deviceId, name: services.devices.name(of: $0.deviceId)) }
        let title = other?.snapshot?.title ?? shown.currentSong?.title
        let cover = other?.snapshot?.coverArtId ?? shown.currentSong?.coverArtId
        let texts = answerTexts(
            to: question.device, isHere: isHere, gives: question.held.title, from: isHere || services.remote.device != nil ? from : nil,
            isPlaying: other != nil || shown.isActive)
        return VStack(alignment: .leading, spacing: 8) {
            Text(isHere ? "What should play here?" : "What should play there?").role(.body, weight: .semibold)
                .foregroundStyle(Palette.text).accessibilityAddTraits(.isHeader)
            choice(title ?? "This music", cover: cover, text: texts[0]) {
                services.mover.move(to: question.device.deviceId, replacing: question.givesWay)
            }
            choice(question.held.title ?? "Its own queue", cover: question.held.coverArtId, text: texts[1]) {
                services.mover.closeQuestion()
                if isHere { services.remote.stopControlling() } else { services.remote.control(question.device.deviceId) }
            }
            Button { services.mover.closeQuestion() } label: { Text("Cancel").frame(maxWidth: .infinity) }
                .buttonStyle(QuietButton())
        }
        .padding([.horizontal, .bottom], 16).padding(.top, 4)
    }

    private func choice(_ title: String, cover: String?, text: String, _ action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                CoverView(id: cover, side: 44)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).role(.body, weight: .semibold).foregroundStyle(Palette.text).lineLimit(2)
                    Text(text).role(.small).foregroundStyle(Palette.textSecondary)
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(12)
            .card(Palette.surfaceHigh)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
    }

    // MARK: Nobody else

    @ViewBuilder private var nobody: some View {
        switch services.devices.reach {
        case .offlineOnly: note("Offline Only Is On", "Go online to see your devices.")
        case .failed(let text): note("Devices can’t be reached", text, canRetry: true)
        case .connecting:
            if services.connection.isOnline {
                HStack(spacing: 12) {
                    ProgressView()
                    Text("Looking for devices…").role(.body).foregroundStyle(Palette.textSecondary)
                }
                .padding(16)
            } else {
                note("Devices can’t be reached", "There is no internet connection.", canRetry: true)
            }
        case .connected:
            if services.devices.devices.isEmpty {
                note(
                    "No other device is online",
                    "Open Soulbeet on a phone, computer or TV with the same account. It shows up here.")
            }
        }
    }

    private func note(_ title: String, _ text: String, canRetry: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
            Text(text).role(.small).foregroundStyle(Palette.textSecondary)
            if canRetry { Button("Try Again") { services.devices.retry() }.buttonStyle(FilledButton()).padding(.top, 8) }
        }
        .padding(16)
    }
}

/// Beside a `FilledButton`.
private struct QuietButton: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .role(.body, weight: .semibold)
            .foregroundStyle(Palette.text)
            .multilineTextAlignment(.center)
            .padding(.horizontal, 20).padding(.vertical, 12)
            .frame(minHeight: 48)
            .background(Palette.surfaceHighest, in: .capsule)
            .opacity(configuration.isPressed ? 0.8 : 1)
            .contentShape(.rect)
    }
}
