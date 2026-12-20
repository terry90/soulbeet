use crate::{db, error::CoreResult, SoulbeetCore};
use serde::{Deserialize, Serialize};
use shared::resume::{merge, ResumePoint, VISIBLE};
use std::time::Duration;

#[derive(Clone, Debug, uniffi::Record)]
pub struct FfiListen {
    pub song_id: String,
    pub playlist_id: Option<String>,
    pub index: u32,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub played_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FfiResumeTile {
    pub playlist: bool,
    pub collection_id: String,
    pub title: String,
    pub subtitle: String,
    pub cover_art_id: Option<String>,
    pub slug: Option<String>,
    pub kind: Option<String>,
    pub song_id: String,
    pub index: u32,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub finishing: bool,
}

const KEY: &str = "home_resume";

#[derive(Default, Deserialize, Serialize)]
struct Cache {
    scope: String,
    points: Vec<ResumePoint>,
    pending: Vec<ResumePoint>,
}

impl Cache {
    async fn load(core: &SoulbeetCore, scope: &str) -> CoreResult<Self> {
        Ok(db::get_cursor(&core.pool, KEY)
            .await?
            .and_then(|s| serde_json::from_str::<Self>(&s).ok())
            .filter(|s| s.scope == scope)
            .unwrap_or_else(|| Self {
                scope: scope.to_string(),
                ..Default::default()
            }))
    }

    async fn store(&self, core: &SoulbeetCore) -> CoreResult<()> {
        db::set_cursor(&core.pool, KEY, &serde_json::to_string(self)?).await
    }
}

impl SoulbeetCore {
    async fn resume_scope(&self) -> Option<String> {
        if let Some(account) = self.discovery_history_sync() {
            return Some(account.session_id);
        }
        let nav = self.navidrome.read().await;
        let nav = nav.as_ref()?;
        serde_json::to_string(&(&self.config.soulbeet_base_url, &nav.base_url, &nav.username)).ok()
    }

    pub async fn record_listen(&self, listen: FfiListen) -> CoreResult<()> {
        let Some(scope) = self.resume_scope().await else {
            return Ok(());
        };
        let Some(track) = self.get_track(&listen.song_id).await? else {
            return Ok(());
        };
        if track.is_discovery || self.outbox.preview_status(&track.id).await? != Some(false) {
            return Ok(());
        }
        let playlist = listen.playlist_id.is_some();
        let Some(collection_id) = listen.playlist_id.or(track.album_id) else {
            return Ok(());
        };
        let point = ResumePoint {
            playlist,
            collection_id,
            song_id: track.id,
            song_title: track.title,
            album: track.album_name,
            cover_art_id: track.cover_art_id,
            index: listen.index,
            position_ms: listen.position_ms,
            duration_ms: listen.duration_ms,
            played_at_ms: listen.played_at_ms,
        };
        if !point.valid() {
            return Ok(());
        }
        let _lock = self.resume_lock.lock().await;
        if self.resume_scope().await.as_ref() != Some(&scope) {
            return Ok(());
        }
        let mut cache = Cache::load(self, &scope).await?;
        merge(&mut cache.points, [point.clone()]);
        merge(&mut cache.pending, [point]);
        cache.store(self).await
    }

    /// The local reader never waits for a network request. A failed upload stays pending.
    pub async fn sync_resume_points(&self) -> CoreResult<()> {
        if self.is_offline_only() {
            return Ok(());
        }
        let _sync = self.resume_sync.lock().await;
        let Some(account) = self.discovery_history().await? else {
            return Ok(());
        };
        let Some(auth) = self.soulbeet_auth.read().await.clone() else {
            return Ok(());
        };
        let scope = account.session_id;
        let pending = Cache::load(self, &scope).await?.pending;
        let url = format!("{}/api/client/resume", account.server);
        let request = if pending.is_empty() {
            self.sync
                .http
                .get(url)
                .query(&[("expected_user_id", &account.user_id)])
        } else {
            self.sync.http.post(url).json(&serde_json::json!({
                "expected_user_id": account.user_id, "points": pending,
            }))
        };
        let (key, value) = auth.header_name_and_value();
        if self.is_offline_only() || self.resume_scope().await.as_ref() != Some(&scope) {
            return Ok(());
        }
        let remote = request
            .header(key, value)
            .timeout(Duration::from_secs(6))
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<ResumePoint>>()
            .await?;
        let _lock = self.resume_lock.lock().await;
        if self.resume_scope().await.as_ref() != Some(&scope) {
            return Ok(());
        }
        let mut cache = Cache::load(self, &scope).await?;
        let old = cache.points.clone();
        merge(&mut cache.points, remote);
        cache.pending.retain(|p| !pending.contains(p));
        if !pending.is_empty() || old != cache.points {
            cache.store(self).await?
        }
        Ok(())
    }

    pub async fn resume_tiles(&self) -> CoreResult<Vec<FfiResumeTile>> {
        let Some(scope) = self.resume_scope().await else {
            return Ok(Vec::new());
        };
        let mut points = Cache::load(self, &scope).await?.points;
        // A pre-upgrade library can supply real album plays, but has no reliable offsets.
        if points.len() < VISIBLE {
            let recent = sqlx::query_as::<_, (String, String, i64)>(
                "SELECT album_id, id, MAX(last_played_at) FROM tracks
                 WHERE last_played_at > 0 AND is_discovery = 0 AND album_id IS NOT NULL
                 GROUP BY album_id ORDER BY MAX(last_played_at) DESC LIMIT 12",
            )
            .fetch_all(&self.pool)
            .await?;
            for (collection_id, song_id, time) in recent {
                if points
                    .iter()
                    .any(|p| !p.playlist && p.collection_id == collection_id)
                {
                    continue;
                }
                points.push(ResumePoint {
                    collection_id,
                    song_id,
                    played_at_ms: time.saturating_mul(1000),
                    ..Default::default()
                });
            }
        }
        let mut result = Vec::new();
        for p in points {
            let Some(song) = self.get_track(&p.song_id).await? else {
                continue;
            };
            if song.is_discovery {
                continue;
            }
            let (title, art, slug, kind) =
                if p.playlist {
                    let row = sqlx::query_as::<_,(String,Option<String>,Option<String>,String)>(
                    "SELECT name, cover_art_id, slug, kind FROM playlists WHERE id=? AND EXISTS
                     (SELECT 1 FROM playlist_tracks WHERE playlist_id=playlists.id AND track_id=?)"
                ).bind(&p.collection_id).bind(&p.song_id).fetch_optional(&self.pool).await?;
                    let Some((name, art, slug, kind)) = row else {
                        continue;
                    };
                    (name, art, slug, Some(kind))
                } else {
                    if song.album_id.as_deref() != Some(&p.collection_id) {
                        continue;
                    }
                    let Some(album) = self.get_album(&p.collection_id).await? else {
                        continue;
                    };
                    (album.name, album.cover_art_id, None, None)
                };
            let finishing = p.finishing();
            result.push(FfiResumeTile {
                playlist: p.playlist,
                collection_id: p.collection_id,
                title,
                subtitle: if p.song_title.is_empty() || finishing {
                    song.artist_name
                } else {
                    song.title
                },
                cover_art_id: art.or(song.cover_art_id),
                slug,
                kind,
                song_id: p.song_id,
                index: p.index,
                position_ms: p.position_ms,
                duration_ms: p.duration_ms,
                finishing,
            });
            if result.len() == VISIBLE && !self.is_offline_only() {
                break;
            }
        }
        Ok(result)
    }
}
