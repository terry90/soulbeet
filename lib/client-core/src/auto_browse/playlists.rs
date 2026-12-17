use super::*;

#[derive(sqlx::FromRow)]
struct PlaylistRow {
    #[sqlx(flatten)]
    playlist: LocalPlaylist,
    members: i64,
    saved: i64,
    first_art: Option<String>,
}

impl PlaylistRow {
    fn into_node(
        self,
        t: soulbeet_i18n::Translator,
        offline: bool,
        group: Option<AutoBrowseGroupKind>,
        art: &HashMap<String, String>,
    ) -> AutoBrowseNode {
        let pl = self.playlist;
        let sleeve = resolve_playlist_sleeve_slug(&pl);
        let cover = if sleeve.is_some() {
            None
        } else {
            pl.cover_art_id
                .filter(|s| !s.trim().is_empty())
                .or(self.first_art)
        };
        let total = self.members.max(pl.song_count);
        AutoBrowseNode {
            id: format!("playlist:{}", pl.id),
            title: pl.name,
            subtitle: Some(download_subtitle(t, total, self.saved, offline)),
            kind: AutoBrowseKind::Playlist,
            playable: true,
            browsable: true,
            cover_art_local_path: cover.as_ref().and_then(|id| art.get(id)).cloned(),
            cover_art_id: cover,
            is_offline_ready: total > 0 && self.saved == total,
            is_pending_discovery: matches!(pl.kind.as_str(), "discovery" | "rolling" | "seasonal"),
            group_title: group.map(|g| localized_group_title(t, g).to_string()),
            group_kind: group,
            sleeve_slug: sleeve,
        }
    }
}

impl AutoBrowseEngine {
    /// Count playlist positions, including repeated songs. Restrict offline results
    /// before the cap so a long list of unavailable mixes cannot hide a saved one.
    async fn playlist_rows(
        &self,
        for_you: bool,
        offline: bool,
        downloads: &str,
        limit: usize,
    ) -> CoreResult<Vec<PlaylistRow>> {
        let selection = if for_you {
            "p.kind IN ('seasonal', 'moment', 'discovery', 'rolling')
             AND (p.kind NOT IN ('seasonal', 'moment') OR p.song_count > 0 OR members > 0)
             ORDER BY CASE
                 WHEN LOWER(COALESCE(p.slug, '')) IN ('drive', 'drive_mix', 'drive-mix') THEN 0
                 WHEN p.offline_priority = 1 THEN 1
                 WHEN p.kind = 'seasonal' THEN 2
                 WHEN LOWER(COALESCE(p.slug, '')) LIKE 'taste_island_%' THEN 4
                 WHEN p.kind = 'moment' THEN 3
                 ELSE 5 END, p.updated_at DESC, p.id"
        } else {
            "p.kind IN ('user', 'smart')
             ORDER BY (saved > 0) DESC, EXISTS (
                 SELECT 1 FROM offline_pins op
                 WHERE op.target_kind = 'playlist' AND op.target_id = p.id
             ) DESC, p.updated_at DESC, p.name COLLATE NOCASE, p.id"
        };
        let sql = format!(
            "SELECT p.*,
                (SELECT COUNT(*) FROM playlist_tracks pt WHERE pt.playlist_id = p.id) AS members,
                (SELECT COUNT(*) FROM playlist_tracks pt WHERE pt.playlist_id = p.id
                 AND pt.track_id IN (SELECT value FROM json_each(?1))) AS saved,
                (SELECT t.cover_art_id FROM playlist_tracks pt JOIN tracks t ON t.id = pt.track_id
                 WHERE pt.playlist_id = p.id AND TRIM(t.cover_art_id) != ''
                 ORDER BY pt.position LIMIT 1) AS first_art
             FROM playlists p WHERE (?2 = 0 OR saved > 0) AND {selection} LIMIT ?3"
        );
        Ok(sqlx::query_as(&sql)
            .bind(downloads)
            .bind(offline)
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?)
    }

    async fn playlist_art(&self, rows: &[PlaylistRow]) -> CoreResult<HashMap<String, String>> {
        self.cover_art_map_for(rows.iter().filter_map(|row| {
            row.playlist
                .cover_art_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or(row.first_art.as_deref())
        }))
        .await
    }

    pub(super) async fn playlist_nodes(&self, offline: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let t = self.translator();
        let mut nodes = Vec::new();
        let downloads = self
            .downloaded_json(
                "t.starred = 1 OR t.id IN (
                SELECT pt.track_id FROM playlist_tracks pt JOIN playlists p ON p.id = pt.playlist_id
                WHERE p.kind IN ('user', 'smart')
            )",
                None,
            )
            .await?;
        let (total, saved): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(SUM(id IN (SELECT value FROM json_each(?))), 0)
             FROM tracks WHERE starred = 1",
        )
        .bind(&downloads)
        .fetch_one(&self.pool)
        .await?;
        if total > 0 && (!offline || saved > 0) {
            nodes.push(AutoBrowseNode {
                id: AUTO_PLAYLIST_STARRED.to_string(),
                title: t.auto_browse_starred_favorites().to_string(),
                subtitle: Some(download_subtitle(t, total, saved, offline)),
                kind: AutoBrowseKind::Playlist,
                playable: true,
                browsable: true,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: saved == total,
                is_pending_discovery: false,
                group_title: None,
                group_kind: None,
                sleeve_slug: Some("starred".to_string()),
            });
        }
        let rows = self
            .playlist_rows(
                false,
                offline,
                &downloads,
                AUTO_PLAYLISTS_LIMIT - nodes.len(),
            )
            .await?;
        let art = self.playlist_art(&rows).await?;
        nodes.extend(
            rows.into_iter()
                .map(|row| row.into_node(t, offline, None, &art)),
        );
        Ok(nodes)
    }

    async fn resume_node(&self, offline: bool) -> CoreResult<Option<AutoBrowseNode>> {
        let Some(session) = self.load_resumption_session().await? else {
            return Ok(None);
        };
        let ids = &session.queue_track_ids;
        if ids.is_empty() {
            return Ok(None);
        }

        // Match PlaybackSessionStore's pruning by queue occurrence. When the saved
        // song is gone, continue forward in listening order, then look backwards.
        let current = session.current_index.min(ids.len() - 1);
        let mut order: Vec<_> = session.shuffle_order.iter().map(|&i| i as usize).collect();
        if order.len() != ids.len()
            || order.iter().any(|&i| i >= ids.len())
            || order.iter().collect::<HashSet<_>>().len() != ids.len()
        {
            order = (0..ids.len()).collect();
        }
        let start = order.iter().position(|&i| i == current).unwrap_or_default();
        let candidates: Vec<_> = order[start..]
            .iter()
            .chain(order[..start].iter().rev())
            .map(|&i| ids[i].as_str())
            .collect();
        let available: HashSet<String> = if offline {
            self.offline_track_set_for(candidates.iter().copied())
                .await?
        } else {
            sqlx::query_scalar("SELECT id FROM tracks WHERE id IN (SELECT value FROM json_each(?))")
                .bind(serde_json::to_string(&candidates)?)
                .fetch_all(&self.pool)
                .await?
                .into_iter()
                .collect()
        };
        let Some((index, id)) = candidates
            .into_iter()
            .enumerate()
            .find(|(_, id)| available.contains(*id))
        else {
            return Ok(None);
        };
        let Some(track) = crate::db::get_track(&self.pool, id).await? else {
            return Ok(None);
        };
        let saved = offline || self.offline_track_set_for([id]).await?.contains(id);
        let mut elapsed = if index == 0 {
            session.position_ms / 1000
        } else {
            0
        };
        if track.duration_secs > 0 {
            elapsed = elapsed.min(track.duration_secs as u64);
        }
        let position = if elapsed >= 3600 {
            format!(
                "{}:{:02}:{:02}",
                elapsed / 3600,
                elapsed / 60 % 60,
                elapsed % 60
            )
        } else {
            format!("{}:{:02}", elapsed / 60, elapsed % 60)
        };
        let t = self.translator();
        let art = self
            .cover_art_map_for(track.cover_art_id.as_deref())
            .await?;
        let subtitle = t.auto_browse_resume_elapsed(&track.artist_name, &position);
        let mut node = track_to_node(track, &art, saved);
        node.id = format!("for_you:resume:{id}");
        node.group_title = Some(
            localized_group_title(t, AutoBrowseGroupKind::ContinueListening).to_string(),
        );
        node.group_kind = Some(AutoBrowseGroupKind::ContinueListening);
        node.subtitle = Some(subtitle);
        Ok(Some(node))
    }

    pub(super) async fn for_you_nodes(&self, offline: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut nodes = Vec::new();
        nodes.extend(self.resume_node(offline).await?);

        let downloads = self
            .downloaded_json(
                "t.id IN (SELECT song_id FROM discovery_tracks WHERE LOWER(status) = 'pending')
             OR t.id IN (
                SELECT pt.track_id FROM playlist_tracks pt JOIN playlists p ON p.id = pt.playlist_id
                WHERE p.kind IN ('seasonal', 'moment', 'discovery', 'rolling')
             )",
                None,
            )
            .await?;
        let rows = self
            .playlist_rows(true, offline, &downloads, AUTO_FOR_YOU_SQL_LIMIT as usize)
            .await?;
        let art = self.playlist_art(&rows).await?;
        let mut now = Vec::new();
        let mut daily = Vec::new();
        let mut discover = Vec::new();
        let mut synced_drive = false;
        for row in rows {
            let pl = &row.playlist;
            let sleeve = resolve_playlist_sleeve_slug(pl);
            if sleeve.as_deref() == Some("drive") {
                synced_drive = true;
                now.insert(0, row);
            } else if matches!(pl.kind.as_str(), "discovery" | "rolling") {
                discover.push(row);
            } else if is_daily_mix_playlist(pl, sleeve.as_deref()) {
                daily.push((daily_mix_sort_key(pl, sleeve.as_deref()), row));
            } else {
                now.push(row);
            }
        }
        daily.sort_by_key(|(key, _)| *key);

        let drive = if synced_drive {
            None
        } else {
            let (total, saved) = self.drive_mix_counts(offline).await?;
            (total > 0).then_some((total, saved))
        };
        let sql = format!(
            "SELECT COUNT(*), COALESCE(SUM(t.id IN (SELECT value FROM json_each(?))), 0)
             FROM discovery_tracks dt JOIN tracks t ON t.id = dt.song_id
             WHERE LOWER(dt.status) = 'pending' AND {NON_SEASONAL_DISCOVERY_DT_SQL}"
        );
        let (pending, saved): (i64, i64) = sqlx::query_as(&sql)
            .bind(&downloads)
            .fetch_one(&self.pool)
            .await?;
        let picks = pending > 0 && (!offline || saved > 0);
        let (now_limit, daily_limit, discover_limit) = allocate_for_you_slots(
            now.len() + usize::from(drive.is_some()),
            daily.len(),
            discover.len() + usize::from(picks),
            AUTO_FOR_YOU_LIMIT - nodes.len(),
        );
        let t = self.translator();
        if let Some((total, saved)) = drive {
            nodes.push(AutoBrowseNode {
                id: AUTO_FOR_YOU_DRIVE_MIX.to_string(),
                title: t.auto_browse_drive_mix().to_string(),
                subtitle: Some(download_subtitle(t, total as i64, saved as i64, offline)),
                kind: AutoBrowseKind::Playlist,
                playable: true,
                browsable: true,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: saved == total,
                is_pending_discovery: false,
                group_title: Some(
                    localized_group_title(t, AutoBrowseGroupKind::RightNow).to_string(),
                ),
                group_kind: Some(AutoBrowseGroupKind::RightNow),
                sleeve_slug: Some("drive".to_string()),
            });
        }
        nodes.extend(
            now.into_iter()
                .take(now_limit.saturating_sub(usize::from(drive.is_some())))
                .map(|row| row.into_node(t, offline, Some(AutoBrowseGroupKind::RightNow), &art)),
        );
        nodes.extend(
            daily
                .into_iter()
                .take(daily_limit)
                .map(|(_, row)| {
                    row.into_node(t, offline, Some(AutoBrowseGroupKind::DailyMixes), &art)
                }),
        );
        nodes.extend(
            discover
                .into_iter()
                .take(discover_limit.saturating_sub(usize::from(picks)))
                .map(|row| row.into_node(t, offline, Some(AutoBrowseGroupKind::Discover), &art)),
        );
        if picks && discover_limit > 0 {
            nodes.push(AutoBrowseNode {
                id: AUTO_FOR_YOU_TRIAGE.to_string(),
                title: t.auto_browse_new_picks().to_string(),
                subtitle: Some(download_subtitle(t, pending, saved, offline)),
                kind: AutoBrowseKind::Folder,
                playable: true,
                browsable: true,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: saved == pending,
                is_pending_discovery: true,
                group_title: Some(
                    localized_group_title(t, AutoBrowseGroupKind::Discover).to_string(),
                ),
                group_kind: Some(AutoBrowseGroupKind::Discover),
                sleeve_slug: Some("triage".to_string()),
            });
        }
        Ok(nodes)
    }
}
