//! The optional music catalog on the server's own disk: installing it, keeping it up to date,
//! going back and removing it. Nothing is asked of the network before an administrator asks.
//!
//! A new version is built next to the active one and takes its place in one step. Whoever holds a
//! `Snapshot` keeps its file on the disk until they let go.

mod download;
mod install;
mod store;
#[cfg(test)]
mod tests;
mod trouble;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::time::Duration;

use futures::future::BoxFuture;
use rand::Rng;
use shared::catalog_admin::{
    CatalogControl, CatalogOffer, CatalogRun, CatalogSnapshot, CatalogStatus, CatalogStep,
    CATALOG_RESERVE_BYTES,
};
use shared::failure::Failure;
use soulbeet::local_catalog::manifest::{Generation, Manifest, VerifyingKey, TRUSTED_KEYS};
use sqlx::SqlitePool;
use tokio::sync::{oneshot, watch, OwnedMutexGuard};
use tracing::warn;

use self::download::{Halts, Signed, Source};
use self::store::Store;
use self::trouble::{Halt, Trouble};
use crate::mcp::status::{free_space, FreeSpaceReads};
use crate::models::app_config::{keys, AppConfig};

const DAY: Duration = Duration::from_secs(24 * 3600);
/// Long enough to find out that a new version is worse.
const KEEP_PREVIOUS: Duration = Duration::from_secs(7 * 24 * 3600);
/// Spreads the servers over time, so that they do not all ask at once.
const JITTER: Duration = Duration::from_secs(2 * 3600);
/// How long the start of the server waits for a slow disk before it goes on without the catalog.
const START_WAIT: Duration = Duration::from_secs(5);
const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);
const FREE_SPACE_WAIT: Duration = Duration::from_secs(10);

/// An installed catalog. Its file stays where it is for as long as this is held.
pub struct Snapshot {
    generation: Generation,
    about: CatalogSnapshot,
    folder: PathBuf,
    /// Deleted when nobody holds it any more.
    retired: AtomicBool,
}

impl Snapshot {
    pub fn path(&self) -> PathBuf {
        self.folder.join(store::CATALOG_FILE)
    }

    pub fn generation(&self) -> Generation {
        self.generation
    }
}

impl Drop for Snapshot {
    fn drop(&mut self) {
        if *self.retired.get_mut() {
            if let Err(e) = store::remove_folder(&self.folder) {
                warn!("Could not remove an old music catalog: {e}");
            }
        }
    }
}

type Probe = dyn Fn(PathBuf) -> BoxFuture<'static, Result<(), String>> + Send + Sync;
type OnActivation = dyn Fn(Option<Arc<Snapshot>>) -> BoxFuture<'static, ()> + Send + Sync;

/// What looks things up in the catalog.
pub struct Reader {
    /// A few sample lookups in a file that is not active yet. An error keeps it from being used.
    pub probe: Box<Probe>,
    /// Hears of the active catalog each time it changes, and of None when it is removed.
    pub activated: Box<OnActivation>,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            probe: Box::new(|_| Box::pin(async { Ok(()) })),
            activated: Box::new(|_| Box::pin(async {})),
        }
    }
}

static READER: Mutex<Option<Reader>> = Mutex::new(None);
static CATALOG: OnceLock<Arc<Catalog>> = OnceLock::new();

/// Sets what reads the catalog. Has an effect only before `start`.
pub fn read_with(reader: Reader) {
    *lock(&READER) = Some(reader);
}

/// The catalog to look things up in. A request asks once and stays on what it got.
pub fn active() -> Option<Arc<Snapshot>> {
    CATALOG.get()?.active()
}

/// Opens the installed catalog and starts the updates. Never waits for the network.
pub async fn start() {
    let catalog = catalog().clone();
    let (opened, is_open) = oneshot::channel();
    tokio::spawn(async move {
        catalog.open_installed().await;
        let _ = opened.send(());
        catalog.finish_interrupted().await;
        catalog.update_daily().await;
    });
    let _ = tokio::time::timeout(START_WAIT, is_open).await;
}

/// Stops a running installation. It goes on after the next start.
pub async fn shutdown() {
    if let Some(catalog) = CATALOG.get() {
        catalog.close().await;
    }
}

pub(crate) async fn status() -> Result<CatalogStatus, Failure> {
    catalog().status().await
}

pub(crate) async fn control(action: CatalogControl) -> Result<CatalogStatus, Failure> {
    catalog().control(action).await
}

fn catalog() -> &'static Arc<Catalog> {
    CATALOG.get_or_init(|| {
        let config = crate::config::CONFIG.catalog();
        let source = config.source.clone().map(|source| {
            let ours = TRUSTED_KEYS
                .iter()
                .map(|key| VerifyingKey::from_bytes(key).expect("a trusted key is a valid key"));
            Source::new(
                source.manifest_url,
                ours.chain(source.public_key).collect(),
                Duration::from_secs(60),
                [5, 30, 120, 300].map(Duration::from_secs).to_vec(),
            )
        });
        Catalog::new(
            crate::db::DB.clone(),
            Store::new(config.dir.clone()),
            source,
            lock(&READER).take().unwrap_or_default(),
            FreeSpaceReads::new(free_space, FREE_SPACE_WAIT),
        )
    })
}

#[derive(Default)]
struct Installed {
    active: Option<Arc<Snapshot>>,
    previous: Option<Arc<Snapshot>>,
}

struct Catalog {
    db: SqlitePool,
    store: Store,
    /// Or what is wrong with the settings.
    source: Result<Source, String>,
    reader: Reader,
    space: Arc<FreeSpaceReads>,
    /// Held by whoever changes anything.
    slot: Arc<tokio::sync::Mutex<()>>,
    run: Mutex<Option<CatalogRun>>,
    halt: watch::Sender<Option<Halt>>,
    installed: RwLock<Installed>,
    /// Every snapshot somebody can still hold.
    opened: Mutex<Vec<Weak<Snapshot>>>,
    /// Newer than what is installed.
    offered: Mutex<Option<Signed>>,
    failure: Mutex<Option<Failure>>,
    /// Unix seconds of the last look since the server started. What it found is not saved either.
    looked_at: Mutex<Option<i64>>,
}

/// The right to change the catalog. Ends the run it was for.
struct Claim {
    catalog: Arc<Catalog>,
    _slot: OwnedMutexGuard<()>,
}

impl Drop for Claim {
    fn drop(&mut self) {
        *lock(&self.catalog.run) = None;
    }
}

impl Catalog {
    fn new(
        db: SqlitePool,
        store: Store,
        source: Result<Source, String>,
        reader: Reader,
        space: Arc<FreeSpaceReads>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            store,
            source,
            reader,
            space,
            slot: Arc::default(),
            run: Mutex::default(),
            halt: watch::Sender::new(None),
            installed: RwLock::default(),
            opened: Mutex::default(),
            offered: Mutex::default(),
            failure: Mutex::default(),
            looked_at: Mutex::default(),
        })
    }

    fn claim(self: &Arc<Self>) -> Result<Claim, Trouble> {
        let slot = (self.slot.clone().try_lock_owned()).map_err(|_| Trouble::Busy)?;
        // A stop meant for the run before.
        self.halt.send_if_modified(|halt| {
            let stale = *halt == Some(Halt::Cancel);
            if stale {
                *halt = None;
            }
            stale
        });
        self.halts().check()?;
        Ok(Claim {
            catalog: self.clone(),
            _slot: slot,
        })
    }

    fn halts(&self) -> Halts {
        Halts(self.halt.subscribe())
    }

    fn active(&self) -> Option<Arc<Snapshot>> {
        self.read_installed().active.clone()
    }

    fn previous(&self) -> Option<Arc<Snapshot>> {
        self.read_installed().previous.clone()
    }

    fn read_installed(&self) -> std::sync::RwLockReadGuard<'_, Installed> {
        self.installed
            .read()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn set_installed(&self, active: Option<Arc<Snapshot>>, previous: Option<Arc<Snapshot>>) {
        let mut installed = (self.installed.write()).unwrap_or_else(PoisonError::into_inner);
        *installed = Installed { active, previous };
    }

    async fn status(&self) -> Result<CatalogStatus, Failure> {
        let run = lock(&self.run).clone();
        let offer = match &run {
            Some(_) => None,
            None => self.offer().await,
        };
        let looked_at = *lock(&self.looked_at);
        let is_recent = |at: &i64| age(*at) < 2 * DAY;
        let updates_itself = self.updates_itself().await?;
        let about = |snapshot: Option<Arc<Snapshot>>| snapshot.map(|s| s.about.clone());
        Ok(CatalogStatus {
            active: about(self.active()),
            previous: about(self.previous()),
            offer,
            run,
            last_failure: lock(&self.failure).clone(),
            checked_at: looked_at.filter(is_recent),
            updates_itself,
        })
    }

    async fn offer(&self) -> Option<CatalogOffer> {
        let signed = lock(&self.offered).clone()?;
        match self.cost(&signed).await {
            Ok((needed_bytes, free_bytes)) => Some(CatalogOffer {
                snapshot: about(&signed.manifest),
                transfer_bytes: signed.manifest.transfer_bytes(),
                needed_bytes,
                free_bytes,
            }),
            Err(trouble) => {
                warn!("Could not measure the space for the music catalog: {trouble:?}");
                None
            }
        }
    }

    /// Needed and free bytes for `signed`.
    async fn cost(&self, signed: &Signed) -> Result<(u64, u64), Trouble> {
        let (store, signed) = (self.store.clone(), signed.clone());
        let active = self.active().map(|active| active.generation);
        let (to_add, volume) =
            blocking(move || Ok((store.bytes_to_add(&signed, active), store.volume()))).await?;
        let free =
            (self.space.read(volume).await).map_err(|e| Trouble::Disk(std::io::Error::other(e)))?;
        let needed = to_add.saturating_add_unsigned(CATALOG_RESERVE_BYTES);
        Ok((needed.max(0) as u64, free))
    }

    async fn control(self: &Arc<Self>, action: CatalogControl) -> Result<CatalogStatus, Failure> {
        let catalog = self.clone();
        // On its own task, so that it is finished when the browser is closed meanwhile.
        let done = tokio::spawn(async move { catalog.act(action).await }).await;
        let done = done.unwrap_or_else(|e| Err(Trouble::Disk(std::io::Error::other(e))));
        done.map_err(|trouble| {
            warn!("The music catalog could not do {action:?}: {trouble:?}");
            trouble.failure()
        })?;
        self.status().await
    }

    async fn act(self: &Arc<Self>, action: CatalogControl) -> Result<(), Trouble> {
        match action {
            CatalogControl::Check => {
                let _claim = self.claim()?;
                self.look().await?;
                self.hide_download_failure();
            }
            CatalogControl::Install => {
                let claim = self.claim()?;
                let found = self.look().await?;
                self.hide_download_failure();
                if let Some(signed) = found {
                    let (needed, free) = self.cost(&signed).await?;
                    if needed > free {
                        return Err(Trouble::NoRoom);
                    }
                    self.show_run(&signed.manifest);
                    tokio::spawn(claim.install(signed));
                }
            }
            CatalogControl::Cancel => {
                if !self.stop_run() {
                    let _claim = self.claim()?;
                    self.forget_download_failure().await?;
                    self.discard_staged().await?;
                }
            }
            CatalogControl::GoBack => {
                let _claim = self.claim()?;
                self.go_back().await?;
            }
            CatalogControl::Remove => {
                let _claim = self.claim()?;
                self.remove().await?;
            }
            CatalogControl::UpdateItself(on) => {
                AppConfig::set_in(&self.db, keys::CATALOG_UPDATES_ITSELF, &on.to_string())
                    .await
                    .map_err(Trouble::Database)?;
            }
        }
        Ok(())
    }

    /// Asks for the published catalog, and offers it when it is newer than what is here.
    async fn look(&self) -> Result<Option<Signed>, Trouble> {
        // Its disk can be there by now.
        self.open_named().await;
        let source = self.source()?;
        let signed = self.halts().guard(source.manifest()).await?;
        // One that was gone back from is still here, and is not news.
        let here = (self.active().into_iter().chain(self.previous())).map(|s| s.generation);
        let newer = (here
            .max()
            .is_none_or(|here| signed.manifest.generation > here))
        .then_some(signed);
        *lock(&self.offered) = newer.clone();
        let now = chrono::Utc::now().timestamp();
        *lock(&self.looked_at) = Some(now);
        AppConfig::set_in(&self.db, keys::CATALOG_CHECKED_AT, &now.to_string())
            .await
            .map_err(Trouble::Database)?;
        if newer.is_none() {
            self.forget_download_failure().await?;
            self.discard_staged().await?;
        }
        Ok(newer)
    }

    fn source(&self) -> Result<&Source, Trouble> {
        (self.source.as_ref()).map_err(|problem| Trouble::Settings(problem.clone()))
    }

    /// Whether there was a run that can still be stopped.
    fn stop_run(&self) -> bool {
        let mut run = lock(&self.run);
        let Some(run) = run.as_mut() else {
            return false;
        };
        if run.step != CatalogStep::Activating {
            run.is_stopping = true;
            self.halt.send_if_modified(|halt| {
                let first = halt.is_none();
                if first {
                    *halt = Some(Halt::Cancel);
                }
                first
            });
        }
        true
    }

    fn show_run(&self, manifest: &Manifest) {
        *lock(&self.run) = Some(CatalogRun {
            step: CatalogStep::Downloading,
            generation: manifest.generation.to_string(),
            done_bytes: 0,
            total_bytes: manifest.transfer_bytes(),
            is_stopping: false,
        });
    }

    fn show_progress(&self, step: CatalogStep, done_bytes: u64, total_bytes: u64) {
        if let Some(run) = lock(&self.run).as_mut() {
            (run.step, run.done_bytes, run.total_bytes) = (step, done_bytes, total_bytes);
        }
    }

    async fn updates_itself(&self) -> Result<bool, Failure> {
        let saved = self.setting(keys::CATALOG_UPDATES_ITSELF).await?;
        Ok(saved.as_deref() != Some("false"))
    }

    async fn setting(&self, key: &str) -> Result<Option<String>, Failure> {
        (AppConfig::get_in(&self.db, key).await).map_err(|e| Trouble::Database(e).failure())
    }

    async fn update_daily(self: &Arc<Self>) {
        let checked_at = self.setting(keys::CATALOG_CHECKED_AT).await;
        let checked_at = checked_at.ok().flatten().and_then(|at| at.parse().ok());
        let mut wait = until_next_check(checked_at, chrono::Utc::now().timestamp());
        let mut halts = self.halt.subscribe();
        loop {
            tokio::select! {
                _ = halts.wait_for(|halt| *halt == Some(Halt::Closing)) => return,
                _ = tokio::time::sleep(wait + jitter()) => {}
            }
            self.retire_after_a_week().await;
            self.update().await;
            wait = DAY;
        }
    }

    /// One automatic check, and the installation of what it finds.
    async fn update(self: &Arc<Self>) {
        let on = self.updates_itself().await.unwrap_or(false);
        if !on || !self.is_wanted().await {
            return;
        }
        let Ok(claim) = self.claim() else {
            return;
        };
        let refused = self.setting(keys::CATALOG_REFUSED).await.ok().flatten();
        match self.look().await {
            // Its failure stays in view.
            Ok(Some(signed)) if refused == Some(signed.manifest.generation.to_string()) => {}
            Ok(Some(signed)) => {
                self.show_run(&signed.manifest);
                claim.install(signed).await;
            }
            Ok(None) | Err(Trouble::Halted(_)) => {}
            Err(trouble) => self.record_failure(&trouble).await,
        }
    }

    /// Whether an administrator installed a catalog, or started to and the download was cut. Also
    /// when the installed copy no longer opens: an update is what repairs it. A disk that is not
    /// mounted has neither.
    async fn is_wanted(&self) -> bool {
        if self.active().is_some() {
            return true;
        }
        let saved = self.setting(keys::CATALOG_ACTIVE).await.ok().flatten();
        let saved = saved.and_then(|generation| generation.parse().ok());
        let store = self.store.clone();
        let is_there = move || {
            let is_installed = saved.is_some_and(|saved| store.snapshot(saved).exists());
            Ok(is_installed || store.staged().is_some())
        };
        blocking(is_there).await.unwrap_or(false)
    }

    async fn close(&self) {
        self.halt.send_replace(Some(Halt::Closing));
        let _ = tokio::time::timeout(SHUTDOWN_WAIT, self.slot.lock()).await;
    }
}

fn about(manifest: &Manifest) -> CatalogSnapshot {
    CatalogSnapshot {
        generation: manifest.generation.to_string(),
        source_date: manifest.source_date.to_string(),
        installed_bytes: manifest.file_bytes,
    }
}

/// Unix seconds in, without the jitter. A last check in the future was made with a wrong clock.
fn until_next_check(checked_at: Option<i64>, now: i64) -> Duration {
    let since = checked_at.and_then(|at| u64::try_from(now - at).ok());
    since.map_or(Duration::ZERO, |since| {
        DAY.saturating_sub(Duration::from_secs(since))
    })
}

/// How long ago `at` was, in unix seconds.
fn age(at: i64) -> Duration {
    let age = chrono::Utc::now().timestamp() - at;
    Duration::from_secs(age.max(0) as u64)
}

fn jitter() -> Duration {
    rand::rng().random_range(Duration::ZERO..JITTER)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs disk work off the async threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Trouble> + Send + 'static,
) -> Result<T, Trouble> {
    (tokio::task::spawn_blocking(work).await)
        .unwrap_or_else(|e| Err(Trouble::Disk(std::io::Error::other(e))))
}
