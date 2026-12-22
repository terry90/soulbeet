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

async fn mood_queue(core: &SoulbeetCore, mood: &str) -> Vec<String> {
    core.auto_browse()
        .children(&format!("radio:mood:{mood}"), false)
        .await
        .unwrap()
        .into_iter()
        .map(|node| node.id.trim_start_matches("track:").to_string())
        .collect()
}

async fn mood_songs(core: &SoulbeetCore, mood: &str) -> Vec<String> {
    let mut ids = mood_queue(core, mood).await;
    ids.sort();
    ids
}

#[tokio::test]
async fn the_car_offers_the_same_four_moods_as_the_app() {
    let songs = || {
        vec![
            MoodSong::new("calm").sound(0.2, 80.0),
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
        MoodSong {
            rating: 5,
            ..played("weeks-ago", 40, Some(80))
        },
        MoodSong {
            rating: 5,
            ..played("yesterday", 40, Some(1))
        },
        MoodSong {
            rating: 0,
            ..played("never", 0, None)
        },
    ])
    .await;
    assert_eq!(
        mood_queue(&core, "deep_cuts").await,
        ["never", "weeks-ago", "yesterday"]
    );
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
