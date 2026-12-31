//! Sends the requests that musicbrainz_rs builds. It writes http:// before every host, and
//! musicbrainz.org is asked encrypted.

use std::future::Future;

use musicbrainz_rs::entity::search::{SearchResult, Searchable};
use musicbrainz_rs::entity::{Browsable, BrowseResult};
use musicbrainz_rs::{
    ApiRequest, BrowseQuery, Error, Fetch, FetchQuery, MusicBrainzClient, Search, SearchQuery,
};
use reqwest::{Response, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::http::ask_musicbrainz;

pub(super) const OFFICIAL_HOST: &str = "musicbrainz.org";

/// In place of `execute_with_client`.
pub(super) trait Ask {
    type Answer: DeserializeOwned;

    fn request(&self, client: &MusicBrainzClient) -> ApiRequest;

    fn ask(
        &self,
        client: &MusicBrainzClient,
    ) -> impl Future<Output = Result<Self::Answer, Error>> + Send {
        get(client, self.request(client))
    }
}

impl<T: Clone + Fetch + DeserializeOwned> Ask for FetchQuery<T> {
    type Answer = T;

    fn request(&self, client: &MusicBrainzClient) -> ApiRequest {
        self.as_api_request(client)
    }
}

impl<T: Clone + Search + Searchable + DeserializeOwned> Ask for SearchQuery<T> {
    type Answer = SearchResult<T>;

    fn request(&self, client: &MusicBrainzClient) -> ApiRequest {
        self.as_api_request(client)
    }
}

impl<T: Clone + Fetch + Browsable + DeserializeOwned> Ask for BrowseQuery<T> {
    type Answer = BrowseResult<T>;

    fn request(&self, client: &MusicBrainzClient) -> ApiRequest {
        self.as_api_request(client)
    }
}

pub(super) async fn get<T: DeserializeOwned>(
    client: &MusicBrainzClient,
    request: ApiRequest,
) -> Result<T, Error> {
    let (answer, address) = get_json(client, request).await?;
    ApiRequest::parse_json(answer, &address)
}

/// The answer as it came, and the address that was asked for it.
pub(super) async fn get_json(
    client: &MusicBrainzClient,
    request: ApiRequest,
) -> Result<(Value, String), Error> {
    let address = address(client, request.url.clone());
    let answer = send_until_let_in(client, request).await?;
    if answer.status() == StatusCode::SERVICE_UNAVAILABLE {
        return Err(Error::MaxRetriesExceeded);
    }
    Ok((answer.json().await?, address))
}

/// In place of the retries of musicbrainz_rs, whose times rarely meet the moment in which
/// MusicBrainz lets requests in, and which panic without a `Retry-After`.
#[expect(clippy::disallowed_methods, reason = "The address is encrypted here.")]
pub(super) async fn send_until_let_in(
    client: &MusicBrainzClient,
    mut request: ApiRequest,
) -> Result<Response, reqwest::Error> {
    request.url = address(client, request.url);
    let is_official = is_official(&client.musicbrainz_domain);
    let turn = || client.wait_for_ratelimit();
    let send = || request.send_raw(client);
    ask_musicbrainz(is_official, client.max_retries, turn, send).await
}

/// One attempt, for who tries again in another way.
#[expect(clippy::disallowed_methods, reason = "The address is encrypted here.")]
pub(super) async fn send(
    client: &MusicBrainzClient,
    mut request: ApiRequest,
) -> Result<Response, reqwest::Error> {
    request.url = address(client, request.url);
    client.wait_for_ratelimit().await;
    request.send_raw(client).await
}

/// Whether `host` belongs to MusicBrainz. A mirror is asked as it is, since many have no
/// certificate.
pub(super) fn is_official(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host == OFFICIAL_HOST || host.ends_with(".musicbrainz.org")
}

fn address(client: &MusicBrainzClient, url: String) -> String {
    match url.strip_prefix("http://") {
        Some(rest) if is_official(&client.musicbrainz_domain) => format!("https://{rest}"),
        _ => url,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU16, Ordering};
    use std::sync::Mutex;

    use musicbrainz_rs::entity::release::Release;
    use musicbrainz_rs::Browse;
    use serde_json::json;

    use super::super::{client_over, new_client};
    use super::*;
    use crate::test_http::{serve_fn, Reply, Seen, WebHost};

    fn addresses(host: Option<&str>) -> [String; 4] {
        let client = &new_client(host);
        let search = Release::search("query=a".into()).request(client);
        let fetch = Release::fetch().id("b").request(client);
        let browse = Release::browse().by_recording("c").request(client);
        let own = format!("http://{}/url?resource=d", client.api_root());
        [search.url, fetch.url, browse.url, own].map(|url| address(client, url))
    }

    #[test]
    fn musicbrainz_is_asked_encrypted_and_a_mirror_as_it_was_set() {
        for (host, start) in [
            (None, "https://musicbrainz.org/ws/2/"),
            (Some("musicbrainz.org"), "https://musicbrainz.org/ws/2/"),
            (Some("MusicBrainz.org"), "https://MusicBrainz.org/ws/2/"),
            (
                Some("beta.musicbrainz.org"),
                "https://beta.musicbrainz.org/ws/2/",
            ),
            (Some("mirror.lan:5000"), "http://mirror.lan:5000/ws/2/"),
            (
                Some("notmusicbrainz.org"),
                "http://notmusicbrainz.org/ws/2/",
            ),
        ] {
            let addresses = addresses(host);
            assert!(
                addresses.iter().all(|url| url.starts_with(start)),
                "{addresses:?}"
            );
        }
    }

    /// Such as a proxy sends.
    #[tokio::test]
    async fn a_refusal_that_names_no_pause_is_asked_again() {
        let refused_once = || {
            let tries = AtomicU16::new(0);
            move |_: &Seen| Reply {
                status: [503, 200][tries.fetch_add(1, Ordering::SeqCst) as usize],
                body: "{}".into(),
            }
        };
        let web = WebHost::serve("musicbrainz.org", refused_once());
        let (mirror, seen) = serve_fn(refused_once());
        let ask = async |http, host| {
            let mut client = client_over(http, host);
            client.drop_ratelimit();
            let request = ApiRequest::new(format!("http://{}/genre/a", client.api_root()));
            get_json(&client, request).await.unwrap().0
        };
        let mirror = mirror.strip_prefix("http://");
        let answers = tokio::join!(
            ask(web.client(), None),
            ask(reqwest::Client::builder(), mirror)
        );
        assert_eq!(answers, (json!({}), json!({})));
        let between = |seen: &Mutex<Vec<Seen>>| {
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 2);
            (seen[1].at - seen[0].at).as_millis()
        };
        let (official, mirror) = (between(&web.seen), between(&seen));
        assert!(official >= 1400, "{official} ms");
        assert!((980..official).contains(&mirror), "{mirror} ms");
    }
}
