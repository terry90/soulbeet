#[cfg(feature = "server")]
use crate::db::DB;
use serde::{Deserialize, Serialize};
use shared::recommendation::DiscoveryProfile;
#[cfg(feature = "server")]
use shared::recommendation::ProfileConfig;
use std::ops::RangeInclusive;

// The bounds the server holds the discovery numbers to, shared with the Settings inputs so both
// sides refuse the same values.
/// The track count each discovery profile may have.
pub const TRACK_COUNTS: RangeInclusive<i64> = 1..=50;
/// The days a discovery profile's tracks may wait for a rating.
pub const LIFETIME_DAYS: RangeInclusive<i64> = 1..=90;
/// The rating at which the rating sync promotes a pending discovery track.
pub const PROMOTE_THRESHOLDS: RangeInclusive<u8> = 1..=5;
/// Allowed Endless feel choices.
pub const ENDLESS_FEELS: [&str; 3] = ["tight", "balanced", "adventurous"];
/// Number of tracks Endless appends per batch.
pub const ENDLESS_BATCH_SIZES: RangeInclusive<i64> = 1..=20;
/// Remaining queue tracks threshold that triggers an Endless refill.
pub const ENDLESS_TRIGGER_REMAININGS: RangeInclusive<i64> = 1..=10;

/// What auto-download does with a backend whose files are lossy only, when no other backend has a
/// match it would take.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::Type))]
#[cfg_attr(feature = "server", sqlx(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum LossyFallback {
    /// Not searched, and never offered.
    Never,
    /// Searched, and offered to pick from; never picked on its own.
    #[default]
    Ask,
    /// Searched, and picked on its own when it scores well enough.
    Auto,
}

impl LossyFallback {
    pub const ALL: [LossyFallback; 3] = [
        LossyFallback::Never,
        LossyFallback::Ask,
        LossyFallback::Auto,
    ];

    /// The stored text of this choice.
    pub fn as_str(self) -> &'static str {
        match self {
            LossyFallback::Never => "never",
            LossyFallback::Ask => "ask",
            LossyFallback::Auto => "auto",
        }
    }

    /// The choice stored as `text`.
    pub fn parse(text: &str) -> Option<LossyFallback> {
        Self::ALL.into_iter().find(|c| c.as_str() == text)
    }
}

/// Controls when lossy library tracks are automatically queued for background archival FLAC upgrades.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::Type))]
#[cfg_attr(feature = "server", sqlx(rename_all = "snake_case"))]
#[serde(rename_all = "snake_case")]
pub enum ArchivalUpgradeMode {
    /// Never auto-queue background FLAC upgrades (manual trigger/retry still works).
    Off,
    /// Auto-queue lossless upgrades only when the user stars, keeps, or promotes a lossy track.
    #[default]
    KeptOnly,
    /// Auto-queue lossless upgrades for every lossy track added to the user's library.
    AllLossy,
}

impl ArchivalUpgradeMode {
    pub const ALL: [ArchivalUpgradeMode; 3] = [
        ArchivalUpgradeMode::Off,
        ArchivalUpgradeMode::KeptOnly,
        ArchivalUpgradeMode::AllLossy,
    ];

    /// The stored text of this choice.
    pub fn as_str(self) -> &'static str {
        match self {
            ArchivalUpgradeMode::Off => "off",
            ArchivalUpgradeMode::KeptOnly => "kept_only",
            ArchivalUpgradeMode::AllLossy => "all_lossy",
        }
    }

    /// The choice stored as `text`.
    pub fn parse(text: &str) -> Option<ArchivalUpgradeMode> {
        Self::ALL.into_iter().find(|c| c.as_str() == text)
    }
}

/// A failed action on one of the listener's managed playlists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaylistRepair {
    Rename(String),
    Remove(String),
    Restore(String),
    RemoveSeasonal,
    RestoreSeasonal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "server", derive(sqlx::FromRow))]
pub struct UserSettings {
    pub user_id: String,
    #[serde(default)]
    pub supports_settings_preconditions: bool,
    #[serde(default)]
    pub scrobble_discovery_previews: bool,
    #[serde(default)]
    pub scrobble_discovery_generation: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "server", sqlx(skip))]
    pub playlist_repairs: Vec<PlaylistRepair>,
    pub last_search_type: Option<String>,
    pub auto_delete_enabled: bool,
    pub discovery_promote_threshold: u8,
    pub navidrome_banner_dismissed: bool,
    pub listenbrainz_username: Option<String>,
    pub listenbrainz_token: Option<String>,
    #[serde(default)]
    pub listenbrainz_publish_feedback: bool,
    pub discovery_enabled: bool,
    pub discovery_seasonal_enabled: bool,
    #[serde(default)]
    pub discovery_skip_live_recordings: bool,
    pub discovery_track_count: String,
    pub discovery_lifetime_days: String,
    pub discovery_profiles: String,
    pub discovery_playlist_name: String,
    pub discovery_navidrome_playlist_id: Option<String>,
    pub discovery_last_generated_at: Option<String>,
    pub deezer_recommendations: bool,
    pub lossy_fallback: LossyFallback,
    #[serde(default)]
    pub archival_upgrade_mode: ArchivalUpgradeMode,
    pub external_rating_sync_enabled: bool,
    pub accept_shares: bool,
    #[serde(default = "default_endless_enabled")]
    pub endless_enabled: bool,
    #[serde(default = "default_endless_feel")]
    pub endless_feel: String,
    #[serde(default = "default_endless_batch_size")]
    pub endless_batch_size: i64,
    #[serde(default = "default_endless_trigger_remaining")]
    pub endless_trigger_remaining: i64,
    #[serde(default)]
    pub endless_include_discovery: bool,
    #[serde(default)]
    pub locale: Option<String>,
}

fn default_endless_enabled() -> bool {
    true
}

fn default_endless_feel() -> String {
    "balanced".to_string()
}

fn default_endless_batch_size() -> i64 {
    5
}

fn default_endless_trigger_remaining() -> i64 {
    2
}

impl Default for UserSettings {
    fn default() -> Self {
        Self::defaults("")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct UpdateUserSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_user_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_scrobble_discovery_generation: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrobble_discovery_previews: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_discovery_track_count: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_discovery_lifetime_days: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_discovery_playlist_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_discovery_profiles: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_endless_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_endless_feel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_endless_batch_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_endless_trigger_remaining: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_endless_include_discovery: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_search_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_delete_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_promote_threshold: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub navidrome_banner_dismissed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listenbrainz_username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listenbrainz_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listenbrainz_publish_feedback: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_seasonal_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_skip_live_recordings: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_track_count: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_lifetime_days: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_profiles: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discovery_playlist_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deezer_recommendations: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lossy_fallback: Option<LossyFallback>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archival_upgrade_mode: Option<ArchivalUpgradeMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_rating_sync_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept_shares: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endless_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endless_feel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endless_batch_size: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endless_trigger_remaining: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endless_include_discovery: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locale: Option<String>,
}

macro_rules! settings_columns {
    ($visit:ident) => {
        $visit!(
            scrobble_discovery_previews,
            last_search_type,
            auto_delete_enabled,
            discovery_promote_threshold,
            navidrome_banner_dismissed,
            listenbrainz_username,
            listenbrainz_token,
            listenbrainz_publish_feedback,
            discovery_enabled,
            discovery_seasonal_enabled,
            discovery_skip_live_recordings,
            discovery_track_count,
            discovery_lifetime_days,
            discovery_profiles,
            discovery_playlist_name,
            deezer_recommendations,
            lossy_fallback,
            archival_upgrade_mode,
            external_rating_sync_enabled,
            accept_shares,
            endless_enabled,
            endless_feel,
            endless_batch_size,
            endless_trigger_remaining,
            endless_include_discovery
        );
    };
}

impl UpdateUserSettings {
    /// Keep the caller's preconditions and only values that change the snapshot.
    pub fn retain_changes(&mut self, current: &UserSettings) -> bool {
        if current.last_search_type.is_none() && self.last_search_type.as_deref() == Some("album") {
            self.last_search_type = None;
        }
        for (next, saved) in [
            (
                &mut self.discovery_track_count,
                &current.discovery_track_count,
            ),
            (
                &mut self.discovery_lifetime_days,
                &current.discovery_lifetime_days,
            ),
            (
                &mut self.discovery_playlist_name,
                &current.discovery_playlist_name,
            ),
        ] {
            if let Some(raw) = next {
                if let (Ok(a), Ok(b)) = (
                    serde_json::from_str::<serde_json::Value>(raw),
                    serde_json::from_str::<serde_json::Value>(saved),
                ) {
                    if a == b {
                        *next = None;
                    }
                }
            }
        }
        if self
            .locale
            .as_deref()
            .is_some_and(|s| normalize_locale_update(s).as_ref() == Ok(&current.locale))
        {
            self.locale = None;
        }
        let mut changed = self.locale.is_some();
        macro_rules! compare {
            ($($field:ident),*) => {
                $(if let Some(value) = self.$field.as_ref() {
                    if same(value, &current.$field) {
                        self.$field = None;
                    } else {
                        changed = true;
                    }
                })*
            };
        }
        fn same<T: Clone + Into<U>, U: PartialEq>(value: &T, current: &U) -> bool {
            value.clone().into() == *current
        }
        settings_columns!(compare);
        changed
    }
}

/// Normalizes a locale update value for `user_settings.locale`.
///
/// - `""` or `"auto"` (case-insensitive, trimmed) -> `Ok(None)` (store SQL `NULL`, follow system/browser default).
/// - Any valid non-pseudo BCP-47 tag supported by `soulbeet_i18n::Locale::from_bcp47` -> `Ok(Some(canonical_bcp47))`.
/// - Unsupported or pseudo-locale tags -> `Err(...)`.
pub fn normalize_locale_update(raw: &str) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    match soulbeet_i18n::Locale::from_bcp47(trimmed) {
        Some(locale) if !locale.is_pseudo() => Ok(Some(locale.bcp47().to_string())),
        _ => Err(format!("Unsupported locale '{raw}'")),
    }
}

#[cfg(feature = "server")]
impl UserSettings {
    pub(crate) fn profile_config(&self, profile: DiscoveryProfile) -> ProfileConfig {
        ProfileConfig {
            skip_live_recordings: self.discovery_skip_live_recordings,
            ..ProfileConfig::from_profile(profile)
        }
    }

    pub async fn get(user_id: &str) -> Result<UserSettings, String> {
        Self::get_in(&DB, user_id).await
    }

    pub(crate) async fn get_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
    ) -> Result<UserSettings, String> {
        Self::read(db, user_id).await
    }

    pub(crate) async fn read<'a>(
        db: impl sqlx::Executor<'a, Database = sqlx::Sqlite>,
        user_id: &str,
    ) -> Result<UserSettings, String> {
        // Partial inserts can still have integer totals in the two mix columns.
        let settings = sqlx::query_as::<_, UserSettings>(
            "SELECT user_id, last_search_type, auto_delete_enabled, discovery_promote_threshold,
             navidrome_banner_dismissed, listenbrainz_username, listenbrainz_token,
             listenbrainz_publish_feedback, discovery_enabled, discovery_seasonal_enabled,
             discovery_skip_live_recordings, CAST(discovery_track_count AS TEXT) AS discovery_track_count,
             CAST(discovery_lifetime_days AS TEXT) AS discovery_lifetime_days, discovery_profiles,
             discovery_playlist_name, discovery_navidrome_playlist_id, discovery_last_generated_at,
             deezer_recommendations, lossy_fallback, archival_upgrade_mode, external_rating_sync_enabled,
             accept_shares, endless_enabled, endless_feel, endless_batch_size, endless_trigger_remaining,
             endless_include_discovery, locale, scrobble_discovery_previews, scrobble_discovery_generation,
             1 AS supports_settings_preconditions FROM user_settings WHERE user_id = ?",
        )
        .bind(user_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?;
        Ok(settings.unwrap_or_else(|| Self::defaults(user_id)))
    }

    #[cfg(test)]
    pub(crate) async fn upsert_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        update: UpdateUserSettings,
    ) -> Result<UserSettings, String> {
        let mut tx = db.begin().await.map_err(|e| e.to_string())?;
        Self::write(&mut tx, user_id, update, None).await?;
        let saved = Self::read(&mut *tx, user_id).await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        Ok(saved)
    }

    /// Insert canonical defaults on first use, then update only the changed columns.
    pub(crate) async fn write(
        conn: &mut sqlx::SqliteConnection,
        user_id: &str,
        update: UpdateUserSettings,
        generated_at: Option<String>,
    ) -> Result<(), String> {
        let increment_generation = update.scrobble_discovery_previews.is_some();
        /// `given` when set, else `default`, as the column's type.
        fn over<T: Into<U>, U>(given: Option<T>, default: U) -> U {
            given.map_or(default, Into::into)
        }
        let touches_feedback = update.listenbrainz_publish_feedback == Some(true)
            || update.listenbrainz_token.is_some();
        let clears_blocks = update.auto_delete_enabled == Some(false);
        let locale_update: Option<Option<String>> = match update.locale.as_deref() {
            Some(raw) => Some(normalize_locale_update(raw)?),
            None => None,
        };
        let defaults = Self::defaults(user_id);
        let mut given: Vec<&str> = Vec::new();
        let mut insert = sqlx::QueryBuilder::<sqlx::Sqlite>::new("");
        // Every field of `update`, named once: a field added to it and not here fails to build.
        macro_rules! columns {
            ($($field:ident),*) => {
                let UpdateUserSettings { locale: _,
                    expected_user_id: _,
                    expected_scrobble_discovery_generation: _,
                    expected_discovery_track_count: _,
                    expected_discovery_lifetime_days: _,
                    expected_discovery_playlist_name: _,
                    expected_discovery_profiles: _,
                    expected_endless_enabled: _,
                    expected_endless_feel: _,
                    expected_endless_batch_size: _,
                    expected_endless_trigger_remaining: _,
                    expected_endless_include_discovery: _,
                    $($field),* } = update;
                $(if $field.is_some() {
                    given.push(stringify!($field));
                })*
                if locale_update.is_some() {
                    given.push("locale");
                }
                insert.push(concat!(
                    "INSERT INTO user_settings (user_id",
                    $(", ", stringify!($field),)*
                    ", locale, scrobble_discovery_generation, discovery_last_generated_at) VALUES ("
                ));
                let mut values = insert.separated(", ");
                values.push_bind(user_id);
                $(values.push_bind(over($field, defaults.$field));)*
                values.push_bind(locale_update.unwrap_or(defaults.locale));
                values.push_bind(i64::from(increment_generation));
                if generated_at.is_some() {
                    given.push("discovery_last_generated_at");
                }
                values.push_bind(generated_at);
                insert.push(")");
            };
        }
        settings_columns!(columns);
        if given.is_empty() {
            insert.push(" ON CONFLICT(user_id) DO NOTHING");
        } else {
            insert.push(" ON CONFLICT(user_id) DO UPDATE SET ");
            let mut set = insert.separated(", ");
            for column in &given {
                set.push(format!("{column} = excluded.{column}"));
            }
            if increment_generation {
                set.push("scrobble_discovery_generation = user_settings.scrobble_discovery_generation + 1");
            }
        }
        insert
            .build()
            .execute(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;
        // A direct model write cannot enable publishing without a token.
        // Keep this check inside the same transaction as the sparse save.
        if touches_feedback {
            sqlx::query(
                "UPDATE user_settings SET listenbrainz_publish_feedback = 0
                 WHERE user_id = ? AND listenbrainz_publish_feedback != 0
                   AND TRIM(COALESCE(listenbrainz_token, '')) = ''",
            )
            .bind(user_id)
            .execute(&mut *conn)
            .await
            .map_err(|e| e.to_string())?;
        }
        if clears_blocks {
            super::deletion_block::DeletionBlockRow::clear_in(conn, user_id).await?;
        }
        Ok(())
    }

    /// Stores `playlist_id` as the Navidrome playlist of discovery `profile`. One statement sets
    /// the key, so a write of another key meanwhile is kept; a value that is not JSON counts as
    /// no ids, as get_playlist_id_for_profile reads it.
    pub(crate) async fn update_discovery_playlist_id_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
        profile: &str,
        playlist_id: &str,
    ) -> Result<(), String> {
        let mut tx = db.begin().await.map_err(|e| e.to_string())?;
        Self::write(&mut tx, user_id, UpdateUserSettings::default(), None).await?;
        sqlx::query(
            "UPDATE user_settings SET discovery_navidrome_playlist_id = json_set(
                 CASE WHEN json_valid(discovery_navidrome_playlist_id)
                      THEN discovery_navidrome_playlist_id ELSE '{}' END,
                 ?, ?)
             WHERE user_id = ?",
        )
        .bind(format!("$.{profile}"))
        .bind(playlist_id)
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| e.to_string())?;
        tx.commit().await.map_err(|e| e.to_string())
    }

    pub fn get_playlist_id_for_profile(
        playlist_ids_json: &Option<String>,
        profile: &str,
    ) -> Option<String> {
        playlist_ids_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<std::collections::HashMap<String, String>>(s).ok())
            .and_then(|m| m.get(profile).cloned())
    }

    /// Update the last generated timestamp for discovery
    pub async fn update_discovery_last_generated(user_id: &str) -> Result<(), String> {
        Self::update_discovery_last_generated_in(&DB, user_id).await
    }

    async fn update_discovery_last_generated_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
    ) -> Result<(), String> {
        let mut conn = db.acquire().await.map_err(|e| e.to_string())?;
        Self::write(
            &mut conn,
            user_id,
            UpdateUserSettings::default(),
            Some(chrono::Utc::now().to_rfc3339()),
        )
        .await
    }

    pub async fn reset_navidrome_banner(user_id: &str) -> Result<(), String> {
        Self::reset_navidrome_banner_in(&DB, user_id).await
    }

    pub async fn reset_navidrome_banner_in(
        db: &sqlx::SqlitePool,
        user_id: &str,
    ) -> Result<(), String> {
        sqlx::query("UPDATE user_settings SET navidrome_banner_dismissed = 0 WHERE user_id = ?")
            .bind(user_id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

impl UserSettings {
    /// What a user without a row has.
    pub fn defaults(user_id: &str) -> UserSettings {
        UserSettings {
            user_id: user_id.to_string(),
            supports_settings_preconditions: !user_id.is_empty(),
            scrobble_discovery_previews: false,
            scrobble_discovery_generation: 0,
            playlist_repairs: Vec::new(),
            last_search_type: Some("album".to_string()),
            auto_delete_enabled: false,
            discovery_promote_threshold: 3,
            navidrome_banner_dismissed: false,
            listenbrainz_username: None,
            listenbrainz_token: None,
            listenbrainz_publish_feedback: false,
            discovery_enabled: true,
            discovery_seasonal_enabled: true,
            discovery_skip_live_recordings: true,
            discovery_track_count: r#"{"Conservative":10,"Balanced":10,"Adventurous":10}"#.to_string(),
            discovery_lifetime_days: r#"{"Conservative":7,"Balanced":7,"Adventurous":7}"#.to_string(),
            discovery_profiles: "Conservative,Balanced,Adventurous".to_string(),
            discovery_playlist_name: r#"{"Conservative":"Comfort Zone","Balanced":"Fresh Picks","Adventurous":"Deep Cuts"}"#.to_string(),
            discovery_navidrome_playlist_id: None,
            discovery_last_generated_at: None,
            deezer_recommendations: false,
            lossy_fallback: LossyFallback::Ask,
            archival_upgrade_mode: ArchivalUpgradeMode::AllLossy,
            external_rating_sync_enabled: false,
            accept_shares: true,
            endless_enabled: true,
            endless_feel: "balanced".to_string(),
            endless_batch_size: 5,
            endless_trigger_remaining: 2,
            endless_include_discovery: false,
            locale: None,
        }
    }

    /// Get the playlist name for a specific profile
    pub fn get_playlist_name_for_profile(names_json: &str, profile: &str) -> String {
        serde_json::from_str::<serde_json::Value>(names_json)
            .ok()
            .and_then(|m| m.get(profile)?.as_str().map(str::to_owned))
            .unwrap_or_else(|| match profile {
                "Conservative" => "Comfort Zone".to_string(),
                "Balanced" => "Fresh Picks".to_string(),
                "Adventurous" => "Deep Cuts".to_string(),
                _ => "Discovery".to_string(),
            })
    }

    /// Parse per-profile track counts from the JSON column, with fallback for legacy integer values.
    pub fn parse_track_counts(&self) -> std::collections::HashMap<String, u32> {
        Self::track_counts(&self.discovery_track_count)
    }

    pub fn track_counts(raw: &str) -> std::collections::HashMap<String, u32> {
        let total: u32 = raw.parse().unwrap_or(30);
        let per = total / 3;
        Self::profile_numbers(raw, [per, per, total - per * 2])
    }

    pub fn parse_lifetime_days(&self) -> std::collections::HashMap<String, u32> {
        Self::lifetime_days(&self.discovery_lifetime_days)
    }

    pub fn lifetime_days(raw: &str) -> std::collections::HashMap<String, u32> {
        Self::profile_numbers(raw, [raw.parse().unwrap_or(7); 3])
    }

    fn profile_numbers(raw: &str, fallback: [u32; 3]) -> std::collections::HashMap<String, u32> {
        let stored = serde_json::from_str::<serde_json::Value>(raw).unwrap_or_default();
        DiscoveryProfile::NAMES
            .into_iter()
            .zip(fallback)
            .map(|(key, default)| {
                let number = stored[key].as_u64().and_then(|v| u32::try_from(v).ok());
                (key.to_owned(), number.unwrap_or(default))
            })
            .collect()
    }

    /// Get track count for a specific profile.
    pub fn track_count_for_profile(&self, profile: &str) -> usize {
        self.parse_track_counts()
            .get(profile)
            .copied()
            .unwrap_or(10) as usize
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::db::test_db;

    #[test]
    fn legacy_peers_cannot_confirm_preview_support() {
        let mut json = serde_json::to_value(UserSettings::defaults("alice")).unwrap();
        let fields = json.as_object_mut().unwrap();
        fields.remove("supports_settings_preconditions");
        fields.remove("scrobble_discovery_previews");
        fields.remove("scrobble_discovery_generation");
        let saved: UserSettings = serde_json::from_value(json).unwrap();
        assert!(!saved.supports_settings_preconditions);
        assert!(!saved.scrobble_discovery_previews);
        assert_eq!(saved.scrobble_discovery_generation, 0);
        let mut no_op = UpdateUserSettings {
            discovery_track_count: Some(
                r#"{"Balanced":10,"Conservative":10,"Adventurous":10}"#.into(),
            ),
            locale: Some("auto".into()),
            expected_user_id: Some("alice".into()),
            ..Default::default()
        };
        assert!(!no_op.retain_changes(&saved));
        assert_eq!(
            serde_json::to_value(no_op).unwrap(),
            serde_json::json!({"expected_user_id":"alice"})
        );
    }

    #[tokio::test]
    async fn first_generation_and_playlist_id_insert_the_same_new_account_defaults() {
        let db = test_db::migrated().await;
        for id in ["first-generation", "first-playlist"] {
            crate::core::folder_of(&db, id).await;
            let defaults = UserSettings::get_in(&db, id).await.unwrap();
            assert!(defaults.discovery_enabled && defaults.discovery_skip_live_recordings);
            assert!(!defaults.external_rating_sync_enabled);
            if id == "first-generation" {
                UserSettings::update_discovery_last_generated_in(&db, id)
                    .await
                    .unwrap();
            } else {
                UserSettings::update_discovery_playlist_id_in(&db, id, "Balanced", "playlist")
                    .await
                    .unwrap();
            }
            let mut stored = UserSettings::get_in(&db, id).await.unwrap();
            if id == "first-generation" {
                assert!(stored.discovery_last_generated_at.take().is_some());
            } else {
                assert_eq!(
                    stored.discovery_navidrome_playlist_id.take().as_deref(),
                    Some(r#"{"Balanced":"playlist"}"#)
                );
            }
            assert_eq!(stored, defaults);
        }
    }

    #[tokio::test]
    async fn a_write_keeps_what_another_write_changed_meanwhile() {
        let db = test_db::migrated().await;
        // user_settings.user_id references users(id).
        crate::core::folder_of(&db, "alice").await;
        let (a, b) = tokio::join!(
            UserSettings::upsert_in(
                &db,
                "alice",
                UpdateUserSettings {
                    auto_delete_enabled: Some(true),
                    ..Default::default()
                }
            ),
            UserSettings::upsert_in(
                &db,
                "alice",
                UpdateUserSettings {
                    discovery_promote_threshold: Some(4),
                    ..Default::default()
                }
            )
        );
        a.unwrap();
        b.unwrap();
        let s = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(
            (s.auto_delete_enabled, s.discovery_promote_threshold),
            (true, 4)
        );
        // A new row has the defaults, not the column defaults of
        // api/migrations/20260323000000_discovery_per_user.sql:5-8.
        assert_eq!(
            s.discovery_track_count,
            UserSettings::defaults("alice").discovery_track_count
        );
    }

    #[tokio::test]
    async fn a_playlist_id_is_stored_beside_the_others() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        UserSettings::upsert_in(&db, "alice", UpdateUserSettings::default())
            .await
            .unwrap();
        let stored = |s: UserSettings| -> std::collections::HashMap<String, String> {
            serde_json::from_str(&s.discovery_navidrome_playlist_id.unwrap()).unwrap()
        };
        // No ids yet, or a value that is not JSON: the id is the only one.
        for start in [None, Some("not json")] {
            sqlx::query("UPDATE user_settings SET discovery_navidrome_playlist_id = ?")
                .bind(start)
                .execute(&db)
                .await
                .unwrap();
            UserSettings::update_discovery_playlist_id_in(&db, "alice", "Balanced", "b1")
                .await
                .unwrap();
            let s = UserSettings::get_in(&db, "alice").await.unwrap();
            assert_eq!(
                stored(s),
                std::collections::HashMap::from([("Balanced".to_string(), "b1".to_string())])
            );
        }
        // Two writes at once keep each other's id.
        let (a, b) = tokio::join!(
            UserSettings::update_discovery_playlist_id_in(&db, "alice", "Conservative", "c1"),
            UserSettings::update_discovery_playlist_id_in(&db, "alice", "Adventurous", "a1")
        );
        a.unwrap();
        b.unwrap();
        UserSettings::update_discovery_playlist_id_in(&db, "alice", "Balanced", "b2")
            .await
            .unwrap();
        let s = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(
            stored(s),
            std::collections::HashMap::from([
                ("Conservative".to_string(), "c1".to_string()),
                ("Adventurous".to_string(), "a1".to_string()),
                ("Balanced".to_string(), "b2".to_string()),
            ])
        );
    }

    #[tokio::test]
    async fn deezer_is_off_until_the_user_turns_it_on() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        assert!(
            !UserSettings::get_in(&db, "alice")
                .await
                .unwrap()
                .deezer_recommendations
        );
        let s = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                deezer_recommendations: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(s.deezer_recommendations);
    }

    #[tokio::test]
    async fn a_user_is_asked_before_lossy_files_until_they_choose_otherwise() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let s = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(s.lossy_fallback, LossyFallback::Ask);
        for choice in LossyFallback::ALL {
            let s = UserSettings::upsert_in(
                &db,
                "alice",
                UpdateUserSettings {
                    lossy_fallback: Some(choice),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            assert_eq!(s.lossy_fallback, choice);
            assert_eq!(LossyFallback::parse(choice.as_str()), Some(choice));
        }
        // The database holds the choice as its text, and nothing else.
        let stored: String =
            sqlx::query_scalar("SELECT lossy_fallback FROM user_settings WHERE user_id = 'alice'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(stored, "auto");
        assert!(
            sqlx::query("UPDATE user_settings SET lossy_fallback = 'sometimes'")
                .execute(&db)
                .await
                .is_err()
        );
        assert_eq!(
            serde_json::to_value(LossyFallback::Never).unwrap(),
            serde_json::json!("never")
        );
    }

    #[tokio::test]
    async fn archival_upgrade_mode_defaults_to_all_lossy_and_enforces_check_constraint() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let s = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(s.archival_upgrade_mode, ArchivalUpgradeMode::AllLossy);
        for choice in ArchivalUpgradeMode::ALL {
            let s = UserSettings::upsert_in(
                &db,
                "alice",
                UpdateUserSettings {
                    archival_upgrade_mode: Some(choice),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
            assert_eq!(s.archival_upgrade_mode, choice);
            assert_eq!(ArchivalUpgradeMode::parse(choice.as_str()), Some(choice));
        }
        let stored: String = sqlx::query_scalar(
            "SELECT archival_upgrade_mode FROM user_settings WHERE user_id = 'alice'",
        )
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(stored, "all_lossy");
        assert!(
            sqlx::query("UPDATE user_settings SET archival_upgrade_mode = 'invalid'")
                .execute(&db)
                .await
                .is_err()
        );
        assert_eq!(
            serde_json::to_value(ArchivalUpgradeMode::AllLossy).unwrap(),
            serde_json::json!("all_lossy")
        );
    }

    #[tokio::test]
    async fn external_rating_sync_defaults_to_off_and_can_be_toggled() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        assert!(
            !UserSettings::get_in(&db, "alice")
                .await
                .unwrap()
                .external_rating_sync_enabled
        );
        let s = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                external_rating_sync_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!s.external_rating_sync_enabled);
        let s = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                external_rating_sync_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(s.external_rating_sync_enabled);
    }

    #[tokio::test]
    async fn endless_settings_default_and_roundtrip_with_check_constraint() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let defaults = UserSettings::get_in(&db, "alice").await.unwrap();
        assert!(defaults.endless_enabled);
        assert_eq!(defaults.endless_feel, "balanced");
        assert_eq!(defaults.endless_batch_size, 5);
        assert_eq!(defaults.endless_trigger_remaining, 2);
        assert!(!defaults.endless_include_discovery);

        let updated = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                endless_enabled: Some(false),
                endless_feel: Some("adventurous".into()),
                endless_batch_size: Some(12),
                endless_trigger_remaining: Some(4),
                endless_include_discovery: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(!updated.endless_enabled);
        assert_eq!(updated.endless_feel, "adventurous");
        assert_eq!(updated.endless_batch_size, 12);
        assert_eq!(updated.endless_trigger_remaining, 4);
        assert!(updated.endless_include_discovery);

        // SQLite CHECK constraint rejects invalid feel strings.
        assert!(
            sqlx::query("UPDATE user_settings SET endless_feel = 'wild' WHERE user_id = 'alice'")
                .execute(&db)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn locale_roundtrip_auto_sentinel_validation_and_legacy_json() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;

        // Defaults to None (system/browser default).
        let initial = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(initial.locale, None);

        // Set explicit regional tag -> canonicalized to "fr".
        let saved_fr = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                locale: Some("fr-CA".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(saved_fr.locale.as_deref(), Some("fr"));

        // Updating another setting with locale: None preserves the stored locale.
        let preserved = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                deezer_recommendations: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(preserved.locale.as_deref(), Some("fr"));
        assert!(preserved.deezer_recommendations);

        // "auto" sentinel resets the SQLite column to NULL.
        let reset_auto = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                locale: Some("auto".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(reset_auto.locale, None);
        let raw_db_val: Option<String> =
            sqlx::query_scalar("SELECT locale FROM user_settings WHERE user_id = 'alice'")
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(raw_db_val, None);

        // Set "de", then empty string sentinel "" also resets to SQL NULL.
        let saved_de = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                locale: Some("de".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(saved_de.locale.as_deref(), Some("de"));

        let reset_empty = UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                locale: Some("".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(reset_empty.locale, None);

        // Invalid tags and pseudo-locale are rejected without touching stored state.
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                locale: Some("es".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        for invalid in ["xx", "klingon", "pseudo", "en-x-pseudo"] {
            let err = UserSettings::upsert_in(
                &db,
                "alice",
                UpdateUserSettings {
                    locale: Some(invalid.into()),
                    ..Default::default()
                },
            )
            .await;
            assert!(err.is_err(), "expected rejection for locale '{invalid}'");
        }
        let still_es = UserSettings::get_in(&db, "alice").await.unwrap();
        assert_eq!(still_es.locale.as_deref(), Some("es"));

        // Legacy JSON without a `locale` field deserializes cleanly via #[serde(default)].
        let mut legacy_val = serde_json::to_value(&still_es).unwrap();
        legacy_val.as_object_mut().unwrap().remove("locale");
        let parsed: UserSettings = serde_json::from_value(legacy_val).unwrap();
        assert_eq!(parsed.locale, None);

        let legacy_update: UpdateUserSettings =
            serde_json::from_str(r#"{"auto_delete_enabled": true}"#).unwrap();
        assert_eq!(legacy_update.locale, None);
        assert_eq!(legacy_update.auto_delete_enabled, Some(true));
    }
}
