//! Catalog covers on desktop. A picture on the page cannot sign in, so the address a row asks for
//! is answered here, with the listener's session.

use std::sync::Arc;

use client_core::SoulbeetCore;
use dioxus::prelude::*;
use dioxus_desktop::use_asset_handler;
use dioxus_desktop::wry::http::{header, Response, StatusCode};
use shared::catalog_cover::catalog_cover_of;
use ui::ServerKeepsCovers;

use crate::desktop_state::DesktopStudio;

/// Lets catalog rows take their covers from the server, when it keeps them.
pub fn use_catalog_covers(studio: DesktopStudio) {
    let bootstrap = studio.bootstrap;
    let kept = use_memo(move || {
        let told = bootstrap.read();
        told.as_ref().is_some_and(|told| told.capabilities.catalog_covers)
    });
    use_context_provider(|| ServerKeepsCovers(kept.into()));
    // A row asks for `/api/catalog/cover/…`, which the webview hands to the handler of `api`.
    let core = studio.core;
    use_asset_handler("api", move |request, responder| {
        let address = request.uri().path_and_query();
        let address = address.map(|address| address.as_str().to_string());
        let core = core.peek().clone();
        tokio::spawn(async move {
            responder.respond(picture(core, &address.unwrap_or_default()).await)
        });
    });
}

/// The picture behind a row's address, or nothing found.
async fn picture(core: Option<Arc<SoulbeetCore>>, address: &str) -> Response<Vec<u8>> {
    let found = async {
        let (release, group) = catalog_cover_of(address)?;
        core?.catalog_cover(release, group).await.ok()?
    };
    match found.await {
        Some(cover) => Response::builder()
            .header(header::CONTENT_TYPE, cover.content_type)
            .header(header::CACHE_CONTROL, "private, max-age=86400")
            .body(cover.bytes),
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Vec::new()),
    }
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use client_core::models::{ClientConfig, DevicePlatform, SoulbeetAuth};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    const RELEASE: &str = "49cb7f86-ab04-4108-a527-3b73e2961584";

    /// Answers one request with `reply` and tells its head.
    async fn answer(listener: TcpListener, reply: &'static str) -> String {
        let (mut client, _) = listener.accept().await.unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(client.read_u8().await.unwrap());
        }
        client.write_all(reply.as_bytes()).await.unwrap();
        String::from_utf8(head).unwrap()
    }

    #[tokio::test]
    async fn a_row_of_the_app_gets_its_cover_with_the_listeners_session() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}", listener.local_addr().unwrap());
        let asked = tokio::spawn(answer(
            listener,
            "HTTP/1.1 200 OK\r\ncontent-type: image/png\r\ncontent-length: 7\r\n\r\npicture",
        ));
        let dir = tempfile::tempdir().unwrap();
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("mirror.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(server),
            soulbeet_auth: Some(SoulbeetAuth::Bearer("token".into())),
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: Default::default(),
        })
        .await
        .unwrap();
        let core = Some(Arc::new(core));

        let address = format!("/api/catalog/cover/{RELEASE}");
        let shown = picture(core.clone(), &address).await;

        assert_eq!(shown.status(), StatusCode::OK);
        assert_eq!(shown.headers()[header::CONTENT_TYPE], "image/png");
        assert_eq!(shown.body(), b"picture");
        let head = asked.await.unwrap().to_ascii_lowercase();
        assert!(head.starts_with(&format!("get {address} ")), "{head}");
        assert!(head.contains("authorization: bearer token"), "{head}");

        for (core, address) in [(core, "/api/cover-art/al-1"), (None, address.as_str())] {
            let shown = picture(core, address).await;
            assert_eq!(shown.status(), StatusCode::NOT_FOUND, "{address}");
        }
    }
}
