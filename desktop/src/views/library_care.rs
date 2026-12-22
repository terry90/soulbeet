//! Library Care on desktop: the page of the website, asking the connected server over HTTP.

use std::future::Future;
use std::time::Duration;

use dioxus::prelude::*;
use dioxus_desktop::use_asset_handler;
use dioxus_desktop::wry::http::{header, Response};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use shared::download::{ArchivalUpgradeOutcome, TriggerArchivalUpgradeRequest};
use shared::library_care::{
    BackfillJobStatus, BackfillRequest, BatchDeleteConfirmation, BatchDeletePreview,
    BatchDeleteResult, DuplicateSelection, DuplicatesReport, LibraryAuditReport, LowBitrateQuery,
    LowBitrateReport, ReplacementConfirmation, ReplacementReview, ReplacementReviewRequest,
    TrackInspectView, TrackRetagRequest, TrackRetagResponse,
};
use shared::system::SystemReadiness;
use soulbeet_i18n::{use_i18n, Translator};
use ui::{
    care_reply, care_unreachable, percent_encode_param, CareAnswer, CareApi, CareServer,
    LibraryCarePage, PaletteCategory, PaletteCommand, TrackRetagDialog,
};

use crate::desktop_state::{desktop_cover_art_url, use_desktop_studio, DesktopServer};

/// A scan of a large library is silent for longer than other requests.
const SCAN_TIMEOUT: Duration = Duration::from_secs(600);

/// Reviewed covers come over this name, because a picture on the page cannot sign in by itself.
const REVIEWED: &str = "care-file";

#[derive(Clone)]
struct DesktopCare {
    server: Memo<DesktopServer>,
    client: Option<reqwest::Client>,
}

impl DesktopCare {
    fn new(server: Memo<DesktopServer>) -> Self {
        let client = client_core::api_http_client_builder()
            .read_timeout(SCAN_TIMEOUT)
            .build();
        Self {
            server,
            client: client.ok(),
        }
    }

    fn request(&self, path: &str, body: Option<Value>) -> Option<reqwest::RequestBuilder> {
        let server = self.server.peek().clone();
        let base = server.base_url.filter(|_| !server.offline_only)?;
        let url = format!("{}{path}", base.trim_end_matches('/'));
        let client = self.client.as_ref()?;
        let request = match body {
            Some(body) => client.post(url).json(&body),
            None => client.get(url),
        };
        Some(match server.auth {
            Some(auth) => {
                let (name, value) = auth.header_name_and_value();
                request.header(name, value)
            }
            None => request,
        })
    }

    /// The picture behind an address of [`CareServer::picture_url`], never kept on this computer.
    fn picture(&self, address: &str) -> impl Future<Output = Response<Vec<u8>>> + Send + 'static {
        let is_id = |id: &str| id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
        let request = (address.strip_prefix(&format!("/{REVIEWED}/")))
            .and_then(|ids| ids.split_once('/'))
            .filter(|(review, file)| is_id(review) && is_id(file))
            .and_then(|(review, file)| {
                self.request(
                    &format!("/api/library-care/replace/file/{review}/{file}"),
                    None,
                )
            });
        async move {
            let found = async {
                let reply = request?.send().await.ok()?.error_for_status().ok()?;
                let kind = reply.headers().get("content-type")?.to_str().ok()?;
                let kind = kind.starts_with("image/").then(|| kind.to_string())?;
                Some((kind, reply.bytes().await.ok()?.to_vec()))
            };
            let answer = Response::builder().header(header::CACHE_CONTROL, "no-store");
            match found.await {
                Some((kind, picture)) => answer.header(header::CONTENT_TYPE, kind).body(picture),
                None => answer.status(404).body(Vec::new()),
            }
            .unwrap_or_default()
        }
    }

    fn ask<T: DeserializeOwned + 'static>(&self, path: &str, body: Option<Value>) -> CareAnswer<T> {
        let request = self.request(path, body);
        Box::pin(async move {
            let request = request.ok_or_else(|| care_unreachable("no server"))?;
            let reply = request.send().await.map_err(care_unreachable)?;
            let status = reply.status().as_u16();
            care_reply(status, &reply.bytes().await.map_err(care_unreachable)?)
        })
    }

    fn get<T: DeserializeOwned + 'static>(&self, path: &str) -> CareAnswer<T> {
        self.ask(path, None)
    }

    fn post<T: DeserializeOwned + 'static>(&self, path: &str, body: Value) -> CareAnswer<T> {
        self.ask(path, Some(body))
    }
}

impl CareServer for DesktopCare {
    fn audit(&self, folder_id: Option<String>, sample: usize) -> CareAnswer<LibraryAuditReport> {
        self.post(
            "/api/library-care/audit",
            json!({ "folder_id": folder_id, "sample_limit": sample }),
        )
    }

    fn duplicates(&self, folder_id: Option<String>) -> CareAnswer<DuplicatesReport> {
        let of = folder_id
            .map(|id| format!("?folder_id={}", percent_encode_param(&id)))
            .unwrap_or_default();
        self.get(&format!("/api/library-care/duplicates{of}"))
    }

    fn review_duplicates(&self, picked: Vec<DuplicateSelection>) -> CareAnswer<BatchDeletePreview> {
        self.post(
            "/api/library-care/duplicates/preview-delete",
            json!({ "selections": picked }),
        )
    }

    fn delete_duplicates(&self, review: BatchDeleteConfirmation) -> CareAnswer<BatchDeleteResult> {
        self.post(
            "/api/library-care/duplicates/execute-delete",
            json!({ "confirmation": review }),
        )
    }

    fn low_quality(&self, query: LowBitrateQuery) -> CareAnswer<LowBitrateReport> {
        self.post("/api/library-care/low-bitrate", json!({ "query": query }))
    }

    fn upgrade(&self, req: TriggerArchivalUpgradeRequest) -> CareAnswer<ArchivalUpgradeOutcome> {
        self.post("/api/archival-upgrades/trigger", json!({ "req": req }))
    }

    fn run(&self) -> CareAnswer<Option<BackfillJobStatus>> {
        self.get("/api/library-care/backfill/status")
    }

    fn add_missing(&self, req: BackfillRequest) -> CareAnswer<BackfillJobStatus> {
        self.post("/api/library-care/backfill/start", json!({ "req": req }))
    }

    fn stop(&self) -> CareAnswer<Option<BackfillJobStatus>> {
        self.post("/api/library-care/backfill/cancel", json!({}))
    }

    fn review_files(&self, req: ReplacementReviewRequest) -> CareAnswer<ReplacementReview> {
        self.post("/api/library-care/replace/review", json!({ "req": req }))
    }

    fn replace_files(&self, review: ReplacementConfirmation) -> CareAnswer<BackfillJobStatus> {
        self.post(
            "/api/library-care/replace/start",
            json!({ "confirmation": review }),
        )
    }

    fn inspect(&self, song_id: String) -> CareAnswer<TrackInspectView> {
        let song = percent_encode_param(&song_id);
        self.get(&format!("/api/library-care/inspect/{song}"))
    }

    fn retag(&self, req: TrackRetagRequest) -> CareAnswer<TrackRetagResponse> {
        self.post("/api/library-care/retag", json!({ "req": req }))
    }

    fn readiness(&self) -> CareAnswer<SystemReadiness> {
        self.get("/api/system/readiness")
    }

    fn cover_url(&self, song_id: &str) -> Option<String> {
        desktop_cover_art_url(Some(song_id))
    }

    fn picture_url(&self, review_id: &str, file_id: &str) -> Option<String> {
        Some(format!("/{REVIEWED}/{review_id}/{file_id}"))
    }
}

/// The entry of the command search.
pub fn care_command(t: Translator) -> PaletteCommand {
    PaletteCommand {
        id: "nav.library_care".into(),
        label: t.palette_go_care().into(),
        subtitle: Some(t.palette_go_care_sub().into()),
        category: PaletteCategory::Navigation,
        shortcut: None,
        keywords: ["care", "duplicates", "artwork", "lyrics", "retag"]
            .map(String::from)
            .to_vec(),
    }
}

#[component]
pub(super) fn LibraryCareView(offline: bool) -> Element {
    let t = use_i18n();
    let studio = use_desktop_studio();
    let base = (studio.server.read().base_url.clone()).filter(|_| !offline);
    // Another account starts with a fresh page.
    let account = studio.current_user_id().unwrap_or_default();
    rsx! {
        if let Some(base) = base {
            Page { key: "{base} {account}", base }
        } else {
            p { class: "py-[16px] text-[14px] leading-[20px] text-beet-text-secondary", "{t.care_needs_server()}" }
        }
    }
}

#[component]
fn Page(base: String) -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let care = use_hook(|| DesktopCare::new(studio.server));
    let server = use_hook(|| CareApi::new(care.clone()));
    use_asset_handler(REVIEWED, move |request, responder| {
        let picture = care.picture(request.uri().path());
        spawn(async move { responder.respond(picture.await) });
    });
    let mut fixing = use_signal(|| None::<String>);
    let mut fixed = use_signal(|| 0u64);
    rsx! {
        LibraryCarePage {
            server: server.clone(),
            on_open_retag: move |song_id| fixing.set(Some(song_id)),
            // Imports, upgrades and the service status live on the website.
            on_navigate_route: move |path: String| {
                let page = format!("{}{path}", base.trim_end_matches('/'));
                if crate::auth_handoff::open_system_browser(&page).is_err() {
                    studio.show_notice(t.errors_try_again());
                }
            },
            on_toast: move |said: String| studio.show_notice(said),
            refresh_rev: fixed(),
        }
        if let Some(song_id) = fixing() {
            TrackRetagDialog {
                key: "{song_id}",
                server,
                song_id,
                on_close: move |_| fixing.set(None),
                on_saved: move |_| {
                    fixed += 1;
                    studio.show_notice(t.care_retag_updated_short());
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::models::SoulbeetAuth;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn care(base_url: Option<String>) -> (VirtualDom, DesktopCare) {
        let dom = VirtualDom::new(|| rsx! {});
        let care = dom.in_scope(ScopeId::ROOT, || {
            DesktopCare::new(Memo::new(move || DesktopServer {
                offline_only: false,
                base_url: base_url.clone(),
                auth: Some(SoulbeetAuth::SessionCookie("secret".into())),
            }))
        });
        (dom, care)
    }

    /// Answers one request with `reply` and tells its head and its body.
    async fn answer(listener: TcpListener, status: &str, reply: Value) -> (String, Value) {
        let (mut client, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(client.read_u8().await.unwrap());
        }
        let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
        let length = (head
            .lines()
            .find_map(|l| l.strip_prefix("content-length: ")))
        .map_or(0, |n| n.parse().unwrap());
        let mut body = vec![0; length];
        client.read_exact(&mut body).await.unwrap();
        let reply = reply.to_string();
        let answer = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        );
        client.write_all(answer.as_bytes()).await.unwrap();
        (head, serde_json::from_slice(&body).unwrap_or_default())
    }

    #[tokio::test]
    async fn a_replacement_sends_the_reviewed_files_only_and_keeps_the_refusal() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (dom, care) = care(Some(format!("http://{}/", listener.local_addr().unwrap())));
        let refusal = json!({
            "message": "changed", "code": 409,
            "data": { "ServerError": { "message": "changed", "code": 409, "details": { "code": "delete_changed_since_preview" } } },
        });
        let server = tokio::spawn(answer(listener, "409 Conflict", refusal));
        let asked = dom.in_scope(ScopeId::ROOT, || {
            care.replace_files(ReplacementConfirmation {
                review_id: "review-1".into(),
                file_ids: vec!["file-2".into()],
            })
        });
        let refused = asked.await.unwrap_err();
        let (head, body) = server.await.unwrap();
        assert!(
            head.starts_with("post /api/library-care/replace/start "),
            "{head}"
        );
        assert!(head.contains("\r\ncookie: auth_token=secret\r\n"), "{head}");
        assert_eq!(
            body,
            json!({ "confirmation": { "review_id": "review-1", "file_ids": ["file-2"] } })
        );
        let ServerFnError::ServerError {
            details: Some(details),
            ..
        } = refused
        else {
            panic!("{refused:?}");
        };
        assert_eq!(details["code"], "delete_changed_since_preview");
    }

    #[tokio::test]
    async fn a_reviewed_cover_is_fetched_signed_in_and_nothing_else_is() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (dom, care) = care(Some(format!("http://{}", listener.local_addr().unwrap())));
        let address = care.picture_url("0b7e-41", "3").unwrap();
        let picture = dom.in_scope(ScopeId::ROOT, || care.picture(&address));
        let server = tokio::spawn(async move {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(client.read_u8().await.unwrap());
            }
            let answer = b"HTTP/1.1 200 OK\r\nContent-Type: image/jpeg\r\nContent-Length: 4\r\nConnection: close\r\n\r\nJPEG";
            client.write_all(answer).await.unwrap();
            String::from_utf8(head).unwrap().to_ascii_lowercase()
        });
        let picture = picture.await;
        assert_eq!(
            (picture.status().as_u16(), &picture.body()[..]),
            (200, &b"JPEG"[..])
        );
        assert_eq!(picture.headers()[header::CONTENT_TYPE], "image/jpeg");
        assert_eq!(picture.headers()[header::CACHE_CONTROL], "no-store");
        let head = server.await.unwrap();
        assert!(
            head.starts_with("get /api/library-care/replace/file/0b7e-41/3 "),
            "{head}"
        );
        assert!(head.contains("\r\ncookie: auth_token=secret\r\n"), "{head}");

        for other in ["/care-file/a/../../retag", "/care-file/a", "/cover-art/a/3"] {
            let refused = dom.in_scope(ScopeId::ROOT, || care.picture(other)).await;
            assert_eq!(refused.status().as_u16(), 404, "{other}");
        }
    }

    #[tokio::test]
    async fn without_a_server_nothing_is_asked() {
        let (dom, care) = care(None);
        let asked = dom.in_scope(ScopeId::ROOT, || care.audit(None, 50));
        assert!(matches!(asked.await, Err(ServerFnError::Request(_))));
    }
}
