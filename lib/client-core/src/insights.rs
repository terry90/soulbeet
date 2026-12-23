//! What the Stats section of Library shows, counted in the local copy so that it is there offline
//! too. The server counts the same way for the website (`api/src/core/library.rs`).

use shared::navidrome::{LibraryStats, TopPlayedTrack};
use sqlx::SqlitePool;

use crate::error::CoreResult;

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiCounted {
    pub name: String,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiPlayedSong {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub plays: u64,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiLibraryInsights {
    pub tracks: u64,
    pub albums: u64,
    pub artists: u64,
    pub duration_secs: u64,
    pub plays: u64,
    pub rated_tracks: u64,
    pub average_rating: f64,
    /// Songs with one star first, with five stars last.
    pub rating_distribution: Vec<u64>,
    pub genres: Vec<FfiCounted>,
    pub top_artists: Vec<FfiCounted>,
    pub top_songs: Vec<FfiPlayedSong>,
}

impl From<LibraryStats> for FfiLibraryInsights {
    fn from(stats: LibraryStats) -> Self {
        let counted = |(name, count): (String, u64)| FfiCounted { name, count };
        Self {
            tracks: stats.total_tracks.into(),
            albums: stats.total_albums.into(),
            artists: stats.total_artists.into(),
            duration_secs: stats.total_duration_secs,
            plays: stats.total_plays,
            rated_tracks: stats.rated_tracks.into(),
            average_rating: stats.average_rating,
            rating_distribution: stats.rating_distribution.map(u64::from).to_vec(),
            genres: (stats.genres.into_iter())
                .map(|(name, count)| counted((name, count.into())))
                .collect(),
            top_artists: stats.top_played_artists.into_iter().map(counted).collect(),
            top_songs: (stats.top_played_tracks.into_iter())
                .map(|song| FfiPlayedSong {
                    song_id: song.song_id,
                    title: song.title,
                    artist: song.artist,
                    plays: song.play_count,
                })
                .collect(),
        }
    }
}

const GENRES: i64 = 20;
const MOST_PLAYED: i64 = 8;

pub(crate) async fn library_insights(pool: &SqlitePool) -> CoreResult<LibraryStats> {
    let (total_tracks, total_artists, total_plays, total_duration_secs): (i64, i64, i64, i64) =
        sqlx::query_as(
            "SELECT COUNT(*), COUNT(DISTINCT NULLIF(LOWER(artist_name), '')),
                    COALESCE(SUM(play_count), 0), COALESCE(SUM(duration_secs), 0)
             FROM tracks",
        )
        .fetch_one(pool)
        .await?;
    let total_albums: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
        .fetch_one(pool)
        .await?;
    let ratings: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT user_rating, COUNT(*) FROM tracks WHERE user_rating BETWEEN 1 AND 5 GROUP BY user_rating",
    )
    .fetch_all(pool)
    .await?;
    let genres: Vec<(String, i64)> = sqlx::query_as(
        "SELECT genre, COUNT(*) AS songs FROM tracks WHERE COALESCE(genre, '') != ''
         GROUP BY genre ORDER BY songs DESC, genre LIMIT ?",
    )
    .bind(GENRES)
    .fetch_all(pool)
    .await?;
    // With MAX, SQLite takes the name from the row of the most played song.
    let artists: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT TRIM(artist_name) AS name, SUM(play_count) AS plays, MAX(play_count) FROM tracks
         WHERE play_count > 0 AND TRIM(artist_name) != ''
         GROUP BY LOWER(TRIM(artist_name)) ORDER BY plays DESC, name LIMIT ?",
    )
    .bind(MOST_PLAYED)
    .fetch_all(pool)
    .await?;
    let songs = sqlx::query_as::<_, crate::models::LocalTrack>(
        "SELECT * FROM tracks WHERE play_count > 0
         ORDER BY play_count DESC, user_rating DESC, title LIMIT ?",
    )
    .bind(MOST_PLAYED)
    .fetch_all(pool)
    .await?;

    let mut rating_distribution = [0u32; 5];
    for (rating, songs) in &ratings {
        rating_distribution[(rating - 1) as usize] = *songs as u32;
    }
    let rated: i64 = ratings.iter().map(|(_, songs)| songs).sum();
    let stars: i64 = ratings.iter().map(|(rating, songs)| rating * songs).sum();
    Ok(LibraryStats {
        total_tracks: total_tracks as u32,
        rated_tracks: rated as u32,
        unrated_tracks: (total_tracks - rated) as u32,
        average_rating: if rated > 0 {
            stars as f64 / rated as f64
        } else {
            0.0
        },
        rating_distribution,
        total_albums: total_albums as u32,
        total_artists: total_artists as u32,
        genres: genres
            .into_iter()
            .map(|(name, songs)| (name, songs as u32))
            .collect(),
        total_plays: total_plays.max(0) as u64,
        total_duration_secs: total_duration_secs.max(0) as u64,
        top_played_artists: artists
            .into_iter()
            .map(|(name, plays, _)| (name, plays as u64))
            .collect(),
        top_played_tracks: songs
            .into_iter()
            .map(|song| TopPlayedTrack {
                song_id: song.id,
                title: song.title,
                artist: song.artist_name,
                album: song.album_name,
                play_count: song.play_count as u64,
                rating: (1..=5)
                    .contains(&song.user_rating)
                    .then_some(song.user_rating as u8),
                duration: u32::try_from(song.duration_secs)
                    .ok()
                    .filter(|secs| *secs > 0),
                suffix: song.suffix.map(|suffix| suffix.to_ascii_lowercase()),
                content_type: song.content_type,
            })
            .collect(),
    })
}
