//! Half a minute of the songs that are not in the library, streamed by the device from Apple.
//! The server only looks the songs up. Nothing here reaches the disk or the log.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::future::{BoxFuture, FutureExt, Shared};
use shared::catalog_key::CatalogKey;
use shared::clips::{
    ClipAnswer, ClipAsk, ClipOf, ClipRegion, ClipSettings, ClipState, MAX_CLIP_KEYS,
};
use shared::failure::{Failure, Stage};
use soulbeet::catalog_track::{TrackFound, TrackOccurrence};
use soulbeet::clips::{clip_of, lookups, ClipError, ClipLookup, ClipRow, Itunes, CLIP_SECS};
use soulbeet::traits::{CatalogReader, ClipSource};
use sqlx::SqlitePool;
use tokio::time::Instant;
use tracing::{debug, error, info};

use super::database_failure;
use crate::models::app_config::{keys, AppConfig};
use crate::services;

/// Apple allows about twenty requests a minute.
const REQUESTS: usize = 15;
const WINDOW: Duration = Duration::from_secs(60);
/// The longest that anybody waits for a turn.
const TURN: Duration = Duration::from_secs(1);
const MAX_REFUSED: Duration = Duration::from_secs(30 * 60);
const OUTAGE: Duration = Duration::from_secs(60);
const KEPT: Duration = Duration::from_secs(10 * 60);
const MAX_ROWS: usize = 2_000;

static CLIPS: LazyLock<Option<Clips>> = LazyLock::new(|| match Itunes::new() {
    Ok(itunes) => Some(Clips::new(Arc::new(itunes))),
    Err(e) => {
        error!("Songs outside the library have no previews: {e}");
        None
    }
});

type Rows = Arc<Vec<ClipRow>>;
/// The rows of an answer, or when to ask again.
type Asked = Result<Rows, Duration>;
type Question = (ClipRegion, ClipLookup);

/// How often Apple may be asked, by everybody on this server together.
#[derive(Default)]
struct Budget {
    sent: VecDeque<Instant>,
    /// Refusals in a row.
    refused: u32,
    closed_until: Option<Instant>,
}

impl Budget {
    /// Counts a request that goes out now, or tells how long it has to wait.
    fn take(&mut self, now: Instant) -> Result<(), Duration> {
        if let Some(until) = self.closed_until.filter(|until| *until > now) {
            return Err(until - now);
        }
        while self.sent.front().is_some_and(|sent| now - *sent >= WINDOW) {
            self.sent.pop_front();
        }
        match self.sent.front() {
            Some(oldest) if self.sent.len() >= REQUESTS => Err(*oldest + WINDOW - now),
            _ => {
                self.sent.push_back(now);
                Ok(())
            }
        }
    }

    /// 1, 2, 4 and up to 30 minutes. Refusals of requests that were under way together are one.
    fn refuse(&mut self, now: Instant) -> Duration {
        if let Some(until) = self.closed_until.filter(|until| *until > now) {
            return until - now;
        }
        let pause = Duration::from_secs(60 << self.refused.min(5)).min(MAX_REFUSED);
        self.refused += 1;
        self.closed_until = Some(now + pause);
        pause
    }

    fn accept(&mut self, now: Instant) {
        if self.closed_until.is_none_or(|until| until <= now) {
            self.refused = 0;
        }
    }
}

#[derive(Default)]
struct State {
    /// Changes when everything is forgotten.
    epoch: u64,
    budget: Budget,
    /// Oldest first.
    kept: VecDeque<(Question, Instant, Rows)>,
    running: HashMap<Question, Shared<BoxFuture<'static, Asked>>>,
}

impl State {
    fn keep(&mut self, question: Question, rows: Rows) {
        self.kept.push_back((question, Instant::now(), rows));
        // One without rows takes room too.
        let room = |rows: &Rows| rows.len().max(1);
        let mut total: usize = self.kept.iter().map(|(_, _, rows)| room(rows)).sum();
        while total > MAX_ROWS {
            total -= self
                .kept
                .pop_front()
                .map_or(total, |(_, _, rows)| room(&rows));
        }
    }
}

struct Clips {
    source: Arc<dyn ClipSource>,
    state: Arc<Mutex<State>>,
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Clips {
    fn new(source: Arc<dyn ClipSource>) -> Self {
        Self {
            source,
            state: Arc::default(),
        }
    }

    fn epoch(&self) -> u64 {
        lock(&self.state).epoch
    }

    fn forget(&self) {
        let mut state = lock(&self.state);
        state.epoch += 1;
        state.kept.clear();
        state.running.clear();
    }

    /// `epoch` is that of the settings and the catalog. When they changed in between nothing is
    /// told.
    async fn find(
        &self,
        catalog: &dyn CatalogReader,
        region: ClipRegion,
        ask: &ClipAsk,
        epoch: u64,
    ) -> ClipAnswer {
        let mut tracks: Vec<TrackOccurrence> = Vec::new();
        let mut asked: Vec<&String> = Vec::new();
        let mut seen = HashSet::new();
        for text in ask
            .keys
            .iter()
            .take(MAX_CLIP_KEYS)
            .filter(|key| seen.insert(*key))
        {
            let Ok(key) = text.parse::<CatalogKey>() else {
                continue;
            };
            match catalog.find_by_key(&key).await {
                Ok(found) => {
                    if let Some(track) = shown(found, &key) {
                        tracks.push(track);
                        asked.push(text);
                    }
                }
                Err(e) => debug!("No preview for a song that could not be read: {e}"),
            }
        }

        let mut states = vec![ClipState::None; tracks.len()];
        for lookup in lookups(&tracks, ask.words.as_deref()) {
            match self.rows((region, lookup.clone()), epoch).await {
                Ok(rows) if rows.iter().all(|row| row.is_video) => {}
                Ok(rows) => {
                    let state = |track| state_of(track, &rows, region, &lookup);
                    states = tracks.iter().map(state).collect();
                    break;
                }
                Err(wait) => {
                    let retry_secs = wait.as_secs_f64().ceil().max(1.0) as u32;
                    states.fill(ClipState::Later { retry_secs });
                    break;
                }
            }
        }
        if self.epoch() != epoch {
            return ClipAnswer::default();
        }
        let clips = asked.into_iter().zip(states).map(|(key, state)| ClipOf {
            key: key.clone(),
            state,
        });
        ClipAnswer {
            clips: clips.collect(),
        }
    }

    /// What is sold for `question`: known already, on its way, or asked now.
    async fn rows(&self, question: Question, epoch: u64) -> Asked {
        let running = {
            let mut state = lock(&self.state);
            if state.epoch != epoch {
                return Err(OUTAGE);
            }
            state.kept.retain(|(_, at, _)| at.elapsed() < KEPT);
            if let Some((_, _, rows)) = state.kept.iter().find(|(kept, _, _)| *kept == question) {
                return Ok(rows.clone());
            }
            match state.running.get(&question) {
                Some(running) => running.clone(),
                None => {
                    let request = request(
                        self.source.clone(),
                        self.state.clone(),
                        question.clone(),
                        epoch,
                    );
                    // Goes on when the one who asked hangs up.
                    let request = tokio::spawn(request);
                    let running = async move { request.await.unwrap_or(Err(OUTAGE)) };
                    let running = running.boxed().shared();
                    state.running.insert(question, running.clone());
                    running
                }
            }
        };
        running.await
    }
}

async fn request(
    source: Arc<dyn ClipSource>,
    state: Arc<Mutex<State>>,
    question: Question,
    epoch: u64,
) -> Asked {
    let answer = match turn(&state, epoch).await {
        Ok(()) => {
            let found = source.find(&question.1, question.0).await;
            settle(&mut lock(&state).budget, found)
        }
        Err(wait) => Err(wait),
    };
    let mut state = lock(&state);
    if state.epoch == epoch {
        state.running.remove(&question);
        if let Ok(rows) = &answer {
            state.keep(question, rows.clone());
        }
    }
    answer
}

fn settle(budget: &mut Budget, found: Result<Vec<ClipRow>, ClipError>) -> Asked {
    match found {
        Ok(rows) => {
            budget.accept(Instant::now());
            Ok(Arc::new(rows))
        }
        Err(ClipError::Refused) => {
            let pause = budget.refuse(Instant::now());
            let minutes = pause.as_secs().div_ceil(60);
            info!("Apple asked to wait, so there are no new previews for {minutes} minutes");
            Err(pause)
        }
        Err(ClipError::Unavailable) => Err(OUTAGE),
    }
}

/// Waits for a turn when one comes soon.
async fn turn(state: &Mutex<State>, epoch: u64) -> Result<(), Duration> {
    let start = Instant::now();
    loop {
        let wait = {
            let mut state = lock(state);
            if state.epoch != epoch {
                return Err(OUTAGE);
            }
            match state.budget.take(Instant::now()) {
                Ok(()) => return Ok(()),
                Err(wait) => wait,
            }
        };
        if start.elapsed() + wait > TURN {
            return Err(wait);
        }
        tokio::time::sleep(wait).await;
    }
}

/// The place that the row shows. None when the song is on that release twice.
fn shown(found: TrackFound, key: &CatalogKey) -> Option<TrackOccurrence> {
    match found {
        TrackFound::One(track) => Some(*track),
        TrackFound::Several(tracks) => {
            let is_shown = |track: &TrackOccurrence| track.release_mbid == key.release();
            let mut there = tracks.into_iter().filter(is_shown);
            let track = there.next()?;
            there.next().is_none().then_some(track)
        }
        TrackFound::Gone => None,
    }
}

fn state_of(
    track: &TrackOccurrence,
    rows: &[ClipRow],
    region: ClipRegion,
    lookup: &ClipLookup,
) -> ClipState {
    let found = clip_of(track, rows, region, lookup).ok();
    let ready = found.and_then(|found| {
        Some(ClipState::Ready {
            address: found.row.address.clone()?,
            seconds: CLIP_SECS,
            other_edition: found.other_edition.map(str::to_string),
        })
    });
    ready.unwrap_or(ClipState::None)
}

/// The clips of the songs that somebody sees. Asks nobody while clips are off.
pub async fn clips(ask: &ClipAsk) -> Result<ClipAnswer, Failure> {
    let Some(clips) = CLIPS.as_ref() else {
        return Ok(ClipAnswer::default());
    };
    let epoch = clips.epoch();
    let settings = settings().await?;
    let device = ask.region.as_deref().and_then(ClipRegion::parse);
    let (true, Some(region), Some(open)) = (
        settings.enabled,
        settings.region.or(device),
        services::local_catalog(),
    ) else {
        return Ok(ClipAnswer::default());
    };
    Ok(clips.find(&open.catalog, region, ask, epoch).await)
}

/// Whether songs outside the library can have a clip at all.
pub async fn are_on() -> bool {
    let settings = settings().await;
    let is_enabled = settings.is_ok_and(|settings| settings.enabled);
    is_enabled && services::local_catalog().is_some() && CLIPS.is_some()
}

pub async fn settings() -> Result<ClipSettings, Failure> {
    settings_in(&crate::db::DB).await
}

async fn settings_in(db: &SqlitePool) -> Result<ClipSettings, Failure> {
    let failed = |e| database_failure(Stage::Metadata, e);
    let enabled = AppConfig::get_in(db, keys::CLIPS_ENABLED)
        .await
        .map_err(failed)?;
    let region = AppConfig::get_in(db, keys::CLIPS_REGION)
        .await
        .map_err(failed)?;
    Ok(ClipSettings {
        enabled: enabled.as_deref() != Some("false"),
        region: region.as_deref().and_then(ClipRegion::parse),
    })
}

pub async fn change_settings(settings: ClipSettings) -> Result<ClipSettings, Failure> {
    let changed = change_settings_in(&crate::db::DB, settings).await;
    forget();
    changed
}

async fn change_settings_in(
    db: &SqlitePool,
    settings: ClipSettings,
) -> Result<ClipSettings, Failure> {
    let failed = |e: String| database_failure(Stage::Input, e);
    let mut change = db.begin().await.map_err(|e| failed(e.to_string()))?;
    let region = settings.region.map_or("", ClipRegion::code);
    for (key, value) in [
        (keys::CLIPS_ENABLED, settings.enabled.to_string().as_str()),
        (keys::CLIPS_REGION, region),
    ] {
        AppConfig::set_in(&mut *change, key, value)
            .await
            .map_err(failed)?;
    }
    change.commit().await.map_err(|e| failed(e.to_string()))?;
    Ok(settings)
}

/// What was found no longer fits the settings or the catalog.
pub fn forget() {
    if let Some(clips) = CLIPS.as_ref() {
        clips.forget();
    }
}

#[cfg(test)]
mod tests;
