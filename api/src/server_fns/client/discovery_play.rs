use crate::auth::UserCtx;
use crate::core::delete_guard::paths;
use crate::core::discovery::{expires_at_with_seasonal, SeasonalExpiryLookup};
use crate::core::index::{is_imported_file, navidrome_keeps, NavidromeOf, LOOKUP_PAGE};
use crate::core::library::{navidrome_failure, navidrome_for};
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::user_settings::UserSettings;
use chrono::Utc;
use sha2::{Digest, Sha256};
use shared::client::{DiscoveryPlayOutcome as Outcome, DiscoveryPlayRequest as Play};
use shared::events::StateDomain;
use shared::failure::{Failure, RetryAdvice, Stage};
use shared::navidrome::DiscoveryTrack;
use soulbeet::navidrome::{models::NativeSong, NavidromeClient};
use sqlx::{SqliteConnection, SqlitePool};
use std::path::{Path, PathBuf};

const DAY_MS: i64 = 86_400_000;

pub(crate) async fn prune_receipts(db: &SqlitePool) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM preview_play_receipts WHERE claimed_at_ms < ?")
        .bind(Utc::now().timestamp_millis() - 31 * DAY_MS)
        .execute(db)
        .await?;
    Ok(())
}

pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && id.bytes().all(|b| b.is_ascii_graphic())
}

pub(super) async fn classify(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    song_id: String,
    expected_user_id: &str,
) -> Option<bool> {
    if expected_user_id != ctx.user_id || !valid_id(&song_id) {
        return None;
    }
    let navi = navidrome_for(navidrome, ctx, Stage::LibraryCheck)
        .await
        .ok()?;
    DiscoveryTrackRow::classify_discovery_songs_in(
        db,
        &navi,
        music_path,
        &ctx.id(),
        std::slice::from_ref(&song_id),
    )
    .await
    .ok()?
    .get(&song_id)
    .copied()
}

fn check_request(ctx: &UserCtx, req: &Play, now: i64) -> Result<(), Outcome> {
    if req.expected_user_id != ctx.user_id || req.generation <= 0 {
        return Err(Outcome::Revoked);
    }
    if !valid_id(&req.play_id)
        || !valid_id(&req.song_id)
        || req
            .discovery_track_id
            .as_deref()
            .is_some_and(|id| !valid_id(id))
        || !(now - 30 * DAY_MS..=now + 300_000).contains(&req.started_at_ms)
    {
        return Err(Outcome::Unavailable);
    }
    Ok(())
}

fn retry(err: sqlx::Error) -> Outcome {
    tracing::warn!("Could not check preview history: {err}");
    Outcome::Retry
}

fn before_dispatch(failure: Failure) -> Outcome {
    match failure.retry {
        RetryAdvice::SameSourceLater => Outcome::Retry,
        _ => Outcome::Unavailable,
    }
}

// Check before any upstream request and again inside the write transaction.
async fn authorize(
    conn: &mut SqliteConnection,
    ctx: &UserCtx,
    req: &Play,
    digest: &[u8],
) -> Result<(), Outcome> {
    let receipt = sqlx::query_as::<_, (Option<Vec<u8>>, Option<String>)>(
        "SELECT r.payload_digest, r.outcome FROM user_settings s
         LEFT JOIN preview_play_receipts r ON r.user_id = s.user_id AND r.play_id = ?
         WHERE s.user_id = ? AND s.scrobble_discovery_previews = 1
           AND s.scrobble_discovery_generation = ?",
    )
    .bind(&req.play_id)
    .bind(&ctx.user_id)
    .bind(req.generation)
    .fetch_optional(conn)
    .await
    .map_err(retry)?;
    match receipt {
        None => Err(Outcome::Revoked),
        Some((None, _)) => Ok(()),
        Some((Some(old), _)) if old != digest => Err(Outcome::Conflict),
        Some((_, status)) if status.as_deref() == Some("forwarded") => Err(Outcome::Duplicate),
        Some(_) => Err(Outcome::Uncertain),
    }
}

#[derive(sqlx::FromRow)]
struct Candidate {
    #[sqlx(flatten)]
    row: DiscoveryTrackRow,
    folder_path: String,
    promoted_path: Option<String>,
    lifetime_days: String,
}

async fn candidates(db: &SqlitePool, ctx: &UserCtx, req: &Play) -> Result<Vec<Candidate>, Outcome> {
    let mut rows = sqlx::query_as::<_, Candidate>(
        "SELECT t.*, f.path AS folder_path, CAST(s.discovery_lifetime_days AS TEXT) AS lifetime_days
         FROM discovery_tracks t
         JOIN folders f ON f.id = t.folder_id
         JOIN user_settings s ON s.user_id = f.user_id
         WHERE f.user_id = ?1 AND (t.id = ?2 OR (?2 IS NULL AND
            (t.song_id = ?3 OR (NULLIF(t.song_id, '') IS NULL AND t.status = 'Pending'))))
         ORDER BY t.song_id = ?3 DESC, t.created_at DESC,
            CASE t.status WHEN 'Promoted' THEN 3 WHEN 'Promoting' THEN 2 WHEN 'Pending' THEN 1 ELSE 0 END DESC,
            t.id DESC",
    )
    .bind(&ctx.user_id)
    .bind(&req.discovery_track_id)
    .bind(&req.song_id)
    .fetch_all(db)
    .await
    .map_err(retry)?;
    let Some(first) = rows.first() else {
        return Err(Outcome::Unavailable);
    };
    match first.row.status.as_str() {
        "Pending" | "Promoted" => (),
        "Promoting" => return Err(Outcome::Retry),
        _ => return Err(Outcome::Unavailable),
    }
    if let Some(id) = first.row.song_id.as_deref().filter(|id| !id.is_empty()) {
        if id != req.song_id {
            return Err(Outcome::Unavailable);
        }
        rows.truncate(1);
    }
    Ok(rows)
}

async fn verify_file(
    db: &SqlitePool,
    ctx: &UserCtx,
    rows: Vec<Candidate>,
    path: &Path,
) -> Result<Candidate, Outcome> {
    let mut found = None;
    for candidate in rows {
        let row = &candidate.row;
        if !tokio::fs::canonicalize(&row.path)
            .await
            .is_ok_and(|p| p == path)
        {
            let ("Promoted", Some(moved)) = (row.status.as_str(), &candidate.promoted_path) else {
                continue;
            };
            if !tokio::fs::canonicalize(moved)
                .await
                .is_ok_and(|p| p == path)
            {
                continue;
            }
        }
        if found.replace(candidate).is_some() {
            return Err(Outcome::Unavailable);
        }
    }
    let candidate = found.ok_or(Outcome::Unavailable)?;
    let root = tokio::fs::canonicalize(&candidate.folder_path)
        .await
        .map_err(|_| Outcome::Unavailable)?;
    if !path.starts_with(root) {
        return Err(Outcome::Unavailable);
    }
    if candidate.row.status == "Pending" {
        let track = DiscoveryTrack::from(candidate.row.clone());
        let expiry = SeasonalExpiryLookup::load_for_tracks_in(
            db,
            &ctx.user_id,
            std::slice::from_ref(&track),
        )
        .await;
        let days = UserSettings::lifetime_days(&candidate.lifetime_days);
        if expires_at_with_seasonal(&track, &days, &expiry).is_some_and(|end| end <= Utc::now()) {
            return Err(Outcome::Unavailable);
        }
    }
    Ok(candidate)
}

// Keep can move the song and leave Navidrome's original ID marked missing.
async fn promoted_song(
    db: &SqlitePool,
    navi: &NavidromeClient,
    music_path: Option<&Path>,
    rows: &[Candidate],
    original: Option<&NativeSong>,
) -> Result<(NativeSong, PathBuf), Outcome> {
    let [candidate] = rows else {
        return Err(Outcome::Unavailable);
    };
    let row = &candidate.row;
    let ("Promoted", Some(moved), Some(id)) = (
        row.status.as_str(),
        &candidate.promoted_path,
        row.song_id.as_deref().filter(|id| !id.is_empty()),
    ) else {
        return Err(Outcome::Unavailable);
    };
    let target = tokio::fs::canonicalize(moved)
        .await
        .map_err(|_| Outcome::Unavailable)?;
    let root = tokio::fs::canonicalize(&candidate.folder_path)
        .await
        .map_err(|_| Outcome::Unavailable)?;
    if !target.starts_with(root) {
        return Err(Outcome::Unavailable);
    }
    let size = tokio::fs::metadata(&target)
        .await
        .map_err(|_| Outcome::Unavailable)?
        .len();
    let text = if let Some(old) = original {
        if !paths::names_file(db, old, music_path, Path::new(&row.path))
            .await
            .map_err(before_dispatch)?
        {
            return Err(Outcome::Unavailable);
        }
        format!("{} {}", old.artist, old.title)
    } else {
        format!("{} {}", row.artist, row.title)
    };
    if !navidrome_keeps(&text) {
        return Err(Outcome::Unavailable);
    }
    // Metadata only narrows one page. Require a unique exact local file, including its size.
    let songs = navi
        .find_songs(&text, 0, LOOKUP_PAGE)
        .await
        .map_err(|e| before_dispatch(navidrome_failure(Stage::LibraryCheck, &e)))?;
    let mut found = None;
    for song in songs {
        if song.id == id
            || !valid_id(&song.id)
            || song.missing
            || !is_imported_file(&song, &target, size)
        {
            continue;
        }
        if paths::local_file_in(db, &song, music_path)
            .await
            .is_ok_and(|(path, _)| path == target)
            && found.replace(song).is_some()
        {
            return Err(Outcome::Unavailable);
        }
    }
    Ok((found.ok_or(Outcome::Unavailable)?, target))
}

async fn claim(
    db: &SqlitePool,
    ctx: &UserCtx,
    req: &Play,
    digest: &[u8],
    candidate: &Candidate,
) -> Result<(), Outcome> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(retry)?;
    authorize(&mut tx, ctx, req, digest).await?;
    let row = &candidate.row;
    let inserted = sqlx::query(
        "INSERT INTO preview_play_receipts
            (user_id, play_id, payload_digest, generation, claimed_at_ms, outcome)
         SELECT f.user_id, ?, ?, ?, ?, 'claimed'
         FROM discovery_tracks t JOIN folders f ON f.id = t.folder_id
         JOIN user_settings s ON s.user_id = f.user_id
         WHERE f.user_id = ? AND f.id = ? AND f.path = ? AND t.id = ?
           AND t.status = ? AND t.song_id IS ? AND t.path = ? AND t.promoted_path IS ?
           AND t.created_at = ? AND CAST(s.discovery_lifetime_days AS TEXT) = ?
           AND NOT EXISTS (
               SELECT 1 FROM discovery_tracks other WHERE other.folder_id = f.id
               AND other.id <> t.id AND other.status IN ('Pending', 'Promoting', 'Removing')
               AND (other.song_id = ? OR other.path = t.path)
           )",
    )
    .bind(&req.play_id)
    .bind(digest)
    .bind(req.generation)
    .bind(Utc::now().timestamp_millis())
    .bind(&ctx.user_id)
    .bind(&row.folder_id)
    .bind(&candidate.folder_path)
    .bind(&row.id)
    .bind(&row.status)
    .bind(&row.song_id)
    .bind(&row.path)
    .bind(&candidate.promoted_path)
    .bind(&row.created_at)
    .bind(&candidate.lifetime_days)
    .bind(&req.song_id)
    .execute(&mut *tx)
    .await
    .map_err(retry)?;
    if inserted.rows_affected() != 1 {
        return Err(Outcome::Unavailable);
    }
    tx.commit().await.map_err(retry)
}

pub(super) async fn submit(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
    ctx: &UserCtx,
    req: &Play,
) -> Result<(), Outcome> {
    check_request(ctx, req, Utc::now().timestamp_millis())?;
    let digest = Sha256::digest(serde_json::to_vec(req).map_err(|_| Outcome::Unavailable)?);
    {
        let mut conn = db.acquire().await.map_err(retry)?;
        authorize(&mut conn, ctx, req, &digest).await?;
    }
    let rows = candidates(db, ctx, req).await?;
    let navi = navidrome_for(navidrome, ctx, Stage::LibraryCheck)
        .await
        .map_err(before_dispatch)?;
    let original = navi
        .get_native_song(&req.song_id)
        .await
        .map_err(|e| before_dispatch(navidrome_failure(Stage::LibraryCheck, &e)))?;
    let (song, path) = match original {
        Some(song) if !song.missing => {
            let (path, _) = paths::local_file_in(db, &song, music_path)
                .await
                .map_err(before_dispatch)?;
            (song, path)
        }
        old => promoted_song(db, &navi, music_path, &rows, old.as_ref()).await?,
    };
    if song.duration < 30.0 {
        return Err(Outcome::Unavailable);
    }
    let candidate = verify_file(db, ctx, rows, &path).await?;
    claim(db, ctx, req, &digest, &candidate).await?;

    // Navidrome cannot deduplicate a request after a crash or a lost response.
    let sent = navi
        .scrobble(&song.id, true, Some(req.started_at_ms))
        .await
        .is_ok();
    if let Err(e) = sqlx::query(
        "UPDATE preview_play_receipts SET outcome = ? WHERE user_id = ? AND play_id = ?",
    )
    .bind(if sent { "forwarded" } else { "uncertain" })
    .bind(&ctx.user_id)
    .bind(&req.play_id)
    .execute(db)
    .await
    {
        tracing::warn!("Could not finalize preview receipt: {e}");
    }
    if !sent {
        return Err(Outcome::Uncertain);
    }
    crate::events::notify_user(
        &ctx.id(),
        &[StateDomain::Curation, StateDomain::Mixes],
        None,
        Some(song.id),
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{delete_guard::test_support::Library, test_ctx};
    use crate::db::test_db;
    use crate::test_navidrome::{NavidromeFor, NavidromeStub};

    const FILE: &str = "alice/Discovery/Balanced/song.flac";

    fn native_song(path: &str) -> String {
        serde_json::json!([{
            "id": "song", "title": "Title", "artist": "Artist", "albumArtist": "Artist",
            "album": "Album", "path": path, "size": 5, "duration": 200.0,
            "libraryId": 1, "libraryPath": "/music", "missing": false,
            "updatedAt": "2026-01-01T12:00:00Z"
        }])
        .to_string()
    }

    fn play() -> Play {
        Play {
            play_id: "occurrence".into(),
            song_id: "song".into(),
            discovery_track_id: Some("track".into()),
            started_at_ms: Utc::now().timestamp_millis() - 105_000,
            expected_user_id: "alice".into(),
            generation: 1,
        }
    }

    async fn stage(lib: &Library) {
        lib.write(FILE, b"audio");
        lib.pending_track(
            "track",
            "alice-music",
            "Balanced",
            &lib.root.join("music").join(FILE),
            Some("song"),
        )
        .await;
        sqlx::query(
            "INSERT INTO user_settings(user_id, scrobble_discovery_previews, scrobble_discovery_generation)
             VALUES ('alice', 1, 1), ('bob', 1, 1)",
        ).execute(&lib.db).await.unwrap();
    }

    async fn send(lib: &Library, stub: &NavidromeStub, req: &Play) -> Result<(), Outcome> {
        submit(
            &lib.db,
            &NavidromeFor(Ok(stub.client())),
            Some(&lib.root.join("music")),
            &test_ctx("alice"),
            req,
        )
        .await
    }

    #[tokio::test]
    async fn classification_resolves_only_the_signed_in_listeners_missing_ids() {
        let lib = Library::new().await;
        stage(&lib).await;
        let stub = NavidromeStub::start();
        stub.answer("/api/song", &[&native_song(FILE)]);
        let navi = NavidromeFor(Ok(stub.client()));
        let ctx = test_ctx("alice");
        let root = lib.root.join("music");
        let lookup = |id: &str, user: &'static str| {
            classify(&lib.db, &navi, Some(&root), &ctx, id.to_owned(), user)
        };
        assert_eq!(lookup("song", "alice").await, Some(true));
        sqlx::query("UPDATE discovery_tracks SET song_id = NULL")
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(lookup("song", "bob").await, None);
        assert_eq!(lookup("", "alice").await, None);
        assert!(stub.asked().is_empty());
        assert_eq!(lookup("song", "alice").await, Some(true));
        assert_eq!(stub.asked().iter().filter(|p| *p == "/api/song").count(), 1);
        assert!(stub.posted("/rest/scrobble").is_empty());
    }

    #[tokio::test]
    async fn simultaneous_handoffs_claim_one_permanent_play_and_replays_get_a_new_id() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new_on(test_db::migrated_file(dir.path()).await).await;
        stage(&lib).await;
        let stub = NavidromeStub::start();
        stub.answer("/api/song", &[&native_song(FILE)]);
        let mut req = play();
        let (a, b) = tokio::join!(send(&lib, &stub, &req), send(&lib, &stub, &req));
        assert_eq!(usize::from(a.is_ok()) + usize::from(b.is_ok()), 1);
        assert_eq!(
            stub.posted("/rest/scrobble"),
            vec![format!(
                "id=song&submission=true&time={}",
                req.started_at_ms
            )]
        );
        let reads = stub.asked();
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Duplicate));
        req.started_at_ms += 1;
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Conflict));
        assert_eq!(stub.asked(), reads);
        req.play_id = "replay".into();
        req.discovery_track_id = None;
        assert_eq!(send(&lib, &stub, &req).await, Ok(()));
        assert_eq!(stub.posted("/rest/scrobble").len(), 2);
        assert_eq!(lib.track_status("track").await, "Pending");
    }

    #[tokio::test]
    async fn account_consent_and_track_ownership_are_checked_before_navidrome() {
        let lib = Library::new().await;
        stage(&lib).await;
        let stub = NavidromeStub::start();
        let mut req = play();
        req.expected_user_id = "bob".into();
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Revoked));
        assert_eq!(
            submit(
                &lib.db,
                &NavidromeFor(Ok(stub.client())),
                None,
                &test_ctx("bob"),
                &req
            )
            .await,
            Err(Outcome::Unavailable)
        );
        req = play();
        req.generation = 3;
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Revoked));
        req = play();
        for status in ["Removed", "Removing", "Expired"] {
            sqlx::query("UPDATE discovery_tracks SET status = ?")
                .bind(status)
                .execute(&lib.db)
                .await
                .unwrap();
            assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Unavailable));
        }
        sqlx::query("UPDATE user_settings SET scrobble_discovery_previews = 0")
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Revoked));
        assert!(stub.asked().is_empty());
    }

    #[tokio::test]
    async fn claim_rechecks_consent_and_removal_after_song_lookup() {
        let lib = Library::new().await;
        stage(&lib).await;
        let ctx = test_ctx("alice");
        let mut req = play();
        let candidate = candidates(&lib.db, &ctx, &req)
            .await
            .unwrap()
            .pop()
            .unwrap();
        sqlx::query("UPDATE user_settings SET scrobble_discovery_generation = 3")
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(
            claim(&lib.db, &ctx, &req, b"hash", &candidate).await,
            Err(Outcome::Revoked)
        );
        req.generation = 3;
        sqlx::query("UPDATE discovery_tracks SET status = 'Removing'")
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(
            claim(&lib.db, &ctx, &req, b"hash", &candidate).await,
            Err(Outcome::Unavailable)
        );
    }

    #[tokio::test]
    async fn a_scan_gap_or_keep_requires_the_verified_file_even_with_a_matching_song_id() {
        let lib = Library::new().await;
        stage(&lib).await;
        let stub = NavidromeStub::start();
        let mut req = play();
        let moved = "alice/A/x.flac";
        stub.answer(
            "/api/song",
            &[&native_song(moved), &native_song(FILE), &native_song(moved)],
        );
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Unavailable));
        sqlx::query("UPDATE discovery_tracks SET song_id = NULL, pack_slug = 'season'")
            .execute(&lib.db)
            .await
            .unwrap();
        req.discovery_track_id = None;
        assert_eq!(send(&lib, &stub, &req).await, Ok(()));
        sqlx::query(
            "UPDATE discovery_tracks SET song_id = 'song', status = 'Promoted', promoted_path = ?",
        )
        .bind(lib.root.join("music").join(moved).to_str().unwrap())
        .execute(&lib.db)
        .await
        .unwrap();
        req.play_id = "kept".into();
        assert_eq!(send(&lib, &stub, &req).await, Ok(()));
        assert_eq!(stub.posted("/rest/scrobble").len(), 2);
    }

    #[tokio::test]
    async fn a_keep_with_a_reassigned_id_counts_only_the_exact_imported_file_once() {
        let lib = Library::new().await;
        stage(&lib).await;
        let moved = "alice/Noise Fixture/Weather Test/Rain Check (live) & more.flac";
        let root = lib.root.join("music");
        lib.write(moved, b"audio");
        std::fs::remove_file(root.join(FILE)).unwrap();
        sqlx::query("UPDATE discovery_tracks SET status = 'Promoted', promoted_path = ?")
            .bind(root.join(moved).to_str().unwrap())
            .execute(&lib.db)
            .await
            .unwrap();
        let stub = NavidromeStub::start();
        let mut old: serde_json::Value = serde_json::from_str(&native_song(FILE)).unwrap();
        old[0]["missing"] = serde_json::json!(true);
        let with_id = |id: &str, path: &str| {
            let mut songs: serde_json::Value = serde_json::from_str(&native_song(path)).unwrap();
            songs[0]["id"] = serde_json::json!(id);
            songs[0].take()
        };
        let duplicate = with_id("unrelated", "alice/A/x.flac");
        let kept = with_id("new", moved);
        let wrong = serde_json::json!([duplicate]);
        let ambiguous = serde_json::json!([kept, with_id("other", moved)]);
        let unique = serde_json::json!([duplicate, kept]);
        stub.answer_when("/api/song", "id=song", 200, &old.to_string());
        stub.answer(
            "/api/song",
            &[
                &wrong.to_string(),
                &ambiguous.to_string(),
                &unique.to_string(),
            ],
        );
        let req = play();
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Unavailable));
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Unavailable));
        assert!(stub.posted("/rest/scrobble").is_empty());
        assert_eq!(send(&lib, &stub, &req).await, Ok(()));
        let reads = stub.asked_with_queries();
        assert_eq!(
            reads
                .iter()
                .filter(|q| q.contains("title=Artist+Title"))
                .count(),
            3
        );
        assert!(reads.iter().all(|q| !q.contains("Fixture")));
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Duplicate));
        assert_eq!(stub.asked_with_queries(), reads);
        assert_eq!(
            stub.posted("/rest/scrobble"),
            vec![format!("id=new&submission=true&time={}", req.started_at_ms)]
        );
    }

    #[tokio::test]
    async fn missing_short_or_expired_songs_never_send_a_play() {
        let lib = Library::new().await;
        stage(&lib).await;
        let stub = NavidromeStub::start();
        let eligible = native_song(FILE);
        let mut short: serde_json::Value = serde_json::from_str(&eligible).unwrap();
        short[0]["duration"] = serde_json::json!(29.9);
        stub.answer("/api/song", &["[]", &short.to_string(), &eligible]);
        let req = play();
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Unavailable));
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Unavailable));
        sqlx::query("UPDATE discovery_tracks SET created_at = datetime('now', '-40 days')")
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Unavailable));
        assert!(stub.posted("/rest/scrobble").is_empty());

        // A seasonal mix without a calendar has no end, so its song is not expired.
        let mix = serde_json::json!({
            "slug": "polka", "kind": "seasonal", "custom_name": "Polka", "theme_tags": ["polka"],
        });
        let mix = serde_json::from_value(mix).unwrap();
        crate::core::contextual::upsert_mix_definition_in(&lib.db, &test_ctx("alice"), mix)
            .await
            .unwrap();
        sqlx::query("UPDATE discovery_tracks SET pack_slug = 'polka'")
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(send(&lib, &stub, &req).await, Ok(()));
        assert_eq!(stub.posted("/rest/scrobble").len(), 1);
    }

    #[tokio::test]
    async fn only_failure_before_claim_is_retryable() {
        let lib = Library::new().await;
        stage(&lib).await;
        let stub = NavidromeStub::start();
        stub.answer_with_status("/api/song", &[(503, ""), (200, &native_song(FILE))]);
        stub.answer_with_status("/rest/scrobble", &[(503, "")]);
        let req = play();
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Retry));
        assert!(stub.posted("/rest/scrobble").is_empty());
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Uncertain));
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Uncertain));
        assert_eq!(stub.posted("/rest/scrobble").len(), 1);
        assert_eq!(stub.asked().iter().filter(|p| *p == "/api/song").count(), 2);
    }

    #[tokio::test]
    async fn upgrade_preserves_tracks_and_receipts_expire_or_follow_account_deletion() {
        const VERSION: i64 = 20261230000001;
        let lib = Library::new_on(test_db::migrated_before(VERSION).await).await;
        stage(&lib).await;
        test_db::apply_from(&lib.db, VERSION).await;
        let req = play();
        let ctx = test_ctx("alice");
        let candidate = candidates(&lib.db, &ctx, &req)
            .await
            .unwrap()
            .pop()
            .unwrap();
        assert!(candidate.promoted_path.is_none());
        let digest = Sha256::digest(serde_json::to_vec(&req).unwrap());
        claim(&lib.db, &ctx, &req, &digest, &candidate)
            .await
            .unwrap();
        let stub = NavidromeStub::start();
        assert_eq!(send(&lib, &stub, &req).await, Err(Outcome::Uncertain));
        assert!(stub.asked().is_empty());
        sqlx::query(
            "INSERT INTO preview_play_receipts VALUES ('bob', 'occurrence', X'00', 1, 0, 'claimed')",
        ).execute(&lib.db).await.unwrap();
        prune_receipts(&lib.db).await.unwrap();
        let users = sqlx::query_scalar::<_, String>("SELECT user_id FROM preview_play_receipts")
            .fetch_all(&lib.db)
            .await
            .unwrap();
        assert_eq!(users, vec!["alice"]);
        sqlx::query("DELETE FROM users WHERE id = 'alice'")
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM preview_play_receipts")
                .fetch_one(&lib.db)
                .await
                .unwrap(),
            0
        );
    }

    #[test]
    fn rejects_expired_plays_and_far_future_timestamps() {
        let mut req = play();
        let now = Utc::now().timestamp_millis();
        for invalid in [now - 30 * DAY_MS - 1, now + 300_001, i64::MIN, i64::MAX] {
            req.started_at_ms = invalid;
            assert_eq!(
                check_request(&test_ctx("alice"), &req, now),
                Err(Outcome::Unavailable)
            );
        }
    }
}
