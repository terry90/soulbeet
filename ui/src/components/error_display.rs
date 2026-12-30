use dioxus::logger::tracing::warn;
use dioxus::prelude::{try_consume_context, ReadableExt, ServerFnError, Signal};
use shared::failure::{Failure, FailureCode, UserActionCode};
use shared::transfers::TransferProblem;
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
            code: api::REFUSAL_CODE,
            message,
            ..
        } => match message.as_str() {
            api::OWNER_PASSWORD_UNAVAILABLE => t.settings_password_owner_unavailable().to_string(),
            api::OWNER_PASSWORD_RESET => t.settings_password_owner_reset().to_string(),
            api::DEFAULT_PASSWORD_REFUSED => t.setup_owner_invalid_password().to_string(),
            "Password cannot be empty" => t.settings_password_empty_error().to_string(),
            "Wrong password." => t.settings_password_current_incorrect().to_string(),
            _ => message.clone(),
        },
        ServerFnError::ServerError {
            code: api::FORBIDDEN_CODE | api::RATE_LIMITED_CODE,
            message,
            ..
        } => message.clone(),
        ServerFnError::ServerError { code, .. } => t.errors_server_status(code),
        ServerFnError::Request(_) => t.errors_server_unreachable().to_string(),
        _ => t.errors_try_again().to_string(),
    }
}

/// Whether the server, or a proxy before it, gave no clear answer, or knows nothing of what it was
/// asked about any more: what was asked for can be done or not.
pub fn leaves_open_what_happened(error: &ServerFnError) -> bool {
    match http_status(error) {
        Some(status) => matches!(status, 404 | 410 | 500..) || is_gone(error),
        None => matches!(error, ServerFnError::Request(_) | ServerFnError::Deserialization(_)),
    }
}

/// Whether the server itself says that it has nothing by the id it was asked about. A proxy without
/// its server answers 404 to everything.
pub fn is_gone(error: &ServerFnError) -> bool {
    failure_code(error) == Some(FailureCode::UnknownHandle)
}

/// Whether a proxy, or nobody at all, answered for the server. It can still be at work.
pub fn server_is_away(error: &ServerFnError) -> bool {
    match http_status(error) {
        Some(status) => matches!(status, 502..=504),
        None => matches!(error, ServerFnError::Request(_)),
    }
}

pub(crate) fn http_status(error: &ServerFnError) -> Option<u16> {
    match error {
        ServerFnError::ServerError { code, .. }
        | ServerFnError::Request(dioxus::fullstack::RequestError::Status(_, code)) => Some(*code),
        _ => None,
    }
}

pub(crate) fn failure_code(error: &ServerFnError) -> Option<FailureCode> {
    let ServerFnError::ServerError { details: Some(details), .. } = error else {
        return None;
    };
    serde_json::from_value(details.get("code")?.clone()).ok()
}

/// Why the server did not do it, never in its own words: those are English and may be technical.
pub fn failure_reason(error: &ServerFnError, t: Translator) -> String {
    if let Some(code) = failure_code(error) {
        return failure_code_message(code, t).to_string();
    }
    match http_status(error) {
        Some(api::FORBIDDEN_CODE) => t.errors_permission_denied().to_string(),
        Some(api::RATE_LIMITED_CODE) => t.errors_code_rate_limited().to_string(),
        Some(502..=504) => t.errors_server_unreachable().to_string(),
        Some(status) if status != 401 => t.errors_try_again().to_string(),
        _ => friendly_error_in(error, t),
    }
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

/// Why the server could not get a song or an album: in the words of Transfers, or in those of the
/// code where Transfers has only general ones.
pub fn download_failure(failure: &Failure, t: Translator) -> &'static str {
    match TransferProblem::of(failure) {
        TransferProblem::DownloadFailed => failure_code_message(failure.code, t),
        problem => crate::problem_text(t, problem),
    }
}

/// `download_failure` of an album. What Transfers says when nobody has something names a song.
pub fn album_failure(failure: &Failure, t: Translator) -> &'static str {
    match TransferProblem::of(failure) {
        TransferProblem::NotFound => failure_code_message(failure.code, t),
        _ => download_failure(failure, t),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    fn server_error(code: u16, message: &str) -> ServerFnError {
        ServerFnError::ServerError {
            message: message.to_string(),
            code,
            details: None,
        }
    }

    fn refused(code: FailureCode) -> ServerFnError {
        api::failure_error(Failure::new(
            code,
            shared::failure::Stage::Input,
            shared::failure::RetryAdvice::NotRetryable,
            "said in English",
        ))
    }

    #[test]
    fn a_refused_deletion_is_told_without_the_words_of_the_server() {
        let t = Translator(Locale::En);
        assert_eq!(failure_reason(&refused(FailureCode::DeleteInUse), t), t.errors_code_delete_in_use());
        assert_eq!(failure_reason(&server_error(api::REFUSAL_CODE, "beets said no"), t), t.errors_try_again());
        assert_eq!(failure_reason(&server_error(500, "already gone"), t), t.errors_try_again());
        assert_eq!(failure_reason(&server_error(401, ""), t), t.errors_session_expired());
        let away = ServerFnError::Request(dioxus::fullstack::RequestError::Timeout("60 s".into()));
        assert_eq!(failure_reason(&away, t), t.errors_server_unreachable());
    }

    #[test]
    fn only_a_proxy_or_silence_means_that_the_server_can_still_be_at_work() {
        use dioxus::fullstack::RequestError;
        for away in [502, 503, 504] {
            assert!(server_is_away(&ServerFnError::Request(RequestError::Status("".into(), away))));
        }
        assert!(server_is_away(&ServerFnError::Request(RequestError::Timeout("60 s".into()))));
        assert!(!server_is_away(&server_error(500, "beets")));
        assert!(!server_is_away(&refused(FailureCode::DeleteInUse)));
    }

    #[test]
    fn only_an_answer_of_the_server_itself_says_what_happened() {
        use dioxus::fullstack::RequestError;
        for unclear in [
            server_error(500, "beets"),
            server_error(504, ""),
            ServerFnError::Request(RequestError::Status("Bad Gateway".into(), 502)),
            ServerFnError::Request(RequestError::Timeout("120 s".into())),
            ServerFnError::Request(RequestError::Request("connection reset".into())),
            ServerFnError::Request(RequestError::Status("Not Found".into(), 404)),
            server_error(410, ""),
            refused(FailureCode::UnknownHandle),
        ] {
            assert!(leaves_open_what_happened(&unclear), "{unclear:?}");
        }
        for clear in [
            server_error(api::REFUSAL_CODE, "in use"),
            server_error(401, ""),
            refused(FailureCode::DeleteInUse),
        ] {
            assert!(!leaves_open_what_happened(&clear), "{clear:?}");
        }
    }

    #[test]
    fn an_unknown_handle_is_gone_and_another_refusal_is_not() {
        assert!(is_gone(&refused(FailureCode::UnknownHandle)));
        assert!(!is_gone(&refused(FailureCode::DeleteInUse)));
        assert!(!is_gone(&server_error(500, "not found")));
        assert!(!is_gone(&server_error(404, "")), "a proxy whose server is away");
    }

    #[test]
    fn a_refused_song_says_why_in_the_words_of_transfers() {
        let failure = |code: &str, stage: &str| {
            serde_json::json!({
                "cause": null, "code": code, "message": "raw words", "retry": "needs_user",
                "retry_after_seconds": null, "stage": stage,
            })
        };
        let why = |failure: &serde_json::Value, locale| {
            download_failure(&Failure::deserialize(failure).unwrap(), Translator(locale))
        };
        let broken = failure("importer_broken", "import");
        assert_eq!(
            why(&broken, Locale::En),
            "Could not be added to your library"
        );
        let german = Translator(Locale::De);
        assert_eq!(
            why(&broken, Locale::De),
            german.downloads_problem_not_added()
        );
        // Transfers has no words for this one.
        assert_eq!(
            why(&failure("rate_limited", "input"), Locale::De),
            german.errors_code_rate_limited()
        );
    }

    #[test]
    fn owner_password_refusals_use_the_listeners_language() {
        for locale in [Locale::En, Locale::Fr, Locale::De, Locale::Es, Locale::Ru] {
            let t = Translator(locale);
            for (cause, expected) in [
                (
                    api::OWNER_PASSWORD_UNAVAILABLE,
                    t.settings_password_owner_unavailable(),
                ),
                (api::OWNER_PASSWORD_RESET, t.settings_password_owner_reset()),
                (
                    api::DEFAULT_PASSWORD_REFUSED,
                    t.setup_owner_invalid_password(),
                ),
                (
                    "Password cannot be empty",
                    t.settings_password_empty_error(),
                ),
                ("Wrong password.", t.settings_password_current_incorrect()),
            ] {
                let error = server_error(api::REFUSAL_CODE, cause);
                assert_eq!(friendly_error_in(&error, t), expected);
            }
        }
    }

    #[test]
    fn refusals_show_their_message() {
        let e = server_error(api::REFUSAL_CODE, "beets cannot start");
        assert_eq!(friendly_error(&e), "beets cannot start");
        let e = server_error(api::REFUSAL_CODE, "Folder not found");
        assert_eq!(friendly_error(&e), "Folder not found");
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
            assert_eq!(refusal_reason(502, "<html>Bad gateway</html>", t), t.errors_server_unreachable());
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
