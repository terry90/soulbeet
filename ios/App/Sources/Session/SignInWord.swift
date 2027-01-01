import Foundation

/// What the sign-in pages say, in the language of the iPhone. The texts are those of the catalogs in `locales`,
/// copied to `<language>.lproj/SignIn.strings` and, where a number changes them, `SignIn.stringsdict`.
enum SignInWord: String, CaseIterable {
    case welcome = "android_onboarding_welcome"
    case aboutServer = "android_onboarding_subtitle"
    case fromAnotherDevice = "android_onboarding_link_computer"
    case scanCode = "android_onboarding_scan_qr"
    case enterCode = "android_onboarding_enter_code"
    case enterCodeInstead = "android_qr_enter_code_instead"
    case withAddress = "android_onboarding_sign_in_address"
    case serverAddress = "android_onboarding_server_address"
    case pairingCode = "android_qr_code_label"
    case linkDevice = "android_qr_link_device"
    case goOn = "android_tv_continue"
    case goOnWith = "android_onboarding_continue_sso"
    case cancel = "android_common_cancel"
    case withPassword = "android_onboarding_signin_password"
    case username = "android_onboarding_username"
    case password = "android_onboarding_password"
    case showPassword = "android_onboarding_show_pw_cd"
    case hidePassword = "android_onboarding_hide_pw_cd"
    case signIn = "android_onboarding_sign_in"
    case signOut = "settings.session.sign_out_btn"
    case replace = "care.replace"
    case notACode = "auth.code_unreadable"
    case waitAWhile = "auth.wait_a_while"
    case browserRefused = "auth.sso_denied"
    case browserStopped = "auth.browser_stopped"
    case whereTheCodeIs = "ios.sign_in.where_code"
    case linkThisIPhone = "ios.sign_in.link_title"
    case noCamera = "ios.scan.no_camera"
    case cameraRefused = "ios.scan.refused"
    case cameraMissing = "ios.scan.missing"
    case pointTheCamera = "ios.scan.point"
    case openSettings = "ios.scan.open_settings"
    case halfCode = "ios.sign_in.half_code"
    case exposedTitle = "ios.sign_in.exposed_title"
    case exposedPassword = "ios.sign_in.exposed_password"
    case exposedOther = "ios.sign_in.exposed_other"
    case signInAnyway = "ios.sign_in.anyway"
    case scanTitle = "ios.sign_in.scan_title"
    case scanMessage = "ios.sign_in.scan_message"
    case scanExposed = "ios.sign_in.scan_exposed"
    case replaceTitle = "ios.sign_in.replace_title"
    case replaceMessage = "ios.sign_in.replace_message"
    case signOutTitle = "ios.sign_out.title"
    case lossLibrary = "ios.loss.library"
    case lossChanges = "ios.loss.changes"
    case lossDownloads = "ios.loss.downloads"
    case waitSeconds = "ios.sign_in.wait_seconds"
    case waitMinutes = "ios.sign_in.wait_minutes"
    case noServer = "ios.error.no_server"
    case noAnswer = "ios.error.no_answer"
    case noHttps = "ios.error.no_https"
    case certificate = "ios.error.certificate"
    case notConnected = "ios.error.not_connected"
    case unreachable = "ios.error.unreachable"
    case unknown = "ios.error.unknown"
    case badAddress = "ios.error.bad_address"
    case wrongPassword = "ios.error.wrong_password"
    case defaultPassword = "ios.error.default_password"
    case noMusicServer = "ios.error.no_music_server"
    case notSoulbeet = "ios.error.not_soulbeet"
    case notOffered = "ios.error.not_offered"
    case sessionEnded = "ios.error.session_ended"
    case codeNotAccepted = "ios.error.code_not_accepted"
    case browserNotLinked = "ios.error.browser_not_linked"
    case noBrowserSignIn = "ios.error.no_browser_sign_in"
    case otherServer = "ios.error.other_server"
    case server = "ios.error.server"
    case navidrome = "ios.error.navidrome"
    case connection = "ios.error.connection"
    case database = "ios.error.database"
    case file = "ios.error.file"

    var text: String { text([:]) }

    /// With names in the places of `{name}`.
    func text(_ values: [String: String], in bundle: Bundle = AppLanguage.shared.bundle) -> String {
        values.reduce(bundle.localizedString(forKey: rawValue, value: nil, table: "SignIn")) { text, value in
            text.replacing("{\(value.key)}", with: value.value)
        }
    }

    func text(count: Int, in bundle: Bundle = AppLanguage.shared.bundle, locale: Locale = AppLanguage.shared.locale) -> String {
        String(format: bundle.localizedString(forKey: rawValue, value: nil, table: "SignIn"), locale: locale, count)
    }
}
