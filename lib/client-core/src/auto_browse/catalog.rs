use super::*;

/// SQLite builds the two name indexes with this collation. Non-Latin initials and
/// numbers sort together after Z. Equal names use the row's ID as a stable tiebreaker.
pub(crate) fn compare_catalog_names(a: &str, b: &str) -> std::cmp::Ordering {
    fn key(name: &str) -> (bool, String) {
        let folded = artist_sort_key(name);
        let other = !folded
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic);
        (other, folded)
    }
    key(a).cmp(&key(b))
}

#[derive(Clone, Copy)]
pub(super) enum Catalog {
    Artists,
    Albums,
}

impl Catalog {
    fn table(self) -> &'static str {
        match self {
            Self::Artists => "artists",
            Self::Albums => "albums",
        }
    }

    // Artist tiles expand through their albums. A guest on a compilation
    // doesn't own that album, even when the song credits them as the performer.
    fn track_source(self) -> (&'static str, &'static str) {
        match self {
            Self::Artists => ("a.artist_id", "tracks t JOIN albums a ON a.id = t.album_id"),
            Self::Albums => ("t.album_id", "tracks t"),
        }
    }

    fn title(self, t: soulbeet_i18n::Translator) -> &'static str {
        match self {
            Self::Artists => t.auto_browse_artists(),
            Self::Albums => t.auto_browse_albums(),
        }
    }

    fn limit(self) -> usize {
        match self {
            Self::Artists => AUTO_BUCKET_ARTISTS_LIMIT,
            Self::Albums => AUTO_BUCKET_ALBUMS_LIMIT,
        }
    }

    /// The table and column references come exclusively from the enum above.
    /// The optional first parameter limits the result to IDs with playable audio.
    fn source(self, offline: bool) -> String {
        let mut sql = format!("FROM {} c WHERE 1", self.table());
        if offline {
            let (key, tracks) = self.track_source();
            sql.push_str(&format!(
                " AND c.id IN (SELECT {key} FROM {tracks} WHERE t.id IN (SELECT value FROM json_each(?)))"
            ));
        }
        sql
    }
}

impl AutoBrowseEngine {
    pub(super) async fn az_bucket(
        &self,
        id: &str,
        offline: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let (catalog, buckets) = if id.starts_with("az_album:") {
            (Catalog::Albums, AZ_ALBUM_BUCKETS)
        } else {
            (Catalog::Artists, AZ_BUCKETS)
        };
        let mut parts = id.split(':');
        let (Some(prefix), Some(letters)) = (parts.next(), parts.next()) else {
            return Ok(vec![]);
        };
        let base = format!("{prefix}:{letters}");
        let Some((_, _, start, end)) = buckets.into_iter().find(|b| b.0 == base) else {
            return Ok(vec![]);
        };
        // Each pair preserves the immediate parent for Media3's item lookups.
        let (mut offset, mut span) = (0usize, usize::MAX);
        while let Some(raw) = parts.next() {
            let Some(from) = raw.parse::<usize>().ok() else {
                return Ok(vec![]);
            };
            let Some(len) = parts.next().and_then(|v| v.parse::<usize>().ok()) else {
                return Ok(vec![]);
            };
            if len == 0
                || from < offset
                || len >= span
                || from.checked_add(len).is_none_or(|end| end > offset + span)
            {
                return Ok(vec![]);
            }
            offset = from;
            span = len;
        }

        // Literal bounds here are from AZ_BUCKETS / AZ_ALBUM_BUCKETS, never a media ID.
        let mut source = catalog.source(offline);
        source.push_str(&format!(" AND c.name COLLATE auto_name >= '{start}'"));
        if end != 'Z' {
            let next = char::from(end as u8 + 1);
            source.push_str(&format!(" AND c.name COLLATE auto_name < '{next}'"));
        }
        let downloads = self.offline_filter(offline).await?;
        let count_sql = format!("SELECT COUNT(*) {source}");
        let mut count = sqlx::query_scalar::<_, i64>(&count_sql);
        if let Some(ids) = &downloads {
            count = count.bind(ids);
        }
        let total = count.fetch_one(&self.pool).await? as usize;
        let len = span.min(total.saturating_sub(offset));
        if len == 0 {
            return Ok(vec![]);
        }
        let order = "ORDER BY c.name COLLATE auto_name, c.id";
        if len <= catalog.limit() {
            return self
                .catalog_page(
                    catalog,
                    &format!("{source} {order} LIMIT {len} OFFSET {offset}"),
                    downloads,
                    None,
                )
                .await;
        }

        // Divide evenly, including libraries large enough to need another level of
        // ranges. SQLite visits just this slice of the covering index for the labels.
        let width = len.div_ceil(len.div_ceil(catalog.limit()).min(catalog.limit()));
        let sql = format!(
            "WITH page AS (
                 SELECT c.name {source} {order} LIMIT {len} OFFSET {offset}
             ), numbered AS (
                 SELECT name, (ROW_NUMBER() OVER () - 1) / {width} AS section FROM page
             )
             SELECT MIN(name COLLATE auto_name), MAX(name COLLATE auto_name), COUNT(*)
             FROM numbered GROUP BY section ORDER BY section"
        );
        let mut query = sqlx::query_as::<_, (String, String, i64)>(&sql);
        if let Some(ids) = &downloads {
            query = query.bind(ids);
        }
        let ranges = query.fetch_all(&self.pool).await?;
        let t = self.translator();
        Ok(ranges
            .into_iter()
            .enumerate()
            .map(|(i, (first, last, size))| {
                let from = offset + i * width;
                let title = if first == last {
                    first
                } else {
                    format!("{first} – {last}")
                };
                folder_node(
                    &format!("{id}:{from}:{size}"),
                    &title,
                    Some(format!(
                        "{} {}–{}",
                        catalog.title(t),
                        from + 1,
                        from + size as usize
                    )),
                    AutoBrowseKind::Folder,
                )
            })
            .collect())
    }

    pub(super) async fn recent_nodes(
        &self,
        catalog: Catalog,
        offline: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let order = match catalog {
            Catalog::Artists => "starred DESC, updated_at DESC, album_count DESC, id",
            Catalog::Albums => "COALESCE(created_at, '') DESC, updated_at DESC, id",
        };
        let source = catalog.source(offline);
        self.catalog_page(
            catalog,
            &format!("{source} ORDER BY {order} LIMIT {AUTO_RECENT_LIMIT}"),
            self.offline_filter(offline).await?,
            None,
        )
        .await
    }

    pub(super) async fn artist_album_nodes(
        &self,
        artist_id: &str,
        offline: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let source = Catalog::Albums.source(offline);
        self.catalog_page(
            Catalog::Albums,
            &format!(
                "{source} AND artist_id = ? ORDER BY COALESCE(year, 0) DESC, name COLLATE auto_name, id"
            ),
            self.offline_filter(offline).await?,
            Some(artist_id),
        )
        .await
    }

    async fn catalog_page(
        &self,
        catalog: Catalog,
        source: &str,
        downloads: Option<String>,
        artist_id: Option<&str>,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let columns = match catalog {
            Catalog::Albums => "artist_name, song_count AS count, year",
            Catalog::Artists => "'' AS artist_name, album_count AS count, NULL AS year",
        };
        let sql = format!("SELECT c.id, c.name, c.cover_art_id, {columns} {source}");
        let mut query = sqlx::query_as::<_, CatalogRow>(&sql);
        if let Some(ids) = &downloads {
            query = query.bind(ids);
        }
        if let Some(id) = artist_id {
            query = query.bind(id);
        }
        let items = query.fetch_all(&self.pool).await?;
        if items.is_empty() {
            return Ok(vec![]);
        }
        let art_map = self
            .cover_art_map_for(items.iter().filter_map(|row| row.cover_art_id.as_deref()))
            .await?;

        // Online, check just the files belonging to this page, not every saved song.
        let ids = serde_json::to_string(&items.iter().map(|row| &row.id).collect::<Vec<_>>())?;
        let (key, tracks) = catalog.track_source();
        let selection = format!("{key} IN (SELECT value FROM json_each(?))");
        let offline = downloads.is_some();
        let available = match downloads {
            Some(ids) => ids,
            None => {
                let filter = match catalog {
                    Catalog::Artists => {
                        format!("t.album_id IN (SELECT a.id FROM albums a WHERE {selection})")
                    }
                    Catalog::Albums => selection.clone(),
                };
                self.downloaded_json(&filter, Some(&ids)).await?
            }
        };
        let sql = format!(
            "SELECT {key}, COUNT(*), SUM(t.id IN (SELECT value FROM json_each(?)))
             FROM {tracks} WHERE {selection} GROUP BY {key}"
        );
        let counts: Vec<(String, i64, i64)> = sqlx::query_as(&sql)
            .bind(available)
            .bind(ids)
            .fetch_all(&self.pool)
            .await?;
        let counts: HashMap<_, _> = counts
            .into_iter()
            .map(|(id, total, saved)| (id, (total, saved)))
            .collect();

        let t = self.translator();
        Ok(items
            .into_iter()
            .map(|row| {
                let (total, saved) = counts.get(&row.id).copied().unwrap_or_default();
                let (kind, prefix, total, subtitle) = match catalog {
                    Catalog::Albums => {
                        let total = total.max(row.count);
                        let artist = match (artist_id, row.year) {
                            (Some(_), Some(year)) => year.to_string(),
                            _ => row.artist_name,
                        };
                        let subtitle = if saved > 0 {
                            format!("{artist} · {}", download_subtitle(t, total, saved, offline))
                        } else {
                            artist
                        };
                        (AutoBrowseKind::Album, "album", total, subtitle)
                    }
                    Catalog::Artists => {
                        let subtitle = if saved > 0 {
                            download_subtitle(t, total, saved, offline)
                        } else {
                            t.auto_browse_album_count(row.count.max(0) as u64)
                        };
                        (AutoBrowseKind::Artist, "artist", total, subtitle)
                    }
                };
                AutoBrowseNode {
                    id: format!("{prefix}:{}", row.id),
                    title: row.name,
                    subtitle: Some(subtitle),
                    kind,
                    playable: true,
                    browsable: true,
                    cover_art_local_path: row
                        .cover_art_id
                        .as_ref()
                        .and_then(|id| art_map.get(id))
                        .cloned(),
                    cover_art_id: row.cover_art_id,
                    is_offline_ready: saved > 0 && saved == total,
                    is_pending_discovery: false,
                    group_title: None,
                    group_kind: None,
                    sleeve_slug: None,
                }
            })
            .collect())
    }
}

#[derive(sqlx::FromRow)]
struct CatalogRow {
    id: String,
    name: String,
    cover_art_id: Option<String>,
    artist_name: String,
    count: i64,
    year: Option<i64>,
}
