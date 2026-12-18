use super::*;
use crate::audio_storage::Availability;

pub(super) fn download_subtitle(
    t: soulbeet_i18n::Translator,
    total: i64,
    saved: i64,
    offline: bool,
) -> String {
    let saved_u64 = saved.max(0) as u64;
    let total_u64 = total.max(0) as u64;
    if offline {
        return t.auto_browse_downloaded_count(saved_u64);
    }
    if saved > 0 && saved < total {
        return t.auto_browse_downloaded_of_total(saved_u64, total_u64);
    }
    if saved > 0 {
        return t.auto_browse_downloaded_count(saved_u64);
    }
    t.player_track_count(total_u64)
}

impl AutoBrowseEngine {
    /// Check real files outside the SQLite worker. A cache entry can outlive an
    /// evicted or truncated file. Verify each file once even if many mixes use it.
    pub(super) async fn available_ids(
        &self,
        condition: &str,
        filter: Option<&str>,
    ) -> CoreResult<HashSet<String>> {
        let sql = format!(
            "SELECT od.track_id, od.local_path, od.size_bytes
             FROM offline_downloads od JOIN tracks t ON t.id = od.track_id WHERE {condition}"
        );
        let mut query = sqlx::query_as::<_, (String, String, i64)>(&sql);
        if let Some(value) = filter {
            query = query.bind(value);
        }
        let rows = query.fetch_all(&self.pool).await?;
        let (ids, files): (Vec<_>, Vec<_>) = rows
            .into_iter()
            .map(|(id, path, size)| (id, (path, size)))
            .unzip();
        let states = self.audio_storage.inspect(files).await?;
        Ok(ids
            .into_iter()
            .zip(states)
            .filter_map(|(id, state)| (state == Availability::Complete).then_some(id))
            .collect())
    }

    /// A single bound JSON array avoids the SQLite bind limit for large collections.
    pub(super) async fn downloaded_json(
        &self,
        condition: &str,
        filter: Option<&str>,
    ) -> CoreResult<String> {
        Ok(serde_json::to_string(
            &self.available_ids(condition, filter).await?,
        )?)
    }

    pub(super) async fn offline_filter(&self, offline: bool) -> CoreResult<Option<String>> {
        if offline {
            Ok(Some(self.downloaded_json("1", None).await?))
        } else {
            Ok(None)
        }
    }

    /// Return just the requested tracks that have a complete audio file on disk.
    pub async fn offline_track_set_for<'a>(
        &self,
        track_ids: impl IntoIterator<Item = &'a str>,
    ) -> CoreResult<HashSet<String>> {
        let ids: HashSet<_> = track_ids.into_iter().collect();
        if ids.is_empty() {
            return Ok(HashSet::new());
        }
        self.available_ids(
            "od.track_id IN (SELECT value FROM json_each(?))",
            Some(&serde_json::to_string(&ids)?),
        )
        .await
    }
}
