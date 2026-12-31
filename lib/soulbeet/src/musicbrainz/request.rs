//! Sends the requests that musicbrainz_rs builds. It writes http:// before every host, and
//! musicbrainz.org is asked encrypted.

use std::future::Future;

use musicbrainz_rs::entity::search::{SearchResult, Searchable};
use musicbrainz_rs::entity::{Browsable, BrowseResult};
use musicbrainz_rs::{
    ApiRequest, BrowseQuery, Error, Fetch, FetchQuery, MusicBrainzClient, Search, SearchQuery,
};
use reqwest::Response;
use serde::de::DeserializeOwned;
use serde_json::Value;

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
#[expect(clippy::disallowed_methods, reason = "The address is encrypted here.")]
pub(super) async fn get_json(
    client: &MusicBrainzClient,
    mut request: ApiRequest,
) -> Result<(Value, String), Error> {
    request.url = address(client, request.url);
    let address = request.url.clone();
    Ok((request.get_json(client).await?, address))
}

/// One attempt, for what is not answered as JSON and for who tries again in another way.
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
    use musicbrainz_rs::entity::release::Release;
    use musicbrainz_rs::Browse;

    use super::super::new_client;
    use super::*;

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
}
