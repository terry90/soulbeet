use super::*;

pub(super) fn download_subtitle(total: i64, saved: i64, offline: bool) -> String {
    if offline {
        return format!("{saved} downloaded");
    }
    if saved > 0 && saved < total {
        return format!("{saved} of {total} downloaded");
    }
    if saved > 0 {
        return format!("{saved} downloaded");
    }
    if total == 1 {
        "1 track".to_string()
    } else {
        format!("{total} tracks")
    }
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
        if rows.is_empty() {
            return Ok(HashSet::new());
        }
        Ok(tokio::task::spawn_blocking(move || {
            rows.into_iter()
                .filter(|(_, path, bytes)| {
                    *bytes > 0
                        && std::fs::metadata(path)
                            .is_ok_and(|m| m.is_file() && m.len() == *bytes as u64)
                })
                .map(|(id, _, _)| id)
                .collect()
        })
        .await
        .map_err(std::io::Error::other)?)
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
