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
use tokio::time::Instant;
use tracing::{info, warn};

use super::download::{Halts, Signed};
use super::schedule::Retries;
use super::trouble::{Halt, Trouble};
use super::{about, age, blocking, lock, Catalog, Claim, Cost, Snapshot, KEEP_PREVIOUS};
use crate::models::app_config::{keys, AppConfig};

/// How long an installation waits for requests that still read an old catalog.
const DRAIN_WAIT: Duration = Duration::from_secs(60);
/// btrfs and ZFS count the space of a deleted file as free only seconds later.
const FREED_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });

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
        // The download can take days.
        match self.ask().await {
            Err(Trouble::Halted(halt)) => return Err(Trouble::Halted(halt)),
            Err(trouble) => warn!("Could not ask for withdrawn music catalogs: {trouble:?}"),
            Ok(_) => {}
        }
        self.is_good(generation)?;
        self.promote(generation).await?;
        self.switch_to(generation).await
    }

    fn is_good(&self, generation: Generation) -> Result<(), Trouble> {
        if self.withdrawn().contains(&generation) {
            return Err(Trouble::Withdrawn);
        }
        Ok(())
    }

    /// After a stop by the administrator, a server without a catalog looks for none any more, and
    /// one with a catalog chooses another time for the update.
    pub(super) async fn give_in(&self) -> Result<(), Trouble> {
        self.forget(keys::CATALOG_DUE).await?;
        let has_none = self.active().is_none()
            && matches!(self.setting(keys::CATALOG_ACTIVE).await, Ok(None))
            && matches!(self.setting(keys::CATALOG_WITHDRAWN).await, Ok(None));
        if has_none {
            self.forget(keys::CATALOG_WANTED).await?;
        }
        Ok(())
    }

    async fn give_up(&self, generation: Generation, trouble: Trouble) {
        if matches!(trouble, Trouble::Halted(Halt::Closing)) {
            return;
        }
        let mut saved = AppConfig::delete_in(&self.db, keys::CATALOG_INSTALLING).await;
        if matches!(trouble, Trouble::Broken(_)) {
            let refused = generation.to_string();
            saved = saved.and(AppConfig::set_in(&self.db, keys::CATALOG_REFUSED, &refused).await);
            saved = saved.and(AppConfig::delete_in(&self.db, keys::CATALOG_DUE).await);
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
            if let Err(e) = self.give_in().await {
                warn!("Could not record that the music catalog was not wanted: {e:?}");
            }
            info!("The installation of the music catalog was stopped");
        } else {
            self.record_failure(&trouble).await;
        }
    }

    /// Retires every catalog but the active one, so that there are never three on the disk. The
    /// active one goes too when that is the only way and the administrator allowed it.
    pub(super) async fn make_room(&self, signed: &Signed) -> Result<(), Trouble> {
        // Nothing is given up for a catalog that does not fit anyway.
        let cost = self.has_room(signed).await?;

        let old = if cost.replaces_first {
            self.is_served(signed).await?;
            self.deactivate().await?
        } else {
            self.keep_only_active().await?
        };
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
        let deadline = Instant::now() + FREED_WAIT;
        while let Err(trouble) = self.has_room(signed).await {
            if !matches!(trouble, Trouble::NoRoom) || Instant::now() > deadline {
                return Err(trouble);
            }
            self.halts().check()?;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Ok(())
    }

    /// Asks for the first byte of every part that is not here yet.
    async fn is_served(&self, signed: &Signed) -> Result<(), Trouble> {
        let (store, of) = (self.store.clone(), signed.clone());
        let done = blocking(move || Ok(store.parts_done(&of))).await?;
        let asking = self.source()?.are_served(&signed.manifest.parts[done..]);
        self.halts().guard(asking).await
    }

    /// Uses no catalog any more, and returns those that somebody can still read.
    pub(super) async fn deactivate(&self) -> Result<Vec<Weak<Snapshot>>, Trouble> {
        let mut tx = self.db.begin().await.map_err(database)?;
        for key in [
            keys::CATALOG_ACTIVE,
            keys::CATALOG_PREVIOUS,
            keys::CATALOG_SWITCHED_AT,
        ] {
            AppConfig::delete_in(&mut *tx, key)
                .await
                .map_err(Trouble::Database)?;
        }
        tx.commit().await.map_err(database)?;

        self.set_installed(None, None);
        (self.reader.activated)(None).await;
        Ok(self.retire_all_but(None))
    }

    /// Retires every catalog but the active one, and returns those that somebody can still read.
    pub(super) async fn keep_only_active(&self) -> Result<Vec<Weak<Snapshot>>, Trouble> {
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
        let now = chrono::Utc::now().timestamp();
        if since.is_some_and(|at: i64| at > now) {
            // The clock was ahead at the switch, so the week starts again.
            if let Err(e) = self.save(keys::CATALOG_SWITCHED_AT, &now.to_string()).await {
                warn!("Could not correct when the music catalog was switched: {e:?}");
            }
            return;
        }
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

    pub(super) async fn has_room(&self, signed: &Signed) -> Result<Cost, Trouble> {
        let cost = self.cost(signed).await?;
        cost.fits().then_some(cost).ok_or(Trouble::NoRoom)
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
        let total = manifest.full().transfer_bytes();
        // Other files grow while a slow line downloads for hours.
        // The active one is not removed under way.
        let fits = || async {
            (self.cost(signed).await).is_ok_and(|cost| cost.fits() && !cost.replaces_first)
        };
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
        // SQLite's own check of the whole file ran when it was built.
        self.halts()
            .guard(async { self.probe(file).await.map_err(Trouble::Broken) })
            .await
    }

    pub(super) async fn probe(&self, file: PathBuf) -> Result<(), String> {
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
    pub(super) async fn activate(&self, new: Arc<Snapshot>) -> Result<(), Trouble> {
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
            keys::CATALOG_DUE,
            keys::CATALOG_WITHDRAWN,
        ] {
            AppConfig::delete_in(&mut *tx, done)
                .await
                .map_err(Trouble::Database)?;
        }
        tx.commit().await.map_err(database)?;

        self.set_installed(Some(new.clone()), old);
        *lock(&self.offered) = None;
        *lock(&self.failure) = None;
        *lock(&self.retries) = Retries::default();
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
        // First what would bring one back.
        for key in [
            keys::CATALOG_WANTED,
            keys::CATALOG_INSTALLING,
            keys::CATALOG_DUE,
            keys::CATALOG_WITHDRAWN,
            keys::CATALOG_FAILURE,
            keys::CATALOG_REFUSED,
            keys::CATALOG_CHECKED_AT,
        ] {
            self.forget(key).await?;
        }
        *lock(&self.offered) = None;
        *lock(&self.failure) = None;
        *lock(&self.retries) = Retries::default();
        self.deactivate().await?;
        self.sweep().await;
        self.discard_staged().await
    }

    pub(super) async fn discard_staged(&self) -> Result<(), Trouble> {
        let store = self.store.clone();
        blocking(move || store.discard_staged().map_err(Trouble::disk)).await
    }

    /// Removes catalogs that nothing refers to: not the settings, and nobody who reads one.
    pub(super) async fn sweep(&self) {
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
        self.retry_after(trouble);
    }

    /// An installed copy that does not open stays in view until it is replaced or removed.
    pub(super) fn hide_download_failure(&self) {
        lock(&self.failure).take_if(|f| f.code != FailureCode::MetadataUnavailable);
    }

    pub(super) async fn forget_download_failure(&self) -> Result<(), Trouble> {
        self.hide_download_failure();
        *lock(&self.retries) = Retries::default();
        self.forget(keys::CATALOG_FAILURE).await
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
        if let Err(e) = self.leave_withdrawn().await {
            warn!("Could not stop using a music catalog that was withdrawn: {e:?}");
        }
    }

    /// The newest other catalog on the disk that opens. A database from a backup names one that
    /// an update has replaced since.
    async fn open_unnamed(&self, named: &[Option<Generation>]) -> Option<Arc<Snapshot>> {
        let installing = self.setting(keys::CATALOG_INSTALLING).await.ok()?;
        let installing = installing.and_then(|saved| saved.parse().ok());
        let mut kept = self.withdrawn();
        kept.extend(named.iter().copied().chain([installing]).flatten());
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
        if let Some(last) = &last {
            self.retry_after_restart(last.retry);
        }
        *lock(&self.failure) = last;

        self.remember_published().await;
        self.open_named().await;
        self.sweep().await;
        self.offer_remembered().await;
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
        if let Err(trouble) = self.is_good(generation) {
            return self.give_up(generation, trouble).await;
        }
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
