use std::cell::RefCell;

use client_core::error::CoreResult;
use client_core::playlist_import::{refusal_of, PlaylistImportClient};
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, ImportOutcome,
    PlaylistImportPreview, RetryPlaylistImportRequest,
};
use ui::{
    ImportAnswer, ImportCalls, ImportEnd, ImportFailure, ImportService, KeptImportNotice,
    KeptImports,
};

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

/// Whether the account that imported is the one the app shows now.
fn still_signed_in<T>(importer: Option<&Arc<T>>, now: Option<&Arc<T>>) -> bool {
    importer
        .zip(now)
        .is_some_and(|(importer, now)| Arc::ptr_eq(importer, now))
}

fn import_failure(error: &CoreError) -> ImportFailure {
    match error {
        CoreError::ServerHttp { status, .. } => {
            ImportFailure::of_status(*status, refusal_of(error).as_ref())
        }
        CoreError::Http(error) if error.is_connect() => ImportFailure::Unreachable,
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

    fn has_playlist(&self, name: &str) -> bool {
        let user = self.studio.current_username();
        let owns = |owner: Option<&String>| match (owner, &user) {
            (Some(owner), Some(user)) => owner.eq_ignore_ascii_case(user),
            _ => true,
        };
        (self.studio.playlists.peek().iter())
            .map(|list| &list.playlist)
            .any(|list| list.name == name && owns(list.owner.as_ref()))
    }

    fn library_notice(&self) -> Option<String> {
        None
    }

    fn offline(&self) -> bool {
        self.studio.config.read().offline_only
    }

    fn ended(&self, end: ImportEnd) {
        let mut studio = self.studio;
        if !still_signed_in(self.importer.borrow().as_ref(), studio.core.peek().as_ref()) {
            return;
        }
        studio.kept_imports.ended(&end);
        if end.answer.is_ok() {
            studio.show_new_playlists(None);
            (self.imported)(&end.asked);
        }
        if let Some(notice) = ui::import_end_notice(studio.settings_translator(), &end) {
            studio.notices.show(notice);
        }
    }

    fn kept(&self) -> KeptImports {
        self.studio.kept_imports
    }

    fn open_playlist(&self, name: String) {
        let mut studio = self.studio;
        studio.open_library_tab(LibrarySection::Playlists);
        studio.show_new_playlists(Some(name));
    }
}

/// Stands in the shell, so that an import can end on any page.
#[component]
pub fn ImportNotice() -> Element {
    let mut studio = use_desktop_studio();
    let service = use_import_service(|_| {});
    rsx! {
        KeptImportNotice {
            service,
            notices: studio.notices,
            on_view_activity: move |()| studio.active_section.set(StudioNavSection::Activity),
        }
    }
}

impl DesktopStudio {
    /// Brings playlists made on the server into the local list, then opens the one named `open`.
    fn show_new_playlists(&mut self, open: Option<String>) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let mut studio = *self;
        AccountTasks::run(self.account_tasks, async move {
            studio.sync_silently(&core).await;
            studio.refresh_cache_and_playlists().await;
            studio.bump_library();
            let id = (studio.playlists.peek().iter())
                .find(|list| {
                    open.as_ref()
                        .is_some_and(|name| list.playlist.name == *name)
                })
                .map(|list| list.playlist.id.clone());
            if let Some(id) = id {
                studio.open_playlist_detail(id);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_import_of_another_account_is_not_told() {
        let (alice, bob) = (Arc::new("alice"), Arc::new("bob"));
        assert!(still_signed_in(Some(&alice), Some(&alice.clone())));
        assert!(!still_signed_in(Some(&alice), Some(&bob)));
        assert!(!still_signed_in(Some(&alice), None));
        assert!(!still_signed_in::<&str>(None, None));
    }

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

    #[tokio::test]
    async fn a_refused_connection_has_asked_for_nothing_and_a_lost_answer_may_have() {
        let http = client_core::api_http_client_builder().build().unwrap();
        let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ask = http.post(format!("http://{}", server.local_addr().unwrap()));
        let again = ask.try_clone().unwrap();

        let lost = tokio::join!(ask.send(), async { drop(server.accept().await) }).0;
        let lost = import_failure(&lost.unwrap_err().into());
        assert_eq!(lost, ImportFailure::NoAnswer);

        drop(server);
        let refused = import_failure(&again.send().await.unwrap_err().into());
        assert_eq!(refused, ImportFailure::Unreachable);
    }
}
