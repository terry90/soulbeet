import SwiftUI

/// The speakers around, on the Devices page.
struct SpeakerRows: View {
    @Environment(AppServices.self) private var services
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            DevicesHeading("Speakers")
            VStack(spacing: 0) {
                applesList
                if !services.connection.settings.isOfflineOnly {
                    ForEach(speakers) { speaker in
                        Rectangle().fill(Palette.border).frame(height: 1).padding(.leading, 72)
                        row(speaker)
                    }
                }
            }
            .card()
            if services.remote.device != nil, !speakers.isEmpty {
                note("Bring the music to this iPhone first to play it on a Google Cast speaker.")
            } else if services.cast.finder.isDenied, !services.connection.settings.isOfflineOnly {
                note("Soulbeet may not look for speakers. Allow Local Network in the iPhone’s Settings.")
                Button("Open Settings") {
                    if let url = URL(string: UIApplication.openSettingsURLString) { openURL(url) }
                }
                .buttonStyle(FilledButton()).padding(.horizontal, 16).padding(.top, 4)
            }
        }
    }

    /// The one in use stays, also when the network does not list it for a moment.
    private var speakers: [CastSpeaker] {
        let found = services.cast.finder.speakers
        guard let mine = services.cast.speaker, !found.contains(where: { $0.id == mine.id }) else { return found }
        return CastSpeaker.sorted(found + [mine])
    }

    private func note(_ text: String) -> some View {
        Text(text).role(.small).foregroundStyle(Palette.textSecondary).padding(.horizontal, 16)
    }

    private func row(_ speaker: CastSpeaker) -> some View {
        let cast = services.cast
        let isChosen = cast.speaker?.id == speaker.id
        let isAsked = if case .connecting(let asked) = cast.state { asked.id == speaker.id } else { false }
        let isAsking = if case .connecting = cast.state { true } else { false }
        return VStack(spacing: 0) {
            Button { cast.move(to: speaker) } label: {
                HStack(spacing: 12) {
                    DeviceTile(icon: "hifispeaker", color: isChosen ? Palette.green : Palette.textSecondary)
                    DeviceText(name: speaker.name, line: speaker.model.isEmpty ? "Google Cast" : speaker.model)
                    if isAsked {
                        ProgressView()
                    } else if isChosen {
                        Image(systemName: "checkmark").font(.system(size: 16, weight: .semibold)).foregroundStyle(Palette.green)
                            .accessibilityHidden(true)
                    }
                }
                .padding(.horizontal, 16).padding(.vertical, 10)
                .frame(minHeight: 64)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .disabled(isAsking)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(isChosen ? .isSelected : [])
            if isChosen, let volume = cast.volume { slider(volume, speaker) }
        }
        .opacity(services.remote.device == nil ? 1 : 0.4)
        .disabled(services.remote.device != nil)
    }

    private func slider(_ volume: Double, _ speaker: CastSpeaker) -> some View {
        HStack(spacing: 12) {
            Image(systemName: "speaker.fill").frame(width: 44)
            LevelSlider(value: Binding { volume } set: { services.cast.setVolume($0) })
            Image(systemName: "speaker.wave.3.fill")
        }
        .font(.system(size: 14)).foregroundStyle(Palette.textSecondary)
        .padding(.horizontal, 16).padding(.bottom, 10)
        .frame(minHeight: 44)
        // The slider itself would read out every digit.
        .accessibilityElement()
        .accessibilityLabel("Volume of \(speaker.name)")
        .accessibilityValue(volume.formatted(.percent.precision(.fractionLength(0))))
        .accessibilityAdjustableAction { direction in
            let step = direction == .increment ? 0.05 : -0.05
            services.cast.setVolume(min(max(volume + step, 0), 1))
        }
    }

    private var applesList: some View {
        let speaker = services.route.speaker
        let line = speaker?.name ?? "Choose a speaker"
        return HStack(spacing: 12) {
            DeviceTile(icon: "airplayaudio", color: speaker == nil ? Palette.textSecondary : Palette.green)
            DeviceText(name: "AirPlay & Bluetooth", line: line)
            Image(systemName: "chevron.up.chevron.down").font(.system(size: 14)).foregroundStyle(Palette.textSecondary)
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
        .frame(minHeight: 64)
        .accessibilityHidden(true)
        .overlay { RoutePicker(label: "AirPlay & Bluetooth", value: line) }
    }
}

struct DevicesHeading: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Text(text).role(.small, weight: .semibold).foregroundStyle(Palette.textSecondary)
            .padding(.horizontal, 16).padding(.top, 24)
            .accessibilityAddTraits(.isHeader)
    }
}

struct DeviceTile: View {
    let icon: String
    let color: Color

    var body: some View {
        Image(systemName: icon).font(.system(size: 19, weight: .medium)).foregroundStyle(color)
            .frame(width: 44, height: 44).background(Palette.surfaceHigh, in: .rect(cornerRadius: Corner.sm))
            .accessibilityHidden(true)
    }
}

struct DeviceText: View {
    let name: String
    let line: String

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(name).role(.body, weight: .semibold).foregroundStyle(Palette.text)
            Text(line).role(.small).foregroundStyle(Palette.textSecondary)
        }
        .lineLimit(2)
        .multilineTextAlignment(.leading)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}
