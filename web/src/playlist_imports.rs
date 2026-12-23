//! How the playlist review of the `ui` crate reaches the server on the website.

use std::future::Future;

use dioxus::prelude::*;
use shared::failure::{Failure, UserActionCode};
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, ImportOutcome,
    PlaylistImportPreview, RetryPlaylistImportRequest,
};
use soulbeet_i18n::{use_i18n, Translator};
use ui::{
    use_player, use_system_health, Auth, Health, ImportAnswer, ImportCalls, ImportEnd,
    ImportFailure, ImportService, PlayerContext,
};

use crate::auth::use_auth;
use crate::web_player::{use_studio, WebStudioContext};

pub fn import_failure(error: &ServerFnError) -> ImportFailure {
    match error {
        ServerFnError::ServerError { code, details, .. } => {
            let failure = (details.clone()).and_then(|d| serde_json::from_value::<Failure>(d).ok());
            ImportFailure::of_status(*code, failure.as_ref())
        }
        ServerFnError::Request(dioxus::fullstack::RequestError::Status(_, code)) => {
            ImportFailure::of_status(*code, None)
        }
        ServerFnError::Request(_) => ImportFailure::NoAnswer,
        _ => ImportFailure::Other,
    }
}

/// Hears of the link of a playlist that was made, and of the answer.
type Imported = dyn Fn(&str, &CommitPlaylistImportResponse);

struct WebImports {
    t: Translator,
    auth: Auth,
    health: Health,
    player: PlayerContext,
    studio: WebStudioContext,
    imported: Box<Imported>,
}

/// The calls of an import on this page. `imported` hears of the link of a playlist that was made,
/// even when the page that asked is gone, so it may only touch what can be gone with care.
pub fn use_import_service(
    imported: impl Fn(&str, &CommitPlaylistImportResponse) + 'static,
) -> ImportService {
    let calls = WebImports {
        t: use_i18n(),
        auth: use_auth(),
        health: use_system_health(),
        player: use_player(),
        studio: use_studio(),
        imported: Box::new(imported),
    };
    use_hook(|| ImportService::new(calls))
}

impl WebImports {
    fn ask<T: 'static>(
        &self,
        call: impl Future<Output = Result<T, ServerFnError>> + 'static,
    ) -> ImportAnswer<T> {
        let auth = self.auth;
        Box::pin(async move { auth.call(call).await.map_err(|e| import_failure(&e)) })
    }
}

impl ImportCalls for WebImports {
    fn preview(&self, url: String) -> ImportAnswer<PlaylistImportPreview> {
        self.ask(api::preview_playlist_import(url))
    }

    fn commit(
        &self,
        request: CommitPlaylistImportRequest,
    ) -> ImportAnswer<CommitPlaylistImportResponse> {
        self.ask(api::commit_playlist_import(request))
    }

    fn retry(&self, request: RetryPlaylistImportRequest) -> ImportAnswer<Vec<ImportOutcome>> {
        self.ask(api::retry_refused_imports(request))
    }

    fn has_folder(&self) -> ImportAnswer<bool> {
        self.ask(async { Ok(api::get_user_folder().await?.is_some()) })
    }

    fn library_notice(&self) -> Option<String> {
        let t = self.t;
        let action = (self.health.get().navidrome_failure)
            .and_then(|failure| failure.user_action)
            .map(|action| action.code)?;
        let notice = match action {
            UserActionCode::ConfigureNavidrome if self.auth.is_admin() => {
                t.home_onboarding_playlist_admin_notice()
            }
            UserActionCode::ConfigureNavidrome => t.home_onboarding_playlist_unconfigured_notice(),
            UserActionCode::RelinkNavidrome => t.home_onboarding_playlist_navidrome_notice(),
            _ => return None,
        };
        Some(notice.to_string())
    }

    fn offline(&self) -> bool {
        self.player.offline_only()
    }

    fn ended(&self, end: ImportEnd) {
        let mut studio = self.studio;
        // Signed out meanwhile: nobody is left to tell.
        if studio.playlists_refresh_tick.try_peek().is_err() {
            return;
        }
        if let Ok(answer) = &end.answer {
            studio.refresh_playlists();
            (self.imported)(&end.asked, answer);
        }
        if let Some(notice) = ui::import_end_notice(self.t, &end) {
            studio.show_toast(notice);
        }
    }
}

#[cfg(test)]
mod tests {
    use shared::failure::{FailureCode, RetryAdvice, Stage};

    use super::*;

    #[test]
    fn a_refusal_keeps_its_reason_and_silence_stays_open() {
        let taken = Failure::new(
            FailureCode::PlaylistNameTaken,
            Stage::Playlist,
            RetryAdvice::NotRetryable,
            "Another playlist has that name",
        );
        assert_eq!(
            import_failure(&api::failure_error(taken)),
            ImportFailure::NameTaken
        );
        let lost = dioxus::fullstack::RequestError::Timeout("no answer".into());
        assert_eq!(
            import_failure(&ServerFnError::Request(lost)),
            ImportFailure::NoAnswer
        );
    }
}
