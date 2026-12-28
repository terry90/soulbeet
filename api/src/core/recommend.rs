//! One recommendation run for a user: the profile built from their Navidrome
//! library and, when saved, their ListenBrainz account, then each discovery
//! profile's candidates from the generators the user's settings turn on.

use std::collections::HashSet;
use std::sync::Arc;

use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserAction, UserActionCode};
use shared::navidrome::LastRun;
use shared::recommendation::{
    canonicalize_stored_track_key, Candidate, CandidateSet, DiscoveryProfile, EngineReport,
    EngineState, KnownMusic, SourceError, SourceErrors, UserMusicProfile, NO_LISTENING_DATA,
};
use soulbeet::deezer::DeezerClient;
use soulbeet::engine::catalog::CatalogGenerator;
use soulbeet::engine::deezer_radio::DeezerGenerator;
use soulbeet::engine::listenbrainz_account::ListenBrainzAccountGenerator;
use soulbeet::engine::{build_profile, recommend, weekly_rotation_seed};
use soulbeet::history::listenbrainz::ListenBrainzHistory;
use soulbeet::history::HistoryError;
use soulbeet::knowledge::metabrainz::MetaBrainzKnowledge;
use soulbeet::knowledge::{KnowledgeError, KnowledgeHosts};
use soulbeet::listenbrainz::client::ListenBrainzClient;
use soulbeet::listenbrainz::labs::LabsClient;
use soulbeet::musicbrainz::MusicBrainzProvider;
use soulbeet::navidrome::models::SubsonicSong;
use soulbeet::polite::{Pace, RemoteError};
use soulbeet::traits::MusicBrainzLookup;
use soulbeet::{CandidateGenerator, KnowledgeCache, ListeningHistory};
use sqlx::SqlitePool;
use tracing::{info, warn};

use crate::auth::UserId;
use crate::core::database_failure;
use crate::core::discovery::parse_profiles;
use crate::core::index::NavidromeOf;
use crate::db::DB;
use crate::models::contextual::DiscoveryRejectionRow;
use crate::models::deletion_review::DeletionReviewRow;
use crate::models::discovery_candidate::DiscoveryCandidateRow;
use crate::models::discovery_history::{DiscoveryHistoryRow, DISCOVERY_HISTORY_COOLDOWN_DAYS};
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::discovery_search_miss;
use crate::models::engine_report::EngineReportRow;
use crate::models::knowledge_cache::SqliteKnowledgeCache;
use crate::models::user::User;
use crate::models::user_settings::UserSettings;

/// Candidates kept per discovery profile and run.
const CANDIDATES_PER_PROFILE: usize = 50;
/// Engine reports kept per user.
const REPORTS_KEPT: u32 = 30;

/// Which optional sources a user's settings turn on.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SourcePlan {
    pub listenbrainz_user: Option<String>,
    pub listenbrainz_token: Option<String>,
    pub deezer: bool,
}

/// ListenBrainz needs only a username, the token is optional; a blank value counts as unset.
pub(crate) fn plan_for(settings: &UserSettings) -> SourcePlan {
    let given = |value: &Option<String>| {
        value
            .as_deref()
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    SourcePlan {
        listenbrainz_user: given(&settings.listenbrainz_username),
        listenbrainz_token: given(&settings.listenbrainz_token),
        deezer: settings.deezer_recommendations,
    }
}

/// What a run reaches beyond the user's own settings: hosts, the shared fact cache,
/// MusicBrainz and the paces of the remote services.
pub(crate) struct DiscoveryServices {
    pub hosts: KnowledgeHosts,
    pub cache: Arc<dyn KnowledgeCache>,
    pub musicbrainz: Arc<dyn MusicBrainzLookup>,
    pub metabrainz_pace: Pace,
    pub deezer_pace: Pace,
}

impl DiscoveryServices {
    /// The server's services: the real hosts, unless the environment overrides them.
    pub(crate) fn live() -> DiscoveryServices {
        Self::for_db((*DB).clone())
    }

    /// The server's services backed by `db` for the shared knowledge cache.
    pub(crate) fn for_db(db: SqlitePool) -> DiscoveryServices {
        DiscoveryServices {
            hosts: KnowledgeHosts::from_env(),
            cache: Arc::new(SqliteKnowledgeCache::new(db)),
            musicbrainz: Arc::new(MusicBrainzProvider::new()),
            metabrainz_pace: Pace::METABRAINZ,
            deezer_pace: Pace::DEEZER,
        }
    }
}

/// The users the background cycle refreshes, each with the discovery profiles they selected:
/// connected to Navidrome, discovery on and a discovery folder chosen. No one else's library
/// is read or sent to MetaBrainz or Deezer.
pub(crate) async fn due_in(db: &SqlitePool) -> Result<Vec<(User, Vec<DiscoveryProfile>)>, String> {
    let mut due = Vec::new();
    for user in User::get_connected_users_in(db).await? {
        let settings = UserSettings::get_in(db, &user.id).await?;
        let has_folder = crate::models::folder::Folder::get_for_user_in(db, &user.id)
            .await?
            .is_some();
        if settings.discovery_enabled && has_folder {
            due.push((user, parse_profiles(&settings.discovery_profiles)));
        }
    }
    Ok(due)
}

/// Tracks excluded from core taste profile building and listening insights: every non-promoted
/// row in `discovery_tracks` (`status != 'promoted'`, including pending, promoting, removing,
/// removed, and expired) and any song staged under a `Discovery/` folder segment.
///
/// Tracks whose status is `Promoted` and whose path is outside `Discovery/` are NOT excluded,
/// even when an earlier `Removed` or `Expired` row exists for the same song. Likewise, historical
/// `Removed`/`Expired` rows never exclude an owned library song outside `Discovery/` via
/// `(artist, title)` fallback, so a track the user later acquires counts normally in both
/// Navidrome and ListenBrainz histories.
#[derive(Debug, Clone, Default)]
pub(crate) struct CoreTasteExclusions {
    song_ids: HashSet<String>,
    paths: HashSet<String>,
    /// Accent-folded `CandidateSet::key(artist, title)` for active staged rows
    /// (`Pending`, `Promoting`, `Removing`) minus promoted track keys.
    active_track_keys: HashSet<String>,
    /// Accent-folded `CandidateSet::key(artist, title)` for all non-promoted rows
    /// (active staged + historical `Removed`/`Expired`) minus promoted track keys.
    track_keys: HashSet<String>,
}

fn is_promoted_status(status: &str) -> bool {
    status.trim().eq_ignore_ascii_case("promoted")
}

fn is_active_staged_status(status: &str) -> bool {
    let trimmed = status.trim();
    trimmed.eq_ignore_ascii_case("pending")
        || trimmed.eq_ignore_ascii_case("promoting")
        || trimmed.eq_ignore_ascii_case("removing")
}

impl CoreTasteExclusions {
    /// Loads all `discovery_tracks` rows (promoted and non-promoted) for `user_id` from SQLite.
    pub(crate) async fn load_in(db: &SqlitePool, user_id: &str) -> Result<Self, String> {
        let rows = DiscoveryTrackRow::all_rows_for_user_in(db, user_id).await?;
        Ok(Self::from_rows(&rows))
    }

    pub(crate) fn from_rows(rows: &[DiscoveryTrackRow]) -> Self {
        let mut promoted_song_ids = HashSet::new();
        let mut promoted_paths = HashSet::new();
        let mut promoted_keys = HashSet::new();
        for row in rows {
            if !is_promoted_status(&row.status) {
                continue;
            }
            if let Some(ref sid) = row.song_id {
                if !sid.is_empty() {
                    promoted_song_ids.insert(sid.clone());
                }
            }
            let norm_path = normalize_path_for_matching(&row.path);
            if !norm_path.is_empty() {
                promoted_paths.insert(norm_path);
            }
            promoted_keys.insert(CandidateSet::key(&row.artist, &row.title));
        }

        let mut song_ids = HashSet::new();
        let mut paths = HashSet::new();
        let mut active_track_keys = HashSet::new();
        let mut track_keys = HashSet::new();
        for row in rows {
            if is_promoted_status(&row.status) {
                continue;
            }
            if let Some(ref sid) = row.song_id {
                if !sid.is_empty() && !promoted_song_ids.contains(sid) {
                    song_ids.insert(sid.clone());
                }
            }
            let norm_path = normalize_path_for_matching(&row.path);
            if !norm_path.is_empty() && !promoted_paths.contains(&norm_path) {
                paths.insert(norm_path);
            }
            let key = CandidateSet::key(&row.artist, &row.title);
            if !promoted_keys.contains(&key) {
                if is_active_staged_status(&row.status) {
                    active_track_keys.insert(key.clone());
                }
                track_keys.insert(key);
            }
        }
        Self {
            song_ids,
            paths,
            active_track_keys,
            track_keys,
        }
    }

    /// True when `song` should be excluded from core taste profile building and insights.
    pub(crate) fn matches_song(&self, song: &soulbeet::navidrome::models::NativeSong) -> bool {
        self.matches_recording(
            &song.id,
            &song.library_path,
            &song.path,
            &song.artist,
            &song.title,
        ) || song
            .participants
            .artist
            .first()
            .is_some_and(|main| self.matches_active_track(&main.name, &song.title))
    }

    fn matches_recording(
        &self,
        id: &str,
        library: &str,
        path: &str,
        artist: &str,
        title: &str,
    ) -> bool {
        is_discovery_path(path)
            || self.song_ids.contains(id)
            || (!self.paths.is_empty() && self.matches_song_path(library, path))
            // Only active previews match by title. An expired pick may have since been acquired.
            || self.matches_active_track(artist, title)
    }

    fn matches_active_track(&self, artist: &str, title: &str) -> bool {
        self.active_track_keys
            .contains(&CandidateSet::key(artist, title))
    }

    /// True when `(artist, title)` matches an excluded non-promoted discovery track (minus
    /// promoted keys) under accent-folded `CandidateSet::key` normalization.
    #[cfg(test)]
    pub(crate) fn matches_track(&self, artist: &str, title: &str) -> bool {
        self.track_keys.contains(&CandidateSet::key(artist, title))
    }

    /// Records the accent-folded `(artist, title)` key(s) of an owned (non-excluded) Navidrome
    /// song so `listenbrainz_track_keys` does not exclude tracks the user later acquired.
    pub(crate) fn record_owned_song(
        owned_keys: &mut HashSet<String>,
        song: &soulbeet::navidrome::models::NativeSong,
    ) {
        owned_keys.insert(CandidateSet::key(&song.artist, &song.title));
        if let Some(main) = song.participants.artist.first() {
            owned_keys.insert(CandidateSet::key(&main.name, &song.title));
        }
    }

    /// Pre-normalized `CandidateSet::key(artist, title)` set for external histories (such as
    /// ListenBrainz) that do not carry Navidrome song IDs or file paths. Subtracts `owned_keys`
    /// (in addition to promoted keys already subtracted during load) so acquired or promoted
    /// library tracks count even if an earlier discovery preview expired or was removed.
    pub(crate) fn listenbrainz_track_keys(&self, owned_keys: &HashSet<String>) -> HashSet<String> {
        if owned_keys.is_empty() {
            return self.track_keys.clone();
        }
        self.track_keys
            .iter()
            .filter(|k| !owned_keys.contains(*k))
            .cloned()
            .collect()
    }

    fn matches_song_path(&self, library_path: &str, song_path: &str) -> bool {
        let rel = normalize_path_for_matching(song_path);
        if !rel.is_empty() && self.paths.contains(&rel) {
            return true;
        }
        if !library_path.trim().is_empty() && !song_path.trim().is_empty() {
            let joined = format!(
                "{}/{}",
                library_path.trim_end_matches(['/', '\\']),
                song_path.trim_start_matches(['/', '\\'])
            );
            let full = normalize_path_for_matching(&joined);
            if !full.is_empty() && self.paths.contains(&full) {
                return true;
            }
        }
        false
    }
}

/// Automatic downloads need a listening signal. A manual run can also start from owned music.
pub(crate) enum DiscoveryStart {
    Manual,
    Automatic,
    AfterRatingSync(bool),
}

pub(crate) async fn local_discovery_seed_in(
    db: &SqlitePool,
    user_id: &str,
    songs: &[SubsonicSong],
    manual: bool,
) -> Result<bool, String> {
    fn eligible(song: &SubsonicSong, manual: bool) -> bool {
        !matches!(song.user_rating, Some(1 | 2))
            && (manual
                || song.play_count.unwrap_or(0) > 0
                || song.starred.is_some()
                || song.user_rating.unwrap_or(0) >= 4)
            && song.artist.as_deref().is_some_and(|s| !s.trim().is_empty())
    }

    let Some(first) = songs.iter().position(|song| eligible(song, manual)) else {
        return Ok(false);
    };
    let excluded = CoreTasteExclusions::load_in(db, user_id).await?;
    Ok(songs[first..].iter().any(|song| {
        eligible(song, manual)
            && !excluded.matches_recording(
                &song.id,
                song.native_library
                    .as_ref()
                    .map_or("", |library| library.path.as_ref()),
                song.path.as_deref().unwrap_or_default(),
                song.artist.as_deref().unwrap_or_default(),
                &song.title,
            )
    }))
}

/// Check before claiming progress, creating folders, contacting recommendation sources or
/// consuming an old candidate pool. The rating sync already read this user's library.
pub(crate) async fn ready_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    services: &DiscoveryServices,
    user_id: &str,
    start: DiscoveryStart,
) -> Result<bool, Failure> {
    let stored = |e| database_failure(Stage::Input, e);
    let settings = UserSettings::get_in(db, user_id).await.map_err(stored)?;
    if !settings.discovery_enabled
        || crate::models::folder::Folder::get_for_user_in(db, user_id)
            .await
            .map_err(stored)?
            .is_none()
    {
        return Ok(false);
    }
    let local = match start {
        DiscoveryStart::AfterRatingSync(ready) => ready,
        DiscoveryStart::Automatic | DiscoveryStart::Manual => {
            let navi = navidrome
                .navidrome_of(&UserId::new(user_id))
                .await
                .map_err(|e| e.failure(Stage::Input, e.to_string()))?;
            let catalog = crate::core::catalog::fetch_user_catalog_cached(user_id, &navi)
                .await
                .map_err(|e| crate::core::library::navidrome_failure(Stage::Input, &e))?;
            local_discovery_seed_in(
                db,
                user_id,
                &catalog.subsonic,
                matches!(start, DiscoveryStart::Manual),
            )
            .await
            .map_err(stored)?
        }
    };
    if local {
        return Ok(true);
    }
    let plan = plan_for(&settings);
    let Some(username) = plan.listenbrainz_user else {
        return Ok(false);
    };
    let (client, _) = listenbrainz_for(services, plan.listenbrainz_token)
        .await
        .map_err(|e| client_failure(e).1)?;
    let excluded = CoreTasteExclusions::load_in(db, user_id)
        .await
        .map_err(stored)?;
    let history =
        ListenBrainzHistory::new(client, username).with_excluded_track_keys(excluded.track_keys);
    let unavailable = |e: HistoryError| {
        let mut errors = SourceErrors::default();
        errors.record(e.service(), e.to_string());
        no_seeds(errors.into_vec())
    };
    let tracks = history
        .top_tracks(shared::recommendation::TimePeriod::AllTime, 200)
        .await
        .map_err(unavailable)?;
    Ok(!tracks.is_empty() || !history.favourites().await.map_err(unavailable)?.is_empty())
}

pub(crate) async fn automatic_discovery_ready(user_id: &str, start: DiscoveryStart) -> bool {
    if crate::services::default_download_switch(&DB).await.is_err() {
        return false;
    }
    match ready_in(
        &DB,
        &crate::core::index::ServerNavidrome,
        &DiscoveryServices::live(),
        user_id,
        start,
    )
    .await
    {
        Ok(ready) => ready,
        Err(f) => {
            warn!(
                "Discovery check failed for {user_id}: {}",
                crate::core::logged(&f)
            );
            false
        }
    }
}

/// True when `path` contains a `Discovery` directory segment (case-insensitive, matching
/// `Discovery/...`, `<user>/Discovery/...`, and absolute paths like `/music/<user>/Discovery/...`).
pub(crate) fn is_discovery_path(path: &str) -> bool {
    shared::recommendation::is_discovery_path(path)
}

fn normalize_path_for_matching(path: &str) -> String {
    path.split(['/', '\\'])
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("/")
}

/// Builds the user's profile once, then stores each of `profiles`' candidates and report.
/// Orders requested profiles as `Balanced -> Conservative -> Adventurous` so core balanced picks
/// anchor the run, conservative gets remaining safe matches, and adventurous explores fresh edges
/// without cross-profile cannibalization.
fn order_profiles_for_generation(profiles: &[DiscoveryProfile]) -> Vec<DiscoveryProfile> {
    let rank = |p: DiscoveryProfile| match p {
        DiscoveryProfile::Balanced => 0u8,
        DiscoveryProfile::Conservative => 1u8,
        DiscoveryProfile::Adventurous => 2u8,
    };
    let mut ordered = Vec::with_capacity(profiles.len());
    for &p in profiles {
        if !ordered.contains(&p) {
            ordered.push(p);
        }
    }
    ordered.sort_by_key(|&p| rank(p));
    ordered
}

/// Load hard track exclusions before selection, retaining the keys for a final check.
async fn load_persistent_excluded_track_keys(
    db: &SqlitePool,
    user_id: &str,
) -> Result<HashSet<String>, Failure> {
    let mut hard =
        DiscoveryHistoryRow::active_exclusion_keys_in(db, user_id, DISCOVERY_HISTORY_COOLDOWN_DAYS)
            .await
            .map_err(|e| database_failure(Stage::Input, e))?;

    let rejected = DiscoveryRejectionRow::keys_for_user_in(db, user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    hard.extend(rejected);

    let disliked = DeletionReviewRow::disliked_keys_in(db, user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    hard.extend(disliked);

    let kept_out = discovery_search_miss::kept_out_keys_in(db, user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    for raw in kept_out {
        for canonical in canonicalize_stored_track_key(&raw) {
            hard.insert(canonical);
        }
    }

    let pending = DiscoveryTrackRow::pending_for_user_in(db, user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    for dt in pending {
        hard.insert(CandidateSet::key(&dt.artist, &dt.title));
    }

    Ok(hard)
}

pub(crate) fn retain_unseen(candidates: &mut Vec<Candidate>, excluded: &HashSet<String>) {
    if !excluded.is_empty() {
        candidates.retain(|c| !excluded.contains(&CandidateSet::key(&c.artist, &c.track)));
    }
}

/// Apply the same track exclusions, artist feedback and weekly rotation to runs and previews.
pub(crate) async fn apply_feedback_in(
    db: &SqlitePool,
    user_id: &str,
    profile: &mut UserMusicProfile,
) -> Result<HashSet<String>, Failure> {
    let hard = load_persistent_excluded_track_keys(db, user_id).await?;
    for key in &hard {
        profile.known.add_excluded_track_key(key.clone());
    }
    let feedback = crate::models::discovery_history::artist_feedback_in(db, user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    profile.known.extend(&feedback);
    profile.rotation_seed = weekly_rotation_seed(user_id, chrono::Utc::now().date_naive());
    Ok(hard)
}

/// Returns how many candidates were stored in all. Fails when the Navidrome library cannot
/// be read, since without it the user's own music could be recommended back to them, when a
/// remote client cannot be set up, and when the profile has nothing to start from, each
/// after storing the reports that say so.
pub(crate) async fn generate_in(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    services: &DiscoveryServices,
    user: &UserId,
    profiles: &[DiscoveryProfile],
) -> Result<u32, Failure> {
    let user_id = user.to_string();
    let settings = UserSettings::get_in(db, &user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let exclusions = CoreTasteExclusions::load_in(db, &user_id)
        .await
        .map_err(|e| database_failure(Stage::Input, e))?;
    let ordered_profiles = order_profiles_for_generation(profiles);

    let RunSources {
        histories,
        generators,
        knowledge,
        errors,
    } = match sources_of_with_exclusions(navidrome, services, user, plan_for(&settings), &exclusions)
        .await
    {
        Ok(sources) => sources,
        Err((source, failure)) => {
            store_failure_in(db, &user_id, profiles, source, &failure).await;
            return Err(failure);
        }
    };

    let mut base_build = build_profile(&histories, knowledge.as_ref()).await;
    let hard = apply_feedback_in(db, &user_id, &mut base_build.profile).await?;

    let stored = |e: String| database_failure(Stage::Input, e);
    let mut soft_cross_profile = if ordered_profiles.len() < DiscoveryProfile::ALL.len() {
        let names: Vec<_> = ordered_profiles.iter().map(|p| p.name()).collect();
        DiscoveryCandidateRow::unused_keys_for_other_profiles_in(db, &user_id, &names)
            .await
            .map_err(stored)?
    } else {
        HashSet::new()
    };
    let mut total = 0u32;
    for profile in ordered_profiles {
        let config = settings.profile_config(profile);
        let mut disjoint_build;
        let build = if soft_cross_profile.is_empty() {
            &base_build
        } else {
            disjoint_build = base_build.clone();
            for key in &soft_cross_profile {
                disjoint_build
                    .profile
                    .known
                    .add_excluded_track_key(key.clone());
            }
            &disjoint_build
        };
        let (mut candidates, mut report) = recommend(
            build,
            &generators,
            knowledge.as_ref(),
            &config,
            CANDIDATES_PER_PROFILE,
        )
        .await;
        retain_unseen(&mut candidates, &hard);
        retain_unseen(&mut candidates, &soft_cross_profile);
        // Only the preference for disjoint profiles may be relaxed for a small pool.
        if candidates.is_empty() && !soft_cross_profile.is_empty() {
            (candidates, report) = recommend(
                &base_build,
                &generators,
                knowledge.as_ref(),
                &config,
                CANDIDATES_PER_PROFILE,
            )
            .await;
            retain_unseen(&mut candidates, &hard);
        }
        report.final_count = candidates.len();
        for c in &candidates {
            soft_cross_profile.insert(CandidateSet::key(&c.artist, &c.track));
        }
        // The setup's errors first, so a refused token is the message its source shows.
        let mut all = errors.clone();
        all.extend(report.source_errors.into());
        report.source_errors = all.into_vec();
        let name = profile.name();
        store_run_with_feedback_in(
            db,
            &user_id,
            name,
            &candidates,
            &report,
            &base_build.profile.known,
        )
        .await
        .map_err(stored)?;
        info!("{name}: {} candidates for {user_id}", candidates.len());
        total += candidates.len() as u32;
    }
    if !base_build.profile.has_seeds() {
        return Err(no_seeds(base_build.errors.into_vec()));
    }
    Ok(total)
}

/// What a run reads: the user's histories, the generators their settings turn on, and the
/// knowledge about music. With what setting them up found wrong but did not stop the run.
pub(crate) struct RunSources {
    pub(crate) histories: Vec<Arc<dyn ListeningHistory>>,
    pub(crate) generators: Vec<Arc<dyn CandidateGenerator>>,
    pub(crate) knowledge: Arc<MetaBrainzKnowledge>,
    pub(crate) errors: SourceErrors,
}

/// Reads the Navidrome library and sets up the remote clients `plan` turns on, applying
/// `exclusions` to both Navidrome and ListenBrainz listening histories. Fails with the name
/// of the source that could not be read or set up.
pub(crate) async fn sources_of_with_exclusions(
    navidrome: &dyn NavidromeOf,
    services: &DiscoveryServices,
    user: &UserId,
    plan: SourcePlan,
    exclusions: &CoreTasteExclusions,
) -> Result<RunSources, (&'static str, Failure)> {
    let navi = navidrome.navidrome_of(user).await.map_err(|e| {
        let failure = e.failure(
            Stage::Input,
            format!("Discovery needs your Navidrome library: {e}"),
        );
        ("Navidrome", failure)
    })?;
    let owned_keys = std::cell::RefCell::new(HashSet::new());
    let library = soulbeet::history::navidrome::read(&navi)
        .await
        .map_err(library_failure)?
        .exclude_from_core_taste(|song| {
            let excluded = exclusions.matches_song(song);
            if !excluded {
                CoreTasteExclusions::record_owned_song(&mut owned_keys.borrow_mut(), song);
            }
            excluded
        });
    let owned_keys = owned_keys.into_inner();

    let (listenbrainz, errors) = listenbrainz_for(services, plan.listenbrainz_token)
        .await
        .map_err(client_failure)?;
    let labs =
        LabsClient::new(&services.hosts.labs, services.metabrainz_pace).map_err(client_failure)?;
    let knowledge = Arc::new(MetaBrainzKnowledge::new(
        listenbrainz.clone(),
        labs,
        services.musicbrainz.clone(),
        services.cache.clone(),
    ));

    // ListenBrainz first: the first history with plays or stars is the profile's base.
    let mut histories: Vec<Arc<dyn ListeningHistory>> = Vec::new();
    let mut generators: Vec<Arc<dyn CandidateGenerator>> =
        vec![Arc::new(CatalogGenerator::new(knowledge.clone()))];
    if let Some(lb_user) = &plan.listenbrainz_user {
        histories.push(Arc::new(
            ListenBrainzHistory::new(listenbrainz.clone(), lb_user.clone())
                .with_excluded_track_keys(exclusions.listenbrainz_track_keys(&owned_keys)),
        ));
        generators.push(Arc::new(ListenBrainzAccountGenerator::new(
            listenbrainz.clone(),
            lb_user.clone(),
        )));
    }
    histories.push(Arc::new(library));
    if plan.deezer {
        let deezer = DeezerClient::new(
            &services.hosts.deezer,
            services.deezer_pace,
            services.cache.clone(),
        )
        .map_err(client_failure)?;
        generators.push(Arc::new(DeezerGenerator::new(Arc::new(deezer))));
    }
    Ok(RunSources {
        histories,
        generators,
        knowledge,
        errors,
    })
}

/// The run's ListenBrainz client. A saved token is checked once: one ListenBrainz does not know
/// is left out of the whole run, since it would refuse every request that sends it, and the
/// errors say so. A check that fails keeps the token, and the run's own calls report the failure.
pub(crate) async fn listenbrainz_for(
    services: &DiscoveryServices,
    token: Option<String>,
) -> Result<(Arc<ListenBrainzClient>, SourceErrors), RemoteError> {
    let client = |token| {
        ListenBrainzClient::new(
            &services.hosts.listenbrainz,
            token,
            services.metabrainz_pace,
        )
    };
    let with_saved = client(token)?;
    let mut errors = SourceErrors::default();
    if !with_saved.has_token() || with_saved.token_is_valid().await.unwrap_or(true) {
        return Ok((Arc::new(with_saved), errors));
    }
    errors.record(
        KnowledgeError::TokenRefused.service(),
        KnowledgeError::TokenRefused,
    );
    Ok((Arc::new(client(None)?), errors))
}

/// Stores for each of `profiles` the report of a run that ended before recommending, because
/// `source` failed, so the Discovery page shows it. Their pools stay, as an outage's do. A
/// report that cannot be stored is logged: the run's own failure is what the caller needs.
async fn store_failure_in(
    db: &SqlitePool,
    user_id: &str,
    profiles: &[DiscoveryProfile],
    source: &str,
    failure: &Failure,
) {
    let mut errors = SourceErrors::default();
    errors.record(source, &failure.message);
    let report = EngineReport {
        source_errors: errors.into_vec(),
        ..Default::default()
    };
    for profile in profiles {
        if let Err(e) = store_run_in(db, user_id, profile.name(), &[], &report).await {
            warn!(
                "Could not store the failed run of {} for {user_id}: {e}",
                profile.name()
            );
        }
    }
}

/// The profile has no seeds. A history that `failed` may hold the user's listening, so the
/// run is retried later and the failure names it; with every history answered, there is no
/// listening data.
pub(crate) fn no_seeds(failed: Vec<SourceError>) -> Failure {
    if failed.is_empty() {
        return no_listening_data();
    }
    let failed: Vec<String> = (failed.iter())
        .map(|e| format!("{} failed: {}", e.source, e.message))
        .collect();
    Failure::new(
        FailureCode::MetadataUnavailable,
        Stage::Input,
        RetryAdvice::SameSourceLater,
        format!(
            "{}. Discovery has no listening data to start from until it answers. Try again later.",
            failed.join("; ")
        ),
    )
}

/// The profile has no seeds: nothing played or starred in Navidrome and no ListenBrainz history.
pub(crate) fn no_listening_data() -> Failure {
    Failure::new(
        FailureCode::NoListeningData,
        Stage::Input,
        RetryAdvice::NeedsUser,
        NO_LISTENING_DATA,
    )
    .with_user_action(UserAction::new(
        UserActionCode::ListenInNavidrome,
        "Play music or add favorites in Navidrome",
        "Navidrome",
    ))
}

pub(crate) async fn store_run_in(
    db: &SqlitePool,
    user_id: &str,
    profile: &str,
    candidates: &[Candidate],
    report: &EngineReport,
) -> Result<(), String> {
    store_run_with_feedback_in(
        db,
        user_id,
        profile,
        candidates,
        report,
        &KnownMusic::default(),
    )
    .await
}

/// Stores a run's report, keeping the user's last `REPORTS_KEPT`, and its candidates. A run
/// that found candidates replaces the profile's pool. One that found none keeps the pool when
/// a source failed, so an outage does not empty it, and clears it when every source answered.
/// One transaction, so a concurrent run of the profile never leaves it empty or mixed.
async fn store_run_with_feedback_in(
    db: &SqlitePool,
    user_id: &str,
    profile: &str,
    candidates: &[Candidate],
    report: &EngineReport,
    known: &KnownMusic,
) -> Result<(), String> {
    let report_json = serde_json::to_string(report).map_err(|e| e.to_string())?;
    // The first statement writes, so the transaction waits for other writers instead of
    // failing as one that read first would.
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    EngineReportRow::insert_in(
        &mut tx,
        user_id,
        profile,
        &report_json,
        candidates.len() as u32,
    )
    .await?;
    EngineReportRow::prune_in(&mut tx, user_id, REPORTS_KEPT).await?;
    if !candidates.is_empty() || report.source_errors.is_empty() {
        DiscoveryCandidateRow::clear_for_user_profile_in(&mut tx, user_id, profile).await?;
    }
    DiscoveryCandidateRow::upsert_batch_in(
        &mut tx,
        user_id,
        profile,
        candidates,
        report.skip_live_recordings,
        known,
    )
    .await?;
    tx.commit().await.map_err(|e| e.to_string())
}

/// The latest run as the Discovery page shows it, from each profile's newest report: when the
/// newest was stored, every source they used and their distinct failures. No listening data
/// only when no profile had any. None when there is no report, or none parses.
pub(crate) fn last_run_of(rows: Vec<EngineReportRow>) -> Option<LastRun> {
    let mut runs = (rows.into_iter()).filter_map(|row| {
        let report: EngineReport = serde_json::from_str(&row.report_json).ok()?;
        Some((row.created_at, report))
    });
    let (created_at, first) = runs.next()?;
    let mut last = LastRun {
        created_at,
        state: first.state,
        sources: first.sources,
        source_errors: first.source_errors,
    };
    for (created_at, report) in runs {
        last.created_at = last.created_at.max(created_at);
        if report.state != EngineState::NoListeningData {
            last.state = report.state;
        }
        for source in report.sources {
            if !last.sources.contains(&source) {
                last.sources.push(source);
            }
        }
        for error in report.source_errors {
            let seen = (last.source_errors.iter())
                .any(|e| e.source == error.source && e.message == error.message);
            if !seen {
                last.source_errors.push(error);
            }
        }
    }
    Some(last)
}

/// The Navidrome library could not be read in full, with the source that failed.
pub(crate) fn library_failure(e: HistoryError) -> (&'static str, Failure) {
    let failure = match &e {
        HistoryError::Navidrome(n) => n.failure(
            Stage::Input,
            format!("Discovery needs your Navidrome library: {e}"),
        ),
        HistoryError::Incomplete { .. } | HistoryError::Remote(_) => Failure::new(
            FailureCode::NavidromeUnreachable,
            Stage::Input,
            RetryAdvice::SameSourceLater,
            format!("{e}. Try again later."),
        ),
    };
    (e.service(), failure)
}

/// A remote client that cannot be set up: its host is not a URL, or no HTTP client builds.
/// With the service it is for.
fn client_failure(e: RemoteError) -> (&'static str, Failure) {
    let failure = Failure::new(
        FailureCode::MetadataUnavailable,
        Stage::Input,
        RetryAdvice::NotRetryable,
        e.to_string(),
    );
    (e.service(), failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_db;
    use crate::models::user_settings::UpdateUserSettings;
    use crate::test_navidrome::{NavidromeFor, NavidromeStub, BAD_GATEWAY};
    use shared::system::NavidromeStatus;

    fn cand(artist: &str, track: &str) -> Candidate {
        Candidate {
            artist: artist.into(),
            track: track.into(),
            album: None,
            mbid: None,
            score: 1.0,
            signals: vec!["artist_hop1".into()],
            source: "catalog".into(),
            artist_listener_count: None,
            primary_genre: None,
            release_year: None,
            artist_mbid: None,
            reason: None,
            culture_bucket: None,
        }
    }

    /// Track names, sorted: candidates of equal score come back in no set order.
    fn tracks(candidates: Vec<Candidate>) -> Vec<String> {
        let mut names: Vec<String> = candidates.into_iter().map(|c| c.track).collect();
        names.sort();
        names
    }

    fn report_row(report_json: &str) -> EngineReportRow {
        EngineReportRow {
            id: "r".into(),
            user_id: "alice".into(),
            profile: "Balanced".into(),
            report_json: report_json.into(),
            candidate_count: 0,
            created_at: "2026-11-19 08:00:00".into(),
        }
    }

    #[test]
    fn no_listening_data_is_a_failure_the_user_can_act_on() {
        let f = no_listening_data();
        assert_eq!(
            (f.code.as_str(), f.message.as_str()),
            (
                "no_listening_data",
                "No listening data yet. Play music or add favorites in Navidrome."
            )
        );
        assert_eq!(
            f.user_action.unwrap().code,
            UserActionCode::ListenInNavidrome
        );
    }

    #[tokio::test]
    async fn saved_pools_must_match_the_current_preference_even_if_an_old_run_finishes_late() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let pool = || async {
            tracks(
                DiscoveryCandidateRow::get_unused_in(&db, "alice", "Balanced", 10)
                    .await
                    .unwrap(),
            )
        };
        let other_profiles = || async {
            DiscoveryCandidateRow::unused_keys_for_other_profiles_in(&db, "alice", &["Adventurous"])
                .await
                .unwrap()
        };
        let candidates = [cand("A", "A live recording with no title marker")];
        let normal = EngineReport::default();
        store_run_in(&db, "alice", "Balanced", &candidates, &normal)
            .await
            .unwrap();
        assert!(pool().await.is_empty());
        assert!(other_profiles().await.is_empty());
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_skip_live_recordings: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(pool().await.len(), 1);
        assert_eq!(other_profiles().await.len(), 1);

        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_skip_live_recordings: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        // An older client can update settings without knowing about the switch.
        let saved = UserSettings::upsert_in(&db, "alice", UpdateUserSettings::default())
            .await
            .unwrap();
        assert!(saved.discovery_skip_live_recordings);
        assert!(pool().await.is_empty());
        store_run_in(&db, "alice", "Balanced", &candidates, &normal)
            .await
            .unwrap();
        assert!(pool().await.is_empty());
        assert!(other_profiles().await.is_empty());

        let filtered = EngineReport {
            skip_live_recordings: true,
            ..Default::default()
        };
        store_run_in(&db, "alice", "Balanced", &[cand("B", "Studio")], &filtered)
            .await
            .unwrap();
        assert_eq!(pool().await, ["Studio"]);
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                discovery_skip_live_recordings: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert!(pool().await.is_empty());
    }

    #[tokio::test]
    async fn cached_candidates_follow_drops_and_keeps_without_applying_penalties_twice() {
        use crate::models::discovery_candidate::{score_lookup_key, scores_for_user_in};

        let db = test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let record = |artist, title| {
            DiscoveryRejectionRow::record_in(
                &db,
                "alice",
                artist,
                title,
                None,
                "removed",
                "Conservative",
            )
        };
        record("Röyksopp", "One").await.unwrap();
        record("Royksopp feat. Guest", "Two").await.unwrap();
        let mut profile = UserMusicProfile::default();
        apply_feedback_in(&db, "alice", &mut profile).await.unwrap();
        let mut fifth = cand("Röyksopp ft. Guest", "Fifth");
        fifth.score = 0.5;
        let mut other = cand("Another Artist", "Other");
        other.score = 0.4;
        store_run_with_feedback_in(
            &db,
            "alice",
            "Balanced",
            &[fifth, other],
            &EngineReport {
                skip_live_recordings: true,
                ..Default::default()
            },
            &profile.known,
        )
        .await
        .unwrap();
        let pool = |limit| DiscoveryCandidateRow::get_unused_in(&db, "alice", "Balanced", limit);
        let scores = || scores_for_user_in(&db, "alice");
        let fifth_key = score_lookup_key("Royksopp", "Fifth", "Balanced");
        let other_key = score_lookup_key("Another Artist", "Other", "Balanced");
        assert_eq!(pool(1).await.unwrap()[0].score, 0.5);
        assert_eq!(scores().await.unwrap()[&fifth_key], 0.5);
        record("Röyksopp", "Three").await.unwrap();
        assert_eq!(pool(1).await.unwrap()[0].track, "Other");
        assert_eq!(pool(2).await.unwrap()[1].score, 0.25);
        assert_eq!(scores().await.unwrap()[&fifth_key], 0.25);
        sqlx::query(
            "INSERT INTO discovery_tracks (id, title, artist, album, path, folder_id, profile)
             VALUES ('staged', 'Earlier', 'Röyksopp', 'Album', 'earlier.flac', ?, 'Balanced')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();
        let staged_key = score_lookup_key("Röyksopp", "Earlier", "Balanced");
        record("Röyksopp", "Four").await.unwrap();
        let outage = report_of(&[], &[("ListenBrainz", "down")]);
        store_run_in(&db, "alice", "Balanced", &[], &outage)
            .await
            .unwrap();
        assert_eq!(tracks(pool(10).await.unwrap()), ["Other"]);
        let suppressed = scores().await.unwrap();
        assert_eq!(suppressed[&fifth_key], 0.0);
        assert_eq!(suppressed[&staged_key], 0.0);
        assert_eq!(suppressed[&other_key], 0.4);
        let pending = DiscoveryTrackRow::pending_for_user_in(&db, "alice")
            .await
            .unwrap();
        assert_eq!(pending[0].id, "staged");
        DiscoveryHistoryRow::update_outcome_in(
            &db,
            "alice",
            "Röyksopp feat. Guest",
            "Loved",
            "Balanced",
            "promoted",
        )
        .await
        .unwrap();
        let restored = pool(1).await.unwrap();
        assert_eq!(restored[0].track, "Fifth");
        assert_eq!(restored[0].score, 1.0);
        let restored_scores = scores().await.unwrap();
        assert_eq!(restored_scores[&fifth_key], 1.0);
        assert!(!restored_scores.contains_key(&staged_key));
        assert_eq!(restored_scores[&other_key], 0.4);
    }

    #[tokio::test]
    async fn a_run_replaces_the_pool_unless_a_failed_source_left_it_with_nothing() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        let pool = || async {
            tracks(
                DiscoveryCandidateRow::get_unused_in(&db, "alice", "Balanced", 10)
                    .await
                    .unwrap(),
            )
        };
        let answered = EngineReport {
            skip_live_recordings: true,
            ..Default::default()
        };
        let failed = EngineReport {
            skip_live_recordings: true,
            source_errors: vec![SourceError {
                source: "ListenBrainz Labs".into(),
                message: "down".into(),
                failures: 1,
            }],
            ..Default::default()
        };
        store_run_in(&db, "alice", "Balanced", &[cand("A", "a1")], &answered)
            .await
            .unwrap();
        store_run_in(&db, "alice", "Balanced", &[], &failed)
            .await
            .unwrap();
        assert_eq!(pool().await, ["a1"], "an outage does not empty the pool");
        store_run_in(&db, "alice", "Balanced", &[cand("B", "b1")], &failed)
            .await
            .unwrap();
        assert_eq!(pool().await, ["b1"], "a run with candidates replaces it");
        store_run_in(&db, "alice", "Balanced", &[], &answered)
            .await
            .unwrap();
        assert!(pool().await.is_empty(), "nothing found with no failure");
    }

    /// The literal of shared's `REPORT_0_9_0`: a report as 0.9.0 stored it.
    const REPORT_0_9_0: &str = r#"{"profile_source":"ListenBrainz+Last.fm","profile_summary":{"genre_count":2,"top_genres":["rock","pop"],"obscurity_score":0.4,"repeat_ratio":0.7,"freshness_half_life_days":90.0,"momentum_artists":["Khruangbin"],"comfort_tags":1,"exploration_tags":1},"pipeline_reports":[{"name":"lastfm_pipeline","signals":[{"name":"lfm_track_graph","candidates_produced":3,"top_candidates":[{"artist":"Muse","track":"Hysteria","score":0.9,"genre":"rock","listeners":3000000}]}],"total_candidates":3,"mbid_failures":0}],"blend_summary":{"sources":1,"total_after_blend":3,"cross_source_matches":0,"top_blended":[]},"freshness_summary":{"known_artists_penalized":1,"total_candidates":3,"penalty_factor":0.67,"new_release_boosted":0},"diversifier_summary":{"popularity_penalized":0,"artist_cap_skipped":0,"genre_quota_skipped":0,"exploration_backfilled":0,"effective_exploration_budget":0.2,"unique_artists":3,"unique_genres":1,"top_selected":[]},"final_count":3,"duration_secs":12.5}"#;

    #[test]
    fn the_last_run_reads_reports_of_both_shapes() {
        assert_eq!(
            last_run_of(vec![report_row(REPORT_0_9_0)]),
            Some(LastRun {
                created_at: "2026-11-19 08:00:00".into(),
                state: EngineState::Recommended,
                sources: vec![],
                source_errors: vec![],
            })
        );
        let empty = EngineReport {
            state: EngineState::NoListeningData,
            sources: vec!["Navidrome".into()],
            ..Default::default()
        };
        let row = report_row(&serde_json::to_string(&empty).unwrap());
        let run = last_run_of(vec![row]).unwrap();
        assert_eq!(
            (run.state, run.sources),
            (EngineState::NoListeningData, vec!["Navidrome".to_string()])
        );
        assert_eq!(last_run_of(vec![report_row("not json")]), None);
        assert_eq!(last_run_of(vec![]), None);
    }

    /// A report that used `sources` and saw `errors`, each (source, message), fail once.
    fn report_of(sources: &[&str], errors: &[(&str, &str)]) -> EngineReport {
        EngineReport {
            sources: sources.iter().map(|s| s.to_string()).collect(),
            source_errors: (errors.iter())
                .map(|(source, message)| SourceError {
                    source: source.to_string(),
                    message: message.to_string(),
                    failures: 1,
                })
                .collect(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn the_last_run_joins_the_newest_report_of_each_profile() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        // Stored within one second, as a cycle's profiles often are.
        for (profile, report) in [
            ("Balanced", report_of(&["Navidrome"], &[("Deezer", "old")])),
            (
                "Balanced",
                report_of(&["Navidrome", "ListenBrainz similar artists"], &[]),
            ),
            (
                "Adventurous",
                report_of(&["Navidrome", "Deezer"], &[("ListenBrainz Labs", "down")]),
            ),
            (
                "Conservative",
                report_of(&["Navidrome"], &[("ListenBrainz Labs", "down")]),
            ),
        ] {
            store_run_in(&db, "alice", profile, &[], &report)
                .await
                .unwrap();
        }
        let rows = EngineReportRow::latest_per_profile_in(&db, "alice")
            .await
            .unwrap();
        let run = last_run_of(rows).unwrap();
        let mut sources = run.sources.clone();
        sources.sort();
        assert_eq!(
            sources,
            ["Deezer", "ListenBrainz similar artists", "Navidrome"]
        );
        assert_eq!(
            run.source_errors,
            report_of(&[], &[("ListenBrainz Labs", "down")]).source_errors
        );
    }

    #[test]
    fn the_last_run_has_no_listening_data_only_when_no_profile_had_any() {
        let empty = EngineReport {
            state: EngineState::NoListeningData,
            ..Default::default()
        };
        let empty = report_row(&serde_json::to_string(&empty).unwrap());
        let state = |rows: Vec<EngineReportRow>| last_run_of(rows).unwrap().state;
        assert_eq!(
            state(vec![empty.clone(), empty.clone()]),
            EngineState::NoListeningData
        );
        let recommended = report_row(&serde_json::to_string(&EngineReport::default()).unwrap());
        assert_eq!(state(vec![empty, recommended]), EngineState::Recommended);
    }

    #[test]
    fn listenbrainz_needs_only_a_username_and_deezer_only_the_switch() {
        let mut s = UserSettings::defaults("alice");
        assert_eq!(plan_for(&s).listenbrainz_user, None);
        s.listenbrainz_username = Some(" rob ".into());
        s.listenbrainz_token = Some(String::new());
        let p = plan_for(&s);
        assert_eq!(
            (
                p.listenbrainz_user.as_deref(),
                p.listenbrainz_token,
                p.deezer
            ),
            (Some("rob"), None, false)
        );
        s.deezer_recommendations = true;
        assert!(plan_for(&s).deezer);
    }

    /// Makes `user` with an optional folder, Navidrome `status` and `discovery` settings.
    async fn user_with(
        db: &SqlitePool,
        user: &str,
        status: &str,
        with_folder: bool,
        discovery: UpdateUserSettings,
    ) {
        if with_folder {
            crate::core::folder_of(db, user).await;
        } else {
            sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, 'x')")
                .bind(user)
                .bind(user)
                .execute(db)
                .await
                .unwrap();
        }
        sqlx::query("UPDATE users SET navidrome_status = ? WHERE id = ?")
            .bind(status)
            .bind(user)
            .execute(db)
            .await
            .unwrap();
        UserSettings::upsert_in(db, user, discovery).await.unwrap();
    }

    fn discovery(enabled: bool) -> UpdateUserSettings {
        UpdateUserSettings {
            discovery_enabled: Some(enabled),
            ..Default::default()
        }
    }

    /// MusicBrainz for runs that must not reach it.
    struct NoMusicBrainz;

    #[async_trait::async_trait]
    impl MusicBrainzLookup for NoMusicBrainz {
        async fn search_artists(
            &self,
            name: &str,
            _: u8,
        ) -> Result<Vec<soulbeet::musicbrainz::ArtistMatch>, soulbeet::MetadataError> {
            panic!("this run asks MusicBrainz nothing, yet searched {name}")
        }

        async fn genre_names(&self) -> Result<Vec<String>, soulbeet::MetadataError> {
            panic!("this run asks MusicBrainz nothing, yet read its genres")
        }
    }

    /// A host nothing listens on, for services a run must not reach.
    const UNREACHED: &str = "http://127.0.0.1:9";

    /// The services of a run whose ListenBrainz is at `listenbrainz`, asked without pauses
    /// or retries.
    fn services_at(db: &SqlitePool, listenbrainz: &str) -> DiscoveryServices {
        let pace = Pace {
            min_interval: std::time::Duration::ZERO,
            backoff: std::time::Duration::ZERO,
            retries: 0,
            timeout: std::time::Duration::from_secs(5),
        };
        DiscoveryServices {
            hosts: KnowledgeHosts {
                listenbrainz: listenbrainz.into(),
                labs: UNREACHED.into(),
                deezer: UNREACHED.into(),
            },
            cache: Arc::new(SqliteKnowledgeCache::new(db.clone())),
            musicbrainz: Arc::new(NoMusicBrainz),
            metabrainz_pace: pace,
            deezer_pace: pace,
        }
    }

    #[tokio::test]
    async fn a_run_that_cannot_read_navidrome_says_so_for_each_profile_and_keeps_the_pool() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        store_run_in(
            &db,
            "alice",
            "Balanced",
            &[cand("A", "a1")],
            &EngineReport {
                skip_live_recordings: true,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let navi = NavidromeStub::start();
        navi.answer_when("/api/song", "_start=0", 502, BAD_GATEWAY);

        let f = generate_in(
            &db,
            &NavidromeFor(Ok(navi.client())),
            &services_at(&db, UNREACHED),
            &UserId::new("alice"),
            &[DiscoveryProfile::Balanced, DiscoveryProfile::Adventurous],
        )
        .await
        .unwrap_err();
        assert_eq!(f.code, FailureCode::NavidromeUnreachable);
        let rows = EngineReportRow::latest_per_profile_in(&db, "alice")
            .await
            .unwrap();
        let mut stored: Vec<&str> = rows.iter().map(|r| r.profile.as_str()).collect();
        stored.sort();
        assert_eq!(stored, ["Adventurous", "Balanced"]);
        let run = last_run_of(rows).unwrap();
        assert!(run.sources.is_empty());
        assert_eq!(
            run.source_errors,
            [SourceError {
                source: "Navidrome".into(),
                message: f.message.clone(),
                failures: 1,
            }]
        );
        assert_eq!(
            tracks(
                DiscoveryCandidateRow::get_unused_in(&db, "alice", "Balanced", 10)
                    .await
                    .unwrap()
            ),
            ["a1"]
        );
    }

    /// ListenBrainz's bot challenge page, captured.
    const CHALLENGE: &str =
        include_str!("../../../lib/soulbeet/src/listenbrainz/fixtures/challenge.html");

    /// ListenBrainz's answer to a token it does not know, captured.
    const TOKEN_INVALID: &str =
        include_str!("../../../lib/soulbeet/src/listenbrainz/fixtures/token_invalid.json");

    /// The ListenBrainz client and errors of a run whose saved token ListenBrainz answers
    /// `validate-token` about with `status` and `body`.
    async fn checked(status: u16, body: &str) -> (Arc<ListenBrainzClient>, SourceErrors) {
        let db = test_db::migrated().await;
        let listenbrainz = NavidromeStub::start();
        listenbrainz.answer_when("/1/validate-token", "", status, body);
        let services = services_at(&db, &listenbrainz.url);
        let checked = listenbrainz_for(&services, Some("t".into())).await.unwrap();
        assert_eq!(listenbrainz.asked(), ["/1/validate-token"]);
        checked
    }

    #[tokio::test]
    async fn a_refused_token_is_left_out_of_the_run_and_said_once() {
        let (client, errors) = checked(200, TOKEN_INVALID).await;
        assert!(!client.has_token());
        assert_eq!(
            errors.into_vec(),
            [SourceError {
                source: "ListenBrainz".into(),
                message: "ListenBrainz refused the saved token".into(),
                failures: 1,
            }]
        );
    }

    #[tokio::test]
    async fn a_known_token_or_a_check_that_fails_keeps_the_token() {
        let valid = r#"{"code":200,"message":"Token valid.","valid":true,"user_name":"rob"}"#;
        for (status, body) in [(200, valid), (502, BAD_GATEWAY)] {
            let (client, errors) = checked(status, body).await;
            assert!(client.has_token(), "{status}");
            assert!(errors.is_empty(), "{status}");
        }
    }

    #[tokio::test]
    async fn a_run_with_a_refused_token_reports_it_before_the_other_errors() {
        let db = test_db::migrated().await;
        let listenbrainz = NavidromeStub::start();
        listenbrainz.answer("/1/validate-token", &[TOKEN_INVALID]);
        listenbrainz.answer("/1/stats/user/rob/artists", &[CHALLENGE]);
        let f = empty_library_run(&db, &listenbrainz.url, Some("rob"), Some("bad")).await;
        assert!(f.message.contains("browser check"), "{}", f.message);
        let rows = EngineReportRow::latest_per_profile_in(&db, "alice")
            .await
            .unwrap();
        let errors = last_run_of(rows).unwrap().source_errors;
        assert_eq!(
            (errors.iter())
                .map(|e| (e.source.as_str(), e.message.as_str()))
                .collect::<Vec<_>>(),
            [("ListenBrainz", "ListenBrainz refused the saved token")]
        );
        assert!(errors[0].failures > 1, "the challenge counts under it");
    }

    /// The failure of alice's Balanced run with an empty Navidrome library, her ListenBrainz
    /// account being `listenbrainz_user` at `listenbrainz`, with `token` saved.
    async fn empty_library_run(
        db: &SqlitePool,
        listenbrainz: &str,
        listenbrainz_user: Option<&str>,
        token: Option<&str>,
    ) -> Failure {
        crate::core::folder_of(db, "alice").await;
        let settings = UpdateUserSettings {
            listenbrainz_username: listenbrainz_user.map(str::to_string),
            listenbrainz_token: token.map(str::to_string),
            ..Default::default()
        };
        UserSettings::upsert_in(db, "alice", settings)
            .await
            .unwrap();
        let navi = NavidromeStub::start();
        navi.answer("/api/song", &["[]"]);
        navi.header("/api/song", "X-Total-Count", "0");
        navi.answer("/api/artist", &["[]"]);
        generate_in(
            db,
            &NavidromeFor(Ok(navi.client())),
            &services_at(db, listenbrainz),
            &UserId::new("alice"),
            &[DiscoveryProfile::Balanced],
        )
        .await
        .unwrap_err()
    }

    #[tokio::test]
    async fn no_listening_data_is_said_only_when_every_history_answered() {
        let db = test_db::migrated().await;
        let f = empty_library_run(&db, UNREACHED, None, None).await;
        assert_eq!(f, no_listening_data());
        let rows = EngineReportRow::latest_per_profile_in(&db, "alice")
            .await
            .unwrap();
        assert_eq!(
            last_run_of(rows).map(|run| run.state),
            Some(EngineState::NoListeningData)
        );
    }

    #[tokio::test]
    async fn no_seeds_while_a_history_failed_is_retried_later_and_names_it() {
        let db = test_db::migrated().await;
        // The stand-in answers any path, so it serves as ListenBrainz too.
        let listenbrainz = NavidromeStub::start();
        listenbrainz.answer("/1/stats/user/rob/artists", &[CHALLENGE]);
        let f = empty_library_run(&db, &listenbrainz.url, Some("rob"), None).await;
        assert_eq!(
            (f.code, f.retry, f.user_action),
            (
                FailureCode::MetadataUnavailable,
                RetryAdvice::SameSourceLater,
                None
            )
        );
        assert!(
            f.message
                .contains("ListenBrainz failed: ListenBrainz answered with a browser check"),
            "{}",
            f.message
        );
        let rows = EngineReportRow::latest_per_profile_in(&db, "alice")
            .await
            .unwrap();
        let run = last_run_of(rows).unwrap();
        assert_eq!(run.state, EngineState::Recommended);
        assert_eq!(
            (run.source_errors.iter())
                .map(|e| e.source.as_str())
                .collect::<Vec<_>>(),
            ["ListenBrainz"]
        );
    }

    #[tokio::test]
    async fn pending_discovery_rechecks_after_a_play_and_reuses_the_library_read() {
        use crate::test_navidrome::{native_song, song_requests};

        let db = test_db::migrated().await;
        let user = "pending-discovery";
        crate::core::folder_of(&db, user).await;
        let navi = NavidromeStub::start();
        let of = NavidromeFor(Ok(navi.client()));
        let services = services_at(&db, UNREACHED);
        let check = |start| ready_in(&db, &of, &services, user, start);
        let mut song: serde_json::Value =
            serde_json::from_str(&native_song("s", "Artist", "Song", 180., None)).unwrap();
        song["starred"] = false.into();
        song["rating"] = 0.into();
        song["playCount"] = 0.into();
        let unplayed = format!("[{song}]");
        song["playCount"] = 1.into();
        navi.answer("/api/song", &[&unplayed, &format!("[{song}]")]);
        navi.header("/api/song", "X-Total-Count", "1");

        assert!(!check(DiscoveryStart::AfterRatingSync(false)).await.unwrap());
        assert!(navi.asked().is_empty());
        for _ in 0..2 {
            assert!(!check(DiscoveryStart::Automatic).await.unwrap());
        }
        assert!(check(DiscoveryStart::Manual).await.unwrap());
        assert_eq!(song_requests(&navi).len(), 1);
        assert!(EngineReportRow::latest_per_profile_in(&db, user)
            .await
            .unwrap()
            .is_empty());
        crate::core::catalog::invalidate_user_catalog_cache(user);
        assert!(check(DiscoveryStart::Automatic).await.unwrap());
        assert_eq!(song_requests(&navi).len(), 2);
        UserSettings::upsert_in(&db, user, discovery(false))
            .await
            .unwrap();
        assert!(!check(DiscoveryStart::AfterRatingSync(true)).await.unwrap());
        assert_eq!(song_requests(&navi).len(), 2);
    }

    #[tokio::test]
    async fn only_owned_positive_signals_start_automatic_discovery() {
        let db = test_db::migrated().await;
        let folder = crate::core::folder_of(&db, "alice").await;
        let mut song: SubsonicSong =
            serde_json::from_str(r#"{"id":"s","title":"Song","artist":"Artist","userRating":3}"#)
                .unwrap();
        let eligible = |song| {
            let db = &db;
            async move {
                local_discovery_seed_in(db, "alice", &[song], false)
                    .await
                    .unwrap()
            }
        };
        assert!(!eligible(song.clone()).await);
        song.user_rating = Some(4);
        assert!(eligible(song.clone()).await);
        song.user_rating = None;
        song.starred = Some("2026-11-18T10:00:00Z".into());
        assert!(eligible(song.clone()).await);
        song.user_rating = Some(2);
        song.play_count = Some(10);
        assert!(!eligible(song.clone()).await);
        song.user_rating = None;
        song.path = Some("alice/Discovery/Balanced/song.flac".into());
        assert!(!eligible(song.clone()).await);
        song.path = None;
        sqlx::query(
            "INSERT INTO discovery_tracks (id, song_id, title, artist, album, path, folder_id, profile)
             VALUES ('preview', 's', 'Song', 'Artist', 'Album', 'preview.flac', ?, 'Balanced')",
        )
        .bind(folder)
        .execute(&db)
        .await
        .unwrap();
        assert!(!eligible(song.clone()).await);
        assert!(!local_discovery_seed_in(&db, "alice", &[song], true)
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn linked_history_can_start_discovery_without_a_local_play() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;
        UserSettings::upsert_in(
            &db,
            "alice",
            UpdateUserSettings {
                listenbrainz_username: Some("rob".into()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let listenbrainz = NavidromeStub::start();
        listenbrainz.answer(
            "/1/stats/user/rob/recordings",
            &[r#"{"payload":{"recordings":[{"track_name":"Song","artist_name":"Artist","artist_mbids":[],"listen_count":3}]}}"#],
        );
        let navi = NavidromeStub::start();
        let ready = ready_in(
            &db,
            &NavidromeFor(Ok(navi.client())),
            &services_at(&db, &listenbrainz.url),
            "alice",
            DiscoveryStart::AfterRatingSync(false),
        )
        .await
        .unwrap();
        assert!(ready);
        assert!(navi.asked().is_empty());
        assert_eq!(listenbrainz.asked(), ["/1/stats/user/rob/recordings"]);
    }

    #[tokio::test]
    async fn the_cycle_covers_only_connected_users_with_discovery_on_and_a_folder() {
        let db = test_db::migrated().await;
        let connected = NavidromeStatus::Connected.as_str();
        user_with(
            &db,
            "alice",
            connected,
            true,
            UpdateUserSettings {
                discovery_profiles: Some("Balanced,Adventurous".into()),
                ..discovery(true)
            },
        )
        .await;
        user_with(&db, "off", connected, true, discovery(false)).await;
        user_with(&db, "nofolder", connected, false, discovery(true)).await;
        let offline = NavidromeStatus::Offline.as_str();
        user_with(&db, "offline", offline, true, discovery(true)).await;

        let due: Vec<(String, Vec<DiscoveryProfile>)> = due_in(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|(user, profiles)| (user.id, profiles))
            .collect();
        assert_eq!(
            due,
            [(
                "alice".to_string(),
                vec![DiscoveryProfile::Balanced, DiscoveryProfile::Adventurous]
            )]
        );
    }

    #[tokio::test]
    async fn seasonal_excluded_tracks_do_not_pollute_core_taste_profile() {
        let db = test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;

        // Mark song "s-holiday-db" as exclude_from_core_taste = 1 in discovery_tracks.
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status, \
                 exclude_from_core_taste, pack_slug) \
             VALUES ('dt-hol', 's-holiday-db', 'Jingle Bells', 'Holiday Singer', 'Xmas', \
                     '/music/alice/Holiday Singer/01.flac', ?, 'Balanced', 'Pending', 1, 'winter_holiday')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let navi = NavidromeStub::start();
        let songs = serde_json::json!([
            {
                "id": "s-holiday-db",
                "path": "alice/Holiday Singer/01.flac",
                "title": "Jingle Bells",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-12-10T10:00:00Z",
                "artist": "Holiday Singer",
                "album": "Xmas",
                "albumArtist": "Holiday Singer",
                "playCount": 25,
                "playDate": "2026-12-10T10:00:00Z",
                "rating": 5,
                "starred": true
            },
            {
                "id": "s-holiday-path",
                "path": "alice/Discovery/Seasonal/winter_holiday/Carolers/02.flac",
                "title": "Silent Night",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-12-10T10:00:00Z",
                "artist": "Carolers",
                "album": "Xmas",
                "albumArtist": "Carolers",
                "playCount": 15,
                "playDate": "2026-12-10T10:00:00Z",
                "rating": 5,
                "starred": true
            }
        ]);
        navi.answer("/api/song", &[&songs.to_string()]);
        navi.header("/api/song", "X-Total-Count", "2");
        navi.answer("/api/artist", &["[]"]);

        // Both seasonal tracks must be excluded from core taste, leaving zero core seeds.
        let err = generate_in(
            &db,
            &NavidromeFor(Ok(navi.client())),
            &services_at(&db, UNREACHED),
            &UserId::new("alice"),
            &[DiscoveryProfile::Balanced],
        )
        .await
        .unwrap_err();
        assert_eq!(err, no_listening_data());
    }

    #[tokio::test]
    async fn discovery_rejections_are_filtered_out_of_core_candidates() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;

        let seed_mbid = "11111111-1111-4111-8111-111111111111";
        let neighbour_mbid = "22222222-2222-4222-8222-222222222222";
        let rec_keep = "33333333-3333-4333-8333-333333333333";
        let rec_drop = "44444444-4444-4444-8444-444444444444";

        // Reject "Vela Norte" - "Foglight" in discovery_rejections.
        DiscoveryRejectionRow::record_in(
            &db,
            "alice",
            "Vela Norte",
            "Foglight",
            None,
            "removed",
            "Balanced",
        )
        .await
        .unwrap();

        let navi = NavidromeStub::start();
        let songs = serde_json::json!([
            {
                "id": "s-core-1",
                "path": "alice/Static Harbor/Northern Line.flac",
                "title": "Northern Line",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-11-10T10:00:00Z",
                "artist": "Static Harbor",
                "album": "Harbor",
                "albumArtist": "Static Harbor",
                "mbzArtistId": seed_mbid,
                "playCount": 12,
                "playDate": "2026-11-18T10:00:00Z",
                "rating": 5,
                "starred": true
            }
        ]);
        navi.answer("/api/song", &[&songs.to_string()]);
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/artist", &["[]"]);

        let meta = NavidromeStub::start();
        // Labs similar artists for seed_mbid -> Vela Norte
        meta.answer(
            "/similar-artists/json",
            &[&serde_json::json!([
                {"artist_mbid": neighbour_mbid, "name": "Vela Norte", "score": 100}
            ])
            .to_string()],
        );
        // ListenBrainz artist radio for neighbour -> 2 recordings (Foglight + Maritime)
        meta.answer(
            &format!("/1/lb-radio/artist/{neighbour_mbid}"),
            &[&serde_json::json!({
                neighbour_mbid: [
                    {"recording_mbid": rec_drop, "total_listen_count": 500},
                    {"recording_mbid": rec_keep, "total_listen_count": 400}
                ]
            })
            .to_string()],
        );
        // Recording metadata for both recordings
        meta.answer(
            "/1/metadata/recording/",
            &[&serde_json::json!({
                rec_drop: {
                    "artist": {"name": "Vela Norte", "artists": [{"artist_mbid": neighbour_mbid}]},
                    "recording": {"name": "Foglight", "first_release_date": "2024-01-01"}
                },
                rec_keep: {
                    "artist": {"name": "Vela Norte", "artists": [{"artist_mbid": neighbour_mbid}]},
                    "recording": {"name": "Maritime", "first_release_date": "2024-01-01"}
                }
            })
            .to_string()],
        );
        // Artist metadata + popularity + sitewide
        meta.answer("/1/metadata/artist/", &["[]"]);
        meta.answer("/1/popularity/artist", &["[]"]);
        meta.answer("/1/stats/sitewide/artists", &[r#"{"payload":{"artists":[]}}"#]);

        let mut services = services_at(&db, &meta.url);
        services.hosts.labs = meta.url.clone();

        let count = generate_in(
            &db,
            &NavidromeFor(Ok(navi.client())),
            &services,
            &UserId::new("alice"),
            &[DiscoveryProfile::Balanced],
        )
        .await
        .unwrap();
        assert_eq!(count, 1);

        let stored = DiscoveryCandidateRow::get_unused_in(&db, "alice", "Balanced", 10)
            .await
            .unwrap();
        assert_eq!(tracks(stored), ["Maritime"]);
    }

    #[tokio::test]
    async fn generate_excludes_discovery_history_and_keeps_profiles_disjoint() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "nana").await;

        let seed_mbid = "11111111-1111-4111-8111-111111111111";
        let n1 = "22222222-2222-4222-8222-222222222221";
        let n2 = "22222222-2222-4222-8222-222222222222";
        let n3 = "22222222-2222-4222-8222-222222222223";

        // Seed 6 recordings across 3 similar artists: 2 already in recent discovery_history (1
        // expired, 1 removed) and 4 unseen tracks so Balanced/Conservative/Adventurous must each
        // draw exclusively unseen tracks with zero cross-profile duplicates.
        let rec_hist_expired = "33333333-3333-4333-8333-333333333301";
        let rec_hist_removed = "33333333-3333-4333-8333-333333333302";
        let rec_fresh_1 = "33333333-3333-4333-8333-333333333303";
        let rec_fresh_2 = "33333333-3333-4333-8333-333333333304";
        let rec_fresh_3 = "33333333-3333-4333-8333-333333333305";
        let rec_fresh_4 = "33333333-3333-4333-8333-333333333306";

        sqlx::query(
            "INSERT INTO discovery_history (id, user_id, artist, track, profile, outcome) VALUES \
             ('dh-1', 'nana', 'Alpha Echo', 'Old Expired', 'Balanced', 'expired'), \
             ('dh-2', 'nana', 'Beta Echo', 'Hard Removed', 'Conservative', 'removed')",
        )
        .execute(&db)
        .await
        .unwrap();

        let navi = NavidromeStub::start();
        let songs = serde_json::json!([
            {
                "id": "s-nana-1",
                "path": "nana/Seed Band/Origin.flac",
                "title": "Origin",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-11-10T10:00:00Z",
                "artist": "Seed Band",
                "album": "Origin",
                "albumArtist": "Seed Band",
                "mbzArtistId": seed_mbid,
                "playCount": 15,
                "playDate": "2026-11-18T10:00:00Z",
                "rating": 5,
                "starred": true
            }
        ]);
        navi.answer("/api/song", &[&songs.to_string()]);
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/artist", &["[]"]);

        let meta = NavidromeStub::start();
        meta.answer(
            "/similar-artists/json",
            &[&serde_json::json!([
                {"artist_mbid": n1, "name": "Alpha Echo", "score": 100},
                {"artist_mbid": n2, "name": "Beta Echo", "score": 90},
                {"artist_mbid": n3, "name": "Gamma Echo", "score": 80}
            ])
            .to_string()],
        );
        meta.answer(
            &format!("/1/lb-radio/artist/{n1}"),
            &[&serde_json::json!({
                n1: [
                    {"recording_mbid": rec_hist_expired, "total_listen_count": 900},
                    {"recording_mbid": rec_fresh_1, "total_listen_count": 700},
                    {"recording_mbid": rec_fresh_2, "total_listen_count": 600}
                ]
            })
            .to_string()],
        );
        meta.answer(
            &format!("/1/lb-radio/artist/{n2}"),
            &[&serde_json::json!({
                n2: [
                    {"recording_mbid": rec_hist_removed, "total_listen_count": 850},
                    {"recording_mbid": rec_fresh_3, "total_listen_count": 500}
                ]
            })
            .to_string()],
        );
        meta.answer(
            &format!("/1/lb-radio/artist/{n3}"),
            &[&serde_json::json!({
                n3: [
                    {"recording_mbid": rec_fresh_4, "total_listen_count": 450}
                ]
            })
            .to_string()],
        );
        meta.answer(
            "/1/metadata/recording/",
            &[&serde_json::json!({
                rec_hist_expired: {
                    "artist": {"name": "Alpha Echo", "artists": [{"artist_mbid": n1}]},
                    "recording": {"name": "Old Expired", "first_release_date": "2024-01-01"}
                },
                rec_hist_removed: {
                    "artist": {"name": "Beta Echo", "artists": [{"artist_mbid": n2}]},
                    "recording": {"name": "Hard Removed", "first_release_date": "2024-01-01"}
                },
                rec_fresh_1: {
                    "artist": {"name": "Alpha Echo", "artists": [{"artist_mbid": n1}]},
                    "recording": {"name": "Fresh One", "first_release_date": "2024-01-01"}
                },
                rec_fresh_2: {
                    "artist": {"name": "Alpha Echo", "artists": [{"artist_mbid": n1}]},
                    "recording": {"name": "Fresh Two", "first_release_date": "2024-01-01"}
                },
                rec_fresh_3: {
                    "artist": {"name": "Beta Echo", "artists": [{"artist_mbid": n2}]},
                    "recording": {"name": "Fresh Three", "first_release_date": "2024-01-01"}
                },
                rec_fresh_4: {
                    "artist": {"name": "Gamma Echo", "artists": [{"artist_mbid": n3}]},
                    "recording": {"name": "Fresh Four", "first_release_date": "2024-01-01"}
                }
            })
            .to_string()],
        );
        meta.answer("/1/metadata/artist/", &["[]"]);
        meta.answer("/1/popularity/artist", &["[]"]);
        meta.answer("/1/stats/sitewide/artists", &[r#"{"payload":{"artists":[]}}"#]);

        let mut services = services_at(&db, &meta.url);
        services.hosts.labs = meta.url.clone();

        // 1. When another profile already holds unused candidates and unseen tracks remain,
        //    single-profile regeneration stays strictly disjoint from the other profile's pool.
        let settings = UserSettings::get_in(&db, "nana").await.unwrap();
        let mut conn = db.acquire().await.unwrap();
        DiscoveryCandidateRow::upsert_batch_in(
            &mut conn,
            "nana",
            "Balanced",
            &[
                Candidate {
                    artist: "Alpha Echo".into(),
                    track: "Fresh One".into(),
                    album: None,
                    mbid: Some(rec_fresh_1.into()),
                    score: 0.9,
                    signals: vec!["artist_hop1".into()],
                    source: "catalog".into(),
                    artist_listener_count: None,
                    primary_genre: None,
                    release_year: Some(2024),
                    artist_mbid: None,
                    reason: None,
                    culture_bucket: None,
                },
                Candidate {
                    artist: "Alpha Echo".into(),
                    track: "Fresh Two".into(),
                    album: None,
                    mbid: Some(rec_fresh_2.into()),
                    score: 0.85,
                    signals: vec!["artist_hop1".into()],
                    source: "catalog".into(),
                    artist_listener_count: None,
                    primary_genre: None,
                    release_year: Some(2024),
                    artist_mbid: None,
                    reason: None,
                    culture_bucket: None,
                },
            ],
            settings.discovery_skip_live_recordings,
            &KnownMusic::default(),
        )
        .await
        .unwrap();
        drop(conn);
        let balanced = DiscoveryCandidateRow::get_unused_in(&db, "nana", "Balanced", 50)
            .await
            .unwrap();
        assert_eq!(tracks(balanced), ["Fresh One", "Fresh Two"]);

        generate_in(
            &db,
            &NavidromeFor(Ok(navi.client())),
            &services,
            &UserId::new("nana"),
            &[DiscoveryProfile::Conservative],
        )
        .await
        .unwrap();

        let conservative_disjoint =
            DiscoveryCandidateRow::get_unused_in(&db, "nana", "Conservative", 50)
                .await
                .unwrap();
        let conservative_tracks: HashSet<&str> = conservative_disjoint
            .iter()
            .map(|c| c.track.as_str())
            .collect();
        assert_eq!(
            conservative_tracks,
            HashSet::from(["Fresh Three", "Fresh Four"]),
            "Conservative must stay disjoint from Balanced's unused pool and skip history"
        );

        // 2. On a tiny 4-track universe where Balanced consumes every available track, later
        //    profiles fall back instead of starving to 0 while still honoring all hard exclusions.
        generate_in(
            &db,
            &NavidromeFor(Ok(navi.client())),
            &services,
            &UserId::new("nana"),
            &DiscoveryProfile::ALL,
        )
        .await
        .unwrap();

        let balanced = DiscoveryCandidateRow::get_unused_in(&db, "nana", "Balanced", 50)
            .await
            .unwrap();
        let conservative = DiscoveryCandidateRow::get_unused_in(&db, "nana", "Conservative", 50)
            .await
            .unwrap();
        let adventurous = DiscoveryCandidateRow::get_unused_in(&db, "nana", "Adventurous", 50)
            .await
            .unwrap();

        for (profile, list) in [
            ("Balanced", &balanced),
            ("Conservative", &conservative),
            ("Adventurous", &adventurous),
        ] {
            assert!(
                !list.is_empty(),
                "{profile} must not starve to 0 on a tiny candidate universe"
            );
            for c in list {
                assert_ne!(c.track, "Old Expired", "{profile} leaked expired history");
                assert_ne!(c.track, "Hard Removed", "{profile} leaked removed history");
            }
        }
        assert_eq!(balanced.len(), 4);
    }

    #[test]
    fn is_discovery_path_matches_discovery_folder_segments_case_insensitively() {
        for yes in [
            "Discovery/Balanced/Artist/01.flac",
            "discovery/explore/track.mp3",
            "alice/Discovery/Balanced/Artist/01.flac",
            "/music/alice/Discovery/Seasonal/winter/01.flac",
            "alice\\DISCOVERY\\Adventurous\\01.flac",
        ] {
            assert!(is_discovery_path(yes), "expected true for {yes}");
        }
        for no in [
            "alice/Static Harbor/Northern Line.flac",
            "Static Harbor/Northern Line.flac",
            "alice/MyDiscovery/01.flac",
            "alice/Artist/Discovery.flac",
            "alice/Artist/Discovery",
            "",
        ] {
            assert!(!is_discovery_path(no), "expected false for {no}");
        }
    }

    #[tokio::test]
    async fn all_non_promoted_discovery_tracks_are_excluded_while_promoted_tracks_count() {
        let db = test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;

        // Non-promoted tracks (all with exclude_from_core_taste = 0): Pending, Promoting, Removed, Expired
        for (id, song_id, title, artist, path, status) in [
            (
                "dt-pending",
                Some("s-pending"),
                "Pending Track",
                "Pending Artist",
                "/music/alice/Pending Artist/01.flac",
                "Pending",
            ),
            (
                "dt-promoting",
                Some("s-promoting"),
                "Promoting Track",
                "Promoting Artist",
                "/music/alice/Promoting Artist/01.flac",
                "Promoting",
            ),
            (
                "dt-removed",
                None,
                "Removed Track",
                "Removed Artist",
                "/music/alice/Discovery/Balanced/03.flac",
                "Removed",
            ),
            (
                "dt-expired",
                None,
                "Expired Track",
                "Expired Artist",
                "/music/alice/Discovery/Explore/04.flac",
                "Expired",
            ),
            // Promoted track moved out of Discovery/ into the main library: MUST NOT be excluded!
            (
                "dt-promoted",
                Some("s-promoted"),
                "Kept Track",
                "Kept Artist",
                "/music/alice/Kept Artist/05.flac",
                "Promoted",
            ),
        ] {
            sqlx::query(
                "INSERT INTO discovery_tracks \
                    (id, song_id, title, artist, album, path, folder_id, profile, status, \
                     exclude_from_core_taste) \
                 VALUES (?, ?, ?, ?, 'Album', ?, ?, 'Balanced', ?, 0)",
            )
            .bind(id)
            .bind(song_id)
            .bind(title)
            .bind(artist)
            .bind(path)
            .bind(&folder_id)
            .bind(status)
            .execute(&db)
            .await
            .unwrap();
        }

        let exclusions = CoreTasteExclusions::load_in(&db, "alice").await.unwrap();
        assert!(exclusions.matches_track("Pending Artist", "Pending Track"));
        assert!(exclusions.matches_track("Promoting Artist", "Promoting Track"));
        assert!(exclusions.matches_track("Removed Artist", "Removed Track"));
        assert!(exclusions.matches_track("Expired Artist", "Expired Track"));
        assert!(!exclusions.matches_track("Kept Artist", "Kept Track"));

        let navi = NavidromeStub::start();
        let songs = serde_json::json!([
            {
                "id": "s-pending",
                "path": "alice/Pending Artist/01.flac",
                "title": "Pending Track",
                "size": 1000, "libraryId": 1, "libraryPath": "/music", "missing": false,
                "updatedAt": "2026-11-18T10:00:00Z", "artist": "Pending Artist",
                "album": "Album", "albumArtist": "Pending Artist",
                "playCount": 20, "playDate": "2026-11-18T10:00:00Z", "rating": 5, "starred": true
            },
            {
                "id": "s-promoting",
                "path": "alice/Promoting Artist/01.flac",
                "title": "Promoting Track",
                "size": 1000, "libraryId": 1, "libraryPath": "/music", "missing": false,
                "updatedAt": "2026-11-18T10:00:00Z", "artist": "Promoting Artist",
                "album": "Album", "albumArtist": "Promoting Artist",
                "playCount": 15, "playDate": "2026-11-18T10:00:00Z", "rating": 5, "starred": true
            },
            {
                "id": "s-discovery-folder",
                "path": "Discovery/Explore/Unlisted Artist/02.flac",
                "title": "Unlisted Staged",
                "size": 1000, "libraryId": 1, "libraryPath": "/music", "missing": false,
                "updatedAt": "2026-11-18T10:00:00Z", "artist": "Unlisted Artist",
                "album": "Album", "albumArtist": "Unlisted Artist",
                "playCount": 30, "playDate": "2026-11-18T10:00:00Z", "rating": 5, "starred": true
            },
            {
                "id": "s-promoted",
                "path": "alice/Kept Artist/05.flac",
                "title": "Kept Track",
                "size": 1000, "libraryId": 1, "libraryPath": "/music", "missing": false,
                "updatedAt": "2026-11-18T10:00:00Z", "artist": "Kept Artist",
                "album": "Album", "albumArtist": "Kept Artist",
                "playCount": 8, "playDate": "2026-11-18T10:00:00Z", "rating": 4, "starred": true
            }
        ]);
        navi.answer("/api/song", &[&songs.to_string()]);
        navi.header("/api/song", "X-Total-Count", "4");
        navi.answer("/api/artist", &["[]"]);

        let plan = SourcePlan {
            listenbrainz_user: None,
            listenbrainz_token: None,
            deezer: false,
        };
        let sources = sources_of_with_exclusions(
            &NavidromeFor(Ok(navi.client())),
            &services_at(&db, UNREACHED),
            &UserId::new("alice"),
            plan,
            &exclusions,
        )
        .await
        .ok()
        .unwrap();

        let nav_history = &sources.histories[0];
        let top = nav_history
            .top_tracks(shared::recommendation::TimePeriod::AllTime, 10)
            .await
            .unwrap();
        let top_titles: Vec<&str> = top.iter().map(|t| t.track.title.as_str()).collect();
        assert_eq!(top_titles, ["Kept Track"]);

        // Staged discovery tracks remain in `known()` so they are not re-recommended while on disk.
        let known = nav_history.known().await.unwrap();
        assert!(known.knows_track(&shared::recommendation::TrackRef {
            is_live: false,
            artist: shared::recommendation::ArtistRef {
                name: "Unlisted Artist".into(),
                mbid: None,
            },
            title: "Unlisted Staged".into(),
            album: None,
            mbid: None,
        }));
    }

    #[tokio::test]
    async fn listenbrainz_history_receives_core_taste_exclusions() {
        let db = test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        sqlx::query(
            "INSERT INTO discovery_tracks \
                (id, song_id, title, artist, album, path, folder_id, profile, status) \
             VALUES ('dt-lb', NULL, 'Ódinn', 'SKÁLD', 'Vikings', \
                     '/music/alice/Discovery/Balanced/odinn.flac', ?, 'Balanced', 'Removed')",
        )
        .bind(&folder_id)
        .execute(&db)
        .await
        .unwrap();

        let exclusions = CoreTasteExclusions::load_in(&db, "alice").await.unwrap();

        let navi = NavidromeStub::start();
        navi.answer("/api/song", &["[]"]);
        navi.header("/api/song", "X-Total-Count", "0");
        navi.answer("/api/artist", &["[]"]);

        let lb = NavidromeStub::start();
        lb.answer(
            "/1/user/alice_lb/listens",
            &[&serde_json::json!({
                "payload": {
                    "listens": [
                        {
                            "listened_at": 1700000100,
                            "track_metadata": {
                                "artist_name": "SKALD",
                                "track_name": "Odinn"
                            }
                        },
                        {
                            "listened_at": 1700000200,
                            "track_metadata": {
                                "artist_name": "Static Harbor",
                                "track_name": "Northern Line"
                            }
                        }
                    ]
                }
            })
            .to_string()],
        );
        lb.answer(
            "/1/stats/user/alice_lb/recordings",
            &[&serde_json::json!({
                "payload": {
                    "recordings": [
                        {
                            "artist_name": "SKALD",
                            "artist_mbids": [],
                            "track_name": "Odinn",
                            "listen_count": 9
                        },
                        {
                            "artist_name": "Static Harbor",
                            "artist_mbids": [],
                            "track_name": "Northern Line",
                            "listen_count": 4
                        }
                    ]
                }
            })
            .to_string()],
        );

        let plan = SourcePlan {
            listenbrainz_user: Some("alice_lb".into()),
            listenbrainz_token: None,
            deezer: false,
        };
        let sources = sources_of_with_exclusions(
            &NavidromeFor(Ok(navi.client())),
            &services_at(&db, &lb.url),
            &UserId::new("alice"),
            plan,
            &exclusions,
        )
        .await
        .ok()
        .unwrap();

        // ListenBrainz is inserted first in `sources.histories`.
        let lb_history = &sources.histories[0];
        assert_eq!(lb_history.name(), "ListenBrainz");
        let listens = lb_history.listens(10).await.unwrap();
        assert_eq!(listens.len(), 1);
        assert_eq!(listens[0].track, "Northern Line");

        let top = lb_history
            .top_tracks(shared::recommendation::TimePeriod::AllTime, 10)
            .await
            .unwrap();
        assert_eq!(top.len(), 1);
        assert_eq!(top[0].track.title, "Northern Line");
    }

    #[tokio::test]
    async fn expired_or_removed_discovery_track_later_acquired_or_promoted_is_not_excluded() {
        let db = test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;

        for (id, song_id, title, artist, path, status) in [
            // Historical Expired row for a track later acquired directly into the owned library.
            (
                "dt-old-expired",
                Some("s-old-expired"),
                "Reclaimed Song",
                "Late Bloomer",
                "/music/alice/Discovery/Balanced/reclaimed.flac",
                "Expired",
            ),
            // Historical Removed row + newer Promoted row sharing the same song_id.
            (
                "dt-old-removed",
                Some("s-repromoted"),
                "Kept Again",
                "Second Chance",
                "/music/alice/Discovery/Balanced/kept_again.flac",
                "Removed",
            ),
            (
                "dt-new-promoted",
                Some("s-repromoted"),
                "Kept Again",
                "Second Chance",
                "/music/alice/Second Chance/Kept Again.flac",
                "Promoted",
            ),
            // Active Pending row with no song_id (ReportRealPath=false fallback must still catch it).
            (
                "dt-active-pending",
                None,
                "Preview Song",
                "Still Staged",
                "/music/alice/Discovery/Balanced/preview.flac",
                "Pending",
            ),
            // Un-acquired Expired row (must remain excluded in ListenBrainz).
            (
                "dt-gone-expired",
                None,
                "Gone Track",
                "Never Kept",
                "/music/alice/Discovery/Explore/gone.flac",
                "Expired",
            ),
        ] {
            sqlx::query(
                "INSERT INTO discovery_tracks \
                    (id, song_id, title, artist, album, path, folder_id, profile, status) \
                 VALUES (?, ?, ?, ?, 'Album', ?, ?, 'Balanced', ?)",
            )
            .bind(id)
            .bind(song_id)
            .bind(title)
            .bind(artist)
            .bind(path)
            .bind(&folder_id)
            .bind(status)
            .execute(&db)
            .await
            .unwrap();
        }

        let exclusions = CoreTasteExclusions::load_in(&db, "alice").await.unwrap();
        assert!(
            !exclusions.matches_track("Second Chance", "Kept Again"),
            "promoted track key must be subtracted from excluded track keys"
        );
        assert!(exclusions.matches_track("Never Kept", "Gone Track"));

        let navi = NavidromeStub::start();
        let songs = serde_json::json!([
            {
                "id": "s-owned-acquired",
                "path": "alice/Late Bloomer/Reclaimed Song.flac",
                "title": "Reclaimed Song",
                "size": 1000, "libraryId": 1, "libraryPath": "/music", "missing": false,
                "updatedAt": "2026-11-18T10:00:00Z", "artist": "Late Bloomer",
                "album": "Album", "albumArtist": "Late Bloomer",
                "playCount": 12, "playDate": "2026-11-18T10:00:00Z", "rating": 5, "starred": true
            },
            {
                "id": "s-repromoted",
                "path": "alice/Second Chance/Kept Again.flac",
                "title": "Kept Again",
                "size": 1000, "libraryId": 1, "libraryPath": "/music", "missing": false,
                "updatedAt": "2026-11-18T10:00:00Z", "artist": "Second Chance",
                "album": "Album", "albumArtist": "Second Chance",
                "playCount": 9, "playDate": "2026-11-18T10:00:00Z", "rating": 4, "starred": true
            },
            // ReportRealPath=false fake path for active Pending track without song_id
            {
                "id": "s-pending-unreconciled",
                "path": "Still Staged/Album/Preview Song.flac",
                "title": "Preview Song",
                "size": 1000, "libraryId": 1, "libraryPath": "/music", "missing": false,
                "updatedAt": "2026-11-18T10:00:00Z", "artist": "Still Staged",
                "album": "Album", "albumArtist": "Still Staged",
                "playCount": 25, "playDate": "2026-11-18T10:00:00Z", "rating": 5, "starred": true
            }
        ]);
        navi.answer("/api/song", &[&songs.to_string()]);
        navi.header("/api/song", "X-Total-Count", "3");
        navi.answer("/api/artist", &["[]"]);

        let lb = NavidromeStub::start();
        lb.answer(
            "/1/user/alice_lb/listens",
            &[&serde_json::json!({
                "payload": {
                    "listens": [
                        {
                            "listened_at": 1700000400,
                            "track_metadata": {
                                "artist_name": "Late Bloomer",
                                "track_name": "Reclaimed Song"
                            }
                        },
                        {
                            "listened_at": 1700000300,
                            "track_metadata": {
                                "artist_name": "Second Chance",
                                "track_name": "Kept Again"
                            }
                        },
                        {
                            "listened_at": 1700000200,
                            "track_metadata": {
                                "artist_name": "Still Staged",
                                "track_name": "Preview Song"
                            }
                        },
                        {
                            "listened_at": 1700000100,
                            "track_metadata": {
                                "artist_name": "Never Kept",
                                "track_name": "Gone Track"
                            }
                        }
                    ]
                }
            })
            .to_string()],
        );

        let plan = SourcePlan {
            listenbrainz_user: Some("alice_lb".into()),
            listenbrainz_token: None,
            deezer: false,
        };
        let sources = sources_of_with_exclusions(
            &NavidromeFor(Ok(navi.client())),
            &services_at(&db, &lb.url),
            &UserId::new("alice"),
            plan,
            &exclusions,
        )
        .await
        .ok()
        .unwrap();

        let lb_history = &sources.histories[0];
        let nav_history = &sources.histories[1];

        let nav_top = nav_history
            .top_tracks(shared::recommendation::TimePeriod::AllTime, 10)
            .await
            .unwrap();
        let nav_titles: Vec<&str> = nav_top.iter().map(|t| t.track.title.as_str()).collect();
        assert_eq!(nav_titles, ["Reclaimed Song", "Kept Again"]);

        let lb_listens = lb_history.listens(10).await.unwrap();
        let lb_titles: Vec<&str> = lb_listens.iter().map(|l| l.track.as_str()).collect();
        assert_eq!(lb_titles, ["Reclaimed Song", "Kept Again"]);
    }

    #[tokio::test]
    async fn generate_in_applies_artist_drop_penalties_suppression_and_keep_forgiveness() {
        let db = test_db::migrated().await;
        crate::core::folder_of(&db, "alice").await;

        let seed_mbid = "11111111-1111-4111-8111-111111111111";
        let a_base = "22222222-2222-4222-8222-222222222201";
        let a_twice = "22222222-2222-4222-8222-222222222202";
        let a_thrice = "22222222-2222-4222-8222-222222222203";
        let a_suppressed = "22222222-2222-4222-8222-222222222204";
        let a_forgiven = "22222222-2222-4222-8222-222222222205";

        let r_base = "33333333-3333-4333-8333-333333333301";
        let r_twice = "33333333-3333-4333-8333-333333333302";
        let r_thrice = "33333333-3333-4333-8333-333333333303";
        let r_suppressed = "33333333-3333-4333-8333-333333333304";
        let r_forgiven = "33333333-3333-4333-8333-333333333305";

        // Seed history rows, and for the last drop of each artist also the rejection row
        // staging records along with the `removed` outcome.
        for (id, artist, track, outcome) in [
            ("dh-t1", "Twice Dropped", "Drop 1", "rejected"),
            ("dh-t2", "Twice Dropped", "Drop 2", "removed"),
            ("dh-h1", "Thrice Dropped", "Drop 1", "removed"),
            ("dh-h2", "Thrice Dropped", "Drop 2", "removed"),
            ("dh-h3", "Thrice Dropped", "Drop 3", "removed"),
            ("dh-s1", "Suppressed Artist", "Drop 1", "rejected"),
            ("dh-s2", "Suppressed Artist", "Drop 2", "rejected"),
            ("dh-s3", "Suppressed Artist", "Drop 3", "removed"),
            ("dh-s4", "Suppressed Artist", "Drop 4", "removed"),
            ("dh-f1", "Forgiven Artist", "Drop 1", "removed"),
            ("dh-f2", "Forgiven Artist", "Drop 2", "removed"),
            ("dh-f3", "Forgiven Artist", "Drop 3", "rejected"),
            ("dh-f4", "Forgiven Artist", "Drop 4", "rejected"),
            ("dh-fk", "Forgiven Artist", "Loved One", "promoted"),
        ] {
            sqlx::query(
                "INSERT INTO discovery_history (id, user_id, artist, track, profile, outcome) \
                 VALUES (?, 'alice', ?, ?, 'Balanced', ?)",
            )
            .bind(id)
            .bind(artist)
            .bind(track)
            .bind(outcome)
            .execute(&db)
            .await
            .unwrap();
        }
        for (artist, track) in [
            ("Twice Dropped", "Drop 2"),
            ("Thrice Dropped", "Drop 3"),
            ("Suppressed Artist", "Drop 4"),
        ] {
            DiscoveryRejectionRow::record_in(
                &db, "alice", artist, track, None, "removed", "Balanced",
            )
            .await
            .unwrap();
        }

        let navi = NavidromeStub::start();
        let songs = serde_json::json!([
            {
                "id": "s-seed-1",
                "path": "alice/Seed Band/Origin.flac",
                "title": "Origin",
                "size": 1000,
                "libraryId": 1,
                "libraryPath": "/music",
                "missing": false,
                "updatedAt": "2026-11-10T10:00:00Z",
                "artist": "Seed Band",
                "album": "Origin",
                "albumArtist": "Seed Band",
                "mbzArtistId": seed_mbid,
                "playCount": 15,
                "playDate": "2026-11-18T10:00:00Z",
                "rating": 5,
                "starred": true
            }
        ]);
        navi.answer("/api/song", &[&songs.to_string()]);
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/artist", &["[]"]);

        let meta = NavidromeStub::start();
        meta.answer_when(
            "/similar-artists/json",
            seed_mbid,
            200,
            &serde_json::json!([
                {"artist_mbid": a_base, "name": "Baseline Artist", "score": 100},
                {"artist_mbid": a_twice, "name": "Twice Dropped", "score": 100},
                {"artist_mbid": a_thrice, "name": "Thrice Dropped", "score": 100},
                {"artist_mbid": a_suppressed, "name": "Suppressed Artist", "score": 100},
                {"artist_mbid": a_forgiven, "name": "Forgiven Artist", "score": 100}
            ])
            .to_string(),
        );
        meta.answer("/similar-artists/json", &["[]"]);
        for (mbid, rec) in [
            (a_base, r_base),
            (a_twice, r_twice),
            (a_thrice, r_thrice),
            (a_suppressed, r_suppressed),
            (a_forgiven, r_forgiven),
        ] {
            meta.answer(
                &format!("/1/lb-radio/artist/{mbid}"),
                &[&serde_json::json!({
                    mbid: [{"recording_mbid": rec, "total_listen_count": 500}]
                })
                .to_string()],
            );
        }
        meta.answer(
            "/1/metadata/recording/",
            &[&serde_json::json!({
                r_base: {
                    "artist": {"name": "Baseline Artist", "artists": [{"artist_mbid": a_base}]},
                    "recording": {"name": "Fresh Base", "first_release_date": "2020-01-01"}
                },
                r_twice: {
                    "artist": {"name": "Twice Dropped", "artists": [{"artist_mbid": a_twice}]},
                    "recording": {"name": "Fresh Twice", "first_release_date": "2020-01-01"}
                },
                r_thrice: {
                    "artist": {"name": "Thrice Dropped", "artists": [{"artist_mbid": a_thrice}]},
                    "recording": {"name": "Fresh Thrice", "first_release_date": "2020-01-01"}
                },
                r_suppressed: {
                    "artist": {"name": "Suppressed Artist", "artists": [{"artist_mbid": a_suppressed}]},
                    "recording": {"name": "Fresh Suppressed", "first_release_date": "2020-01-01"}
                },
                r_forgiven: {
                    "artist": {"name": "Forgiven Artist", "artists": [{"artist_mbid": a_forgiven}]},
                    "recording": {"name": "Fresh Forgiven", "first_release_date": "2020-01-01"}
                }
            })
            .to_string()],
        );
        meta.answer("/1/metadata/artist/", &["[]"]);
        meta.answer("/1/popularity/artist", &["[]"]);
        meta.answer("/1/stats/sitewide/artists", &[r#"{"payload":{"artists":[]}}"#]);

        let mut services = services_at(&db, &meta.url);
        services.hosts.labs = meta.url.clone();

        let count = generate_in(
            &db,
            &NavidromeFor(Ok(navi.client())),
            &services,
            &UserId::new("alice"),
            &[DiscoveryProfile::Balanced],
        )
        .await
        .unwrap();
        assert_eq!(count, 4);

        let stored = DiscoveryCandidateRow::get_unused_in(&db, "alice", "Balanced", 10)
            .await
            .unwrap();
        let score_of = |artist: &str| stored.iter().find(|c| c.artist == artist).map(|c| c.score);

        assert_eq!(score_of("Suppressed Artist"), None);
        let base_score = score_of("Baseline Artist").unwrap();
        let forgiven_score = score_of("Forgiven Artist").unwrap();
        let twice_score = score_of("Twice Dropped").unwrap();
        let thrice_score = score_of("Thrice Dropped").unwrap();

        assert!((forgiven_score - base_score).abs() < 1e-6);
        assert!((twice_score / base_score - 0.5).abs() < 1e-6);
        assert!((thrice_score / base_score - 0.25).abs() < 1e-6);

        let reports = EngineReportRow::latest_per_profile_in(&db, "alice")
            .await
            .unwrap();
        let report: EngineReport = serde_json::from_str(&reports[0].report_json).unwrap();
        assert_eq!(report.blend_summary.total_after_blend, 4);
        assert!(report
            .blend_summary
            .top_blended
            .iter()
            .all(|c| c.artist != "Suppressed Artist"));
    }
}
