import SoulbeetCore
import SwiftUI

func memberText(_ key: String) -> String {
    AppLanguage.shared.bundle.localizedString(forKey: key, value: nil, table: "MemberRemote")
}

/// A shared player is never selected in the list of the listener's own devices.
struct MemberControls<Empty: View>: View {
    @ViewBuilder let empty: () -> Empty
    @Environment(AppServices.self) private var services
    @State private var member = MemberRemote()
    @State private var managing = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            if member.unavailable {
                VStack(alignment: .leading, spacing: 4) {
                    Text(memberText(member.access == nil ? "member.access_error" : "member.unavailable"))
                        .role(.small).foregroundStyle(Palette.gold)
                    Button(memberText("player.devices_try_again")) { member.retry() }.frame(minHeight: 44)
                }
                .padding(16)
            } else if member.players.isEmpty {
                empty()
            } else {
                DevicesHeading(memberText("member.shared")).padding(.bottom, 8)
                VStack(spacing: 8) {
                    ForEach(member.players, id: \.grantId) { player in
                        shared(player)
                    }
                }
            }
            if let access = member.access {
                DisclosureGroup(isExpanded: $managing) {
                    MemberAccessEditor(member: member, grants: access.grants)
                } label: {
                    Label(memberText("member.share"), systemImage: "person.badge.plus")
                        .role(.body, weight: .semibold).frame(minHeight: 48)
                }
                .padding(.horizontal, 16).card().padding(.top, 16)
            }
        }
        .task { await member.observe { services.devices.memberCore } }
        .onDisappear { member.close() }
    }

    private func shared(_ player: FfiMemberPlayer) -> some View {
        let open = member.selected == player.grantId
        return VStack(spacing: 12) {
            Button { member.select(player) } label: {
                HStack(spacing: 12) {
                    DeviceTile(icon: "hifispeaker.2", color: open ? Palette.green : Palette.textSecondary)
                    DeviceText(name: player.deviceName, line: player.owner)
                    Image(systemName: open ? "chevron.up" : "chevron.down")
                        .font(.system(size: 16)).foregroundStyle(Palette.textSecondary)
                }
                .frame(minHeight: 48).contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(open ? .isSelected : [])
            .accessibilityHint(memberText("member.remote"))
            if open {
                MemberPlayerControls(player: player) { member.control(player, $0) }
                    .id(player.session)
                    .disabled(member.busy)
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 12).card()
    }
}

struct MemberAccessEditor: View {
    let member: MemberRemote
    let grants: [FfiMemberGrant]
    @Environment(AppServices.self) private var services
    @State private var deviceID = ""
    @State private var username = ""
    @State private var adding = false

    private var choices: [(value: String, name: String)] {
        let devices = services.devices
        let thisPhone = memberText("player.devices_this_phone")
        return [(devices.ownID, "\(thisPhone) · \(devices.ownName)")]
            + devices.devices.map { ($0.deviceId, devices.name(of: $0.deviceId)) }
    }

    var body: some View {
        let options = choices
        let name = username.trimmingCharacters(in: .whitespacesAndNewlines)
        let chosen = options.contains { $0.value == deviceID }
        VStack(alignment: .leading, spacing: 12) {
            ChoiceRow(title: memberText("member.device"), selection: $deviceID, options: options)
                .frame(minHeight: 48)
            if services.devices.devices.contains(where: { $0.deviceId == deviceID && $0.platform == .web }) {
                Text(memberText("member.web")).role(.small).foregroundStyle(Palette.gold)
            }
            TextField(memberText("member.username"), text: $username)
                .textInputAutocapitalization(.never).autocorrectionDisabled().submitLabel(.done)
                .padding(.horizontal, 12).frame(minHeight: 48).card(Palette.surfaceHigh, corner: Corner.sm)
                .accessibilityLabel(memberText("member.username"))
            Text(memberText("member.help")).role(.small).foregroundStyle(Palette.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            Button {
                let target = deviceID
                adding = true
                Task {
                    if await member.grant(deviceID: target, username: name) { username = "" }
                }
            } label: {
                Text(memberText("member.allow")).frame(maxWidth: .infinity)
            }
            .buttonStyle(FilledButton())
            .disabled(!chosen || name.isEmpty)
            if member.failed {
                Text(memberText(adding ? "member.failed" : "member.access_error"))
                    .role(.small).foregroundStyle(Palette.gold)
            }
            if !grants.isEmpty {
                Text(memberText("member.manage")).role(.small, weight: .semibold).foregroundStyle(Palette.textSecondary)
                    .accessibilityAddTraits(.isHeader)
                ForEach(grants, id: \.grantId) { grant in
                    let device = options.first { $0.value == grant.deviceId }?.name ?? grant.deviceName
                    VStack(alignment: .leading, spacing: 0) {
                        DeviceText(name: grant.username, line: device)
                        Button {
                            adding = false
                            member.revoke(grant)
                        } label: {
                            Label(memberText("member.remove"), systemImage: "person.badge.minus")
                                .role(.small, weight: .semibold).foregroundStyle(Palette.red)
                                .frame(minHeight: 48).contentShape(.rect)
                        }
                        .buttonStyle(.plain)
                        .accessibilityValue("\(grant.username) · \(device)")
                    }
                }
            }
        }
        .padding(.bottom, 16)
        .disabled(member.busy)
        .onChange(of: chosen) { if !chosen { deviceID = "" } }
    }
}

struct MemberPlayerControls: View {
    let player: FfiMemberPlayer
    let send: (FfiMemberAction) -> Void

    var body: some View {
        VStack(spacing: 8) {
            DeviceText(name: player.title, line: player.artist)
                .accessibilityElement(children: .combine)
            if player.durationMs > 0 {
                MemberSlider(level: Double(player.positionMs) / Double(player.durationMs), duration: player.durationMs) { value in
                    send(.seek(positionMs: memberSeek(value, duration: player.durationMs)))
                }
            }
            HStack(spacing: 24) {
                skip(previous: true)
                Button { send(player.playing ? .pause : .play) } label: {
                    PlayDisc(size: .member, sign: player.playing ? .pause : .play)
                        // Every press switches it off for a moment. It must not blink then.
                        .environment(\.isEnabled, true)
                }
                .accessibilityLabel(memberText(player.playing ? "player.pause" : "player.play"))
                skip(previous: false)
            }
            .buttonStyle(.plain)
            if player.playing, let volume = player.volume, volume.isFinite {
                HStack(spacing: 12) {
                    Image(systemName: "speaker.fill").accessibilityHidden(true)
                    MemberSlider(level: Double(volume), duration: nil) { send(.volume(volume: Float($0))) }
                    Image(systemName: "speaker.wave.3.fill").accessibilityHidden(true)
                }
                .font(.system(size: 16)).foregroundStyle(Palette.textSecondary)
            }
        }
    }

    private func skip(previous: Bool) -> some View {
        Button { send(previous ? .previous : .next) } label: {
            Image(systemName: previous ? "backward.fill" : "forward.fill")
                .font(.system(size: 24)).frame(width: 48, height: 48).contentShape(.rect)
        }
        .disabled(!player.playing)
        .accessibilityLabel(memberText(previous ? "player.previous" : "player.next"))
    }
}

func memberSeek(_ fraction: Double, duration: UInt64) -> UInt64 {
    guard fraction.isFinite, fraction > 0 else { return 0 }
    guard fraction < 1 else { return duration }
    return UInt64((Double(duration) * fraction).rounded(.down))
}

/// Commit only on release. Changing the player's session discards the gesture.
private struct MemberSlider: View {
    let level: Double
    let duration: UInt64?
    let commit: (Double) -> Void
    @GestureState private var dragged: Double?

    var body: some View {
        let value = dragged ?? min(max(level, 0), 1)
        VStack(spacing: 0) {
            GeometryReader { space in
                let width = max(space.size.width - 20, 1)
                ZStack(alignment: .leading) {
                    Capsule().fill(Palette.surfaceHighest).frame(height: 4)
                    Capsule().fill(Palette.green).frame(width: value * width + 10, height: 4)
                    Circle().fill(Palette.green).frame(width: 20, height: 20).offset(x: value * width)
                }
                .frame(maxHeight: .infinity)
                .contentShape(.rect)
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .updating($dragged) { touch, level, _ in
                            level = scrubTarget(at: touch.location.x - 10, width: width, length: 1)
                        }
                        .onEnded { commit(scrubTarget(at: $0.location.x - 10, width: width, length: 1)) })
            }
            .frame(height: 44)
            if let duration {
                HStack {
                    Text(playingTime(Int64(memberSeek(value, duration: duration) / 1000)))
                    Spacer()
                    Text(playingTime(Int64(duration / 1000)))
                }
                .role(.mono).foregroundStyle(Palette.textSecondary)
            }
        }
        .accessibilityElement()
        .accessibilityLabel(memberText(duration == nil ? "player.volume_aria" : "player.seek_aria"))
        .accessibilityValue(
            duration.map { spokenTime(Int64(memberSeek(value, duration: $0) / 1000)) }
                ?? value.formatted(.percent.precision(.fractionLength(0))))
        .accessibilityAdjustableAction { direction in
            let step = duration.map { 10_000 / Double($0) } ?? 0.05
            switch direction {
            case .increment: commit(min(1, value + step))
            case .decrement: commit(max(0, value - step))
            @unknown default: break
            }
        }
    }
}
