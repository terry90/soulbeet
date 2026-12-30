//! Where music outside the library is looked up: the catalog on this server, and MusicBrainz
//! behind it.

use std::any::Any;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use futures::future::BoxFuture;
use soulbeet::catalog_track::{ArtistRef, EditionsOf, TrackFound};
use soulbeet::local_catalog::manifest::Manifest;
use soulbeet::local_catalog::LocalCatalog;
use soulbeet::musicbrainz::MusicBrainzProvider;
use soulbeet::traits::{CatalogReader, KnowledgeCache};
use soulbeet::MetadataError;
use tracing::{error, warn};

use super::music_catalog::{Reader, Snapshot};
use crate::models::knowledge_cache::SqliteKnowledgeCache;
use crate::services;

/// Some of these words are in every catalog worth having.
const SAMPLES: [&str; 3] = ["love", "live", "the"];

/// Keeps answers of MusicBrainz for everybody on this server.
pub(super) static KEPT: LazyLock<Arc<dyn KnowledgeCache>> =
    LazyLock::new(|| Arc::new(SqliteKnowledgeCache::new((*crate::db::DB).clone())));

static LIVE: LazyLock<Arc<dyn CatalogReader>> =
    LazyLock::new(|| Arc::new(MusicBrainzProvider::new().kept_in(KEPT.clone())));

/// The active catalog, opened.
pub struct OpenCatalog {
    pub catalog: LocalCatalog,
    /// Leaves the file on the disk until this is dropped. Stands last, so that the file is closed
    /// by then.
    _file: Arc<dyn Any + Send + Sync>,
}

/// Opens what `music_catalog` activates.
pub fn opener() -> Reader {
    Reader {
        probe: Box::new(|file| Box::pin(async move { probe(&file).await })),
        activated: Box::new(|snapshot| Box::pin(activate(snapshot))),
    }
}

async fn activate(snapshot: Option<Arc<Snapshot>>) {
    let opened = match snapshot {
        Some(snapshot) => match LocalCatalog::open(&snapshot.path()).await {
            Ok(catalog) => Some(Arc::new(OpenCatalog {
                catalog,
                _file: snapshot,
            })),
            Err(e) => {
                error!("The music catalog does not open, MusicBrainz is asked instead: {e}");
                None
            }
        },
        None => None,
    };
    services::set_local_catalog(opened);
}

/// Tells whether `file` can be used: it is what the manifest beside it says, and the pages of what
/// a search finds in it open.
async fn probe(file: &Path) -> Result<(), String> {
    let manifest = tokio::fs::read(file.with_file_name("manifest.json")).await;
    let manifest = manifest.map_err(|e| format!("its manifest cannot be read: {e}"))?;
    let manifest = Manifest::parse(&manifest).map_err(|e| e.to_string())?;
    let catalog = LocalCatalog::open(file).await.map_err(|e| e.to_string())?;
    let result = match catalog.generation() {
        Some(own) if own == manifest.generation.to_string() => sample(&catalog).await,
        own => Err(format!(
            "it is version {} and not {}",
            own.unwrap_or("unknown"),
            manifest.generation
        )),
    };
    catalog.close().await;
    result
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

    pub fn generation(&self) -> Option<String> {
        let local = self.local.as_ref()?;
        local.catalog.generation().map(str::to_string)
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
    use std::sync::Mutex;
    use std::time::Duration;

    use async_trait::async_trait;
    use shared::catalog_key::CatalogKey;
    use shared::failure::Service;
    use shared::metadata::{
        AlbumEdition, ArtistCatalog, CatalogAlbum, CatalogAlbumDetail, CatalogArtist, CatalogTrack,
    };
    use soulbeet::catalog_track::{DeezerId, LateAlbum, LinkedToDeezer};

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

    /// The builder's small catalog, opened.
    pub async fn small_catalog() -> Arc<OpenCatalog> {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("catalog.db");
        catalog_builder::fixture::build_snapshot(&file).unwrap();
        Arc::new(OpenCatalog {
            catalog: LocalCatalog::open(&file).await.unwrap(),
            _file: Arc::new(dir),
        })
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
        async fn find_tracks(
            &self,
            _: &str,
            _: usize,
        ) -> Result<Vec<CatalogTrack>, MetadataError> {
            self.hear("tracks", Some(self.tracks.clone())).await
        }
        async fn find_albums(
            &self,
            _: &str,
            _: usize,
        ) -> Result<Vec<CatalogAlbum>, MetadataError> {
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
    use super::*;
    use catalog_builder::fixture::{build_snapshot, GENERATION};

    /// A catalog file as an installation leaves it, with a manifest that names `generation`.
    fn installed(generation: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("catalog.db");
        build_snapshot(&file).unwrap();
        let bytes = std::fs::metadata(&file).unwrap().len();
        let manifest = serde_json::json!({
            "format": 1, "schema": 1, "min_reader": 1, "generation": generation,
            "source_date": "2026-12-30", "counts": {}, "file_bytes": bytes,
            "file_sha256": "0".repeat(64),
            "parts": [{"name": "catalog-0000.zst", "bytes": 1, "sha256": "0".repeat(64),
                       "offset": 0, "raw_bytes": bytes}],
        });
        std::fs::write(dir.path().join("manifest.json"), manifest.to_string()).unwrap();
        (dir, file)
    }

    #[tokio::test]
    async fn a_catalog_is_used_only_when_it_is_what_its_manifest_says() {
        let (_dir, file) = installed(GENERATION);
        assert_eq!(probe(&file).await, Ok(()));

        let (_dir, other) = installed("20270101-000000-1");
        let refused = probe(&other).await.unwrap_err();
        assert!(refused.contains(GENERATION), "{refused}");
        assert!(refused.contains("20270101-000000-1"), "{refused}");

        std::fs::write(&file, "no catalog").unwrap();
        assert!(probe(&file).await.is_err());
    }
}
