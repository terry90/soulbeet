import SwiftUI

/// What the server chooses its mixes for. Nothing is sent before Save.
struct TasteSettingsPage: View {
    @Environment(AppServices.self) private var services
    @Environment(\.dismiss) private var dismiss
    @Environment(\.scenePhase) private var phase
    @State private var choices: TasteChoices?

    var body: some View {
        let taste = services.taste
        CardList {
            if let known = taste.known {
                if !known.origins.isEmpty || !known.inferredLocalTags.isEmpty {
                    Section { Origins(taste: known) } header: { ScopeHeading(SettingsWord.musicOrigins.text) }
                }
                let chosen = choices ?? known.choices
                let binding = Binding { choices ?? known.choices } set: { choices = $0 }
                Section {
                    NavigationLink {
                        CountryList(chosen: binding.country)
                    } label: {
                        LabeledContent(
                            SettingsWord.homeCountry.text, value: chosen.country.isEmpty ? SettingsWord.countryNotSet.text : countryName(chosen.country))
                    }
                    CityField(city: binding.city, isUnknown: taste.cityIsUnknown)
                    LiveWeather()
                    BalanceSlider(balance: binding.balance)
                }
                Section {
                    VStack(alignment: .leading, spacing: 12) {
                        if taste.note != nil { TasteNote().padding(.horizontal, 20) }
                        Button { Task { if await taste.save(chosen) { dismiss() } } } label: {
                            HStack(spacing: 8) {
                                if taste.isSaving { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                                Text(SettingsWord.save.text)
                            }
                            .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(FilledButton())
                        .disabled(!taste.canSave(chosen))
                    }
                    .listRowInsets(EdgeInsets()).listRowBackground(Color.clear)
                }
            } else {
                Section { TasteNote().listRowBackground(Color.clear) }
                // It belongs to this iPhone, so it works without the account.
                Section { LiveWeather() }
            }
        }
        .pageTop(SettingsPage.taste.title)
        .onChange(of: taste.known) { old, now in
            if let old, let now { choices = choices?.joining(now.choices, since: old.choices) }
        }
        .task(id: services.connection.isOnline) { await taste.load() }
        // Also on the way back from the settings of iOS.
        .task(id: phase) { services.weather.checkPermission() }
    }
}

private struct TasteNote: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let taste = services.taste
        VStack(alignment: .leading, spacing: 12) {
            if let note = taste.note { SettingNote(text: note.word.text, isProblem: note.isProblem, hasSign: note.isProblem) }
            if taste.canRetry { RetryButton { await taste.load() } }
        }
    }
}

/// Where the music comes from that the account plays.
private struct Origins: View {
    let taste: TasteProfile
    private static let colors = [Palette.greenSolid, Palette.pink, Palette.gold, Palette.textMuted]

    var body: some View {
        let origins = Array(zip(taste.origins, Self.colors))
        VStack(alignment: .leading, spacing: 12) {
            if !origins.isEmpty {
                GeometryReader { space in
                    let width = space.size.width - CGFloat(origins.count - 1) * 2
                    let all = CGFloat(origins.reduce(0) { $0 + $1.0.percent })
                    HStack(spacing: 2) {
                        ForEach(origins, id: \.0.code) { origin, color in color.frame(width: width * CGFloat(origin.percent) / all) }
                    }
                }
                .frame(height: 8).clipShape(.capsule).accessibilityHidden(true)
                WrappingRow(spacing: 14, lineSpacing: 6) {
                    ForEach(origins, id: \.0.code) { origin, color in
                        HStack(spacing: 6) {
                            Circle().fill(color).frame(width: 8, height: 8).accessibilityHidden(true)
                            Text("\(countryName(origin.code)) \(origin.percent)%").role(.small).foregroundStyle(Palette.textSecondary)
                        }
                    }
                }
            }
            if !taste.preferredLanguages.isEmpty || !taste.inferredLocalTags.isEmpty {
                WrappingRow(spacing: 6, lineSpacing: 6) {
                    ForEach(taste.preferredLanguages.prefix(3), id: \.self) { chip(languageName($0), isLanguage: true) }
                    ForEach(taste.inferredLocalTags.prefix(5), id: \.self) { chip($0, isLanguage: false) }
                }
            }
        }
        .padding(.vertical, 4)
    }

    private func chip(_ text: String, isLanguage: Bool) -> some View {
        Text(text).role(.small).foregroundStyle(isLanguage ? Palette.green : Palette.textSecondary)
            .padding(.horizontal, 10).padding(.vertical, 4)
            .background {
                let shape = RoundedRectangle(cornerRadius: 14)
                if isLanguage { shape.fill(Palette.greenSurface) } else { shape.strokeBorder(Palette.border) }
            }
    }

    private func languageName(_ code: String) -> String {
        AppLanguage.shared.locale.localizedString(forLanguageCode: code)?.capitalized(with: AppLanguage.shared.locale) ?? code.uppercased()
    }
}

private struct CityField: View {
    @Binding var city: String
    let isUnknown: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            let title = SettingsWord.weatherCity.text
            Text(title).role(.small).foregroundStyle(Palette.textSecondary).accessibilityHidden(true)
            TextField(
                title, text: Binding { city } set: { city = String($0.prefix(TasteChoices.longestCity)) },
                prompt: Text(SettingsWord.cityExample.text).foregroundStyle(Palette.textMuted)
            )
            .role(.body).foregroundStyle(Palette.text).autocorrectionDisabled().textContentType(.addressCity).submitLabel(.done)
            if isUnknown { SettingNote(text: SettingsWord.cityNotFound.text, isProblem: true, hasSign: true) }
        }
    }
}

/// Works at once, because iOS may have to ask.
private struct LiveWeather: View {
    @Environment(AppServices.self) private var services

    var body: some View {
        let weather = services.weather
        Switch(
            SettingsWord.liveLocation.text,
            detail: (weather.needsPermission ? SettingsWord.locationDenied : weather.isMissing ? .locationMissing : .aboutLiveLocation).text,
            isOn: Binding { weather.isOn } set: { on in Task { await weather.turn(on: on) } })
        if weather.needsPermission { PhoneSettingsButton() }
    }
}

/// In steps of one percent.
private struct BalanceSlider: View {
    @Binding var balance: Double

    var body: some View {
        let share = Int((balance * 100).rounded())
        let value = SettingsWord.localShare.text(["local": "\(share)", "intl": "\(100 - share)"])
        VStack(alignment: .leading, spacing: 4) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) {
                    Text(SettingsWord.localBalance.text)
                    Spacer(minLength: 0)
                    Text(value).role(.small).monospacedDigit().foregroundStyle(Palette.textSecondary)
                }
                VStack(alignment: .leading, spacing: 4) {
                    Text(SettingsWord.localBalance.text)
                    Text(value).role(.small).monospacedDigit().foregroundStyle(Palette.textSecondary)
                }
            }
            LevelSlider(value: Binding { balance } set: { place in choose(Int((place * 100).rounded())) })
        }
        // The slider itself would read out one side only.
        .accessibilityElement()
        .accessibilityLabel(SettingsWord.localBalance.text)
        .accessibilityValue(value)
        .accessibilityAdjustableAction { choose(share + ($0 == .increment ? 5 : -5)) }
    }

    private func choose(_ share: Int) {
        let new = Double(min(max(share, 0), 100)) / 100
        if new != balance { balance = new }
    }
}

struct CountryList: View {
    @Binding var chosen: String
    @State private var words = ""
    @FocusState private var isTyping: Bool
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let all = [(code: "", name: SettingsWord.countryNotSet.text)] + countries()
        let found = words.unlessBlank.map { words in all.filter { $0.name.localizedStandardContains(words) } } ?? all
        CardList {
            ForEach(found, id: \.code) { country in
                Button {
                    chosen = country.code
                    dismiss()
                } label: {
                    HStack(spacing: 8) {
                        Text(country.name).foregroundStyle(Palette.text).frame(maxWidth: .infinity, alignment: .leading)
                        if country.code == chosen { Image(systemName: "checkmark").foregroundStyle(Palette.green).accessibilityHidden(true) }
                    }
                    .contentShape(.rect)
                }
                .accessibilityAddTraits(country.code == chosen ? .isSelected : [])
            }
        }
        .contentMargins(.top, 2, for: .scrollContent)
        .scrollDismissesKeyboard(.immediately)
        .pinnedAtTop {
            let search = SettingsWord.searchList.text
            SearchField(title: search, prompt: search, clear: SettingsWord.clearSearch.text, words: $words, isTyping: $isTyping)
        }
        .pageTop(SettingsWord.homeCountry.text)
    }
}
