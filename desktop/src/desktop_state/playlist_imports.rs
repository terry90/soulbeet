use std::cell::RefCell;

use client_core::error::CoreResult;
use client_core::playlist_import::{refusal_of, PlaylistImportClient};
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, ImportOutcome,
    PlaylistImportPreview, RetryPlaylistImportRequest,
};
use ui::{ImportAnswer, ImportCalls, ImportEnd, ImportFailure, ImportService};

use super::*;

/// How the shared playlist review reaches the server.
struct DesktopImports {
    studio: DesktopStudio,
    /// The account the last import went to.
    importer: RefCell<Option<Arc<SoulbeetCore>>>,
    imported: Box<dyn Fn(&str)>,
}

/// `imported` hears of a playlist made even when the page that asked is gone, so it may only touch
/// what can be gone with care.
pub fn use_import_service(imported: impl Fn(&str) + 'static) -> ImportService {
    let studio = use_desktop_studio();
    use_hook(|| {
        ImportService::new(DesktopImports {
            studio,
            importer: RefCell::default(),
            imported: Box::new(imported),
        })
    })
}

fn import_failure(error: &CoreError) -> ImportFailure {
    match error {
        CoreError::ServerHttp { status, .. } => {
            ImportFailure::of_status(*status, refusal_of(error).as_ref())
        }
        CoreError::Http(_) => ImportFailure::NoAnswer,
        _ => ImportFailure::Other,
    }
}

impl DesktopImports {
    fn ask<T: 'static>(
        &self,
        call: impl AsyncFnOnce(&PlaylistImportClient) -> CoreResult<T> + 'static,
    ) -> ImportAnswer<T> {
        let core = self.studio.core.peek().clone();
        Box::pin(async move {
            let core = core.ok_or(ImportFailure::Other)?;
            let answer = call(core.playlist_import_client()).await;
            answer.map_err(|error| import_failure(&error))
        })
    }
}

impl ImportCalls for DesktopImports {
    fn preview(&self, url: String) -> ImportAnswer<PlaylistImportPreview> {
        self.ask(async move |client| client.preview(&url).await)
    }

    fn commit(
        &self,
        request: CommitPlaylistImportRequest,
    ) -> ImportAnswer<CommitPlaylistImportResponse> {
        self.importer.replace(self.studio.core.peek().clone());
        self.ask(async move |client| client.commit(&request).await)
    }

    fn retry(&self, request: RetryPlaylistImportRequest) -> ImportAnswer<Vec<ImportOutcome>> {
        self.ask(async move |client| client.retry_refused(&request).await)
    }

    fn has_folder(&self) -> ImportAnswer<bool> {
        self.ask(async |client| client.has_folder().await)
    }

    fn library_notice(&self) -> Option<String> {
        None
    }

    fn offline(&self) -> bool {
        self.studio.config.read().offline_only
    }

    fn ended(&self, end: ImportEnd) {
        let mut studio = self.studio;
        let importer = self.importer.borrow().clone();
        if !importer.is_some_and(|core| studio.is_current_core(&core)) {
            return;
        }
        if end.answer.is_ok() {
            studio.show_new_playlists();
            (self.imported)(&end.asked);
        }
        if let Some(notice) = ui::import_end_notice(studio.settings_translator(), &end) {
            studio.notices.show(notice);
        }
    }
}

impl DesktopStudio {
    /// Brings playlists made on the server into the local list.
    fn show_new_playlists(&mut self) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let mut studio = *self;
        AccountTasks::run(self.account_tasks, async move {
            if let Err(error) = core.sync_now(false).await {
                tracing::warn!("sync after a playlist import failed: {error}");
            }
            studio.refresh_cache_and_playlists().await;
            studio.bump_library();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_keeps_its_reason_and_a_silent_proxy_leaves_it_open() {
        let http = |status, body: &str| CoreError::ServerHttp {
            status,
            body: body.to_string(),
        };
        let taken = r#"{"data":{"ServerError":{"details":{"code":"playlist_name_taken",
            "stage":"playlist","message":"taken","retry":"not_retryable"}}}}"#;
        assert_eq!(import_failure(&http(409, taken)), ImportFailure::NameTaken);
        let silent = http(504, "<html>Gateway timeout</html>");
        assert_eq!(import_failure(&silent), ImportFailure::NoAnswer);
    }
}
