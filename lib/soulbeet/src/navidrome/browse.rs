//! Navidrome client methods for library scanning with options, artist lookup, and browsing
//! songs/albums with genre and timestamp metadata.

use serde::Deserialize;
use shared::navidrome::{LibrarySongItem, LibrarySongsPage, LibrarySongsQuery};
use tracing::info;

use super::client::{found, native_failure, parse, NavidromeClient, SONG_PAGE};
use super::error::{NavidromeError, Result};
use super::models::{
    ArtistBody, BrowseAlbumList2Body, NamedGenre, NativeBrowseSong, Participants, PingBody,
    SubsonicArtistWithAlbums, SubsonicBrowseAlbum,
};

fn null_as_default<'de, D, T>(deserializer: D) -> std::result::Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

/// Internal native `GET /api/song` row mapped into [`LibrarySongItem`].
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct NativeLibrarySong {
    id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    title: String,
    #[serde(default, deserialize_with = "null_as_default")]
    artist: String,
    #[serde(default, deserialize_with = "null_as_default")]
    artist_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    album: String,
    #[serde(default, deserialize_with = "null_as_default")]
    album_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    duration: f64,
    #[serde(default, deserialize_with = "null_as_default")]
    track_number: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    year: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    genre: String,
    #[serde(default, deserialize_with = "null_as_default")]
    genres: Vec<NamedGenre>,
    #[serde(default, deserialize_with = "null_as_default")]
    bit_rate: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    suffix: String,
    #[serde(default, deserialize_with = "null_as_default")]
    starred: bool,
    #[serde(default, deserialize_with = "null_as_default")]
    rating: i64,
    #[serde(default, deserialize_with = "null_as_default")]
    play_count: i64,
    #[serde(default, alias = "coverArt")]
    cover_art_id: Option<String>,
    #[serde(default)]
    created_at: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    participants: Participants,
}

impl From<NativeLibrarySong> for LibrarySongItem {
    fn from(song: NativeLibrarySong) -> Self {
        let non_empty = |s: String| {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        };
        let artist_id = non_empty(song.artist_id)
            .or_else(|| {
                song.participants
                    .artist
                    .into_iter()
                    .find_map(|p| non_empty(p.id))
            })
            .or_else(|| {
                song.participants
                    .albumartist
                    .into_iter()
                    .find_map(|p| non_empty(p.id))
            });
        let album_id = non_empty(song.album_id);
        let genre = non_empty(song.genre).or_else(|| {
            song.genres
                .into_iter()
                .find_map(|g| non_empty(g.name))
        });
        let suffix = non_empty(song.suffix);
        let duration = if song.duration.is_finite() && song.duration > 0.0 {
            (song.duration.round() as u64).min(u64::from(u32::MAX)) as u32
        } else {
            0
        };
        let cover_art_id = song
            .cover_art_id
            .and_then(non_empty)
            .or_else(|| (!song.id.trim().is_empty()).then(|| song.id.clone()));
        let created = song.created_at.and_then(non_empty);

        Self {
            id: song.id,
            title: song.title,
            artist: song.artist,
            artist_id,
            album: song.album,
            album_id,
            duration,
            track_number: u32::try_from(song.track_number).ok().filter(|&n| n > 0),
            year: u32::try_from(song.year).ok().filter(|&n| n > 0),
            genre,
            bit_rate: u32::try_from(song.bit_rate).ok().filter(|&n| n > 0),
            suffix,
            starred: song.starred,
            user_rating: u8::try_from(song.rating)
                .ok()
                .filter(|r| (1..=5).contains(r)),
            play_count: u64::try_from(song.play_count).ok().filter(|&n| n > 0),
            cover_art_id,
            created,
        }
    }
}

/// A page of `list_browse_songs`: its songs (carrying `genre`, `genres` and `created_at`), and
/// how many matching songs Navidrome counted in `X-Total-Count`.
#[derive(Debug)]
pub struct BrowseSongPage {
    pub songs: Vec<NativeBrowseSong>,
    pub total: u64,
}

impl NavidromeClient {
    /// `startScan` as a form post, passing `fullScan=true` when `full_scan` is set
    /// (`server/subsonic/library_scanning.go:48`).
    pub async fn start_scan_options(&self, full_scan: bool) -> Result<()> {
        let params: &[(&str, &str)] = if full_scan {
            &[("fullScan", "true")]
        } else {
            &[]
        };
        let _: PingBody = self.post_form("startScan", params).await?;
        Ok(())
    }

    /// `getArtist` with its albums, as this user sees the artist; `Ok(None)` on `DATA_NOT_FOUND`
    /// (`server/subsonic/browsing.go:165-186`).
    pub async fn get_artist(&self, id: &str) -> Result<Option<SubsonicArtistWithAlbums>> {
        let Some(body) = found(self.get::<ArtistBody>("getArtist", &[("id", id)]).await)? else {
            return Ok(None);
        };
        let artist = body
            .artist
            .ok_or_else(|| NavidromeError::Parse("getArtist answered without an artist".into()))?;
        if artist.artist.id != id {
            return Err(NavidromeError::Parse(format!(
                "Navidrome answered another artist for {id}"
            )));
        }
        Ok(Some(artist))
    }

    /// Songs from `GET /api/song` rows `start` to `end` (exclusive) with `genre`, `genres` and
    /// `createdAt`. When `include_missing` is false, sends `missing=false`; when true, omits the
    /// `missing` filter so both present and missing songs are returned.
    pub async fn list_browse_songs(
        &self,
        start: u32,
        end: u32,
        include_missing: bool,
    ) -> Result<BrowseSongPage> {
        let missing = (!include_missing).then_some(false);
        self.list_browse_songs_filtered(start, end, missing).await
    }

    /// Every song in a complete listing, checked against Navidrome's count.
    pub async fn all_browse_songs(&self, include_missing: bool) -> Result<BrowseSongPage> {
        let missing = (!include_missing).then_some(false);
        self.all_browse_songs_filtered(missing).await
    }

    /// `GET /api/song` rows `start` to `end` (exclusive), optionally filtered by `missing`
    /// (`Some(false)` -> `missing=false`, `Some(true)` -> `missing=true`, `None` -> omitted).
    pub async fn list_browse_songs_filtered(
        &self,
        start: u32,
        end: u32,
        missing: Option<bool>,
    ) -> Result<BrowseSongPage> {
        let mut page = self.browse_song_page(start, end, missing).await?;
        self.resolve_library_paths(page.songs.iter_mut().map(|row| &mut row.song))
            .await;
        Ok(page)
    }

    async fn browse_song_page(
        &self,
        start: u32,
        end: u32,
        missing: Option<bool>,
    ) -> Result<BrowseSongPage> {
        let url = self.base_url.join("api/song")?;
        let mut query = vec![
            ("_start", start.to_string()),
            ("_end", end.to_string()),
            ("_sort", "recently_added".to_string()),
            ("_order", "ASC".to_string()),
        ];
        if let Some(m) = missing {
            query.push(("missing", if m { "true" } else { "false" }.to_string()));
        }
        let resp = self
            .native_request(self.client.get(url).query(&query))
            .await?;
        if !resp.status().is_success() {
            return Err(native_failure("List songs", resp).await);
        }
        let total = resp
            .headers()
            .get("x-total-count")
            .and_then(|count| count.to_str().ok()?.parse().ok())
            .ok_or_else(|| {
                NavidromeError::Parse("Navidrome listed songs without a valid X-Total-Count".into())
            })?;
        let songs = resp.json().await.map_err(parse)?;
        Ok(BrowseSongPage { songs, total })
    }

    /// Offset pages can shift as the scanner changes the library. Never hand a partial
    /// catalog to callers that use absence to decide which files can be removed.
    pub async fn all_browse_songs_filtered(&self, missing: Option<bool>) -> Result<BrowseSongPage> {
        let mut songs = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut expected = None;
        let mut start = 0u32;
        let inconsistent =
            |reason: &str| NavidromeError::Parse(format!("Inconsistent song pages: {reason}"));
        loop {
            let end = start
                .checked_add(SONG_PAGE)
                .ok_or_else(|| inconsistent("page overflow"))?;
            let page = self.browse_song_page(start, end, missing).await?;
            let total = *expected.get_or_insert(page.total);
            if total != page.total {
                return Err(inconsistent("total changed during the listing"));
            }
            let expected_rows = total.saturating_sub(u64::from(start)).min(SONG_PAGE.into());
            if page.songs.len() as u64 != expected_rows {
                return Err(inconsistent("row count differs from the reported total"));
            }
            for song in page.songs {
                if song.song.id.trim().is_empty() || !seen.insert(song.song.id.clone()) {
                    return Err(inconsistent("empty or repeated song ID"));
                }
                songs.push(song);
            }
            if songs.len() as u64 == total {
                self.resolve_library_paths(songs.iter_mut().map(|row| &mut row.song))
                    .await;
                return Ok(BrowseSongPage { songs, total });
            }
            start = end;
        }
    }

    /// Every album from `getAlbumList2` (`alphabeticalByName`, paged 500 at a time), carrying
    /// `created`, `played` and `genres` alongside `SubsonicAlbum`.
    pub async fn all_browse_albums(&self) -> Result<Vec<SubsonicBrowseAlbum>> {
        let mut all_albums = Vec::new();
        let mut offset = 0u32;
        let page_size = 500;

        loop {
            let offset_str = offset.to_string();
            let size_str = page_size.to_string();
            let body: BrowseAlbumList2Body = self
                .get(
                    "getAlbumList2",
                    &[
                        ("type", "alphabeticalByName"),
                        ("size", &size_str),
                        ("offset", &offset_str),
                    ],
                )
                .await?;

            let albums = body.album_list.map(|al| al.album).unwrap_or_default();
            let count = albums.len();
            all_albums.extend(albums);

            if count < page_size as usize {
                break;
            }
            offset += page_size;
        }

        info!("Fetched {} browse albums from Navidrome", all_albums.len());
        Ok(all_albums)
    }

    /// Queries Navidrome's native `GET /api/song` endpoint with server-side sorting, filtering,
    /// search, and pagination, returning mapped [`LibrarySongItem`] rows plus the `X-Total-Count`.
    pub async fn query_library_songs(
        &self,
        query: &LibrarySongsQuery,
    ) -> Result<LibrarySongsPage> {
        let url = self.base_url.join("api/song")?;
        let clamped_limit = query.limit.clamp(1, 200);
        let end = u64::from(query.offset) + u64::from(clamped_limit);
        let order = if query.ascending { "ASC" } else { "DESC" };

        let mut params = vec![
            ("_start", query.offset.to_string()),
            ("_end", end.to_string()),
            ("_sort", query.sort.as_navidrome_sort().to_string()),
            ("_order", order.to_string()),
            ("missing", "false".to_string()),
        ];

        if let Some(q) = query
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            params.push(("title", q.to_string()));
        }

        if query.starred_only {
            params.push(("starred", "true".to_string()));
        }

        let resp = self
            .native_request(self.client.get(url).query(&params))
            .await?;
        if !resp.status().is_success() {
            return Err(native_failure("Query library songs", resp).await);
        }

        let header_total = resp
            .headers()
            .get("x-total-count")
            .and_then(|v| v.to_str().ok()?.trim().parse::<u64>().ok());

        let raw_songs: Vec<NativeLibrarySong> = resp.json().await.map_err(parse)?;
        let songs: Vec<LibrarySongItem> = raw_songs.into_iter().map(LibrarySongItem::from).collect();
        let total = header_total
            .unwrap_or_else(|| u64::from(query.offset).saturating_add(songs.len() as u64));

        Ok(LibrarySongsPage { songs, total })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::navidrome::NavidromeClientBuilder;
    use crate::test_http::{serve, serve_with_headers, Reply};

    fn client(base_url: &str) -> NavidromeClient {
        NavidromeClientBuilder::new()
            .base_url(base_url)
            .username("alice")
            .password("secret-password")
            .build()
            .unwrap()
    }

    const OK: &str = r#"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#;

    #[tokio::test]
    async fn start_scan_options_sends_full_scan_only_when_requested() {
        let (url, seen) = serve(vec![
            Reply {
                status: 200,
                body: OK.into(),
            },
            Reply {
                status: 200,
                body: OK.into(),
            },
        ]);
        let navi = client(&url);
        navi.start_scan_options(false).await.unwrap();
        navi.start_scan_options(true).await.unwrap();

        let requests = seen.lock().unwrap();
        assert_eq!(requests[0].method, "POST");
        assert_eq!(requests[0].target, "/rest/startScan");
        assert!(!requests[0].body.contains("fullScan"));

        assert_eq!(requests[1].method, "POST");
        assert_eq!(requests[1].target, "/rest/startScan");
        assert!(
            requests[1].body.split('&').any(|p| p == "fullScan=true"),
            "{}",
            requests[1].body
        );
    }

    #[tokio::test]
    async fn get_artist_reads_artist_with_albums_and_maps_not_found_to_none() {
        let artist_ok = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","artist":{"id":"ar1","name":"Marrow Choir","albumCount":1,"starred":"2026-11-02T18:04:51Z","userRating":5,"musicBrainzId":"4d5e6f7a-8b9c-4d0e-9f1a-2b3c4d5e6f7a","album":[{"id":"al1","name":"Winter Songs","artist":"Marrow Choir","songCount":12,"duration":2841,"year":2019,"genre":"Choral","userRating":4,"playCount":9}]}}}"#;
        let not_found = r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":70,"message":"Artist not found"}}}"#;
        let wrong_id = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","artist":{"id":"ar2","name":"Other"}}}"#;
        let (url, seen) = serve(vec![
            Reply {
                status: 200,
                body: artist_ok.into(),
            },
            Reply {
                status: 200,
                body: not_found.into(),
            },
            Reply {
                status: 200,
                body: wrong_id.into(),
            },
        ]);
        let navi = client(&url);

        let found = navi.get_artist("ar1").await.unwrap().unwrap();
        assert_eq!(found.artist.id, "ar1");
        assert_eq!(found.artist.name, "Marrow Choir");
        assert_eq!(found.artist.album_count, Some(1));
        assert_eq!(found.artist.user_rating, Some(5));
        assert_eq!(found.album.len(), 1);
        assert_eq!(found.album[0].id, "al1");
        assert_eq!(found.album[0].display_name(), "Winter Songs");

        assert!(navi.get_artist("missing").await.unwrap().is_none());

        let err = navi.get_artist("ar1").await.unwrap_err();
        assert!(matches!(err, NavidromeError::Parse(_)));
        assert!(seen.lock().unwrap()[0].target.contains("id=ar1"));
    }

    #[tokio::test]
    async fn list_browse_songs_handles_genre_genres_created_at_and_missing_filter() {
        let songs = r#"[{"id":"s1","libraryId":1,"libraryPath":"/music","path":"a.flac","title":"T1","album":"A1","artist":"Art1","albumArtist":"Art1","size":10,"missing":false,"updatedAt":"2026-11-01T10:00:00Z","createdAt":"2026-10-15T08:00:00Z","genre":"Ambient","genres":[{"id":"g1","name":"Ambient"},{"id":"g2","name":"Drone"}]}]"#;
        let (url, seen) = serve_with_headers(vec![
            (
                Reply {
                    status: 200,
                    body: r#"{"token":"jwt"}"#.into(),
                },
                vec![],
            ),
            (
                Reply {
                    status: 200,
                    body: songs.into(),
                },
                vec![("X-Total-Count", "1".to_string())],
            ),
            (
                Reply {
                    status: 200,
                    body: songs.into(),
                },
                vec![("X-Total-Count", "1".to_string())],
            ),
            (
                Reply {
                    status: 200,
                    body: songs.into(),
                },
                vec![("X-Total-Count", "1".to_string())],
            ),
        ]);
        let navi = client(&url);

        let present = navi.all_browse_songs(false).await.unwrap();
        assert_eq!(present.total, 1);
        assert_eq!(present.songs.len(), 1);
        assert_eq!(present.songs[0].genre, "Ambient");
        assert_eq!(present.songs[0].genres.len(), 2);
        assert_eq!(present.songs[0].genres[1].name, "Drone");
        assert_eq!(
            present.songs[0].created_at,
            Some("2026-10-15T08:00:00Z".parse().unwrap())
        );

        let _all = navi.all_browse_songs(true).await.unwrap();
        let _only_missing = navi.all_browse_songs_filtered(Some(true)).await.unwrap();

        let requests = seen.lock().unwrap();
        assert!(requests[1].target.contains("missing=false"));
        assert!(!requests[2].target.contains("missing="));
        assert!(requests[3].target.contains("missing=true"));
    }

    #[tokio::test]
    async fn offset_pages_must_cover_the_same_total_without_repeated_songs() {
        let row = |id| {
            serde_json::json!({
                "id": format!("s{id}"), "libraryId": 1, "libraryPath": "/music",
                "path": format!("{id}.flac"), "title": "Song", "artist": "Artist",
                "albumArtist": "Artist", "album": "Album", "size": 1, "missing": false,
                "updatedAt": "2026-11-01T10:00:00Z"
            })
        };
        let page = |rows: Vec<serde_json::Value>, total: u64| {
            (
                Reply {
                    status: 200,
                    body: serde_json::to_string(&rows).unwrap(),
                },
                vec![("X-Total-Count", total.to_string())],
            )
        };
        let first = (0..1000).map(row).collect::<Vec<_>>();
        for (tail, total, valid) in [
            // Song 1000 moved to the front, pushing 999 onto both pages.
            (vec![row(999)], 1001, false),
            (vec![row(1000)], 1002, false),
            (vec![], 1001, false),
            (vec![row(1000)], 1001, true),
        ] {
            let (url, seen) = serve_with_headers(vec![
                (
                    Reply {
                        status: 200,
                        body: r#"{"token":"jwt"}"#.into(),
                    },
                    vec![],
                ),
                page(first.clone(), 1001),
                page(tail, total),
            ]);
            let result = client(&url).all_browse_songs(false).await;
            assert!(seen.lock().unwrap()[2].target.contains("_start=1000"));
            if valid {
                assert_eq!(result.unwrap().songs.len(), 1001);
            } else {
                assert!(
                    matches!(result, Err(NavidromeError::Parse(e)) if e.starts_with("Inconsistent song pages"))
                );
            }
        }
    }

    #[tokio::test]
    async fn query_library_songs_sends_params_parses_total_and_maps_fields() {
        use shared::navidrome::{LibrarySongSort, LibrarySongsQuery};

        let songs_json = r#"[
            {
                "id": "s-1",
                "title": "Northern Line",
                "artist": "Static Harbor",
                "artistId": "ar-1",
                "album": "Winter Songs",
                "albumId": "al-1",
                "duration": 214.6,
                "trackNumber": 3,
                "year": 2024,
                "genre": "Post-Rock",
                "bitRate": 945,
                "suffix": "flac",
                "starred": true,
                "rating": 5,
                "playCount": 19,
                "createdAt": "2026-10-15T08:00:00Z"
            },
            {
                "id": "s-2",
                "title": "Silent Track",
                "artist": "Vela Norte",
                "artistId": "",
                "album": "",
                "albumId": "",
                "duration": 0.0,
                "trackNumber": 0,
                "year": 0,
                "genre": "",
                "genres": [{"name": "Ambient"}],
                "bitRate": 0,
                "suffix": "",
                "starred": false,
                "rating": 0,
                "playCount": 0,
                "participants": {
                    "artist": [{"id": "ar-fallback", "name": "Vela Norte"}]
                }
            }
        ]"#;

        let (url, seen) = serve_with_headers(vec![
            (
                Reply {
                    status: 200,
                    body: r#"{"token":"jwt"}"#.into(),
                },
                vec![],
            ),
            (
                Reply {
                    status: 200,
                    body: songs_json.into(),
                },
                vec![("X-Total-Count", "1444".to_string())],
            ),
            (
                Reply {
                    status: 200,
                    body: "[]".into(),
                },
                vec![],
            ),
        ]);

        let navi = client(&url);

        let page = navi
            .query_library_songs(&LibrarySongsQuery {
                query: Some("  harbor ".to_string()),
                sort: LibrarySongSort::RecentlyAdded,
                ascending: false,
                starred_only: true,
                offset: 50,
                limit: 500, // should clamp to 200
            })
            .await
            .unwrap();

        assert_eq!(page.total, 1444);
        assert_eq!(page.songs.len(), 2);

        let s1 = &page.songs[0];
        assert_eq!(s1.id, "s-1");
        assert_eq!(s1.title, "Northern Line");
        assert_eq!(s1.artist, "Static Harbor");
        assert_eq!(s1.artist_id.as_deref(), Some("ar-1"));
        assert_eq!(s1.album, "Winter Songs");
        assert_eq!(s1.album_id.as_deref(), Some("al-1"));
        assert_eq!(s1.duration, 215);
        assert_eq!(s1.track_number, Some(3));
        assert_eq!(s1.year, Some(2024));
        assert_eq!(s1.genre.as_deref(), Some("Post-Rock"));
        assert_eq!(s1.bit_rate, Some(945));
        assert_eq!(s1.suffix.as_deref(), Some("flac"));
        assert!(s1.starred);
        assert_eq!(s1.user_rating, Some(5));
        assert_eq!(s1.play_count, Some(19));
        assert_eq!(s1.cover_art_id.as_deref(), Some("s-1"));
        assert_eq!(s1.created.as_deref(), Some("2026-10-15T08:00:00Z"));

        let s2 = &page.songs[1];
        assert_eq!(s2.id, "s-2");
        assert_eq!(s2.artist_id.as_deref(), Some("ar-fallback"));
        assert_eq!(s2.album_id, None);
        assert_eq!(s2.duration, 0);
        assert_eq!(s2.track_number, None);
        assert_eq!(s2.year, None);
        assert_eq!(s2.genre.as_deref(), Some("Ambient"));
        assert_eq!(s2.bit_rate, None);
        assert_eq!(s2.suffix, None);
        assert!(!s2.starred);
        assert_eq!(s2.user_rating, None);
        assert_eq!(s2.play_count, None);
        assert_eq!(s2.cover_art_id.as_deref(), Some("s-2"));
        assert_eq!(s2.created, None);

        // Fallback when X-Total-Count header is absent and limit is 0 (clamps to 1)
        let page_fallback = navi
            .query_library_songs(&LibrarySongsQuery {
                query: Some("   ".to_string()),
                sort: LibrarySongSort::Title,
                ascending: true,
                starred_only: false,
                offset: 10,
                limit: 0,
            })
            .await
            .unwrap();
        assert_eq!(page_fallback.total, 10);
        assert!(page_fallback.songs.is_empty());

        let requests = seen.lock().unwrap();
        let req1 = &requests[1].target;
        assert!(req1.starts_with("/api/song?"), "{req1}");
        assert!(req1.contains("_start=50"), "{req1}");
        assert!(req1.contains("_end=250"), "{req1}");
        assert!(req1.contains("_sort=recently_added"), "{req1}");
        assert!(req1.contains("_order=DESC"), "{req1}");
        assert!(req1.contains("missing=false"), "{req1}");
        assert!(req1.contains("title=harbor"), "{req1}");
        assert!(req1.contains("starred=true"), "{req1}");

        let req2 = &requests[2].target;
        assert!(req2.contains("_start=10"), "{req2}");
        assert!(req2.contains("_end=11"), "{req2}");
        assert!(req2.contains("_sort=title"), "{req2}");
        assert!(req2.contains("_order=ASC"), "{req2}");
        assert!(req2.contains("missing=false"), "{req2}");
        assert!(!req2.contains("title="), "{req2}");
        assert!(!req2.contains("starred="), "{req2}");
    }

    #[tokio::test]
    async fn query_library_songs_handles_nulls_negative_tags_albumartist_fallback_and_u32_max_offset()
    {
        use shared::navidrome::{LibrarySongSort, LibrarySongsQuery};

        let messy_json = r#"[
            {
                "id": "s-messy",
                "title": "Edge Tag",
                "artist": "Unknown",
                "artistId": null,
                "album": null,
                "albumId": null,
                "duration": null,
                "trackNumber": -3,
                "year": -1999,
                "genre": null,
                "genres": null,
                "bitRate": -128,
                "suffix": null,
                "starred": null,
                "rating": -2,
                "playCount": -10,
                "participants": null
            },
            {
                "id": "s-albumartist",
                "title": "Fallback Artist",
                "artist": "Band",
                "artistId": "",
                "album": "LP",
                "participants": {
                    "artist": [],
                    "albumartist": [{"id": "ar-album", "name": "Band"}]
                }
            }
        ]"#;

        let (url, seen) = serve_with_headers(vec![
            (
                Reply {
                    status: 200,
                    body: r#"{"token":"jwt"}"#.into(),
                },
                vec![],
            ),
            (
                Reply {
                    status: 200,
                    body: messy_json.into(),
                },
                vec![("X-Total-Count", "2".to_string())],
            ),
        ]);

        let navi = client(&url);
        let page = navi
            .query_library_songs(&LibrarySongsQuery {
                query: None,
                sort: LibrarySongSort::Title,
                ascending: true,
                starred_only: false,
                offset: u32::MAX,
                limit: 100,
            })
            .await
            .unwrap();

        assert_eq!(page.total, 2);
        assert_eq!(page.songs.len(), 2);

        let s1 = &page.songs[0];
        assert_eq!(s1.id, "s-messy");
        assert_eq!(s1.artist_id, None);
        assert_eq!(s1.album_id, None);
        assert_eq!(s1.duration, 0);
        assert_eq!(s1.track_number, None);
        assert_eq!(s1.year, None);
        assert_eq!(s1.bit_rate, None);
        assert!(!s1.starred);
        assert_eq!(s1.user_rating, None);
        assert_eq!(s1.play_count, None);

        let s2 = &page.songs[1];
        assert_eq!(s2.artist_id.as_deref(), Some("ar-album"));

        let req = &seen.lock().unwrap()[1].target;
        let expected_start = format!("_start={}", u32::MAX);
        let expected_end = format!("_end={}", u64::from(u32::MAX) + 100);
        assert!(req.contains(&expected_start), "{req}");
        assert!(req.contains(&expected_end), "{req}");
    }
}
