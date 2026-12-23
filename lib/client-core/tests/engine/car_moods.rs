use client_core::auto_browse::AUTO_TAB_RADIO;
use client_core::models::AutoBrowseNode;
use client_core::SoulbeetCore;
use tempfile::TempDir;

use super::test_config;

struct MoodSong {
    id: &'static str,
    artist: String,
    genre: Option<&'static str>,
    rating: i64,
    gain: Option<f32>,
    plays: i64,
    played_days_ago: Option<i64>,
    sound: Option<(f64, f64)>,
    downloaded: bool,
}

impl MoodSong {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            artist: format!("Artist {id}"),
            genre: None,
            rating: 4,
            gain: None,
            plays: 1,
            played_days_ago: Some(1),
            sound: None,
            downloaded: false,
        }
    }

    fn sound(mut self, energy: f64, bpm: f64) -> Self {
        self.sound = Some((energy, bpm));
        self
    }
}

async fn car_with(songs: Vec<MoodSong>) -> (TempDir, SoulbeetCore) {
    let dir = TempDir::new().unwrap();
    let core = SoulbeetCore::init(test_config(&dir, None, 10_000_000))
        .await
        .unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    for song in songs {
        sqlx::query(
            "INSERT INTO tracks (id, title, artist_name, album_name, genre, user_rating,
                                 rg_track_gain, play_count, last_played_at, updated_at)
             VALUES (?, ?, ?, 'Album', ?, ?, ?, ?, ?, 1)",
        )
        .bind(song.id)
        .bind(format!("Song {}", song.id))
        .bind(&song.artist)
        .bind(song.genre)
        .bind(song.rating)
        .bind(song.gain)
        .bind(song.plays)
        .bind(song.played_days_ago.map(|days| now - days * 86_400))
        .execute(core.pool())
        .await
        .unwrap();
        if song.downloaded {
            let file = dir.path().join(song.id);
            std::fs::write(&file, [0; 64]).unwrap();
            sqlx::query(
                "INSERT INTO offline_downloads (track_id, local_path, format, size_bytes,
                                                downloaded_at, last_accessed_at)
                 VALUES (?, ?, 'flac', 64, 1, 1)",
            )
            .bind(song.id)
            .bind(file.to_str().unwrap())
            .execute(core.pool())
            .await
            .unwrap();
        }
        if let Some((energy, bpm)) = song.sound {
            sqlx::query("INSERT INTO track_sonic_meta (song_id, bpm, energy) VALUES (?, ?, ?)")
                .bind(song.id)
                .bind(bpm)
                .bind(energy)
                .execute(core.pool())
                .await
                .unwrap();
        }
    }
    (dir, core)
}

async fn songs_of(core: &SoulbeetCore, mood: &str, offline: bool) -> Vec<String> {
    let mut ids: Vec<String> = core
        .auto_browse()
        .children(&format!("radio:mood:{mood}"), offline)
        .await
        .unwrap()
        .into_iter()
        .map(|node| node.id.trim_start_matches("track:").to_string())
        .collect();
    ids.sort();
    ids
}

async fn mood_songs(core: &SoulbeetCore, mood: &str) -> Vec<String> {
    songs_of(core, mood, false).await
}

/// The moods on the car's screen, each with whether all its songs are downloaded.
async fn offered(core: &SoulbeetCore, offline: bool) -> Vec<(String, bool)> {
    core.auto_browse()
        .children(AUTO_TAB_RADIO, offline)
        .await
        .unwrap()
        .into_iter()
        .filter_map(|node| {
            let mood = node.id.strip_prefix("radio:mood:")?;
            Some((mood.to_string(), node.is_offline_ready))
        })
        .collect()
}

#[tokio::test]
async fn the_car_offers_the_same_four_moods_as_the_app() {
    let songs = || {
        vec![
            MoodSong::new("calm").sound(0.2, 80.0),
            MoodSong::new("bright").sound(0.9, 130.0),
            MoodSong {
                plays: 9,
                played_days_ago: Some(200),
                ..MoodSong::new("long-ago")
            },
            MoodSong {
                genre: Some("Ambient"),
                ..MoodSong::new("wordless")
            },
        ]
    };
    let (_dir, core) = car_with(songs()).await;
    let moods = |radio: &[AutoBrowseNode]| {
        radio
            .iter()
            .filter(|node| node.id.starts_with("radio:mood:"))
            .map(|node| {
                assert!(node.playable && !node.browsable, "{node:?}");
                assert_eq!(node.group_title.as_deref(), radio[0].group_title.as_deref());
                (
                    node.id.clone(),
                    node.title.clone(),
                    node.sleeve_slug.clone().unwrap(),
                )
            })
            .collect::<Vec<_>>()
    };
    let radio = core
        .auto_browse()
        .children(AUTO_TAB_RADIO, false)
        .await
        .unwrap();
    assert_eq!(radio[0].id, "radio:shuffle");
    assert_eq!(radio[0].group_title.as_deref(), Some("Quick moods"));
    let expected = [
        ("late_night_calm", "Late Night Calm", "late_night"),
        ("upbeat_sunny", "Upbeat & Sunny", "sunny_day"),
        ("focus_instrumental", "Focus Instrumental", "focus"),
        ("deep_cuts", "Deep Cuts", "deep_cuts"),
    ]
    .map(|(id, title, sleeve)| (format!("radio:mood:{id}"), title.into(), sleeve.into()));
    assert_eq!(moods(&radio), expected);
    let ids: Vec<String> = shared::vibe::quick_moods().iter().map(|mood| mood.id.clone()).collect();
    assert_eq!(expected.map(|mood| mood.0.replace("radio:mood:", "")).to_vec(), ids);

    core.set_active_locale("ru".into());
    let radio = core
        .auto_browse()
        .children(AUTO_TAB_RADIO, false)
        .await
        .unwrap();
    let titles: Vec<String> = moods(&radio).into_iter().map(|mood| mood.1).collect();
    assert_eq!(
        titles,
        [
            "Ночное спокойствие",
            "Бодро и солнечно",
            "Инструментальный фокус",
            "Редкие находки"
        ]
    );

    let mut sung = songs();
    sung.pop();
    let (_dir, core) = car_with(sung).await;
    let radio = core
        .auto_browse()
        .children(AUTO_TAB_RADIO, false)
        .await
        .unwrap();
    assert!(
        radio
            .iter()
            .all(|node| node.id != "radio:mood:focus_instrumental"),
        "a library without wordless music must not promise any"
    );
}

#[tokio::test]
async fn car_moods_follow_the_measured_sound_and_spread_artists() {
    let same: Vec<&'static str> = vec!["same0", "same1", "same2", "same3", "same4"];
    let mut songs: Vec<MoodSong> = same
        .iter()
        .map(|id| MoodSong {
            artist: "Same Artist".into(),
            rating: 5,
            ..MoodSong::new(id).sound(0.9, 130.0)
        })
        .collect();
    for i in 0..55 {
        let id: &'static str = Box::leak(format!("bright{i}").into_boxed_str());
        songs.push(MoodSong::new(id).sound(0.82, 126.0));
    }
    songs.extend([
        MoodSong {
            rating: 2,
            ..MoodSong::new("disliked").sound(0.9, 132.0)
        },
        MoodSong::new("calm").sound(0.18, 68.0),
        MoodSong::new("late").sound(0.42, 96.0),
        MoodSong::new("quiet-but-fast").sound(0.3, 140.0),
        MoodSong::new("loud-but-slow").sound(0.8, 80.0),
    ]);
    let (_dir, core) = car_with(songs).await;

    let upbeat = mood_songs(&core, "upbeat_sunny").await;
    assert_eq!(upbeat.len(), 50);
    assert!(upbeat
        .iter()
        .all(|id| id.starts_with("bright") || id.starts_with("same")));
    let same = upbeat.iter().filter(|id| id.starts_with("same")).count();
    assert!(same <= 2, "one artist fills {same} of 50 places");

    assert_eq!(mood_songs(&core, "late_night_calm").await, ["calm", "late"]);
}

#[tokio::test]
async fn car_moods_use_loudness_where_nothing_was_measured() {
    let with_gain = |id, gain| MoodSong {
        gain: Some(gain),
        ..MoodSong::new(id)
    };
    let (_dir, core) = car_with(vec![
        with_gain("loud1", -9.5),
        with_gain("loud2", -8.0),
        with_gain("soft1", -1.0),
        with_gain("soft2", -2.0),
        MoodSong {
            rating: 2,
            ..with_gain("disliked", -9.5)
        },
    ])
    .await;
    assert_eq!(mood_songs(&core, "upbeat_sunny").await, ["loud1", "loud2"]);
    assert_eq!(
        mood_songs(&core, "late_night_calm").await,
        ["soft1", "soft2"]
    );
}

#[tokio::test]
async fn focus_in_the_car_plays_steady_music_without_words() {
    let of = |id, genre| MoodSong {
        genre: Some(genre),
        ..MoodSong::new(id)
    };
    let mut songs = vec![
        of("ambient", "Ambient"),
        of("piano", "Solo Piano").sound(0.3, 70.0),
        of("frantic", "Jazz").sound(0.92, 180.0),
        of("pop", "Pop").sound(0.4, 100.0),
    ];
    for i in 0..510 {
        let id: &'static str = Box::leak(format!("favourite{i}").into_boxed_str());
        songs.push(MoodSong {
            rating: 5,
            plays: 90,
            ..of(id, "Rock")
        });
    }
    let (_dir, core) = car_with(songs).await;
    assert_eq!(
        mood_songs(&core, "focus_instrumental").await,
        ["ambient", "piano"]
    );
}

#[tokio::test]
async fn deep_cuts_in_the_car_are_songs_not_played_for_a_season() {
    let played = |id, plays, days| MoodSong {
        plays,
        played_days_ago: days,
        ..MoodSong::new(id)
    };
    let (_dir, core) = car_with(vec![
        played("yesterday", 40, Some(1)),
        played("last-month", 9, Some(30)),
        played("last-year", 9, Some(365)),
        played("spring", 2, Some(120)),
        played("once", 1, Some(400)),
        played("never", 0, None),
    ])
    .await;
    assert_eq!(
        mood_songs(&core, "deep_cuts").await,
        ["last-year", "spring"]
    );

    let (_dir, core) = car_with(vec![
        played("weeks-ago", 40, Some(80)),
        played("yesterday", 40, Some(1)),
        played("never", 0, None),
    ])
    .await;
    assert_eq!(offered(&core, false).await, [], "nothing was left alone for a season");
    assert!(mood_songs(&core, "deep_cuts").await.is_empty());
}

#[tokio::test]
async fn a_station_saved_by_an_older_car_screen_still_plays() {
    let (_dir, core) = car_with(vec![
        MoodSong::new("bright").sound(0.9, 130.0),
        MoodSong::new("calm").sound(0.2, 80.0),
    ])
    .await;
    assert_eq!(mood_songs(&core, "upbeat").await, ["bright"]);
    assert_eq!(mood_songs(&core, "chill").await, ["calm"]);
    assert_eq!(mood_songs(&core, "late_night").await, ["calm"]);
}

#[tokio::test]
async fn songs_nobody_measured_are_found_behind_hundreds_of_favourites() {
    let of = |id, genre| MoodSong {
        genre: Some(genre),
        ..MoodSong::new(id)
    };
    let mut songs = vec![
        of("ambient", "Ambient"),
        of("folk", "Indie Folk"),
        of("chill", "Chillout"),
        MoodSong {
            gain: Some(-9.0),
            ..of("loud-jazz", "Jazz")
        },
    ];
    for i in 0..510 {
        let id: &'static str = Box::leak(format!("favourite{i}").into_boxed_str());
        songs.push(MoodSong {
            rating: 5,
            plays: 90,
            ..of(id, "Rock").sound(0.9, 140.0)
        });
    }
    let (_dir, core) = car_with(songs).await;
    assert_eq!(
        mood_songs(&core, "late_night_calm").await,
        ["ambient", "chill", "folk"]
    );
}

#[tokio::test]
async fn a_half_scanned_library_plays_only_songs_that_fit() {
    let (_dir, core) = car_with(vec![
        MoodSong::new("measured-calm").sound(0.2, 80.0),
        MoodSong::new("measured-loud").sound(0.9, 140.0),
        MoodSong {
            gain: Some(-1.0),
            ..MoodSong::new("soft")
        },
        MoodSong {
            gain: Some(-9.0),
            ..MoodSong::new("loud")
        },
        MoodSong {
            genre: Some("Folk"),
            ..MoodSong::new("folk")
        },
        MoodSong {
            genre: Some("Punk"),
            ..MoodSong::new("punk")
        },
        MoodSong::new("unknown"),
    ])
    .await;
    assert_eq!(
        mood_songs(&core, "late_night_calm").await,
        ["folk", "measured-calm", "soft"]
    );
    assert_eq!(
        mood_songs(&core, "upbeat_sunny").await,
        ["loud", "measured-loud", "punk"]
    );
}

#[tokio::test]
async fn a_scan_without_a_tempo_falls_back_to_the_loudness() {
    let (_dir, core) = car_with(vec![
        MoodSong {
            gain: Some(-8.0),
            ..MoodSong::new("loud")
        },
        MoodSong {
            gain: Some(-0.5),
            ..MoodSong::new("soft")
        },
    ])
    .await;
    sqlx::query("INSERT INTO track_sonic_meta (song_id, bpm) SELECT id, 0.0 FROM tracks")
        .execute(core.pool())
        .await
        .unwrap();
    assert_eq!(mood_songs(&core, "upbeat_sunny").await, ["loud"]);
    assert_eq!(mood_songs(&core, "late_night_calm").await, ["soft"]);
}

#[tokio::test]
async fn the_car_offers_a_mood_only_with_a_song_that_fits() {
    let songs = || {
        vec![
            MoodSong {
                downloaded: true,
                ..MoodSong::new("calm").sound(0.2, 80.0)
            },
            MoodSong::new("calm-online").sound(0.3, 70.0),
            MoodSong::new("bright-online").sound(0.9, 130.0),
            MoodSong {
                rating: 2,
                downloaded: true,
                ..MoodSong::new("disliked").sound(0.9, 130.0)
            },
        ]
    };
    let mood = |id: &str, saved| (id.to_string(), saved);
    let (_dir, core) = car_with(songs()).await;
    assert_eq!(
        offered(&core, false).await,
        [mood("late_night_calm", false), mood("upbeat_sunny", false)]
    );
    assert_eq!(offered(&core, true).await, [mood("late_night_calm", false)]);
    assert_eq!(songs_of(&core, "late_night_calm", true).await, ["calm"]);
    assert!(songs_of(&core, "upbeat_sunny", true).await.is_empty());

    let (_dir, core) = car_with(songs().into_iter().take(1).collect()).await;
    assert_eq!(offered(&core, true).await, [mood("late_night_calm", true)]);
}
