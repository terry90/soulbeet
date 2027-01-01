import Foundation

/// What the first page of Settings says, in the language of the iPhone. The texts are those of the catalogs in `locales`,
/// copied to `<language>.lproj/Settings.strings`.
enum SettingsWord: String, CaseIterable {
    case settings = "android_settings_title"
    case done = "android_common_done"
    case search = "android_settings_search"
    case clearSearch = "android_search_clear_cd"
    case nothingFound = "android_settings_no_matches"
    case general = "settings.tab.general"
    case library = "settings.tab.library"
    case discovery = "settings.tab.discovery"
    case account = "settings.tab.account"
    case advanced = "settings.tab.advanced"
    case downloads = "android_settings_downloads"
    case aboutGeneral = "android_settings_general_summary"
    case aboutLibrary = "android_settings_library_summary"
    case aboutDiscovery = "android_settings_discovery_summary"
    case aboutAccount = "android_settings_account_summary"
    case aboutAdvanced = "android_settings_advanced_summary"
    case about = "ios.settings.about"
    case aboutAbout = "ios.settings.about_summary"

    var text: String { Bundle.main.localizedString(forKey: rawValue, value: nil, table: "Settings") }
}
