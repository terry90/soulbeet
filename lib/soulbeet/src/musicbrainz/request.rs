//! Sends the requests that musicbrainz_rs builds. It writes http:// before every host, and
//! musicbrainz.org is asked encrypted.

use std::future::Future;

use musicbrainz_rs::entity::search::{SearchResult, Searchable};
use musicbrainz_rs::entity::{Browsable, BrowseResult};
use musicbrainz_rs::{
    ApiRequest, BrowseQuery, Error, Fetch, FetchQuery, MusicBrainzClient, Search, SearchQuery,
};
use serde::de::DeserializeOwned;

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
    mut request: ApiRequest,
) -> Result<T, Error> {
    request.url = address(client, request.url);
    request.get(client).await
}

/// A mirror is asked as it is, since many have no certificate.
fn address(client: &MusicBrainzClient, url: String) -> String {
    let host = client.musicbrainz_domain.as_str();
    let is_official = host == "musicbrainz.org" || host.ends_with(".musicbrainz.org");
    match url.strip_prefix("http://") {
        Some(rest) if is_official => format!("https://{rest}"),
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
