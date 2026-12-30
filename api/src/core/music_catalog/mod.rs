//! The optional music catalog on the server's own disk: installing it, keeping it up to date,
//! going back and removing it. Nothing is asked of the network before an administrator asks.
//!
//! A new version is built next to the active one and takes its place in one step. On a disk
//! without room for two, the administrator can allow that the active one goes first. Whoever
//! holds a `Snapshot` keeps its files on the disk until they let go.
//!
//! A catalog can have additions, a small file with newer albums that replaces the one before every
//! month. It is of use only with its own full catalog, which never depends on it.

mod download;
mod install;
mod published;
mod schedule;
mod store;
#[cfg(test)]
mod tests;
mod trouble;

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock, Weak};
use std::time::Duration;

use futures::future::BoxFuture;
use shared::catalog_admin::{
    CatalogControl, CatalogOffer, CatalogRun, CatalogSnapshot, CatalogStatus, CatalogStep,
    CATALOG_RESERVE_BYTES,
};
use shared::failure::Failure;
use soulbeet::local_catalog::manifest::{Generation, VerifyingKey, TRUSTED_KEYS};
use sqlx::SqlitePool;
use tokio::sync::{oneshot, watch, Notify, OwnedMutexGuard};
use tracing::warn;

use self::download::{Halts, Signed, Source, Wanted};
use self::published::Published;
use self::schedule::{Retries, DAY};
use self::store::{Entry, Id, Kind, Store};
use self::trouble::{Halt, Trouble};
use crate::mcp::status::{free_space, FreeSpaceReads};
use crate::models::app_config::{keys, AppConfig};

/// Long enough to find out that a new version is worse.
const KEEP_PREVIOUS: Duration = Duration::from_secs(7 * 24 * 3600);
/// How long the start of the server waits for a slow disk before it goes on without the catalog.
const START_WAIT: Duration = Duration::from_secs(5);
const SHUTDOWN_WAIT: Duration = Duration::from_secs(3);
const FREE_SPACE_WAIT: Duration = Duration::from_secs(10);

/// An installed catalog. Its files stay where they are for as long as this is held.
pub struct Snapshot {
    full: Arc<CatalogFile>,
    additions: Option<Arc<CatalogFile>>,
}

/// Where a catalog is on the disk.
#[derive(Debug, Clone)]
pub struct Files {
    pub full: PathBuf,
    pub additions: Option<PathBuf>,
}

struct CatalogFile {
    id: Id,
    entry: Entry,
    folder: PathBuf,
    /// Deleted when nobody holds it any more.
    retired: AtomicBool,
}

impl Snapshot {
    pub fn files(&self) -> Files {
        Files {
            full: self.full.path(),
            additions: self.additions.as_ref().map(|additions| additions.path()),
        }
    }

    /// Of the full catalog, which is what is updated and gone back from.
    fn generation(&self) -> Generation {
        self.full.id.generation
    }

    fn held(&self) -> impl Iterator<Item = &Arc<CatalogFile>> {
        [&self.full].into_iter().chain(&self.additions)
    }

    fn ids(&self) -> Vec<Id> {
        self.held().map(|file| file.id).collect()
    }

    fn without_additions(&self) -> Arc<Self> {
        Arc::new(Self {
            full: self.full.clone(),
            additions: None,
        })
    }

    fn about(&self) -> CatalogSnapshot {
        let newest = self.additions.as_ref().unwrap_or(&self.full);
        CatalogSnapshot {
            generation: self.generation().to_string(),
            source_date: newest.entry.source_date.to_string(),
            installed_bytes: self.held().map(|file| file.entry.file_bytes).sum(),
        }
    }
}

impl CatalogFile {
    fn path(&self) -> PathBuf {
        self.folder.join(self.id.kind.file())
    }
}

impl Drop for CatalogFile {
    fn drop(&mut self) {
        if *self.retired.get_mut() {
            if let Err(e) = store::remove_folder(&self.folder) {
                warn!("Could not remove an old music catalog: {e}");
            }
        }
    }
}

type Probe = dyn Fn(Files) -> BoxFuture<'static, Result<(), String>> + Send + Sync;
type OnActivation = dyn Fn(Option<Arc<Snapshot>>) -> BoxFuture<'static, ()> + Send + Sync;

/// What looks things up in the catalog.
pub struct Reader {
    /// A few sample lookups in files that are not active yet. An error keeps them from being used.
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
    /// Every file somebody can still hold.
    opened: Mutex<Vec<Weak<CatalogFile>>>,
    published: Mutex<Published>,
    /// Lists something newer than what is installed.
    offered: Mutex<Option<Signed>>,
    failure: Mutex<Option<Failure>>,
    retries: Mutex<Retries>,
    /// Wakes the updates when what they wait for may have changed.
    replanned: Notify,
    /// Unix seconds of the last look.
    looked_at: Mutex<Option<i64>>,
}

/// What an installation needs on the disk that holds the catalogs.
struct Cost {
    needed: u64,
    free: u64,
    /// The active catalog has to go first.
    replaces_first: bool,
}

impl Cost {
    fn fits(&self) -> bool {
        self.needed <= self.free
    }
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
            published: Mutex::default(),
            offered: Mutex::default(),
            failure: Mutex::default(),
            retries: Mutex::default(),
            replanned: Notify::new(),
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

    /// Returns what was installed. A file is deleted when it is let go of after `retire_unused`.
    fn set_installed(
        &self,
        active: Option<Arc<Snapshot>>,
        previous: Option<Arc<Snapshot>>,
    ) -> Installed {
        let mut installed = (self.installed.write()).unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut *installed, Installed { active, previous })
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
        let may_replace_first = self.may_replace_first().await?;
        let fits = offer
            .as_ref()
            .is_some_and(|offer| offer.shortfall().is_none());
        let starts_at = if fits { self.starts_at().await } else { None };
        let withdrawn = self.setting(keys::CATALOG_WITHDRAWN).await?;
        let about = |snapshot: Option<Arc<Snapshot>>| snapshot.map(|s| s.about());
        Ok(CatalogStatus {
            active: about(self.active()),
            previous: about(self.previous()),
            offer,
            run,
            last_failure: lock(&self.failure).clone(),
            checked_at: looked_at.filter(is_recent),
            updates_itself,
            starts_at,
            may_replace_first,
            withdrawn: withdrawn.and_then(|saved| serde_json::from_str(&saved).ok()),
        })
    }

    async fn offer(&self) -> Option<CatalogOffer> {
        let signed = lock(&self.offered).clone()?;
        let (news, cost) = match self.next(self.news(&signed)).await {
            Ok(next) => next,
            Err(trouble) => {
                warn!("Could not measure the space for the music catalog: {trouble:?}");
                return None;
            }
        };
        let manifest = &signed.manifest;
        let additions = manifest.additions.as_ref();
        let new_additions = additions.filter(|_| news.iter().any(|w| w.kind == Kind::Additions));
        Some(CatalogOffer {
            snapshot: CatalogSnapshot {
                generation: manifest.generation.to_string(),
                source_date: new_additions
                    .map_or(manifest.source_date, |additions| additions.source_date)
                    .to_string(),
                installed_bytes: manifest.file_bytes
                    + new_additions.map_or(0, |additions| additions.file_bytes),
            },
            transfer_bytes: news.iter().map(|w| w.listed.transfer_bytes()).sum(),
            needed_bytes: cost.needed,
            free_bytes: cost.free,
            replaces_first: cost.replaces_first,
            quarterly_bytes: Some(manifest.full().transfer_bytes()),
            monthly_bytes: additions.map(|additions| additions.listed().transfer_bytes()),
        })
    }

    /// What of `news` comes next, and its cost. The additions wait when there is room for the full
    /// catalog alone, or when only they would cost the active one.
    async fn next(&self, mut news: Vec<Wanted>) -> Result<(Vec<Wanted>, Cost), Trouble> {
        let all = self.cost(&news).await?;
        if news.len() < 2 || all.fits() && !all.replaces_first {
            return Ok((news, all));
        }
        let first = self.cost(&news[..1]).await?;
        if first.fits() && !(all.fits() && first.replaces_first) {
            news.truncate(1);
            return Ok((news, first));
        }
        Ok((news, all))
    }

    /// Of all of `wanted`, with the active catalog kept when there is room for that.
    async fn cost(&self, wanted: &[Wanted]) -> Result<Cost, Trouble> {
        let replaces = wanted.iter().any(|wanted| wanted.kind == Kind::Full);
        let active = self.active().map_or(Vec::new(), |active| active.ids());
        let has_active = !active.is_empty();
        let stays = if replaces { active } else { self.in_use() };
        let (store, of) = (self.store.clone(), wanted.to_vec());
        let (beside, instead, volume) = blocking(move || {
            let beside = store.bytes_to_add(&of, &stays);
            Ok((beside, store.bytes_to_add(&of, &[]), store.volume()))
        })
        .await?;
        let free =
            (self.space.read(volume).await).map_err(|e| Trouble::Disk(std::io::Error::other(e)))?;
        let cost = |to_add: i64, replaces_first| Cost {
            needed: to_add.saturating_add_unsigned(CATALOG_RESERVE_BYTES).max(0) as u64,
            free,
            replaces_first,
        };
        let beside = cost(beside, false);
        let can_replace = replaces && has_active;
        if beside.fits() || !can_replace || !self.may_replace_first().await.unwrap_or(false) {
            return Ok(beside);
        }
        Ok(cost(instead, true))
    }

    /// The active catalog and the one to go back to.
    fn in_use(&self) -> Vec<Id> {
        let both = self.active().into_iter().chain(self.previous());
        both.flat_map(|snapshot| snapshot.ids()).collect()
    }

    async fn may_replace_first(&self) -> Result<bool, Failure> {
        let saved = self.setting(keys::CATALOG_REPLACES_FIRST).await?;
        Ok(saved.as_deref() == Some("true"))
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
        self.replanned.notify_one();
        self.status().await
    }

    async fn act(self: &Arc<Self>, action: CatalogControl) -> Result<(), Trouble> {
        match action {
            CatalogControl::Check => {
                let _claim = self.claim()?;
                let found = self.look().await?;
                self.hide_download_failure();
                if found.is_none() && self.active().is_none() {
                    return Err(Trouble::Withdrawn);
                }
            }
            CatalogControl::Install => {
                let claim = self.claim()?;
                let found = self.look().await?;
                self.hide_download_failure();
                match found {
                    Some(news) => {
                        let (news, cost) = self.next(news).await?;
                        if !cost.fits() {
                            return Err(Trouble::NoRoom);
                        }
                        self.save(keys::CATALOG_WANTED, "true").await?;
                        self.plan_now(&news[0]).await?;
                        self.show_run(&news[0]);
                        tokio::spawn(claim.install(news));
                    }
                    None if self.active().is_none() => return Err(Trouble::Withdrawn),
                    None => {}
                }
            }
            CatalogControl::Cancel => {
                if !self.stop_run() {
                    let _claim = self.claim()?;
                    self.forget_download_failure().await?;
                    self.discard_staged().await?;
                    self.give_in().await?;
                    if self.active().is_some() {
                        self.forget(keys::CATALOG_WITHDRAWN).await?;
                    }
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
                self.save(keys::CATALOG_UPDATES_ITSELF, &on.to_string())
                    .await?;
            }
            CatalogControl::ReplaceFirst(on) => {
                self.save(keys::CATALOG_REPLACES_FIRST, &on.to_string())
                    .await?;
            }
        }
        Ok(())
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

    fn show_run(&self, wanted: &Wanted) {
        *lock(&self.run) = Some(CatalogRun {
            step: CatalogStep::Downloading,
            generation: wanted.listed.generation.to_string(),
            done_bytes: 0,
            total_bytes: wanted.listed.transfer_bytes(),
            is_stopping: false,
        });
    }

    fn show_progress(&self, step: CatalogStep, done_bytes: u64, total_bytes: u64) {
        if let Some(run) = lock(&self.run).as_mut() {
            (run.step, run.done_bytes, run.total_bytes) = (step, done_bytes, total_bytes);
        }
    }

    async fn setting(&self, key: &str) -> Result<Option<String>, Failure> {
        (AppConfig::get_in(&self.db, key).await).map_err(|e| Trouble::Database(e).failure())
    }

    async fn save(&self, key: &str, value: &str) -> Result<(), Trouble> {
        (AppConfig::set_in(&self.db, key, value).await).map_err(Trouble::Database)
    }

    async fn forget(&self, key: &str) -> Result<(), Trouble> {
        (AppConfig::delete_in(&self.db, key).await).map_err(Trouble::Database)
    }

    /// Whether an administrator installed a catalog and did not remove it. Also when there is
    /// none left, as an update is what brings one back. A disk that is not mounted has to come
    /// back first.
    async fn is_wanted(&self) -> bool {
        if self.active().is_some() {
            return true;
        }
        let store = self.store.clone();
        let wanted = self.setting(keys::CATALOG_WANTED).await.ok().flatten();
        wanted.is_some()
            && blocking(move || Ok(store.is_there()))
                .await
                .unwrap_or(false)
    }

    async fn close(&self) {
        self.halt.send_replace(Some(Halt::Closing));
        let _ = tokio::time::timeout(SHUTDOWN_WAIT, self.slot.lock()).await;
    }
}

/// How long ago `at` was, in unix seconds.
fn age(at: i64) -> Duration {
    let age = chrono::Utc::now().timestamp() - at;
    Duration::from_secs(age.max(0) as u64)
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
