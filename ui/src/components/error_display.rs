use dioxus::logger::tracing::warn;
use dioxus::prelude::{try_consume_context, ReadableExt, ServerFnError, Signal};
use serde::Deserialize;
use shared::failure::{Failure, FailureCode, UserActionCode};
use soulbeet_i18n::{Locale, Translator};

/// Reads the active [`Translator`] from Dioxus context if a runtime is active,
/// falling back to English when called outside a Dioxus runtime (e.g., unit tests).
pub fn current_translator() -> Translator {
    if dioxus::core::Runtime::try_current().is_some() {
        if let Some(sig) = try_consume_context::<Signal<Locale>>() {
            return Translator(*sig.peek());
        }
    }
    Translator(Locale::En)
}

/// Maps a [`ServerFnError`] to a short, user-facing localized message.
/// Logs the full technical error via `tracing::warn` for debugging.
pub fn friendly_error(error: &ServerFnError) -> String {
    friendly_error_in(error, current_translator())
}

/// Maps a [`ServerFnError`] to a short, user-facing message using `t`.
pub fn friendly_error_in(error: &ServerFnError, t: Translator) -> String {
    warn!("Server error: {error:?}");

    match error {
        ServerFnError::ServerError { code: 401, .. }
        | ServerFnError::Request(dioxus::fullstack::RequestError::Status(_, 401)) => {
            t.errors_session_expired().to_string()
        }
        ServerFnError::ServerError {
            code: 500, message, ..
        } => {
            if message.contains("not found") {
                t.errors_item_not_found().to_string()
            } else if message.contains("not authorized") || message.contains("Not authorized") {
                t.errors_permission_denied().to_string()
            } else if message.contains("already") {
                message.clone()
            } else {
                t.errors_try_again().to_string()
            }
        }
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE | api::FORBIDDEN_CODE | api::RATE_LIMITED_CODE,
            message,
            ..
        } => message.clone(),
        ServerFnError::ServerError { code, .. } => t.errors_server_status(code),
        ServerFnError::Request(_) => t.errors_server_unreachable().to_string(),
        _ => t.errors_try_again().to_string(),
    }
}

/// Why the server did not do it, never in its own words: those are English and may be technical.
pub fn failure_reason(error: &ServerFnError, t: Translator) -> String {
    let reason = match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE,
            details: Some(details),
            ..
        } => Failure::deserialize(details)
            .map_or(t.errors_try_again(), |failure| failure_code_message(failure.code, t)),
        ServerFnError::ServerError {
            code: api::FORBIDDEN_CODE,
            ..
        } => t.errors_permission_denied(),
        ServerFnError::ServerError {
            code: api::RATE_LIMITED_CODE,
            ..
        } => t.errors_code_rate_limited(),
        ServerFnError::ServerError { code: 401, .. } | ServerFnError::Request(_) => {
            return friendly_error_in(error, t)
        }
        _ => t.errors_try_again(),
    };
    reason.to_string()
}

/// Where the answer of a server function carries the `Failure` of a refusal.
pub fn refusal_details(answer: &serde_json::Value) -> Option<&serde_json::Value> {
    answer.pointer("/data/ServerError/details")
}

/// [`failure_reason`] for a client that reads the answer itself.
pub fn refusal_reason(status: u16, body: &str, t: Translator) -> String {
    let answer = serde_json::from_str(body).unwrap_or_default();
    let details = refusal_details(&answer).cloned();
    let error = ServerFnError::ServerError {
        message: String::new(),
        code: status,
        details,
    };
    failure_reason(&error, t)
}

/// What the login form shows: the server's own words for a refusal or a
/// sign-in limit, and one fixed localized text for everything else.
pub fn login_failure_message(error: &ServerFnError) -> String {
    login_failure_message_in(error, current_translator())
}

/// Localized variant of [`login_failure_message`] using `t`.
pub fn login_failure_message_in(error: &ServerFnError, t: Translator) -> String {
    match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE | api::RATE_LIMITED_CODE,
            message,
            ..
        } => message.clone(),
        _ => t.errors_invalid_credentials().to_string(),
    }
}

/// What the login form shows when reverse-proxy sign-in fails.
pub fn proxy_login_failure_message(error: &ServerFnError) -> String {
    proxy_login_failure_message_in(error, current_translator())
}

/// Localized variant of [`proxy_login_failure_message`] using `t`.
pub fn proxy_login_failure_message_in(error: &ServerFnError, t: Translator) -> String {
    match error {
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE | api::RATE_LIMITED_CODE | 401,
            message,
            ..
        } if !message.trim().is_empty() => message.clone(),
        _ => t.errors_sso_failed().to_string(),
    }
}

/// Whether the server refused the request for a reason it gave for display.
pub fn is_refusal(error: &ServerFnError) -> bool {
    matches!(
        error,
        ServerFnError::ServerError {
            code: api::REFUSAL_CODE,
            ..
        }
    )
}

/// Localized, human-readable summary for a structured [`FailureCode`].
pub fn failure_code_message(code: FailureCode, t: Translator) -> &'static str {
    match code {
        FailureCode::InvalidInput => t.errors_code_invalid_input(),
        FailureCode::UnknownHandle => t.errors_code_unknown_handle(),
        FailureCode::ExpiredHandle => t.errors_code_expired_handle(),
        FailureCode::PermissionNotGranted => t.errors_code_permission_not_granted(),
        FailureCode::FolderRequired => t.errors_code_folder_required(),
        FailureCode::NoListeningData => t.errors_code_no_listening_data(),
        FailureCode::RateLimited => t.errors_code_rate_limited(),
        FailureCode::MetadataUnavailable => t.errors_code_metadata_unavailable(),
        FailureCode::MetadataNotFound => t.errors_code_metadata_not_found(),
        FailureCode::MetadataRateLimited => t.errors_code_metadata_rate_limited(),
        FailureCode::NavidromeUnreachable => t.errors_code_navidrome_unreachable(),
        FailureCode::NavidromeAuthFailed => t.errors_code_navidrome_auth_failed(),
        FailureCode::NavidromeNotLinked => t.errors_code_navidrome_not_linked(),
        FailureCode::NavidromeCircuitOpen => t.errors_code_navidrome_circuit_open(),
        FailureCode::NavidromeRefused => t.errors_code_navidrome_refused(),
        FailureCode::BackendNotConfigured => t.errors_code_backend_not_configured(),
        FailureCode::BackendUnreachable => t.errors_code_backend_unreachable(),
        FailureCode::SettingsUnreadable => t.errors_code_settings_unreadable(),
        FailureCode::BackendResponseUnreadable => t.errors_code_backend_response_unreadable(),
        FailureCode::SearchRateLimited => t.errors_code_search_rate_limited(),
        FailureCode::SearchNoResults => t.errors_code_search_no_results(),
        FailureCode::SearchAllFiltered => t.errors_code_search_all_filtered(),
        FailureCode::SearchTimeout => t.errors_code_search_timeout(),
        FailureCode::SearchQueryRejected => t.errors_code_search_query_rejected(),
        FailureCode::SearchAlreadyRunning => t.errors_code_search_already_running(),
        FailureCode::SearchLost => t.errors_code_search_lost(),
        FailureCode::PeerOffline => t.errors_code_peer_offline(),
        FailureCode::AlreadyRunning => t.errors_code_already_running(),
        FailureCode::AlreadyInFlightOtherUser => t.errors_code_already_in_flight_other_user(),
        FailureCode::AlreadyInFlightOtherFolder => t.errors_code_already_in_flight_other_folder(),
        FailureCode::EnqueueFailed => t.errors_code_enqueue_failed(),
        FailureCode::SlskdTooOld => t.errors_code_slskd_too_old(),
        FailureCode::TransferConnectionFailed => t.errors_code_transfer_connection_failed(),
        FailureCode::TransferSizeMismatch => t.errors_code_transfer_size_mismatch(),
        FailureCode::TransferChecksumMismatch => t.errors_code_transfer_checksum_mismatch(),
        FailureCode::SourceFileChanged => t.errors_code_source_file_changed(),
        FailureCode::TransferRejectedNotShared => t.errors_code_transfer_rejected_not_shared(),
        FailureCode::TransferRejectedPeerBusy => t.errors_code_transfer_rejected_peer_busy(),
        FailureCode::TransferRejectedFailureLimit => {
            t.errors_code_transfer_rejected_failure_limit()
        }
        FailureCode::TransferRejectedOther => t.errors_code_transfer_rejected_other(),
        FailureCode::TransferTimedOut => t.errors_code_transfer_timed_out(),
        FailureCode::TransferAborted => t.errors_code_transfer_aborted(),
        FailureCode::TransferCancelled => t.errors_code_transfer_cancelled(),
        FailureCode::TransferNeverAppeared => t.errors_code_transfer_never_appeared(),
        FailureCode::TransferDisappeared => t.errors_code_transfer_disappeared(),
        FailureCode::TransferStuckInRemoteQueue => t.errors_code_transfer_stuck_in_remote_queue(),
        FailureCode::TransferListUnreadable => t.errors_code_transfer_list_unreadable(),
        FailureCode::FileNotFoundAfterDownload => t.errors_code_file_not_found_after_download(),
        FailureCode::DownloadDiskFull => t.errors_code_download_disk_full(),
        FailureCode::AudioCorrupt => t.errors_code_audio_corrupt(),
        FailureCode::AudioSilent => t.errors_code_audio_silent(),
        FailureCode::AudioTruncated => t.errors_code_audio_truncated(),
        FailureCode::AudioFakeLossless => t.errors_code_audio_fake_lossless(),
        FailureCode::ReplacementDurationMismatch => t.errors_code_replacement_duration_mismatch(),
        FailureCode::ImportNoMatch => t.errors_code_import_no_match(),
        FailureCode::ImportAlreadyInLibrary => t.errors_code_import_already_in_library(),
        FailureCode::ImportNothingToImport => t.errors_code_import_nothing_to_import(),
        FailureCode::ImportLookupFailed => t.errors_code_import_lookup_failed(),
        FailureCode::ImportBeetsFailed => t.errors_code_import_beets_failed(),
        FailureCode::ImportTargetUnwritable => t.errors_code_import_target_unwritable(),
        FailureCode::ImportDiskFull => t.errors_code_import_disk_full(),
        FailureCode::ImportLibraryLocked => t.errors_code_import_library_locked(),
        FailureCode::ImportIdleTimeout => t.errors_code_import_idle_timeout(),
        FailureCode::ImportTotalTimeout => t.errors_code_import_total_timeout(),
        FailureCode::ImporterBroken => t.errors_code_importer_broken(),
        FailureCode::ImportAsIsMissingTags => t.errors_code_import_as_is_missing_tags(),
        FailureCode::ImportChoiceInvalid => t.errors_code_import_choice_invalid(),
        FailureCode::ImportFilesGone => t.errors_code_import_files_gone(),
        FailureCode::IndexNotFoundAfterScan => t.errors_code_index_not_found_after_scan(),
        FailureCode::IndexNoScanPossible => t.errors_code_index_no_scan_possible(),
        FailureCode::ScanFailed => t.errors_code_scan_failed(),
        FailureCode::PlaylistNotFound => t.errors_code_playlist_not_found(),
        FailureCode::PlaylistNotOwner => t.errors_code_playlist_not_owner(),
        FailureCode::PlaylistNameTaken => t.errors_code_playlist_name_taken(),
        FailureCode::PlaylistTracksNotWritten => t.errors_code_playlist_tracks_not_written(),
        FailureCode::PlaylistNotWritten => t.errors_code_playlist_not_written(),
        FailureCode::PlaylistChanged => t.errors_code_playlist_changed(),
        FailureCode::PlaylistNotEditable => t.errors_code_playlist_not_editable(),
        FailureCode::DeletePathUnresolved => t.errors_code_delete_path_unresolved(),
        FailureCode::DeleteOutsideLibrary => t.errors_code_delete_outside_library(),
        FailureCode::DeleteNotATrack => t.errors_code_delete_not_a_track(),
        FailureCode::DeleteBlockedByOtherUser => t.errors_code_delete_blocked_by_other_user(),
        FailureCode::DeleteVetoUnknown => t.errors_code_delete_veto_unknown(),
        FailureCode::DeleteInUse => t.errors_code_delete_in_use(),
        FailureCode::DeleteChangedSincePreview => t.errors_code_delete_changed_since_preview(),
        FailureCode::DeleteFailed => t.errors_code_delete_failed(),
        FailureCode::DeleteDailyLimit => t.errors_code_delete_daily_limit(),
        FailureCode::ServerRestarted => t.errors_code_server_restarted(),
        FailureCode::Partial => t.errors_code_partial(),
        FailureCode::WrongJobState => t.errors_code_wrong_job_state(),
        FailureCode::SourcesExhausted => t.errors_code_sources_exhausted(),
        FailureCode::ResultRejected => t.errors_code_result_rejected(),
        FailureCode::SearchStopped => t.errors_code_search_stopped(),
        FailureCode::ShareRecipientDisabled => t.errors_code_share_recipient_disabled(),
        FailureCode::ShareNoTargetFolder => t.errors_code_share_no_target_folder(),
        FailureCode::ShareSelfDisallowed => t.errors_code_share_self_disallowed(),
        FailureCode::ShareTargetExists => t.errors_code_share_target_exists(),
        FailureCode::ShareAlreadyInLibrary => t.errors_code_share_already_in_library(),
        FailureCode::ShareFailed => t.errors_code_share_failed(),
        FailureCode::RetagFailed => t.errors_code_retag_failed(),
        FailureCode::RetagRelocateNeedsScan => t.errors_code_retag_relocate_needs_scan(),
    }
}

/// Localized, human-readable guidance label for a [`UserActionCode`].
pub fn user_action_code_label(code: UserActionCode, t: Translator) -> &'static str {
    match code {
        UserActionCode::ConfigureBackend => t.errors_action_configure_backend(),
        UserActionCode::UpgradeBackend => t.errors_action_upgrade_backend(),
        UserActionCode::UpdateSoulfulOrBackend => t.errors_action_update_soulful_or_backend(),
        UserActionCode::FixImporter => t.errors_action_fix_importer(),
        UserActionCode::FixDownloadPath => t.errors_action_fix_download_path(),
        UserActionCode::FreeDiskSpace => t.errors_action_free_disk_space(),
        UserActionCode::RelinkNavidrome => t.errors_action_relink_navidrome(),
        UserActionCode::ConfigureNavidrome => t.errors_action_configure_navidrome(),
        UserActionCode::EnableDeletion => t.errors_action_enable_deletion(),
        UserActionCode::EnableIndexing => t.errors_action_enable_indexing(),
        UserActionCode::AddFolder => t.errors_action_add_folder(),
        UserActionCode::RateInNavidrome => t.errors_action_rate_in_navidrome(),
        UserActionCode::EnableAutoDelete => t.errors_action_enable_auto_delete(),
        UserActionCode::ChangeDiscoverySettings => t.errors_action_change_discovery_settings(),
        UserActionCode::ListenInNavidrome => t.errors_action_listen_in_navidrome(),
    }
}

/// Localized message for a structured [`Failure`], preserving English server details
/// when English is active and using the localized [`FailureCode`] copy otherwise.
pub fn friendly_failure_message(failure: &Failure, t: Translator) -> String {
    if t.locale() == Locale::En && !failure.message.trim().is_empty() {
        failure.message.clone()
    } else {
        failure_code_message(failure.code, t).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server_error(code: u16, message: &str) -> ServerFnError {
        ServerFnError::ServerError {
            message: message.to_string(),
            code,
            details: None,
        }
    }

    #[test]
    fn refusals_show_their_message() {
        let e = server_error(api::REFUSAL_CODE, "beets cannot start");
        assert_eq!(friendly_error(&e), "beets cannot start");
        let e = server_error(api::REFUSAL_CODE, "Folder not found");
        assert_eq!(friendly_error(&e), "Folder not found");
        assert!(is_refusal(&e));
        assert!(!is_refusal(&server_error(500, "Nothing to retry")));
    }

    #[test]
    fn a_reason_never_repeats_the_words_of_the_server() {
        let raw = "Navidrome answered with invalid JSON";
        let failure = Failure::new(
            FailureCode::NavidromeUnreachable,
            shared::failure::Stage::Input,
            shared::failure::RetryAdvice::NotRetryable,
            raw,
        );
        let refused = api::failure_error(failure);
        let codes = [api::REFUSAL_CODE, api::FORBIDDEN_CODE, api::RATE_LIMITED_CODE, 500];
        for locale in [Locale::En, Locale::Fr, Locale::Ru] {
            let t = Translator(locale);
            assert_eq!(failure_reason(&refused, t), t.errors_code_navidrome_unreachable());
            let body = serde_json::json!({ "message": raw, "code": 409, "data": refused });
            assert_eq!(
                refusal_reason(api::REFUSAL_CODE, &body.to_string(), t),
                t.errors_code_navidrome_unreachable()
            );
            assert_eq!(refusal_reason(502, "<html>Bad gateway</html>", t), t.errors_try_again());
            for code in codes {
                let reason = failure_reason(&server_error(code, "already gone: database error"), t);
                assert!(!reason.contains("already") && !reason.contains("database"), "{reason}");
            }
        }
    }

    #[test]
    fn forbidden_shows_its_message() {
        assert_eq!(
            friendly_error(&server_error(403, "Only an admin can do this")),
            "Only an admin can do this"
        );
    }

    #[test]
    fn rate_limits_show_their_message() {
        assert_eq!(
            friendly_error(&server_error(
                api::RATE_LIMITED_CODE,
                "Too many failed sign-ins on this server. Try again in 5 seconds."
            )),
            "Too many failed sign-ins on this server. Try again in 5 seconds."
        );
    }

    #[test]
    fn raw_server_errors_stay_generic() {
        let e = server_error(
            500,
            "error returned from database: (code: 14) unable to open",
        );
        assert_eq!(friendly_error(&e), "Something went wrong. Try again.");
    }

    #[test]
    fn login_failures_show_refusals_and_hide_the_rest() {
        assert_eq!(
            login_failure_message(&server_error(
                429,
                "Too many failed sign-ins on this server. Try again in 5 seconds."
            )),
            "Too many failed sign-ins on this server. Try again in 5 seconds."
        );
        assert_eq!(
            login_failure_message(&server_error(
                409,
                "There is no Soulbeet account named 'x'. An admin creates accounts in Settings > Users & Libraries."
            )),
            "There is no Soulbeet account named 'x'. An admin creates accounts in Settings > Users & Libraries."
        );
        assert_eq!(
            login_failure_message(&server_error(401, "Invalid username or password")),
            "Invalid username or password"
        );
        assert_eq!(
            login_failure_message(&server_error(500, "database locked")),
            "Invalid username or password"
        );
    }

    #[test]
    fn proxy_login_failures_show_auth_and_refusal_messages_and_hide_server_errors() {
        assert_eq!(
            proxy_login_failure_message(&server_error(
                401,
                "Proxy header authentication failed: untrusted peer"
            )),
            "Proxy header authentication failed: untrusted peer"
        );
        assert_eq!(
            proxy_login_failure_message(&server_error(
                409,
                "There is no Soulbeet account named 'alice'."
            )),
            "There is no Soulbeet account named 'alice'."
        );
        assert_eq!(
            proxy_login_failure_message(&server_error(500, "database locked")),
            "Single sign-on failed. Try again or sign in with your password."
        );
    }

    #[test]
    fn request_status_401_maps_to_session_expired() {
        let err = ServerFnError::Request(dioxus::fullstack::RequestError::Status(
            "Unauthorized".to_string(),
            401,
        ));
        assert_eq!(
            friendly_error(&err),
            "Session expired. Please log in again."
        );

        let err_503 = ServerFnError::Request(dioxus::fullstack::RequestError::Status(
            "Service Unavailable".to_string(),
            503,
        ));
        assert_eq!(
            friendly_error(&err_503),
            "Could not reach the server. Check your connection."
        );
    }

    #[test]
    fn localized_errors_and_codes_translate_across_locales() {
        let err_401 = server_error(401, "Unauthorized");
        assert_eq!(
            friendly_error_in(&err_401, Translator(Locale::Fr)),
            "Session expirée. Veuillez vous reconnecter."
        );
        assert_eq!(
            friendly_error_in(&err_401, Translator(Locale::De)),
            "Sitzung abgelaufen. Bitte melde dich erneut an."
        );
        assert_eq!(
            friendly_error_in(&err_401, Translator(Locale::Es)),
            "La sesión ha caducado. Inicia sesión de nuevo."
        );
        assert_eq!(
            friendly_error_in(&err_401, Translator(Locale::Ru)),
            "Сессия истекла. Войдите снова."
        );

        assert_eq!(
            failure_code_message(FailureCode::SlskdTooOld, Translator(Locale::Fr)),
            "Votre version de slskd est trop ancienne. Veuillez mettre à jour slskd."
        );
        assert_eq!(
            failure_code_message(FailureCode::PlaylistNotFound, Translator(Locale::Ru)),
            "Плейлист не найден."
        );
        assert_eq!(
            user_action_code_label(UserActionCode::FreeDiskSpace, Translator(Locale::De)),
            "Speicherplatz freigeben"
        );
    }
}
