//! Where music outside the library is looked up: the catalog on this server, and MusicBrainz
//! behind it.

use std::any::Any;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use futures::future::BoxFuture;
use soulbeet::catalog_track::{ArtistRef, EditionsOf, TrackFound};
use soulbeet::local_catalog::manifest::Manifest;
use soulbeet::local_catalog::{LocalCatalog, OpenError};
use soulbeet::musicbrainz::MusicBrainzProvider;
use soulbeet::traits::{CatalogReader, KnowledgeCache};
use soulbeet::MetadataError;
use tracing::{error, warn};

use super::music_catalog::{Files, Reader, Snapshot};
use crate::models::knowledge_cache::SqliteKnowledgeCache;
use crate::services;

/// Some of these words are in every catalog worth having.
const SAMPLES: [&str; 3] = ["love", "live", "the"];
/// How long they are looked for. A disk that takes longer says nothing about the file.
const SAMPLE_TIME: Duration = Duration::from_secs(60);

/// Keeps answers of MusicBrainz for everybody on this server.
pub(super) static KEPT: LazyLock<Arc<dyn KnowledgeCache>> =
    LazyLock::new(|| Arc::new(SqliteKnowledgeCache::new((*crate::db::DB).clone())));

static LIVE: LazyLock<Arc<dyn CatalogReader>> =
    LazyLock::new(|| Arc::new(MusicBrainzProvider::new().kept_in(KEPT.clone())));

/// The active catalog, opened.
pub struct OpenCatalog {
    pub catalog: LocalCatalog,
    /// Leaves the files on the disk until this is dropped. Stands last, so that they are closed by
    /// then.
    _file: Arc<dyn Any + Send + Sync>,
}

impl AsRef<LocalCatalog> for OpenCatalog {
    fn as_ref(&self) -> &LocalCatalog {
        &self.catalog
    }
}

/// Opens what `music_catalog` activates.
pub fn opener() -> Reader {
    Reader {
        probe: Box::new(|files| Box::pin(async move { probe(&files, SAMPLE_TIME).await })),
        activated: Box::new(|snapshot| Box::pin(activate(snapshot))),
    }
}

async fn activate(snapshot: Option<Arc<Snapshot>>) {
    let opened = match snapshot {
        Some(snapshot) => open_best(snapshot.files()).await.map(|catalog| {
            Arc::new(OpenCatalog {
                catalog,
                _file: snapshot,
            })
        }),
        None => None,
    };
    services::set_local_catalog(opened);
    super::clips::forget();
}

/// Without its additions when only those do not open.
async fn open_best(mut files: Files) -> Option<LocalCatalog> {
    let mut opened = open(&files).await;
    if let (Err(e), Some(_)) = (&opened, files.additions.take()) {
        error!("The music catalog does not open with its additions: {e}");
        opened = open(&files).await;
    }
    opened
        .inspect_err(|e| {
            error!("The music catalog does not open, MusicBrainz is asked instead: {e}")
        })
        .ok()
}

async fn open(files: &Files) -> Result<LocalCatalog, OpenError> {
    match &files.additions {
        Some(additions) => LocalCatalog::open_with(&files.full, additions).await,
        None => LocalCatalog::open(&files.full).await,
    }
}

/// Tells whether `files` can be used: the newest is what the manifest beside it says, and the pages
/// of what a search finds in them open, as far as `time` allows to look.
async fn probe(files: &Files, time: Duration) -> Result<(), String> {
    let newest = files.additions.as_ref().unwrap_or(&files.full);
    let manifest = tokio::fs::read(newest.with_file_name("manifest.json")).await;
    let manifest = manifest.map_err(|e| format!("its manifest cannot be read: {e}"))?;
    let manifest = Manifest::parse(&manifest).map_err(|e| e.to_string())?;
    let listed = match &files.additions {
        Some(_) => manifest.additions.map(|additions| additions.generation),
        None => Some(manifest.generation),
    };
    let listed = listed.map(|generation| generation.to_string());
    let catalog = open(files).await.map_err(|e| e.to_string())?;
    let catalog = catalog.with_time_limit(Duration::MAX);
    let own = catalog.additions().or_else(|| catalog.generation());
    let result = if own == listed.as_deref() {
        let sampled = tokio::time::timeout(time, sample(&catalog)).await;
        sampled.unwrap_or_else(|_| {
            warn!("The disk is too slow to try the whole music catalog, which is used");
            Ok(())
        })
    } else {
        let named = |generation: Option<&str>| generation.unwrap_or("unknown").to_string();
        let (own, listed) = (named(own), named(listed.as_deref()));
        Err(format!("it is version {own} and not {listed}"))
    };
    let unread = catalog.unread_additions().map(str::to_string);
    catalog.close().await;
    result.and(unread.map_or(Ok(()), Err))
}

async fn sample(catalog: &LocalCatalog) -> Result<(), String> {
    let broken = |e: MetadataError| e.to_string();
    for words in SAMPLES {
        for track in catalog.find_tracks(words, 3).await.map_err(broken)? {
            let key = track.key.as_deref().and_then(|key| key.parse().ok());
            let key = key.ok_or_else(|| format!("'{}' has no key", track.title))?;
            if catalog.find_by_key(&key).await.map_err(broken)? == TrackFound::Gone {
                return Err(format!("{key} leads nowhere"));
            }
        }
        for album in catalog.find_albums(words, 3).await.map_err(broken)? {
            let detail = catalog.album_detail(&album.id).await.map_err(broken)?;
            if detail.tracks.is_empty() {
                return Err(format!("'{}' has no tracks", album.title));
            }
            let editions = catalog.editions(EditionsOf::Mbid(&album.id));
            editions.await.map_err(broken)?;
        }
        for artist in catalog.find_artists(words, 3).await.map_err(broken)? {
            let page = catalog.artist_catalog(ArtistRef::Mbid(&artist.id), 10);
            page.await.map_err(broken)?;
        }
    }
    Ok(())
}

/// Whom one request asks. It stays on the catalog that was active when it came in.
#[derive(Clone)]
pub(crate) struct Readers {
    pub local: Option<Arc<OpenCatalog>>,
    pub live: Arc<dyn CatalogReader>,
}

impl Readers {
    pub fn now() -> Self {
        Self {
            local: services::local_catalog(),
            live: LIVE.clone(),
        }
    }

    /// Names both files of the catalog.
    pub fn generation(&self) -> Option<String> {
        let catalog = &self.local.as_ref()?.catalog;
        let full = catalog.generation()?;
        Some(match catalog.additions() {
            Some(additions) => format!("{full}+{additions}"),
            None => full.to_string(),
        })
    }

    /// The catalog on this server, else MusicBrainz where that does not know it or cannot be read.
    /// `is_known` tells an answer from one that only says that there is none.
    pub async fn ask<'a, T>(
        &'a self,
        ask: impl Fn(&'a dyn CatalogReader) -> BoxFuture<'a, Result<T, MetadataError>>,
        is_known: impl Fn(&T) -> bool,
    ) -> Result<T, MetadataError> {
        if let Some(local) = &self.local {
            match ask(&local.catalog).await {
                Ok(found) if is_known(&found) => return Ok(found),
                Ok(_) | Err(MetadataError::NotFound { .. }) => {}
                Err(e) => warn!("Asking MusicBrainz in place of the music catalog: {e}"),
            }
        }
        ask(self.live.as_ref()).await
    }
}

#[cfg(test)]
pub(crate) mod test_readers {
    use std::collections::HashSet;
    use std::path::Path;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use shared::catalog_key::CatalogKey;
    use shared::failure::Service;
    use shared::metadata::{
        AlbumEdition, ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogArtist, CatalogTrack,
    };
    use soulbeet::catalog_track::{DeezerId, LateAlbum, LinkedToDeezer};
    use sqlx::sqlite::SqliteConnectOptions;
    use sqlx::{ConnectOptions, Connection};

    use super::*;

    /// An id of the builder's small catalog: `kind` is a for artists, b for release groups, c for
    /// releases, d for recordings and e for tracks.
    pub fn mbid(kind: char, nth: u32) -> String {
        format!("{kind}0000000-0000-4000-8000-{nth:012}")
    }

    pub fn track(id: &str, title: &str, artist: &str) -> CatalogTrack {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": title, "artist": artist, "provider": "musicbrainz",
        }))
        .unwrap()
    }

    pub fn album(id: &str, title: &str, artist: &str) -> CatalogAlbum {
        serde_json::from_value(serde_json::json!({
            "id": id, "title": title, "artist": artist, "provider": "musicbrainz",
        }))
        .unwrap()
    }

    pub fn artist(id: &str, name: &str) -> CatalogArtist {
        serde_json::from_value(serde_json::json!({
            "id": id, "name": name, "provider": "musicbrainz",
        }))
        .unwrap()
    }

    /// Damage after which no lookup of a song ends.
    pub const ENDLESS_SONGS: &str = "ALTER TABLE recording RENAME TO kept;
        CREATE VIEW recording AS
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n)
        SELECT kept.* FROM kept, n WHERE n.i < 0";

    /// The builder's small catalog, opened.
    pub async fn small_catalog() -> Arc<OpenCatalog> {
        damaged_catalog("").await
    }

    /// The same after `damage`, which is SQL.
    pub async fn damaged_catalog(damage: &str) -> Arc<OpenCatalog> {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("catalog.db");
        catalog_builder::fixture::build_snapshot(&file).unwrap();
        change(&file, damage).await;
        Arc::new(OpenCatalog {
            catalog: LocalCatalog::open(&file).await.unwrap(),
            _file: Arc::new(dir),
        })
    }

    pub async fn change(file: &Path, sql: &str) {
        let options = SqliteConnectOptions::new().filename(file);
        let mut db = options.connect().await.unwrap();
        sqlx::raw_sql(sql).execute(&mut db).await.unwrap();
        db.close().await.unwrap();
    }

    /// A MusicBrainz that knows what a test gave it and notes what it is asked.
    #[derive(Default)]
    pub struct FakeLive {
        pub tracks: Vec<CatalogTrack>,
        pub albums: Vec<CatalogAlbum>,
        pub artists: Vec<CatalogArtist>,
        pub detail: Option<CatalogAlbumDetail>,
        pub editions: Vec<AlbumEdition>,
        pub linked: Option<LinkedToDeezer>,
        pub late: Vec<LateAlbum>,
        /// How long each answer takes.
        pub takes: Duration,
        /// The questions that get no answer.
        pub down: Mutex<HashSet<&'static str>>,
        pub asked: Mutex<Vec<&'static str>>,
        /// The albums that the last question for late ones left out.
        pub known: Mutex<Vec<String>>,
    }

    pub const EVERYTHING: [&str; 9] = [
        "tracks", "albums", "artists", "album", "artist", "editions", "key", "linked", "late",
    ];

    impl FakeLive {
        pub fn down(self) -> Self {
            *self.down.lock().unwrap() = EVERYTHING.into();
            self
        }

        pub fn asked(&self) -> Vec<&'static str> {
            self.asked.lock().unwrap().clone()
        }

        async fn hear<T>(
            &self,
            question: &'static str,
            answer: Option<T>,
        ) -> Result<T, MetadataError> {
            self.asked.lock().unwrap().push(question);
            if !self.takes.is_zero() {
                tokio::time::sleep(self.takes).await;
            }
            let service = Service::Musicbrainz;
            if self.down.lock().unwrap().contains(question) {
                return Err(MetadataError::Unavailable {
                    service,
                    status: Some(503),
                    raw: "no answer".into(),
                });
            }
            answer.ok_or(MetadataError::NotFound {
                service,
                status: Some(404),
                raw: "Not Found".into(),
            })
        }
    }

    #[async_trait]
    impl CatalogReader for FakeLive {
        fn generation(&self) -> Option<&str> {
            None
        }
        async fn find_tracks(&self, _: &str, _: usize) -> Result<Vec<CatalogTrack>, MetadataError> {
            self.hear("tracks", Some(self.tracks.clone())).await
        }
        async fn find_albums(&self, _: &str, _: usize) -> Result<Vec<CatalogAlbum>, MetadataError> {
            self.hear("albums", Some(self.albums.clone())).await
        }
        async fn find_artists(
            &self,
            _: &str,
            _: usize,
        ) -> Result<Vec<CatalogArtist>, MetadataError> {
            self.hear("artists", Some(self.artists.clone())).await
        }
        async fn album_detail(&self, _: &str) -> Result<CatalogAlbumDetail, MetadataError> {
            self.hear("album", self.detail.clone()).await
        }
        async fn artist_catalog(
            &self,
            _: ArtistRef<'_>,
            _: usize,
        ) -> Result<ArtistCatalog, MetadataError> {
            self.hear("artist", None).await
        }
        async fn late_albums(
            &self,
            _: &str,
            known: &[String],
        ) -> Result<Vec<LateAlbum>, MetadataError> {
            *self.known.lock().unwrap() = known.to_vec();
            self.hear("late", Some(self.late.clone())).await
        }
        async fn editions(&self, _: EditionsOf<'_>) -> Result<Vec<AlbumEdition>, MetadataError> {
            self.hear("editions", Some(self.editions.clone())).await
        }
        async fn find_by_key(&self, _: &CatalogKey) -> Result<TrackFound, MetadataError> {
            self.hear("key", Some(TrackFound::Gone)).await
        }
        async fn linked_to_deezer(&self, _: DeezerId) -> Result<LinkedToDeezer, MetadataError> {
            self.hear("linked", self.linked.clone()).await
        }
    }

    /// Readers with the small catalog, and what stands in for MusicBrainz.
    pub async fn with_catalog(live: FakeLive) -> (Readers, Arc<FakeLive>) {
        let (readers, live) = without_catalog(live);
        let local = Some(small_catalog().await);
        (Readers { local, ..readers }, live)
    }

    pub fn without_catalog(live: FakeLive) -> (Readers, Arc<FakeLive>) {
        let live = Arc::new(live);
        let readers = Readers {
            local: None,
            live: live.clone(),
        };
        (readers, live)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use catalog_builder::fixture::{
        build_additions, build_snapshot, ADDITIONS_GENERATION, GENERATION,
    };

    use super::*;

    /// Puts the manifest that an installation leaves beside `file`, with these generations.
    fn list(file: &Path, full: &str, additions: Option<&str>) {
        let bytes = std::fs::metadata(file).unwrap().len();
        let sha256 = "0".repeat(64);
        let part = |name: &str| {
            serde_json::json!([{"name": name, "bytes": 1, "sha256": sha256, "offset": 0,
                                "raw_bytes": bytes}])
        };
        let mut manifest = serde_json::json!({
            "format": 1, "schema": 1, "issue": 1, "generation": full,
            "source_date": "2026-12-30", "counts": {}, "file_bytes": bytes,
            "file_sha256": sha256, "parts": part("catalog-0000.zst"),
        });
        if let Some(additions) = additions {
            manifest["additions"] = serde_json::json!({
                "base": full, "generation": additions, "source_date": "2027-01-27", "counts": {},
                "file_bytes": bytes, "sha256": sha256, "parts": part("additions-0000.zst"),
            });
        }
        std::fs::write(file.with_file_name("manifest.json"), manifest.to_string()).unwrap();
    }

    /// The small catalog and its additions, each as an installation leaves it.
    fn installed(dir: &Path) -> (PathBuf, PathBuf) {
        let (full, additions) = (dir.join("full/catalog.db"), dir.join("new/additions.db"));
        for file in [&full, &additions] {
            std::fs::create_dir(file.parent().unwrap()).unwrap();
        }
        build_snapshot(&full).unwrap();
        list(&full, GENERATION, None);
        build_additions(&additions).unwrap();
        list(&additions, GENERATION, Some(ADDITIONS_GENERATION));
        (full, additions)
    }

    #[tokio::test]
    async fn a_catalog_is_used_only_when_it_is_what_its_manifest_says() {
        let dir = tempfile::tempdir().unwrap();
        let (full, _) = installed(dir.path());
        let files = Files {
            full: full.clone(),
            additions: None,
        };
        assert_eq!(probe(&files, SAMPLE_TIME).await, Ok(()));

        list(&full, "20270101-000000-1", None);
        let refused = probe(&files, SAMPLE_TIME).await.unwrap_err();
        assert!(refused.contains(GENERATION), "{refused}");
        assert!(refused.contains("20270101-000000-1"), "{refused}");

        std::fs::write(&full, "no catalog").unwrap();
        assert!(probe(&files, SAMPLE_TIME).await.is_err());
    }

    #[tokio::test]
    async fn additions_are_used_only_with_the_catalog_they_belong_to() {
        let dir = tempfile::tempdir().unwrap();
        let (full, additions) = installed(dir.path());
        let files = Files {
            full: full.clone(),
            additions: Some(additions.clone()),
        };
        assert_eq!(probe(&files, SAMPLE_TIME).await, Ok(()));
        let with_itself = Files {
            full: full.clone(),
            additions: Some(full.clone()),
        };
        assert!(probe(&with_itself, SAMPLE_TIME).await.is_err());

        list(&additions, GENERATION, Some("20270201-000000-1"));
        let refused = probe(&files, SAMPLE_TIME).await.unwrap_err();
        assert!(refused.contains(ADDITIONS_GENERATION), "{refused}");
        std::fs::write(&additions, "no catalog").unwrap();
        assert!(probe(&files, SAMPLE_TIME).await.is_err());
    }

    #[tokio::test]
    async fn additions_that_open_and_cannot_be_read_are_not_used() {
        let dir = tempfile::tempdir().unwrap();
        let (full, additions) = installed(dir.path());
        test_readers::change(&additions, "DROP TABLE recording").await;
        let additions = Some(additions);
        let refused = probe(&Files { full, additions }, SAMPLE_TIME)
            .await
            .unwrap_err();
        assert!(refused.contains("recording"), "{refused}");
    }

    #[tokio::test]
    async fn a_catalog_on_a_disk_too_slow_to_tell_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let (full, _) = installed(dir.path());
        test_readers::change(&full, test_readers::ENDLESS_SONGS).await;
        let files = Files {
            full,
            additions: None,
        };
        assert_eq!(probe(&files, Duration::from_millis(300)).await, Ok(()));
    }

    #[tokio::test]
    async fn additions_that_went_bad_on_the_disk_leave_the_full_catalog_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let (full, additions) = installed(dir.path());
        let bytes = std::fs::metadata(&additions).unwrap().len();
        std::fs::write(&additions, vec![b'x'; bytes as usize]).unwrap();
        let additions = Some(additions);
        let catalog = open_best(Files { full, additions }).await.unwrap();
        assert_eq!(catalog.generation(), Some(GENERATION));
        assert_eq!(catalog.additions(), None);
    }

    #[tokio::test]
    async fn a_running_search_is_not_shared_with_one_that_knows_newer_albums() {
        let dir = tempfile::tempdir().unwrap();
        let (full, additions) = installed(dir.path());
        let mut generations = Vec::new();
        for additions in [None, Some(additions)] {
            let files = Files {
                full: full.clone(),
                additions,
            };
            let local = Some(Arc::new(OpenCatalog {
                catalog: open(&files).await.unwrap(),
                _file: Arc::new(()),
            }));
            let live = LIVE.clone();
            generations.push(Readers { local, live }.generation().unwrap());
        }
        assert_ne!(generations[0], generations[1]);
    }
}
