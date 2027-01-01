import SwiftUI

struct AdvancedSettings: View {
    @Environment(AppServices.self) private var services
    @State var changedOnly = false

    var body: some View {
        @Bindable var settings = services.connection.settings
        let pages = services.advancedPages(changedOnly: changedOnly)
        let showsFollow = !changedOnly || settings.followsDevices
        CardList {
            Section {
                Switch(SettingsWord.changedOnly.text, isOn: $changedOnly)
            }
            if !pages.isEmpty {
                Section {
                    ForEach(pages, id: \.self) { page in
                        NavigationLink(value: page) { SettingsRow(page: page, detail: services.choice(on: page)) }
                    }
                }
            }
            if showsFollow {
                Section {
                    Switch(SettingsWord.followDevices.text, detail: SettingsWord.aboutFollowDevices.text, isOn: $settings.followsDevices)
                }
            }
            if pages.isEmpty, !showsFollow {
                Text(SettingsWord.noChanges.text).role(.body).foregroundStyle(Palette.textSecondary)
                    .listRowBackground(Color.clear)
            }
        }
        .pageTop(SettingsPage.advanced.title)
        .task(id: services.connection.isOnline) { await services.discoveryPlays.load() }
        .task(id: services.connection.isOnline) { await services.endlessSettings.load() }
    }
}

extension AppServices {
    /// The pages that Advanced leads to.
    func advancedPages(changedOnly: Bool) -> [SettingsPage] {
        [.history, .volume, .queue].filter { page in
            switch page {
            case .history where changedOnly: discoveryPlays.isOn == true && !discoveryPlays.canRetry
            case .history: choice(on: page) != SettingsWord.updateServer.text
            case .volume: !changedOnly || !connection.settings.hasUsualVolume
            default: !changedOnly || endlessSettings.isKnown && !endlessSettings.hasUsualQueue
            }
        }
    }

    /// What is chosen on a page that Advanced leads to.
    func choice(on page: SettingsPage) -> String {
        switch page {
        case .history: return discoveryPlays.summary(isOnline: connection.isOnline).text
        case .volume: return connection.settings.balance.name
        default:
            let endless = endlessSettings
            guard endless.isKnown else { return (endless.isMissing ? SettingsWord.queueUnavailable : .loadingChoice).text }
            return SettingsWord.queueChoice.text(["batch": "\(endless.now.batchSize)", "remaining": "\(endless.now.triggerRemaining)"])
        }
    }
}
