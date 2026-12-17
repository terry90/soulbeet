use std::io;
use std::sync::{Arc, OnceLock};

use sqlx::SqlitePool;

use crate::error::CoreResult;
use crate::ffi::SharedAudioStorage;

pub(crate) fn is_document(path: &str) -> bool {
    path.starts_with("content://")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Availability {
    Complete,
    Incomplete,
    Missing,
    Inaccessible,
}

impl Availability {
    fn from_size(actual: i64, expected: i64) -> Self {
        match actual {
            -1 => Self::Missing,
            n if n < 0 => Self::Inaccessible,
            n if n > 0 && n == expected => Self::Complete,
            _ => Self::Incomplete,
        }
    }

    fn local(path: &str, expected: i64) -> Self {
        match std::fs::metadata(path) {
            Ok(meta) if meta.is_file() => Self::from_size(meta.len() as i64, expected),
            Ok(_) => Self::Incomplete,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Self::Missing,
            Err(_) => Self::Inaccessible,
        }
    }
}

/// One storage provider per open library. The provider may change its chosen
/// destination, but existing documents are always accessed by their own URI.
#[derive(Clone, Default)]
pub(crate) struct AudioStorage(Arc<OnceLock<Arc<dyn SharedAudioStorage>>>);

impl AudioStorage {
    pub(crate) fn install(&self, storage: Box<dyn SharedAudioStorage>) {
        let _ = self.0.set(storage.into());
    }

    pub(crate) async fn destination(&self) -> CoreResult<Option<String>> {
        let Some(host) = self.0.get().cloned() else {
            return Ok(None);
        };
        let destination = tokio::task::spawn_blocking(move || host.destination())
            .await
            .map_err(io::Error::other)?;
        if destination.as_deref() == Some("") {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Choose the download folder again in Settings",
            )
            .into());
        }
        Ok(destination)
    }

    pub(crate) async fn document_states(
        &self,
        pool: &SqlitePool,
    ) -> CoreResult<Vec<(String, i64, Availability)>> {
        let rows = sqlx::query_as::<_, (String, String, i64)>(
            "SELECT track_id, local_path, size_bytes FROM offline_downloads
             WHERE local_path GLOB 'content://*'",
        )
        .fetch_all(pool)
        .await?;
        let (tracks, files): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .map(|(id, path, size)| ((id, size), (path, size)))
            .unzip();
        let states = self.inspect(files).await?;
        Ok(tracks
            .into_iter()
            .zip(states)
            .map(|((id, size), state)| (id, size, state))
            .collect())
    }

    /// One batch per offline request, shared by every query in that request.
    /// SQL excludes unavailable documents and missing or truncated private files
    /// before counting, ranking or paging. None means an unrestricted online query.
    pub(crate) async fn offline_exclusions(
        &self,
        pool: &SqlitePool,
        offline_only: bool,
    ) -> CoreResult<Option<String>> {
        if !offline_only {
            return Ok(None);
        }
        let rows = sqlx::query_as::<_, (String, String, i64)>(
            "SELECT track_id, local_path, size_bytes FROM offline_downloads",
        )
        .fetch_all(pool)
        .await?;
        let (ids, files): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .map(|(id, path, size)| (id, (path, size)))
            .unzip();
        let states = self.inspect(files).await?;
        let excluded: Vec<_> = ids
            .into_iter()
            .zip(states)
            .filter_map(|(id, state)| (state != Availability::Complete).then_some(id))
            .collect();
        Ok(Some(serde_json::to_string(&excluded)?))
    }

    /// One host call for every document in a mixed batch. A provider failure
    /// must never look like the user deleted every file in a folder.
    pub(crate) async fn inspect(&self, files: Vec<(String, i64)>) -> CoreResult<Vec<Availability>> {
        if files.is_empty() {
            return Ok(Vec::new());
        }
        let host = self.0.get().cloned();
        Ok(tokio::task::spawn_blocking(move || {
            let uris: Vec<_> = files
                .iter()
                .filter(|(path, _)| is_document(path))
                .map(|(path, _)| path.clone())
                .collect();
            let count = uris.len();
            let sizes = host
                .filter(|_| count > 0)
                .map(|host| host.sizes(uris))
                .filter(|sizes| sizes.len() == count)
                .unwrap_or_default();
            let mut sizes = sizes.into_iter();
            files
                .into_iter()
                .map(|(path, expected)| {
                    if is_document(&path) {
                        Availability::from_size(sizes.next().unwrap_or(-2), expected)
                    } else {
                        Availability::local(&path, expected)
                    }
                })
                .collect()
        })
        .await
        .map_err(io::Error::other)?)
    }

    /// Publish only a finished private staging file. The returned URI must
    /// already be readable and complete before the database can point to it.
    pub(crate) async fn publish(
        &self,
        destination: String,
        source_path: String,
        artist: String,
        title: String,
        format: String,
        size_bytes: u64,
    ) -> CoreResult<String> {
        let host = self
            .0
            .get()
            .cloned()
            .ok_or_else(|| io::Error::other("shared audio provider unavailable"))?;
        let uri = tokio::task::spawn_blocking(move || {
            let uri = host
                .publish(destination, source_path, artist, title, format)
                .filter(|uri| is_document(uri) && uri.len() > "content://".len())
                .ok_or_else(|| io::Error::other("could not save shared audio"))?;
            if host.sizes(vec![uri.clone()]) != [size_bytes as i64] {
                host.remove(uri);
                return Err(io::Error::other("could not verify shared audio"));
            }
            Ok(uri)
        })
        .await
        .map_err(io::Error::other)??;
        Ok(uri)
    }

    pub(crate) async fn remove(&self, path: &str) -> bool {
        if !is_document(path) {
            return match tokio::fs::remove_file(path).await {
                Ok(()) => true,
                Err(e) => e.kind() == io::ErrorKind::NotFound,
            };
        }
        let Some(host) = self.0.get().cloned() else {
            return false;
        };
        let uri = path.to_owned();
        tokio::task::spawn_blocking(move || host.remove(uri))
            .await
            .unwrap_or(false)
    }
}
