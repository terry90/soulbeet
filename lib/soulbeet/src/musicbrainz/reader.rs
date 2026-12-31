//! MusicBrainz asked live, as a `CatalogReader`.

use async_trait::async_trait;
use itertools::Itertools;
use serde::de::DeserializeOwned;
use shared::catalog_key::canonical_mbid;

use super::*;
use crate::catalog_track::{
    ArtistRef, CreditedArtist, DeezerId, EditionsOf, LateAlbum, LinkedToDeezer, TrackFound,
    TrackOccurrence, MAX_OCCURRENCES,
};
use crate::traits::CatalogReader;

/// Pages of releases read to find where one recording is. A page holds fewer than 100 releases
/// when their tracklists are long.
const APPEARANCE_PAGES: usize = 3;

impl MusicBrainzProvider {
    /// Keeps what was answered, for a while.
    pub fn kept_in(mut self, cache: Arc<dyn KnowledgeCache>) -> Self {
        self.cache = Some(cache);
        self
    }

    #[cfg(test)]
    fn over(client: MusicBrainzClient) -> Self {
        Self {
            client: Cow::Owned(client),
            cache: None,
        }
    }

    async fn section<T>(
        &self,
        name: &str,
        query: &str,
        limit: usize,
        ask: impl Future<Output = Result<Vec<T>, MetadataError>>,
    ) -> Result<Vec<T>, MetadataError>
    where
        T: Serialize + DeserializeOwned,
    {
        let words = search_cache_fragment(query);
        let key = format!("{name}:{words}:{limit}");
        self.kept(&key, TTL_MUSICBRAINZ_SEARCH, ask).await
    }

    /// What was answered under `key` a while ago, else what `ask` says now. Without its cache it
    /// still answers.
    async fn kept<T>(
        &self,
        key: &str,
        ttl: Duration,
        ask: impl Future<Output = Result<T, MetadataError>>,
    ) -> Result<T, MetadataError>
    where
        T: Serialize + DeserializeOwned,
    {
        let Some(cache) = self.cache.as_deref() else {
            return ask.await;
        };
        let key = format!("kc1:musicbrainz:{key}");
        match knowledge::read::<T>(cache, &key).await {
            Ok(Some(kept)) => return Ok(kept),
            Ok(None) => {}
            Err(e) => warn!("Could not look for an earlier MusicBrainz answer: {e}"),
        }
        let found = ask.await?;
        if let Err(e) = knowledge::store(cache, &key, &found, ttl).await {
            warn!("Could not keep a MusicBrainz answer: {e}");
        }
        Ok(found)
    }
}

pub(super) async fn track_rows(
    client: &MusicBrainzClient,
    query: &str,
    limit: usize,
) -> Result<Vec<CatalogTrack>, MetadataError> {
    let query = bound_query(query);
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let limit = limit.min(100) as u8;
    let lucene = titled_query("recording", query, "artistname", None);
    let (recordings, places) = recording_search(client, lucene, track_pool(limit)).await?;
    Ok(
        rank_and_select_tracks_detailed(recordings, query, None, limit.into())
            .into_iter()
            .map(|(track, variant, artist_mbid)| {
                let label = variant.label().map(str::to_string);
                let mut row = CatalogTrack::from_mb_track(track, label);
                row.artist_id = artist_mbid;
                placed_row(row, &places)
            })
            .collect(),
    )
}

pub(super) async fn album_rows(
    client: &MusicBrainzClient,
    query: &str,
    limit: usize,
) -> Result<Vec<CatalogAlbum>, MetadataError> {
    let query = bound_query(query);
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let found = search_albums_with(client, query, None, limit.min(100) as u8).await?;
    Ok(found
        .into_iter()
        .map(|(album, artist_mbid, group_mbid)| {
            let mut row = CatalogAlbum::from_mb_album(album);
            row.artist_id = artist_mbid;
            row.release_group_mbid = Some(group_mbid);
            row
        })
        .collect())
}

pub(super) async fn artist_rows(
    client: &MusicBrainzClient,
    query: &str,
    limit: usize,
) -> Result<Vec<CatalogArtist>, MetadataError> {
    let query = bound_query(query);
    if query.is_empty() || limit == 0 {
        return Ok(Vec::new());
    }
    let intent = QueryVariantIntent::from_query(query);
    let found = search_artists_with(client, query, limit.min(100) as u8).await?;
    Ok(found
        .into_iter()
        .filter(|a| {
            intent.karaoke
                || intent.cover
                || query_targets_artist(query, &a.name)
                || !is_karaoke_or_tribute_artist(&a.name)
        })
        .unique_by(|a| a.mbid.clone())
        .take(limit)
        .map(catalog_artist_from_match)
        .collect())
}

/// Names a search row: by its track when the recording is in one place and the answer says which,
/// else by the recording and the release shown.
fn placed_row(mut row: CatalogTrack, places: &Places) -> CatalogTrack {
    let (Some(release), Some(releases)) = (row.release_mbid.as_deref(), places.get(&row.id)) else {
        return row;
    };
    let tracks: Vec<&str> = (releases.iter())
        .flat_map(|r| &r.media)
        .flat_map(|m| &m.tracks)
        .map(|t| t.id.as_str())
        .collect();
    let key = match (releases.len(), tracks.as_slice()) {
        (1, []) => None,
        (1, [track]) => CatalogKey::track(release, track),
        _ => CatalogKey::recording(release, &row.id),
    };
    let group = (releases.iter())
        .find(|r| r.id == release)
        .and_then(|r| r.release_group.as_ref())
        .map(|g| g.id.clone());
    row.key = key.map(|k| k.to_string());
    row.release_group_mbid = group;
    row
}

fn not_found(raw: impl Into<String>) -> MetadataError {
    MetadataError::NotFound {
        service: Service::Musicbrainz,
        status: None,
        raw: raw.into(),
    }
}

fn mbid(id: &str) -> Result<String, MetadataError> {
    canonical_mbid(id).ok_or_else(|| not_found(format!("'{id}' is not an MBID")))
}

/// None when MusicBrainz has no such thing.
fn unless_gone<T>(found: Result<T, MetadataError>) -> Result<Option<T>, MetadataError> {
    match found {
        Ok(found) => Ok(Some(found)),
        Err(MetadataError::NotFound { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

fn credits(credit: &Option<Vec<ArtistCredit>>) -> Vec<CreditedArtist> {
    (credit.iter().flatten())
        .map(|c| CreditedArtist {
            mbid: c.artist.id.clone(),
            own_name: c.artist.name.clone(),
            name: c.name.clone(),
            own_name: c.artist.name.clone(),
            join_phrase: c.joinphrase.clone().unwrap_or_default(),
        })
        .collect()
}

/// The tracks of `release` that `wanted` picks, with everything known of them.
fn occurrences(release: &Release, wanted: impl Fn(&Placed) -> bool) -> Vec<TrackOccurrence> {
    let tracks = audio_tracks(release);
    let discs = audio_media(release);
    let group = release.release_group.as_ref();
    let release_types = group.and_then(release_types).unwrap_or_default();
    let live = release_types.iter().any(|t| t == "Live");
    (tracks.iter())
        .filter(|placed| wanted(placed))
        .filter_map(|placed| {
            let credit = placed.credit(release);
            let title = placed.title();
            let on_disc = tracks.iter().filter(|t| t.disc == placed.disc).count();
            Some(TrackOccurrence {
                key: CatalogKey::track(&release.id, &placed.track.id)?,
                recording_mbid: placed.recording.id.clone(),
                release_mbid: release.id.clone(),
                release_track_mbid: placed.track.id.clone(),
                release_group_mbid: group.and_then(|g| given(Some(g.id.clone()))),
                title: title.to_string(),
                recording_title: placed.recording.title.clone(),
                recording_note: trimmed(placed.recording.disambiguation.clone()),
                credits: credits(credit),
                release_title: release.title.clone(),
                release_credits: credits(&release.artist_credit),
                release_types: release_types.clone(),
                edition: trimmed(release.disambiguation.clone()),
                date: trimmed(release.date.as_ref().map(|d| d.0.clone())),
                country: trimmed(release.country.clone()),
                format: format_audio_media_summary(&discs),
                barcode: trimmed(release.barcode.clone()),
                disc: placed.disc,
                disc_count: discs.len() as u32,
                position: placed.track.position,
                track_count: on_disc as u32,
                duration_ms: placed.length().filter(|ms| *ms > 0),
                isrcs: placed.recording.isrcs.clone().unwrap_or_default(),
                variant: classify_track_variant(
                    &credited_artist(credit),
                    title,
                    Some(&release.title),
                    placed.recording.disambiguation.as_deref(),
                    live,
                ),
                is_explicit: None,
            })
        })
        .collect()
}

/// The releases `recording` is on, with their tracklists. `shown` is among them when it still has
/// the recording, however many releases come before it.
async fn appearances(
    client: &MusicBrainzClient,
    recording: &str,
    shown: &str,
) -> Result<Vec<Release>, MetadataError> {
    let mut query = Release::browse();
    query
        .by_recording(recording)
        .with_recordings()
        .with_artist_credits()
        .with_release_groups()
        .with_medias()
        .with_isrcs();
    let browsed = browse_releases(
        client,
        "MusicBrainz recording appearances",
        APPEARANCE_PAGES,
        &query,
    )
    .await;
    let Some((mut releases, whole)) = unless_gone(browsed)? else {
        return Ok(Vec::new());
    };
    if !whole && !releases.iter().any(|r| r.id == shown) {
        releases.extend(unless_gone(fetch_release(client, shown).await)?);
    }
    Ok(releases)
}

async fn find_recording(
    client: &MusicBrainzClient,
    release: &str,
    recording: &str,
) -> Result<TrackFound, MetadataError> {
    let mut releases = appearances(client, recording, release).await?;
    releases.sort_by_cached_key(|r| {
        let date = r.date.as_ref().map(|d| d.0.as_str());
        (
            r.id != release,
            recording_release_tier(r),
            is_compilation_album_title(&r.title),
            date.filter(|d| !d.is_empty()).unwrap_or("9999").to_string(),
        )
    });
    let mut found: Vec<TrackOccurrence> = (releases.iter())
        .flat_map(|r| occurrences(r, |placed| placed.recording.id == recording))
        .take(MAX_OCCURRENCES)
        .collect();
    Ok(match found.len() {
        0 => TrackFound::Gone,
        1 => TrackFound::One(Box::new(found.remove(0))),
        _ => TrackFound::Several(found),
    })
}

/// A `url` answer. `relations` is required, so that an error body is not read as no relations.
#[derive(Deserialize)]
struct Linked {
    relations: Vec<Relation>,
}

#[derive(Deserialize)]
struct Relation {
    artist: Option<Target>,
    release: Option<Target>,
    recording: Option<Target>,
}

#[derive(Deserialize)]
struct Target {
    id: String,
}

/// What MusicBrainz relates to the web page `resource`; NotFound when it does not have the page.
async fn linked(
    client: &MusicBrainzClient,
    resource: &str,
) -> Result<Vec<Relation>, MetadataError> {
    let resource: String = url::form_urlencoded::byte_serialize(resource.as_bytes()).collect();
    // musicbrainz_rs has no lookup by resource. `get` changes the scheme where it has to.
    let url = format!(
        "http://{}/url?resource={resource}&inc=artist-rels+release-rels+recording-rels&fmt=json",
        client.api_root()
    );
    let found: Linked = with_retry("MusicBrainz link lookup", || {
        request::get(client, ApiRequest::new(url.clone()))
    })
    .await?;
    Ok(found.relations)
}

/// A row for each of the recordings `ids`, on the release it is best known from.
async fn recording_rows(
    client: &MusicBrainzClient,
    ids: &[String],
) -> Result<Vec<CatalogTrack>, MetadataError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let lucene = query_param(&ids.iter().map(|id| format!("rid:{id}")).join(" OR "));
    let (recordings, places) = recording_search(client, lucene, ids.len().min(100) as u8).await?;
    let mut found: HashMap<String, Recording> =
        recordings.into_iter().map(|r| (r.id.clone(), r)).collect();
    let mut rows = Vec::with_capacity(ids.len());
    for id in ids {
        let recording = match found.remove(id) {
            Some(recording) => recording,
            // The search index trails the database, and every linked recording counts.
            None => fetch_recording(client, id).await?,
        };
        let artist = credited_artist(&recording.artist_credit);
        let artist_mbid = primary_artist_mbid(&recording.artist_credit);
        let variant = classify_track_variant(
            &artist,
            &recording.title,
            best_recording_release(&recording).map(|r| r.title.as_str()),
            recording.disambiguation.as_deref(),
            is_live_release_only(&recording),
        );
        let label = variant.label().map(str::to_string);
        let mut row = CatalogTrack::from_mb_track(track_of(recording, artist), label);
        row.artist_id = artist_mbid;
        rows.push(placed_row(row, &places));
    }
    Ok(rows)
}

#[async_trait]
impl CatalogReader for MusicBrainzProvider {
    fn generation(&self) -> Option<&str> {
        None
    }

    async fn find_tracks(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<CatalogTrack>, MetadataError> {
        let ask = track_rows(&self.client, query, limit);
        self.section("tracks", query, limit, ask).await
    }

    async fn find_albums(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<CatalogAlbum>, MetadataError> {
        let ask = album_rows(&self.client, query, limit);
        self.section("albums", query, limit, ask).await
    }

    async fn find_artists(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<CatalogArtist>, MetadataError> {
        let ask = artist_rows(&self.client, query, limit);
        self.section("artists", query, limit, ask).await
    }

    async fn album_detail(&self, release_mbid: &str) -> Result<CatalogAlbumDetail, MetadataError> {
        let release = mbid(release_mbid)?;
        let ask = async {
            let release = fetch_release(&self.client, &release).await?;
            Ok(catalog_album_detail_from_release(release))
        };
        self.kept(&format!("album:{release}"), TTL_MUSICBRAINZ_PAGE, ask)
            .await
    }

    async fn artist_catalog(
        &self,
        artist: ArtistRef<'_>,
        limit: usize,
    ) -> Result<ArtistCatalog, MetadataError> {
        let key = match artist {
            ArtistRef::Mbid(id) => format!("artist:{}:{limit}", mbid(id)?),
            ArtistRef::Name(name) => format!("artist-named:{}:{limit}", search_cache_fragment(name)),
        };
        let ask = async {
            let found = match artist {
                ArtistRef::Mbid(id) => artist_catalog_by_mbid_with(&self.client, id, limit).await?,
                ArtistRef::Name(name) => artist_catalog_with(&self.client, name, limit).await?,
            };
            found.ok_or_else(|| not_found("no such artist"))
        };
        self.kept(&key, TTL_MUSICBRAINZ_PAGE, ask).await
    }

    async fn late_albums(
        &self,
        artist_mbid: &str,
        known: &[String],
    ) -> Result<Vec<LateAlbum>, MetadataError> {
        late_albums::late_albums(&self.client, &mbid(artist_mbid)?, known).await
    }

    async fn editions(&self, of: EditionsOf<'_>) -> Result<Vec<AlbumEdition>, MetadataError> {
        match of {
            EditionsOf::Mbid(id) => find_album_editions_with(&self.client, &mbid(id)?).await,
            EditionsOf::Named { artist, title } => {
                find_album_editions_by_artist_title_with(&self.client, artist, title).await
            }
        }
    }

    async fn find_by_key(&self, key: &CatalogKey) -> Result<TrackFound, MetadataError> {
        match key {
            CatalogKey::Track { release, track } => {
                let fetched = fetch_release(&self.client, release).await;
                let found = unless_gone(fetched)?.and_then(|release| {
                    occurrences(&release, |placed| placed.track.id == *track).pop()
                });
                Ok(found.map_or(TrackFound::Gone, |o| TrackFound::One(Box::new(o))))
            }
            CatalogKey::Recording { release, recording } => {
                find_recording(&self.client, release, recording).await
            }
        }
    }

    async fn linked_to_deezer(&self, id: DeezerId) -> Result<LinkedToDeezer, MetadataError> {
        let (kind, number) = match id {
            DeezerId::Album(number) => ("album", number),
            DeezerId::Artist(number) => ("artist", number),
            DeezerId::Track(number) => ("track", number),
        };
        let page = format!("https://www.deezer.com/{kind}/{number}");
        let relations = linked(&self.client, &page).await?;
        let ids: Vec<String> = (relations.into_iter())
            .filter_map(|relation| match id {
                DeezerId::Album(_) => relation.release,
                DeezerId::Artist(_) => relation.artist,
                DeezerId::Track(_) => relation.recording,
            })
            .map(|target| target.id)
            .unique()
            .collect();
        if ids.is_empty() {
            return Err(not_found(format!("nothing is linked to {page}")));
        }
        // One candidate that cannot be read fails the answer: a shorter list could name a wrong one.
        Ok(match id {
            DeezerId::Album(_) => {
                let mut albums = Vec::with_capacity(ids.len());
                for release in &ids {
                    albums.push(self.album_detail(release).await?.album);
                }
                LinkedToDeezer::Albums(albums)
            }
            DeezerId::Artist(_) => {
                let mut artists = Vec::with_capacity(ids.len());
                for artist in &ids {
                    let found = fetch_artist(&self.client, artist).await?;
                    artists.push(catalog_artist_from_match(found));
                }
                LinkedToDeezer::Artists(artists)
            }
            DeezerId::Track(_) => LinkedToDeezer::Tracks(recording_rows(&self.client, &ids).await?),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::MbTurns;
    use crate::knowledge::MemoryCache;
    use crate::musicbrainz::lookups::start_over;
    use crate::musicbrainz::tests::stub_client;
    use crate::test_http::{serve, serve_fn, serve_with_headers, Reply, Seen, WebHost};
    use crate::traits::{MetadataProvider, MusicBrainzLookup};

    const PLACES: &str = include_str!("../fixtures/musicbrainz/recording_search_places.json");
    const TWO_DISCS: &str = include_str!("../fixtures/musicbrainz/release_two_discs.json");
    const APPEARANCES: &str =
        include_str!("../fixtures/musicbrainz/recording_releases_browse.json");
    const DEEZER_TRACK: &str = include_str!("../fixtures/musicbrainz/url_deezer_track.json");
    const LINKED_SEARCH: &str =
        include_str!("../fixtures/musicbrainz/recording_search_linked.json");
    const GROUPS: &str = r#"{"created":"2026-12-30T00:00:00Z","count":1,"offset":0,"release-groups":[{
        "id":"c0000001-5555-4555-8555-555555555555","title":"Night Ferry","primary-type":"Album",
        "artist-credit":[{"name":"Marrow Choir","artist":{"id":"a0000001-2222-4222-8222-222222222222","name":"Marrow Choir","sort-name":"Marrow Choir"}}],
        "releases":[{"id":"b0000001-1111-4111-8111-111111111111","title":"Night Ferry","status":"Official"}]}]}"#;
    const ARTISTS: &str = r#"{"created":"2026-12-30T00:00:00Z","count":2,"offset":0,"artists":[
        {"id":"a0000001-2222-4222-8222-222222222222","name":"Marrow Choir","sort-name":"Marrow Choir"},
        {"id":"a0000002-2222-4222-8222-222222222222","name":"Marrow Choir Karaoke","sort-name":"Marrow Choir Karaoke"}]}"#;
    const NOT_FOUND: &str = r#"{"help":"For usage, please see: https://musicbrainz.org/development/mmd","error":"Not Found"}"#;

    const RELEASE: &str = "b0000001-1111-4111-8111-111111111111";
    const SINGLE: &str = "b0000003-1111-4111-8111-111111111111";
    const SLACK_TIDE: &str = "e0000001-4444-4444-8444-444444444444";
    const ONE_MORE_TIME: &str = "60fa767a-d85d-4991-82bc-4294e0b11ae7";
    const SOLTERA: &str = "40c6f370-d647-4705-9a62-198c3e3feff3";

    fn ok(body: impl Into<String>) -> Reply {
        Reply {
            status: 200,
            body: body.into(),
        }
    }

    fn missing() -> Reply {
        Reply {
            status: 404,
            body: NOT_FOUND.into(),
        }
    }

    fn reader(base: &str) -> MusicBrainzProvider {
        MusicBrainzProvider::over(stub_client(base))
    }

    fn targets(seen: &std::sync::Mutex<Vec<Seen>>) -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .map(|s| s.target.clone())
            .collect()
    }

    /// The three indexes, the release group one failing when `albums_fail`.
    fn search_answer(request: &Seen, albums_fail: bool) -> Reply {
        if request.target.starts_with("/ws/2/recording") {
            ok(PLACES)
        } else if request.target.starts_with("/ws/2/artist") {
            ok(ARTISTS)
        } else if albums_fail {
            ok("not what was asked for")
        } else {
            ok(GROUPS)
        }
    }

    #[tokio::test]
    async fn each_section_of_a_search_is_asked_on_its_own() {
        let (base, seen) = serve_fn(|request| search_answer(request, false));
        let reader = reader(&base);

        assert!(reader.find_tracks("  ", 10).await.unwrap().is_empty());
        assert!(reader.find_albums("marrow", 0).await.unwrap().is_empty());
        assert!(seen.lock().unwrap().is_empty());

        assert_eq!(
            reader.find_tracks("marrow choir", 10).await.unwrap().len(),
            3
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
        let albums = reader.find_albums("marrow choir", 10).await.unwrap();
        assert_eq!(albums[0].id, RELEASE);
        assert_eq!(
            albums[0].release_group_mbid.as_deref(),
            Some("c0000001-5555-4555-8555-555555555555")
        );
        assert_eq!(seen.lock().unwrap().len(), 2);
        let artists = reader.find_artists("marrow choir", 10).await.unwrap();
        assert_eq!(artists.len(), 1, "the karaoke act is left out");
        assert_eq!(seen.lock().unwrap().len(), 3);
        assert_eq!(reader.generation(), None);
    }

    #[tokio::test]
    async fn a_section_that_fails_is_asked_again_while_the_others_are_kept() {
        let (base, seen) = serve_fn(|request| search_answer(request, true));
        let cache = Arc::new(MemoryCache::default());
        let reader = reader(&base).kept_in(cache);

        let tracks = reader.find_tracks("Marrow Choir", 10).await.unwrap();
        assert!(reader.find_albums("Marrow Choir", 10).await.is_err());
        let asked = seen.lock().unwrap().len();

        assert_eq!(
            reader.find_tracks("marrow  choir", 10).await.unwrap(),
            tracks
        );
        assert_eq!(seen.lock().unwrap().len(), asked);
        assert!(reader.find_albums("Marrow Choir", 10).await.is_err());
        assert!(seen.lock().unwrap().len() > asked);
        let artists = reader.find_artists("Marrow Choir", 10).await.unwrap();
        assert_eq!(
            reader.find_artists("Marrow Choir", 10).await.unwrap(),
            artists
        );
    }

    #[tokio::test]
    async fn a_search_row_names_its_track_only_when_the_recording_is_in_one_place() {
        let (base, _) = serve(vec![ok(PLACES)]);
        let rows = reader(&base).find_tracks("marrow choir", 10).await.unwrap();
        let key = |title: &str| {
            let row = rows.iter().find(|row| row.title == title).unwrap();
            row.key.clone()
        };
        assert_eq!(
            key("Slack Tide").as_deref(),
            Some("mb:track:b0000001-1111-4111-8111-111111111111:70000001-3333-4333-8333-333333333333")
        );
        // On two releases: named by the recording and the release the row shows.
        assert_eq!(
            key("Lanterns").as_deref(),
            Some("mb:recording:b0000002-1111-4111-8111-111111111111:e0000002-4444-4444-8444-444444444444")
        );
        assert_eq!(key("Last Boat"), None);
        let group = |title: &str| {
            let row = rows.iter().find(|row| row.title == title).unwrap();
            row.release_group_mbid.clone()
        };
        assert_eq!(
            group("Slack Tide").as_deref(),
            Some("c0000001-5555-4555-8555-555555555555")
        );
    }

    #[tokio::test]
    async fn the_key_of_an_album_row_finds_its_track_again() {
        let (base, seen) = serve(vec![ok(TWO_DISCS), ok(TWO_DISCS)]);
        let reader = reader(&base);
        let detail = reader.album_detail(RELEASE).await.unwrap();
        let row = &detail.tracks[0];
        let key: CatalogKey = row.key.as_deref().unwrap().parse().unwrap();

        let TrackFound::One(found) = reader.find_by_key(&key).await.unwrap() else {
            panic!("the key names one track");
        };
        assert_eq!(found.key, key);
        assert_eq!((found.disc, found.disc_count), (1, 2));
        assert_eq!((found.position, found.track_count), (1, 2));
        assert_eq!(found.title, row.title);
        assert_eq!(found.recording_title, "Slack Tide (2009 mix)");
        assert_eq!(found.duration_ms, Some(254000));
        assert_eq!(found.barcode.as_deref(), Some("0724384960650"));
        assert_eq!(found.date.as_deref(), Some("2009-09-07"));
        assert_eq!(found.country.as_deref(), Some("GB"));
        assert_eq!(found.format.as_deref(), Some("2xCD"));
        assert_eq!(found.edition.as_deref(), Some("remastered"));
        assert_eq!(found.release_types, ["Album"]);
        assert_eq!(found.isrcs, ["GBAAA0900001"]);
        assert_eq!(found.variant, TrackVariantKind::Studio);
        assert_eq!(found.is_explicit, None);
        let credited: Vec<(&str, &str)> = (found.credits.iter())
            .map(|c| (c.name.as_str(), c.join_phrase.as_str()))
            .collect();
        assert_eq!(credited, [("Marrow Choir", " feat. "), ("Ilse Vant", "")]);
        assert_eq!(found.release_credits.len(), 1);
        assert!(targets(&seen)[1].contains("isrcs"));
    }

    #[tokio::test]
    async fn a_recording_key_lists_where_it_is_the_shown_release_first_then_the_best_known() {
        let (base, seen) = serve(vec![ok(APPEARANCES)]);
        let key = CatalogKey::recording(SINGLE, SLACK_TIDE).unwrap();
        let TrackFound::Several(found) = reader(&base).find_by_key(&key).await.unwrap() else {
            panic!("the recording is on several releases");
        };
        let places: Vec<(&str, u32)> = (found.iter())
            .map(|o| (o.release_title.as_str(), o.position))
            .collect();
        assert_eq!(
            places,
            [("Slack Tide", 1), ("Night Ferry", 1), ("Ten Years Out", 2)]
        );
        assert!(found
            .iter()
            .all(|o| o.recording_mbid == SLACK_TIDE && o.key.is_exact()));
        assert!(targets(&seen)[0].contains(&format!("recording={SLACK_TIDE}")));
    }

    #[tokio::test]
    async fn a_recording_in_one_place_is_one_track() {
        let (base, _) = serve(vec![ok(APPEARANCES)]);
        let key = CatalogKey::recording(RELEASE, "e0000002-4444-4444-8444-444444444444").unwrap();
        let TrackFound::One(found) = reader(&base).find_by_key(&key).await.unwrap() else {
            panic!("the recording is on one release");
        };
        assert_eq!(found.release_title, "Ten Years Out");
    }

    #[tokio::test]
    async fn the_shown_release_is_read_when_it_is_past_the_pages_read() {
        let mut page: serde_json::Value = serde_json::from_str(APPEARANCES).unwrap();
        page["release-count"] = 500.into();
        let shown = page["releases"][2].clone();
        let mut rest = page.clone();
        rest["releases"].as_array_mut().unwrap().remove(2);
        let rest = rest.to_string();
        let (base, seen) = serve(vec![
            ok(rest.clone()),
            ok(rest.clone()),
            ok(rest),
            ok(shown.to_string()),
        ]);
        let key = CatalogKey::recording(SINGLE, SLACK_TIDE).unwrap();
        let TrackFound::Several(found) = reader(&base).find_by_key(&key).await.unwrap() else {
            panic!("the recording is on several releases");
        };
        assert_eq!(found[0].release_mbid, SINGLE);
        assert_eq!(targets(&seen).len(), APPEARANCE_PAGES + 1);
    }

    #[tokio::test]
    async fn a_key_whose_track_or_release_is_gone_says_so() {
        let (base, _) = serve(vec![ok(TWO_DISCS), missing(), missing()]);
        let reader = reader(&base);
        let track = CatalogKey::track(RELEASE, SLACK_TIDE).unwrap();
        assert_eq!(reader.find_by_key(&track).await.unwrap(), TrackFound::Gone);
        assert_eq!(reader.find_by_key(&track).await.unwrap(), TrackFound::Gone);
        let recording = CatalogKey::recording(RELEASE, SLACK_TIDE).unwrap();
        assert_eq!(
            reader.find_by_key(&recording).await.unwrap(),
            TrackFound::Gone
        );
    }

    #[tokio::test]
    async fn what_musicbrainz_does_not_know_is_not_found() {
        let (base, seen) = serve_fn(|request| {
            if request.target.starts_with("/ws/2/artist?") {
                ok(r#"{"created":"2026-12-30T00:00:00Z","count":0,"offset":0,"artists":[]}"#)
            } else {
                missing()
            }
        });
        let reader = reader(&base);
        let not_found =
            |e: MetadataError| assert!(matches!(e, MetadataError::NotFound { .. }), "{e}");

        not_found(reader.album_detail("12").await.unwrap_err());
        not_found(reader.editions(EditionsOf::Mbid("12")).await.unwrap_err());
        not_found(
            reader
                .artist_catalog(ArtistRef::Mbid("12"), 5)
                .await
                .unwrap_err(),
        );
        assert!(seen.lock().unwrap().is_empty());

        not_found(reader.album_detail(RELEASE).await.unwrap_err());
        not_found(
            reader
                .editions(EditionsOf::Mbid(RELEASE))
                .await
                .unwrap_err(),
        );
        not_found(
            reader
                .artist_catalog(ArtistRef::Mbid(RELEASE), 5)
                .await
                .unwrap_err(),
        );
        not_found(
            reader
                .artist_catalog(ArtistRef::Name("Nobody"), 5)
                .await
                .unwrap_err(),
        );
    }

    #[tokio::test]
    async fn a_deezer_track_linked_to_two_recordings_gives_both() {
        let (base, seen) = serve(vec![ok(DEEZER_TRACK), ok(LINKED_SEARCH)]);
        let linked = reader(&base)
            .linked_to_deezer(DeezerId::Track(3135553))
            .await
            .unwrap();
        let LinkedToDeezer::Tracks(rows) = linked else {
            panic!("a track id gives tracks");
        };
        let found: Vec<(&str, &str, &str, Option<u32>)> = (rows.iter())
            .map(|r| {
                (
                    r.id.as_str(),
                    r.title.as_str(),
                    r.artist.as_str(),
                    r.duration_secs,
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (ONE_MORE_TIME, "One More Time", "Daft Punk", Some(320)),
                (SOLTERA, "Soltera codiciada", "Andrés Yudiche", Some(170)),
            ]
        );
        assert!(rows[0].key.as_deref().unwrap().starts_with("mb:recording:"));
        assert!(rows[1].key.as_deref().unwrap().starts_with("mb:track:"));

        let asked = targets(&seen);
        assert!(asked[0]
            .starts_with("/ws/2/url?resource=https%3A%2F%2Fwww.deezer.com%2Ftrack%2F3135553&"));
        for relations in ["artist-rels", "release-rels", "recording-rels"] {
            assert!(asked[0].contains(relations), "{}", asked[0]);
        }
        assert!(asked[1].contains(ONE_MORE_TIME) && asked[1].contains(SOLTERA));
        assert_eq!(asked.len(), 2);
    }

    #[tokio::test]
    async fn a_linked_recording_the_search_does_not_know_yet_is_still_given() {
        let mut search: serde_json::Value = serde_json::from_str(LINKED_SEARCH).unwrap();
        search["recordings"]
            .as_array_mut()
            .unwrap()
            .retain(|r| r["id"] == ONE_MORE_TIME);
        let fetched = serde_json::json!({
            "id": SOLTERA,
            "title": "Soltera codiciada",
            "length": 170000,
            "artist-credit": [{"name": "Andrés Yudiche", "artist": {"id": "7c1dd6c2-9fe8-4aa5-944f-e7d30aa7b6ff", "name": "Andrés Yudiche", "sort-name": "Yudiche, Andrés"}}]
        });
        let (base, _) = serve(vec![
            ok(DEEZER_TRACK),
            ok(search.to_string()),
            ok(fetched.to_string()),
        ]);
        let linked = reader(&base)
            .linked_to_deezer(DeezerId::Track(3135553))
            .await
            .unwrap();
        let LinkedToDeezer::Tracks(rows) = linked else {
            panic!("a track id gives tracks");
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].artist, "Andrés Yudiche");
        assert_eq!(rows[1].key, None);
    }

    fn links(of: &str, ids: &[&str]) -> String {
        let relations: Vec<_> = (ids.iter())
            .map(|id| serde_json::json!({"type": "free streaming", "target-type": of, of: {"id": id}}))
            .collect();
        serde_json::json!({"id": "a00c8627-f541-43ca-8ac6-c4edcc93257c", "resource": "https://www.deezer.com/", "relations": relations})
            .to_string()
    }

    #[tokio::test]
    async fn a_deezer_album_or_artist_gives_everything_linked_to_it() {
        let artist = serde_json::json!({
            "id": "a0000001-2222-4222-8222-222222222222",
            "name": "Marrow Choir",
            "sort-name": "Marrow Choir"
        });
        let (base, seen) = serve(vec![
            // Two relations to one release, such as streaming and free streaming.
            ok(links("release", &[RELEASE, RELEASE])),
            ok(TWO_DISCS),
            ok(links("artist", &["a0000001-2222-4222-8222-222222222222"])),
            ok(artist.to_string()),
        ]);
        let reader = reader(&base);

        let LinkedToDeezer::Albums(albums) = reader
            .linked_to_deezer(DeezerId::Album(302127))
            .await
            .unwrap()
        else {
            panic!("an album id gives albums");
        };
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].title, "Night Ferry");

        let LinkedToDeezer::Artists(artists) =
            reader.linked_to_deezer(DeezerId::Artist(27)).await.unwrap()
        else {
            panic!("an artist id gives artists");
        };
        assert_eq!(artists[0].name, "Marrow Choir");
        assert_eq!(seen.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn a_deezer_id_nothing_is_linked_to_is_not_found() {
        let (base, _) = serve(vec![missing(), ok(links("artist", &[RELEASE]))]);
        let reader = reader(&base);
        for id in [DeezerId::Track(1), DeezerId::Album(2)] {
            let answer = reader.linked_to_deezer(id).await;
            assert!(
                matches!(answer, Err(MetadataError::NotFound { .. })),
                "{answer:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_candidate_that_cannot_be_read_fails_the_whole_answer() {
        let (base, _) = serve(vec![
            ok(links("release", &[RELEASE, SINGLE])),
            ok(TWO_DISCS),
            ok("not what was asked for"),
        ]);
        assert!(reader(&base)
            .linked_to_deezer(DeezerId::Album(302127))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn a_busy_musicbrainz_is_asked_again_and_then_reported_busy() {
        let busy = || {
            (
                Reply {
                    status: 503,
                    body: r#"{"error":"The MusicBrainz web server is currently busy."}"#.into(),
                },
                vec![("Retry-After", "0".to_string())],
            )
        };
        let (base, seen) = serve_with_headers(vec![
            busy(),
            (ok(links("artist", &[])), vec![]),
            busy(),
            busy(),
        ]);
        let mut client = stub_client(&base);
        client.max_retries = 2;
        let reader = MusicBrainzProvider::over(client);

        let answer = reader.linked_to_deezer(DeezerId::Artist(27)).await;
        assert!(matches!(answer, Err(MetadataError::NotFound { .. })));
        let answer = reader.find_tracks("marrow choir", 10).await;
        assert!(
            matches!(answer, Err(MetadataError::RateLimited { .. })),
            "{answer:?}"
        );
        assert_eq!(seen.lock().unwrap().len(), 4);
    }

    /// Each kind of address that is asked for has an answer that leads to the next one.
    fn musicbrainz(request: &Seen) -> Reply {
        let (path, query) = (request.target.trim_start_matches("/ws/2/"))
            .split_once('?')
            .unwrap();
        let artist = r#"{"id":"a0000001-2222-4222-8222-222222222222","name":"Marrow Choir","sort-name":"Marrow Choir"}"#;
        ok(match path.split_once('/').unwrap_or((path, "")) {
            ("url", _) if query.contains("Ftrack%2F") => DEEZER_TRACK.to_string(),
            ("url", _) if query.contains("Falbum%2F") => links("release", &[RELEASE]),
            ("url", _) => links("artist", &[RELEASE]),
            ("genre", "all") => "folk\nrock\n".into(),
            ("recording", "") => PLACES.into(),
            ("recording", id) => format!(r#"{{"id":"{id}","title":"Slack Tide"}}"#),
            ("artist", "") => ARTISTS.into(),
            ("artist", _) => artist.into(),
            ("release-group", _) => GROUPS.into(),
            ("release", "") if query.contains("query=") => {
                r#"{"created":"2026-12-30T00:00:00Z","count":0,"offset":0,"releases":[]}"#.into()
            }
            ("release", "") => APPEARANCES.into(),
            ("release", _) => TWO_DISCS.into(),
            other => panic!("{other:?} has no answer"),
        })
    }

    #[tokio::test]
    async fn every_search_and_lookup_asks_musicbrainz_encrypted() {
        let web = WebHost::serve("musicbrainz.org", musicbrainz);
        let mut client = client_over(web.client(), None);
        client.drop_ratelimit();
        let reader = &MusicBrainzProvider::over(client);
        let track = &CatalogKey::track(RELEASE, SLACK_TIDE).unwrap();
        let recording = &CatalogKey::recording(SINGLE, SLACK_TIDE).unwrap();
        let named = EditionsOf::Named {
            artist: "Marrow Choir",
            title: "Night Ferry",
        };
        let (words, by) = ("night ferry", Some("Marrow Choir"));
        let turns = Arc::new(MbTurns::every(Duration::from_millis(1)));
        let imports = start_over(web.client(), None, turns, Box::new(|| None)).unwrap();
        let import_asks = async |target: String| {
            let answer = reqwest::get(format!("http://{imports}/ws/2/{target}&fmt=json")).await?;
            answer.error_for_status()
        };

        macro_rules! asks_encrypted {
            ($($lookup:expr => $requests:literal),+ $(,)?) => {$(
                let answer = $lookup.await.map(drop);
                let asked = std::mem::take(&mut *web.seen.lock().unwrap());
                let what = stringify!($lookup);
                assert!(asked.iter().all(|r| r.is_encrypted), "{what} asked {asked:?}");
                assert!(answer.is_ok(), "{what}: {answer:?}");
                assert_eq!(asked.len(), $requests, "{what} asked {asked:?}");
            )+};
        }
        asks_encrypted! {
            reader.find_tracks(words, 5) => 1,
            reader.find_albums(words, 5) => 1,
            reader.find_artists(words, 5) => 1,
            reader.album_detail(RELEASE) => 1,
            reader.artist_catalog(ArtistRef::Mbid(RELEASE), 5) => 5,
            reader.artist_catalog(ArtistRef::Name("Marrow Choir"), 5) => 4,
            reader.late_albums(RELEASE, &[]) => 1,
            reader.editions(EditionsOf::Mbid(RELEASE)) => 2,
            reader.editions(named) => 2,
            reader.find_by_key(track) => 1,
            reader.find_by_key(recording) => 1,
            reader.linked_to_deezer(DeezerId::Album(1)) => 2,
            reader.linked_to_deezer(DeezerId::Artist(1)) => 2,
            reader.linked_to_deezer(DeezerId::Track(3135553)) => 4,
            reader.search_albums(by, words, 5) => 2,
            reader.search_tracks(by, words, 5) => 2,
            reader.search_studio_tracks(by, words, 5) => 2,
            reader.search_artists(words, 5) => 1,
            discography_with(&reader.client, "Marrow Choir", None, 5) => 4,
            recording_releases_with(&reader.client, SLACK_TIDE, 0, 5) => 2,
            reader.genre_names() => 1,
            import_asks("recording?query=recording:(slack+tide)".into()) => 1,
            import_asks(format!("recording/{SLACK_TIDE}?inc=artists%2Bisrcs")) => 1,
            import_asks("release?query=release:(night+ferry)".into()) => 1,
            import_asks(format!("release/{RELEASE}?inc=recordings")) => 1,
            import_asks(format!("artist/{RELEASE}?inc=genres")) => 1,
        }
    }
}
