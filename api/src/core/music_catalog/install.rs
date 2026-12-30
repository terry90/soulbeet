//! The steps from a published catalog to the active one. A crash after any of them leaves what
//! was active, and `open_installed` and `finish_interrupted` pick up the rest.

use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};
use std::time::Duration;

use sha2::{Digest, Sha256};
use shared::catalog_admin::CatalogStep;
use shared::failure::{Failure, FailureCode};
use soulbeet::local_catalog::manifest::{Generation, Manifest};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection};
use tokio::time::Instant;
use tracing::{info, warn};

use super::download::{Halts, Signed};
use super::trouble::{Halt, Trouble};
use super::{about, age, blocking, lock, Catalog, Claim, Snapshot, KEEP_PREVIOUS};
use crate::models::app_config::{keys, AppConfig};

/// How long an installation waits for requests that still read an old catalog.
const DRAIN_WAIT: Duration = Duration::from_secs(60);
/// SQLite steps between two looks at whether to stop.
const CHECK_STEPS: i32 = 100_000;

impl Claim {
    /// Installs `signed` and records how it ended.
    pub(super) async fn install(self, signed: Signed) {
        let generation = signed.manifest.generation;
        match self.catalog.install(&signed).await {
            Ok(()) => info!("The music catalog {generation} is active"),
            Err(trouble) => self.catalog.give_up(generation, trouble).await,
        }
    }
}

impl Catalog {
    async fn install(&self, signed: &Signed) -> Result<(), Trouble> {
        let generation = signed.manifest.generation;
        self.make_room(signed).await?;
        let done = self.stage(signed).await?;
        self.download(signed, done).await?;
        self.check(&signed.manifest).await?;
        self.promote(generation).await?;
        self.switch_to(generation).await
    }

    async fn give_up(&self, generation: Generation, trouble: Trouble) {
        if matches!(trouble, Trouble::Halted(Halt::Closing)) {
            return;
        }
        let mut saved = AppConfig::delete_in(&self.db, keys::CATALOG_INSTALLING).await;
        if matches!(trouble, Trouble::Broken(_)) {
            let refused = generation.to_string();
            saved = saved.and(AppConfig::set_in(&self.db, keys::CATALOG_REFUSED, &refused).await);
        }
        if let Err(e) = saved {
            warn!("Could not record that the music catalog was not installed: {e}");
        }
        if !trouble.keeps_parts() {
            if let Err(e) = self.discard_staged().await {
                warn!("Could not remove a music catalog that was not used: {e:?}");
            }
        }
        self.sweep().await;
        if matches!(trouble, Trouble::Halted(Halt::Cancel)) {
            info!("The installation of the music catalog was stopped");
        } else {
            self.record_failure(&trouble).await;
        }
    }

    /// Retires every catalog but the active one, so that there are never three on the disk.
    pub(super) async fn make_room(&self, signed: &Signed) -> Result<(), Trouble> {
        // Nothing is given up for a catalog that does not fit anyway.
        self.has_room(signed).await?;

        let old = self.keep_only_active().await?;
        let deadline = Instant::now() + DRAIN_WAIT;
        while old.iter().any(|old| old.strong_count() > 0) {
            if Instant::now() > deadline {
                return Err(Trouble::StillRead);
            }
            self.halts().check()?;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let kept: Vec<_> = (self.active().iter().map(|active| active.generation)).collect();
        let store = self.store.clone();
        blocking(move || store.remove_others(&kept).map_err(Trouble::disk)).await?;
        self.has_room(signed).await
    }

    /// Retires every catalog but the active one, and returns those that somebody can still read.
    async fn keep_only_active(&self) -> Result<Vec<Weak<Snapshot>>, Trouble> {
        let active = self.active();
        let mut tx = self.db.begin().await.map_err(database)?;
        if let Some(active) = &active {
            let generation = active.generation.to_string();
            AppConfig::set_in(&mut *tx, keys::CATALOG_ACTIVE, &generation)
                .await
                .map_err(Trouble::Database)?;
        }
        AppConfig::delete_in(&mut *tx, keys::CATALOG_PREVIOUS)
            .await
            .map_err(Trouble::Database)?;
        tx.commit().await.map_err(database)?;

        self.set_installed(active.clone(), None);
        Ok(self.retire_all_but(active.as_ref()))
    }

    /// Gives the space of the catalog before the active one back once it is no longer needed.
    pub(super) async fn retire_after_a_week(self: &Arc<Self>) {
        let Ok(_claim) = self.claim() else {
            return;
        };
        let (Some(active), Some(previous)) = (self.active(), self.previous()) else {
            return;
        };
        let since = self.setting(keys::CATALOG_SWITCHED_AT).await.ok().flatten();
        let since = since.and_then(|at| at.parse().ok());
        if since.is_none_or(|at| age(at) < KEEP_PREVIOUS) {
            return;
        }
        let (was_left, generation) = (previous.generation > active.generation, previous.generation);
        drop(previous);
        let retired = async {
            if was_left {
                // Or the next update would bring back what the administrator went back from.
                let refused = generation.to_string();
                AppConfig::set_in(&self.db, keys::CATALOG_REFUSED, &refused)
                    .await
                    .map_err(Trouble::Database)?;
            }
            self.keep_only_active().await
        };
        match retired.await {
            Ok(_) => self.sweep().await,
            Err(e) => warn!("Could not remove the music catalog {generation}: {e:?}"),
        }
    }

    async fn has_room(&self, signed: &Signed) -> Result<(), Trouble> {
        let (needed, free) = self.cost(signed).await?;
        if needed > free {
            return Err(Trouble::NoRoom);
        }
        Ok(())
    }

    /// Marks every other snapshot for deletion and returns them.
    fn retire_all_but(&self, kept: Option<&Arc<Snapshot>>) -> Vec<Weak<Snapshot>> {
        let opened = lock(&self.opened).clone();
        let is_kept =
            |snapshot: &Arc<Snapshot>| kept.is_some_and(|kept| Arc::ptr_eq(kept, snapshot));
        (opened.into_iter())
            .filter(|old| match old.upgrade() {
                Some(snapshot) if !is_kept(&snapshot) => {
                    snapshot.retired.store(true, Ordering::SeqCst);
                    true
                }
                _ => false,
            })
            .collect()
    }

    /// Prepares the staging folder and returns how many parts are already there.
    pub(super) async fn stage(&self, signed: &Signed) -> Result<usize, Trouble> {
        let (store, staged) = (self.store.clone(), signed.clone());
        let done = blocking(move || store.stage(&staged).map_err(Trouble::disk)).await?;
        let generation = signed.manifest.generation.to_string();
        AppConfig::set_in(&self.db, keys::CATALOG_INSTALLING, &generation)
            .await
            .map_err(Trouble::Database)?;
        Ok(done)
    }

    pub(super) async fn download(&self, signed: &Signed, done: usize) -> Result<(), Trouble> {
        let manifest = &signed.manifest;
        let total = manifest.transfer_bytes();
        // Other files grow while a slow line downloads for hours.
        let fits = || async { !matches!(self.has_room(signed).await, Err(Trouble::NoRoom)) };
        let progress = |here| self.show_progress(CatalogStep::Downloading, here, total);
        self.source()?
            .parts(manifest, done, &self.store, &self.halts(), fits, progress)
            .await
    }

    /// Whether the staged file is what was published and answers lookups.
    pub(super) async fn check(&self, manifest: &Manifest) -> Result<(), Trouble> {
        let file = self.store.staged_file();
        let total = manifest.file_bytes;
        let progress = |done| self.show_progress(CatalogStep::Checking, done, total);
        progress(0);
        let (hashed, mut done) = tokio::sync::watch::channel(0);
        let hashing = {
            let (file, halts) = (file.clone(), self.halts());
            blocking(move || {
                sha256(&file, &halts, |done| {
                    hashed.send_replace(done);
                })
            })
        };
        tokio::pin!(hashing);
        let sha256 = loop {
            tokio::select! {
                sha256 = &mut hashing => break sha256?,
                Ok(()) = done.changed() => progress(*done.borrow_and_update()),
            }
        };
        if sha256 != manifest.file_sha256 {
            return Err(Trouble::Broken("the file is not the published one".into()));
        }
        progress(total);
        quick_check(&file, &self.halts()).await?;
        self.halts()
            .guard(async { self.probe(file).await.map_err(Trouble::Broken) })
            .await
    }

    async fn probe(&self, file: PathBuf) -> Result<(), String> {
        // On its own task, so that a panic in it is an answer too.
        (tokio::spawn((self.reader.probe)(file)).await).unwrap_or_else(|e| Err(e.to_string()))
    }

    pub(super) async fn promote(&self, generation: Generation) -> Result<(), Trouble> {
        self.show_progress(CatalogStep::Activating, 0, 0);
        // A stop that came first still counts. Later ones are refused by the step shown.
        self.halts().check()?;
        let store = self.store.clone();
        blocking(move || store.promote(generation).map_err(Trouble::disk)).await
    }

    /// Makes a catalog that is in its place the active one.
    pub(super) async fn switch_to(&self, generation: Generation) -> Result<(), Trouble> {
        let new = self.open(generation).await.map_err(Trouble::Broken)?;
        self.activate(new).await
    }

    async fn open(&self, generation: Generation) -> Result<Arc<Snapshot>, String> {
        // One per folder, since the last one to go can take the folder with it.
        let is_open = (lock(&self.opened).iter().filter_map(Weak::upgrade))
            .find(|s| s.generation == generation && !s.retired.load(Ordering::SeqCst));
        if let Some(snapshot) = is_open {
            return Ok(snapshot);
        }
        let store = self.store.clone();
        let manifest = tokio::task::spawn_blocking(move || store.installed(generation))
            .await
            .map_err(|e| e.to_string())??;
        let snapshot = Arc::new(Snapshot {
            generation,
            about: about(&manifest),
            folder: self.store.snapshot(generation),
            retired: false.into(),
        });
        self.probe(snapshot.path()).await?;
        let mut opened = lock(&self.opened);
        opened.retain(|old| old.strong_count() > 0);
        opened.push(Arc::downgrade(&snapshot));
        Ok(snapshot)
    }

    /// The active one becomes the one to go back to.
    async fn activate(&self, new: Arc<Snapshot>) -> Result<(), Trouble> {
        let old = self.active();
        let mut tx = self.db.begin().await.map_err(database)?;
        AppConfig::set_in(&mut *tx, keys::CATALOG_ACTIVE, &new.generation.to_string())
            .await
            .map_err(Trouble::Database)?;
        let now = chrono::Utc::now().timestamp().to_string();
        AppConfig::set_in(&mut *tx, keys::CATALOG_SWITCHED_AT, &now)
            .await
            .map_err(Trouble::Database)?;
        if let Some(old) = &old {
            AppConfig::set_in(
                &mut *tx,
                keys::CATALOG_PREVIOUS,
                &old.generation.to_string(),
            )
            .await
            .map_err(Trouble::Database)?;
        }
        for done in [
            keys::CATALOG_INSTALLING,
            keys::CATALOG_FAILURE,
            keys::CATALOG_REFUSED,
        ] {
            AppConfig::delete_in(&mut *tx, done)
                .await
                .map_err(Trouble::Database)?;
        }
        tx.commit().await.map_err(database)?;

        self.set_installed(Some(new.clone()), old);
        *lock(&self.offered) = None;
        *lock(&self.failure) = None;
        (self.reader.activated)(Some(new)).await;
        Ok(())
    }

    pub(super) async fn go_back(&self) -> Result<(), Trouble> {
        let previous = self.previous().ok_or(Trouble::NothingToGoBackTo)?;
        self.probe(previous.path())
            .await
            .map_err(Trouble::Unusable)?;
        self.activate(previous).await
    }

    pub(super) async fn remove(&self) -> Result<(), Trouble> {
        let mut tx = self.db.begin().await.map_err(database)?;
        for key in [
            keys::CATALOG_ACTIVE,
            keys::CATALOG_PREVIOUS,
            keys::CATALOG_INSTALLING,
            keys::CATALOG_FAILURE,
            keys::CATALOG_REFUSED,
            keys::CATALOG_CHECKED_AT,
            keys::CATALOG_SWITCHED_AT,
        ] {
            AppConfig::delete_in(&mut *tx, key)
                .await
                .map_err(Trouble::Database)?;
        }
        tx.commit().await.map_err(database)?;

        self.set_installed(None, None);
        *lock(&self.offered) = None;
        *lock(&self.failure) = None;
        (self.reader.activated)(None).await;
        self.retire_all_but(None);
        self.sweep().await;
        self.discard_staged().await
    }

    pub(super) async fn discard_staged(&self) -> Result<(), Trouble> {
        let store = self.store.clone();
        blocking(move || store.discard_staged().map_err(Trouble::disk)).await
    }

    /// Removes catalogs that nothing refers to: not the settings, and nobody who reads one.
    async fn sweep(&self) {
        let mut kept: Vec<Generation> = (lock(&self.opened).iter())
            .filter_map(|opened| Some(opened.upgrade()?.generation))
            .collect();
        for key in [
            keys::CATALOG_ACTIVE,
            keys::CATALOG_PREVIOUS,
            keys::CATALOG_INSTALLING,
        ] {
            match AppConfig::get_in(&self.db, key).await {
                Ok(saved) => kept.extend(saved.and_then(|saved| saved.parse::<Generation>().ok())),
                // Better to keep one too many.
                Err(_) => return,
            }
        }
        let store = self.store.clone();
        let swept = blocking(move || store.remove_others(&kept).map_err(Trouble::disk)).await;
        if let Err(e) = swept {
            warn!("Could not remove an old music catalog: {e:?}");
        }
    }

    pub(super) async fn record_failure(&self, trouble: &Trouble) {
        warn!("The music catalog was not installed: {trouble:?}");
        let failure = trouble.failure();
        let saved = serde_json::to_string(&failure).expect("a failure is plain data");
        *lock(&self.failure) = Some(failure);
        if let Err(e) = AppConfig::set_in(&self.db, keys::CATALOG_FAILURE, &saved).await {
            warn!("Could not save why the music catalog was not installed: {e}");
        }
    }

    /// An installed copy that does not open stays in view until it is replaced or removed.
    pub(super) fn hide_download_failure(&self) {
        lock(&self.failure).take_if(|f| f.code != FailureCode::MetadataUnavailable);
    }

    pub(super) async fn forget_download_failure(&self) -> Result<(), Trouble> {
        self.hide_download_failure();
        AppConfig::delete_in(&self.db, keys::CATALOG_FAILURE)
            .await
            .map_err(Trouble::Database)
    }

    /// Makes the catalog active that the settings name, else the one before it. Leaves what is
    /// open as it is.
    pub(super) async fn open_named(&self) {
        let mut named = Vec::new();
        for key in [keys::CATALOG_ACTIVE, keys::CATALOG_PREVIOUS] {
            match self.setting(key).await {
                Ok(saved) => named.push(saved.and_then(|saved| saved.parse().ok())),
                Err(_) => return,
            }
        }
        if named[0].is_none() {
            return;
        }
        let mut usable = Vec::new();
        let mut problem = None;
        for (n, generation) in named.iter().enumerate() {
            let Some(generation) = *generation else {
                continue;
            };
            match self.open(generation).await {
                Ok(snapshot) => usable.push(snapshot),
                Err(e) => {
                    warn!("The music catalog {generation} cannot be opened: {e}");
                    if n == 0 {
                        problem = Some(Trouble::Unusable(e).failure());
                    }
                }
            }
        }
        if usable.is_empty() {
            if let Some(other) = self.open_unnamed(&named).await {
                usable.push(other);
                problem = None;
            }
        }
        match problem {
            Some(problem) => *lock(&self.failure) = Some(problem),
            None => {
                lock(&self.failure).take_if(|f| f.code == FailureCode::MetadataUnavailable);
            }
        }

        let mut usable = usable.into_iter();
        let (active, previous) = (usable.next(), usable.next());
        let generation = |of: &Option<Arc<Snapshot>>| of.as_ref().map(|s| s.generation);
        let is_new = generation(&active) != generation(&self.active());
        self.set_installed(active.clone(), previous);
        if is_new {
            (self.reader.activated)(active).await;
        }
    }

    /// The newest other catalog on the disk that opens. A database from a backup names one that
    /// an update has replaced since.
    async fn open_unnamed(&self, named: &[Option<Generation>]) -> Option<Arc<Snapshot>> {
        let installing = self.setting(keys::CATALOG_INSTALLING).await.ok()?;
        let installing = installing.and_then(|saved| saved.parse().ok());
        let kept: Vec<_> = (named.iter().copied().chain([installing]).flatten()).collect();
        let store = self.store.clone();
        let mut others = (blocking(move || Ok(store.others(&kept))).await).ok()?;
        others.sort_unstable();
        while let Some(newest) = others.pop() {
            if let Ok(snapshot) = self.open(newest).await {
                return Some(snapshot);
            }
        }
        None
    }

    /// The first step after the start of the server.
    pub(super) async fn open_installed(self: &Arc<Self>) {
        let Ok(_claim) = self.claim() else {
            return;
        };
        let last = self.setting(keys::CATALOG_FAILURE).await.ok().flatten();
        let last = last.and_then(|failure| serde_json::from_str::<Failure>(&failure).ok());
        let has_failed = last.is_some();
        *lock(&self.failure) = last;

        self.open_named().await;
        self.sweep().await;
        // Parts are kept for an installation that goes on, or that the administrator can retry.
        let ended = matches!(self.setting(keys::CATALOG_INSTALLING).await, Ok(None));
        if ended && !has_failed {
            if let Err(e) = self.discard_staged().await {
                warn!("Could not remove an unfinished music catalog: {e:?}");
            }
        }
    }

    /// Goes on with an installation that the end of the server interrupted.
    pub(super) async fn finish_interrupted(self: &Arc<Self>) {
        let saved = self.setting(keys::CATALOG_INSTALLING).await.ok().flatten();
        let Some(generation) = saved.and_then(|saved| saved.parse::<Generation>().ok()) else {
            return;
        };
        let Ok(claim) = self.claim() else {
            return;
        };
        if self.store.snapshot(generation).exists() {
            // It was checked before it was moved there.
            if let Err(trouble) = self.switch_to(generation).await {
                self.give_up(generation, trouble).await;
            }
            return;
        }
        let staged = (self.store.staged().zip(self.source().ok()))
            .and_then(|((bytes, signature), source)| source.verified(bytes, signature).ok())
            .filter(|signed| signed.manifest.generation == generation);
        match staged {
            Some(signed) => {
                info!("Going on with the installation of the music catalog {generation}");
                self.show_run(&signed.manifest);
                claim.install(signed).await;
            }
            None => {
                let trouble = Trouble::Unreachable("the server stopped".into());
                self.give_up(generation, trouble).await
            }
        }
    }
}

fn database(e: sqlx::Error) -> Trouble {
    Trouble::Database(e.to_string())
}

fn sha256(file: &PathBuf, halts: &Halts, progress: impl Fn(u64)) -> Result<String, Trouble> {
    let mut file = File::open(file).map_err(Trouble::disk)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 1024 * 1024];
    let mut done = 0;
    loop {
        halts.check()?;
        let n = file.read(&mut buf).map_err(Trouble::disk)?;
        if n == 0 {
            return Ok(format!("{:x}", hash.finalize()));
        }
        hash.update(&buf[..n]);
        done += n as u64;
        progress(done);
    }
}

async fn quick_check(file: &PathBuf, halts: &Halts) -> Result<(), Trouble> {
    let broken = |e: sqlx::Error| Trouble::Broken(e.to_string());
    let mut db = SqliteConnectOptions::new()
        .filename(file)
        .read_only(true)
        .immutable(true)
        .connect()
        .await
        .map_err(broken)?;
    let stops = halts.clone();
    (db.lock_handle().await.map_err(broken)?)
        .set_progress_handler(CHECK_STEPS, move || stops.check().is_ok());
    let found: Result<Vec<String>, _> = sqlx::query_scalar("PRAGMA quick_check(1)")
        .fetch_all(&mut db)
        .await;
    let _ = db.close().await;
    halts.check()?;
    match found.map_err(broken)?.as_slice() {
        [ok] if ok == "ok" => Ok(()),
        problems => Err(Trouble::Broken(problems.join("; "))),
    }
}
