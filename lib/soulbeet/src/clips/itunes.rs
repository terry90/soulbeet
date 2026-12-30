//! The search of the iTunes Store, which is open to everybody and asks to be used sparingly.

use std::time::Duration;

use async_trait::async_trait;
use itertools::Itertools;
use reqwest::redirect::Policy;
use reqwest::StatusCode;
use serde::Deserialize;
use shared::clips::{ClipAddress, ClipRegion};
use url::Url;

use super::{ClipError, ClipLookup, ClipRow, Wording};
use crate::playlist_import::read_bounded_bytes;
use crate::polite::USER_AGENT;
use crate::traits::ClipSource;

const API: &str = "https://itunes.apple.com";
const TIMEOUT: Duration = Duration::from_secs(6);
/// The most that Apple gives.
const LIMIT: &str = "200";
/// About ten times what it sends for that many songs.
const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;
const CLIP_HOSTS: &[&str] = &[".itunes.apple.com", ".mzstatic.com"];

pub struct Itunes {
    http: reqwest::Client,
    base_url: String,
}

impl Itunes {
    pub fn new() -> Result<Self, reqwest::Error> {
        Self::at(API)
    }

    pub(super) fn at(base_url: &str) -> Result<Self, reqwest::Error> {
        let http = reqwest::Client::builder()
            .user_agent(USER_AGENT)
            // It would be a second request, with the words of the listener for another host.
            .redirect(Policy::none())
            .timeout(TIMEOUT);
        Ok(Self {
            http: http.build()?,
            base_url: base_url.to_string(),
        })
    }
}

#[async_trait]
impl ClipSource for Itunes {
    async fn find(
        &self,
        lookup: &ClipLookup,
        region: ClipRegion,
    ) -> Result<Vec<ClipRow>, ClipError> {
        let (path, key, value) = match lookup {
            ClipLookup::Barcode(barcode) => ("lookup", "upc", barcode),
            ClipLookup::Words(words) => ("search", "term", words),
        };
        let request = self.http.get(format!("{}/{path}", self.base_url)).query(&[
            (key, value.as_str()),
            ("country", region.code()),
            ("media", "music"),
            ("entity", "song"),
            ("limit", LIMIT),
        ]);
        // Without its URL, which has what the listener typed.
        let unavailable = |error: reqwest::Error| {
            tracing::debug!("No previews from Apple: {}", error.without_url());
            ClipError::Unavailable
        };
        let answer = request.send().await.map_err(unavailable)?;
        match answer.status() {
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => Err(ClipError::Refused),
            status if status.is_success() => {
                let body = read_bounded_bytes(answer, MAX_ANSWER_BYTES).await;
                let mut rows = parse(&body.map_err(|_| ClipError::Unavailable)?)?;
                for row in &mut rows {
                    row.address = row.address.take().filter(is_of_apple);
                }
                Ok(rows)
            }
            status => {
                tracing::debug!("No previews from Apple: HTTP {}", status.as_u16());
                Err(ClipError::Unavailable)
            }
        }
    }
}

fn is_of_apple(address: &ClipAddress) -> bool {
    Url::parse(address.reveal()).is_ok_and(|url| {
        let is_known = |host: &str| CLIP_HOSTS.iter().any(|known| host.ends_with(known));
        url.scheme() == "https" && url.host_str().is_some_and(is_known)
    })
}

#[derive(Deserialize)]
struct Answer {
    results: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Track {
    kind: String,
    track_id: u64,
    collection_id: u64,
    artist_name: String,
    track_name: String,
    collection_name: String,
    collection_artist_name: Option<String>,
    disc_number: u32,
    disc_count: u32,
    track_number: u32,
    track_count: u32,
    release_date: Option<String>,
    track_time_millis: Option<u32>,
    track_explicitness: Option<String>,
    collection_explicitness: Option<String>,
    country: String,
    preview_url: Option<String>,
}

/// The songs and videos of an answer. A row that lacks a fact, like the release itself, is left out.
pub(super) fn parse(body: &[u8]) -> Result<Vec<ClipRow>, ClipError> {
    let answer: Answer = serde_json::from_slice(body).map_err(|_| ClipError::Unavailable)?;
    let tracks = answer
        .results
        .into_iter()
        .filter_map(|row| Track::deserialize(row).ok());
    Ok(tracks.map(ClipRow::from).collect())
}

impl From<Track> for ClipRow {
    fn from(track: Track) -> Self {
        let country = track.country;
        Self {
            id: track.track_id,
            release: track.collection_id,
            is_video: track.kind != "song",
            region: ClipRegion::all().find(|region| region.long_code() == country),
            artist: track.artist_name,
            title: track.track_name,
            album: one_line(&track.collection_name),
            album_artist: track.collection_artist_name,
            disc: track.disc_number,
            disc_count: track.disc_count,
            position: track.track_number,
            track_count: track.track_count,
            year: (track.release_date).and_then(|date| Some(date.get(..4)?.to_string())),
            duration_ms: track.track_time_millis.filter(|ms| *ms > 0),
            words: wording(track.track_explicitness.as_deref()),
            album_words: wording(track.collection_explicitness.as_deref()),
            address: track.preview_url.map(ClipAddress::new),
        }
    }
}

/// Without what breaks a line or turns the direction of the text around it.
fn one_line(name: &str) -> String {
    let is_turning = |c: char| matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let name = name.replace(is_turning, "").replace(char::is_control, " ");
    name.split_whitespace().join(" ")
}

fn wording(said: Option<&str>) -> Wording {
    match said {
        Some("explicit") => Wording::Explicit,
        Some("cleaned") => Wording::Clean,
        _ => Wording::Plain,
    }
}
