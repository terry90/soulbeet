//! Covers of catalog releases, from the copy the server keeps.

use std::time::Duration;

use reqwest::{header::CONTENT_TYPE, StatusCode};
use shared::catalog_cover::catalog_cover_path;

use crate::{CoreError, CoreResult, SoulbeetCore};

/// Longer than the server waits for the archive, twice over.
const COVER_WAIT: Duration = Duration::from_secs(35);

/// A small front cover.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogCover {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

impl SoulbeetCore {
    /// The front cover of a release, else of its group. None when there is none, or `release_mbid`
    /// is no release. Only for a server whose capabilities name `catalog_covers`.
    pub async fn catalog_cover(
        &self,
        release_mbid: &str,
        release_group_mbid: Option<&str>,
    ) -> CoreResult<Option<CatalogCover>> {
        let Some(path) = catalog_cover_path(release_mbid, release_group_mbid) else {
            return Ok(None);
        };
        if self.is_offline_only() {
            return Err(CoreError::Offline("this needs the server".into()));
        }
        let base = self
            .config
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let url = format!("{}{path}", base.trim_end_matches('/'));
        let mut request = self.sync.http.get(url).timeout(COVER_WAIT);
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, value) = auth.header_name_and_value();
            request = request.header(name, value);
        }
        let response = request.send().await?;
        let status = response.status();
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        let content_type = (response.headers().get(CONTENT_TYPE))
            .and_then(|kind| kind.to_str().ok())
            .filter(|kind| status.is_success() && kind.starts_with("image/"))
            .map(str::to_string)
            .ok_or_else(|| CoreError::ServerHttp {
                status: status.as_u16(),
                body: "no picture".into(),
            })?;
        Ok(Some(CatalogCover {
            content_type,
            bytes: response.bytes().await?.to_vec(),
        }))
    }
}
#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::extract::{Path, RawQuery};
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::response::{IntoResponse, Response};
    use axum::routing::get;
    use axum::Router;
    use tempfile::TempDir;

    use super::*;
    use crate::models::{ClientConfig, DevicePlatform, SoulbeetAuth};

    const RELEASE: &str = "49cb7f86-ab04-4108-a527-3b73e2961584";
    const GROUP: &str = "1b022e01-4da6-387b-8658-8678046e4cef";
    const BARE: &str = "00000000-0000-4000-8000-000000000001";
    const BUSY: &str = "00000000-0000-4000-8000-000000000002";
    const PAGE: &str = "00000000-0000-4000-8000-000000000003";

    async fn core(
        dir: &TempDir,
        asked: Arc<Mutex<Vec<String>>>,
        offline_only: bool,
    ) -> SoulbeetCore {
        let route = get(
            move |Path(release): Path<String>, RawQuery(query): RawQuery, headers: HeaderMap| {
                let asked = asked.clone();
                async move {
                    assert_eq!(headers[header::COOKIE], "auth_token=cookie");
                    asked.lock().unwrap().push(format!("{release} {query:?}"));
                    answer(&release)
                }
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/music/", listener.local_addr().unwrap());
        let router = Router::new().nest(
            "/music",
            Router::new().route("/api/catalog/cover/{release}", route),
        );
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("mirror.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(server),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("cookie".into())),
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only,
            cache_policy: Default::default(),
        })
        .await
        .unwrap()
    }

    fn answer(release: &str) -> Response {
        match release {
            RELEASE => ([(header::CONTENT_TYPE, "image/jpeg")], "picture").into_response(),
            BUSY => StatusCode::SERVICE_UNAVAILABLE.into_response(),
            // What a server that keeps no covers answers: its web page.
            PAGE => ([(header::CONTENT_TYPE, "text/html")], "<html>").into_response(),
            _ => StatusCode::NOT_FOUND.into_response(),
        }
    }

    #[tokio::test]
    async fn a_cover_is_asked_of_the_server_as_the_signed_in_listener() {
        let dir = TempDir::new().unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let core = core(&dir, asked.clone(), false).await;

        let cover = core.catalog_cover(RELEASE, Some(GROUP)).await.unwrap();
        let expected = CatalogCover {
            content_type: "image/jpeg".into(),
            bytes: b"picture".to_vec(),
        };
        assert_eq!(cover, Some(expected));
        assert_eq!(core.catalog_cover(BARE, None).await.unwrap(), None);
        assert_eq!(
            core.catalog_cover("deezer:album:3", None).await.unwrap(),
            None
        );
        for release in [BUSY, PAGE] {
            assert!(
                core.catalog_cover(release, None).await.is_err(),
                "{release}"
            );
        }
        assert_eq!(
            asked.lock().unwrap()[..2],
            [
                format!("{RELEASE} Some(\"group={GROUP}\")"),
                format!("{BARE} None")
            ]
        );
        assert_eq!(asked.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn offline_only_asks_for_no_cover() {
        let dir = TempDir::new().unwrap();
        let asked = Arc::new(Mutex::new(Vec::new()));
        let core = core(&dir, asked.clone(), true).await;

        let cover = core.catalog_cover(RELEASE, None).await;

        assert!(matches!(cover, Err(CoreError::Offline(_))));
        assert!(asked.lock().unwrap().is_empty());
    }
}
