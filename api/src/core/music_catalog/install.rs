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
use soulbeet::local_catalog::manifest::Generation;
use tokio::task::JoinSet;
use tokio::time::Instant;
use tracing::{info, warn};

use super::download::{Halts, Wanted};
use super::schedule::Retries;
use super::store::{remove_folder, Id, Kind};
use super::trouble::{Halt, Trouble};
use super::{
    age, blocking, lock, Catalog, CatalogFile, Claim, Cost, Files, Snapshot, KEEP_PREVIOUS,
};
use crate::models::app_config::{keys, AppConfig};

/// How long an installation waits for requests that still read an old catalog.
const DRAIN_WAIT: Duration = Duration::from_secs(60);
/// btrfs and ZFS count the space of a deleted file as free only seconds later.
const FREED_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 60 });

impl Claim {
    /// Installs `news` one after the other and records how it ended.
    pub(super) async fn install(self, news: Vec<Wanted>) {
        let catalog = &self.catalog;
        for wanted in news {
            let is_full = wanted.kind == Kind::Full;
            // Newer ones can be published while a full catalog is on its way.
            let wanted = match wanted.kind {
                Kind::Full => wanted,
                Kind::Additions => match catalog.newest_additions() {
                    Some(newest) => newest,
                    None => return,
                },
            };
            catalog.show_run(&wanted);
            let generation = wanted.listed.generation;
            if let Err(trouble) = catalog.install(&wanted).await {
                return catalog.give_up(generation, trouble).await;
            }
            match is_full {
                true => info!("The music catalog {generation} is active"),
                false => info!("The additions {generation} to the music catalog are active"),
            }
        }
    }
}

impl Catalog {
    /// Those for the active catalog that are not here.
    fn newest_additions(&self) -> Option<Wanted> {
        let news = self.news(&self.last_seen()?);
        news.into_iter()
            .next()
            .filter(|w| w.kind == Kind::Additions)
    }

    async fn install(&self, wanted: &Wanted) -> Result<(), Trouble> {
        self.make_room(wanted).await?;
        let done = self.stage(wanted).await?;
        self.download(wanted, done).await?;
        self.check(wanted).await?;
        // The download can take days.
        match self.ask().await {
            Err(Trouble::Halted(halt)) => return Err(Trouble::Halted(halt)),
            Err(trouble) => warn!("Could not ask for withdrawn music catalogs: {trouble:?}"),
            Ok(_) => {}
        }
        self.is_good(wanted.id(), Some(wanted.signed.manifest.generation))?;
        self.promote(wanted.id()).await?;
        self.switch_to(wanted.id()).await
    }

    /// `of` is the full catalog that additions belong to. Without it they are of no use.
    fn is_good(&self, id: Id, of: Option<Generation>) -> Result<(), Trouble> {
        let active = self.active().map(|active| active.generation());
        let has_base = id.kind == Kind::Full || active.is_some() && active == of;
        if !has_base || self.withdrawn().contains(&id.generation) {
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

    /// Makes room for `wanted`. For a full catalog that retires every other but the active one, so
    /// that there are never three on the disk. The active one goes too when that is the only way
    /// and the administrator allowed it.
    pub(super) async fn make_room(&self, wanted: &Wanted) -> Result<(), Trouble> {
        // Nothing is given up for a catalog that does not fit anyway.
        let wanted = std::slice::from_ref(wanted);
        let cost = self.has_room(wanted).await?;

        let id = wanted[0].id();
        let old = match id.kind {
            Kind::Full if cost.replaces_first => {
                self.is_served(&wanted[0]).await?;
                self.deactivate().await?
            }
            Kind::Full => self.keep_only_active().await?,
            // The same ones can come back while a request still reads them.
            Kind::Additions => (lock(&self.opened).iter())
                .filter(|open| open.upgrade().is_some_and(|open| open.id == id))
                .cloned()
                .collect(),
        };
        let deadline = Instant::now() + DRAIN_WAIT;
        while old.iter().any(|old| old.strong_count() > 0) {
            if Instant::now() > deadline {
                return Err(Trouble::StillRead);
            }
            self.halts().check()?;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        match id.kind {
            Kind::Full => {
                let (store, kept) = (self.store.clone(), self.in_use());
                blocking(move || store.remove_others(&kept).map_err(Trouble::disk)).await?;
            }
            Kind::Additions => {
                let folder = self.store.folder(id);
                blocking(move || remove_folder(&folder).map_err(Trouble::disk)).await?;
            }
        }
        let deadline = Instant::now() + FREED_WAIT;
        while let Err(trouble) = self.has_room(wanted).await {
            if !matches!(trouble, Trouble::NoRoom) || Instant::now() > deadline {
                return Err(trouble);
            }
            self.halts().check()?;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        Ok(())
    }

    /// Asks for the first byte of every part that is not here yet.
    async fn is_served(&self, wanted: &Wanted) -> Result<(), Trouble> {
        let (store, of) = (self.store.clone(), wanted.clone());
        let done = blocking(move || Ok(store.parts_done(&of))).await?;
        let asking = self.source()?.are_served(&wanted.listed.parts[done..]);
        self.halts().guard(asking).await
    }

    /// Uses no catalog any more, and returns the files that somebody can still read.
    pub(super) async fn deactivate(&self) -> Result<Vec<Weak<CatalogFile>>, Trouble> {
        let mut tx = self.db.begin().await.map_err(database)?;
        for key in [
            keys::CATALOG_ACTIVE,
            keys::CATALOG_ADDITIONS,
            keys::CATALOG_PREVIOUS,
            keys::CATALOG_SWITCHED_AT,
        ] {
            AppConfig::delete_in(&mut *tx, key)
                .await
                .map_err(Trouble::Database)?;
        }
        tx.commit().await.map_err(database)?;

        let _replaced = self.set_installed(None, None);
        (self.reader.activated)(None).await;
        Ok(self.retire_unused())
    }

    /// Goes on with the full catalog of `active` alone, as its additions were withdrawn.
    pub(super) async fn leave_additions(&self, active: &Snapshot) -> Result<(), Trouble> {
        let about = serde_json::to_string(&active.about()).expect("a snapshot is plain data");
        let mut tx = self.db.begin().await.map_err(database)?;
        AppConfig::delete_in(&mut *tx, keys::CATALOG_ADDITIONS)
            .await
            .map_err(Trouble::Database)?;
        AppConfig::set_in(&mut *tx, keys::CATALOG_WITHDRAWN, &about)
            .await
            .map_err(Trouble::Database)?;
        tx.commit().await.map_err(database)?;

        let full = active.without_additions();
        let _replaced = self.set_installed(Some(full.clone()), self.previous());
        (self.reader.activated)(Some(full)).await;
        self.retire_unused();
        Ok(())
    }

    /// Retires every catalog but the active one, and returns the files that somebody can still
    /// read.
    pub(super) async fn keep_only_active(&self) -> Result<Vec<Weak<CatalogFile>>, Trouble> {
        let active = self.active();
        let mut tx = self.db.begin().await.map_err(database)?;
        if let Some(active) = &active {
            let generation = active.generation().to_string();
            AppConfig::set_in(&mut *tx, keys::CATALOG_ACTIVE, &generation)
                .await
                .map_err(Trouble::Database)?;
        }
        AppConfig::delete_in(&mut *tx, keys::CATALOG_PREVIOUS)
            .await
            .map_err(Trouble::Database)?;
        tx.commit().await.map_err(database)?;

        let _replaced = self.set_installed(active, None);
        Ok(self.retire_unused())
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
        let generation = previous.generation();
        let was_left = generation > active.generation();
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

    pub(super) async fn has_room(&self, wanted: &[Wanted]) -> Result<Cost, Trouble> {
        let cost = self.cost(wanted).await?;
        cost.fits().then_some(cost).ok_or(Trouble::NoRoom)
    }

    /// Marks every file for deletion that no installed catalog uses, and returns them.
    fn retire_unused(&self) -> Vec<Weak<CatalogFile>> {
        let used: Vec<_> = (self.active().iter().chain(&self.previous()))
            .flat_map(|snapshot| snapshot.held().cloned().collect::<Vec<_>>())
            .collect();
        let opened = lock(&self.opened).clone();
        let is_used = |file: &Arc<CatalogFile>| used.iter().any(|used| Arc::ptr_eq(used, file));
        (opened.into_iter())
            .filter(|old| match old.upgrade() {
                Some(file) if !is_used(&file) => {
                    file.retired.store(true, Ordering::SeqCst);
                    true
                }
                _ => false,
            })
            .collect()
    }

    /// Prepares the staging folder and returns how many parts are already there.
    pub(super) async fn stage(&self, wanted: &Wanted) -> Result<usize, Trouble> {
        let (store, staged) = (self.store.clone(), wanted.clone());
        let done = blocking(move || store.stage(&staged).map_err(Trouble::disk)).await?;
        let generation = wanted.listed.generation.to_string();
        AppConfig::set_in(&self.db, keys::CATALOG_INSTALLING, &generation)
            .await
            .map_err(Trouble::Database)?;
        Ok(done)
    }

    pub(super) async fn download(&self, wanted: &Wanted, done: usize) -> Result<(), Trouble> {
        let total = wanted.listed.transfer_bytes();
        // Other files grow while a slow line downloads for hours.
        // The active one is not removed under way.
        let fits = || async {
            let cost = self.cost(std::slice::from_ref(wanted)).await;
            cost.is_ok_and(|cost| cost.fits() && !cost.replaces_first)
        };
        let progress = |here| self.show_progress(CatalogStep::Downloading, here, total);
        self.source()?
            .parts(wanted, done, &self.store, &self.halts(), fits, progress)
            .await
    }

    /// Whether the staged file is what was published and answers lookups.
    pub(super) async fn check(&self, wanted: &Wanted) -> Result<(), Trouble> {
        let file = self.store.staged_file(wanted.kind);
        let total = wanted.listed.file_bytes;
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
        if sha256 != wanted.listed.sha256 {
            return Err(Trouble::Broken("the file is not the published one".into()));
        }
        progress(total);
        let active = self.active();
        let files = match (wanted.kind, &active) {
            (Kind::Full, _) => Files {
                full: file,
                additions: None,
            },
            (Kind::Additions, Some(active)) => Files {
                full: active.full.path(),
                additions: Some(file),
            },
            (Kind::Additions, None) => return Err(Trouble::Withdrawn),
        };
        // SQLite's own check of the whole file ran when it was built.
        self.halts()
            .guard(async { self.probe(files).await.map_err(Trouble::Broken) })
            .await
    }

    pub(super) async fn probe(&self, files: Files) -> Result<(), String> {
        // On its own task, so that a panic in it is an answer too. The set stops it when dropped.
        let mut task = JoinSet::new();
        task.spawn((self.reader.probe)(files));
        let probed = task.join_next().await.expect("one was started");
        probed.unwrap_or_else(|e| Err(e.to_string()))
    }

    pub(super) async fn promote(&self, id: Id) -> Result<(), Trouble> {
        self.show_progress(CatalogStep::Activating, 0, 0);
        // A stop that came first still counts. Later ones are refused by the step shown.
        self.halts().check()?;
        let store = self.store.clone();
        blocking(move || store.promote(id).map_err(Trouble::disk)).await
    }

    /// Makes a file that is in its place part of the active catalog.
    pub(super) async fn switch_to(&self, id: Id) -> Result<(), Trouble> {
        let new = match (id.kind, self.active()) {
            (Kind::Full, _) => Snapshot {
                full: self.open(id, None).await.map_err(Trouble::Broken)?,
                additions: None,
            },
            (Kind::Additions, Some(active)) => {
                let additions = self.open(id, Some(&active.full)).await;
                Snapshot {
                    full: active.full.clone(),
                    additions: Some(additions.map_err(Trouble::Broken)?),
                }
            }
            (Kind::Additions, None) => return Err(Trouble::Withdrawn),
        };
        self.activate(Arc::new(new)).await
    }

    /// Additions are opened together with the full catalog they belong to.
    async fn open(&self, id: Id, of: Option<&CatalogFile>) -> Result<Arc<CatalogFile>, String> {
        // One per folder, since the last one to go can take the folder with it.
        let is_open = (lock(&self.opened).iter().filter_map(Weak::upgrade))
            .find(|file| file.id == id && !file.retired.load(Ordering::SeqCst));
        if let Some(file) = is_open {
            return Ok(file);
        }
        let store = self.store.clone();
        let entry = tokio::task::spawn_blocking(move || store.installed(id))
            .await
            .map_err(|e| e.to_string())??;
        if entry.base != of.map(|full| full.id.generation) {
            return Err("it belongs to another catalog".into());
        }
        let file = Arc::new(CatalogFile {
            id,
            entry,
            folder: self.store.folder(id),
            retired: false.into(),
        });
        let files = match of {
            None => Files {
                full: file.path(),
                additions: None,
            },
            Some(full) => Files {
                full: full.path(),
                additions: Some(file.path()),
            },
        };
        self.probe(files).await?;
        let mut opened = lock(&self.opened);
        opened.retain(|old| old.strong_count() > 0);
        opened.push(Arc::downgrade(&file));
        Ok(file)
    }

    /// Unless only its additions are new, the active one becomes the one to go back to, without
    /// its additions.
    pub(super) async fn activate(&self, new: Arc<Snapshot>) -> Result<(), Trouble> {
        let old = self.active();
        let is_other = !(old.as_ref()).is_some_and(|old| Arc::ptr_eq(&old.full, &new.full));
        let previous = match is_other {
            true => old.map(|old| old.without_additions()),
            false => self.previous(),
        };
        let mut saved = vec![(keys::CATALOG_ACTIVE, new.generation().to_string())];
        if let Some(additions) = &new.additions {
            let generation = additions.id.generation.to_string();
            saved.push((keys::CATALOG_ADDITIONS, generation));
        }
        if is_other {
            let now = chrono::Utc::now().timestamp().to_string();
            saved.push((keys::CATALOG_SWITCHED_AT, now));
            saved.extend((previous.iter()).map(|previous| {
                let generation = previous.generation().to_string();
                (keys::CATALOG_PREVIOUS, generation)
            }));
        }
        saved.extend((self.due_after(&new).await).map(|due| (keys::CATALOG_DUE, due)));
        let mut tx = self.db.begin().await.map_err(database)?;
        for done in [
            keys::CATALOG_ADDITIONS,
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
        for (key, value) in saved {
            AppConfig::set_in(&mut *tx, key, &value)
                .await
                .map_err(Trouble::Database)?;
        }
        tx.commit().await.map_err(database)?;

        let _replaced = self.set_installed(Some(new.clone()), previous);
        self.offer_last_seen();
        *lock(&self.failure) = None;
        *lock(&self.retries) = Retries::default();
        (self.reader.activated)(Some(new)).await;
        self.retire_unused();
        Ok(())
    }

    pub(super) async fn go_back(&self) -> Result<(), Trouble> {
        let previous = self.previous().ok_or(Trouble::NothingToGoBackTo)?;
        self.probe(previous.files())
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
        let mut kept: Vec<Id> = (lock(&self.opened).iter())
            .filter_map(|opened| Some(opened.upgrade()?.id))
            .collect();
        for (key, kinds) in [
            (keys::CATALOG_ACTIVE, &[Kind::Full][..]),
            (keys::CATALOG_PREVIOUS, &[Kind::Full]),
            (keys::CATALOG_ADDITIONS, &[Kind::Additions]),
            (keys::CATALOG_INSTALLING, &Kind::ALL),
        ] {
            match AppConfig::get_in(&self.db, key).await {
                Ok(saved) => {
                    let generation = saved.and_then(|saved| saved.parse::<Generation>().ok());
                    let ids = |generation| kinds.iter().map(move |&kind| Id { kind, generation });
                    kept.extend(generation.into_iter().flat_map(ids));
                }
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
        for key in [
            keys::CATALOG_ACTIVE,
            keys::CATALOG_PREVIOUS,
            keys::CATALOG_ADDITIONS,
        ] {
            match self.setting(key).await {
                Ok(saved) => named.push(saved.and_then(|saved| saved.parse().ok())),
                Err(_) => return,
            }
        }
        let additions = named.pop().flatten();
        if named[0].is_none() {
            return;
        }
        let mut usable = Vec::new();
        let mut problem = None;
        for (n, generation) in named.iter().enumerate() {
            let Some(generation) = *generation else {
                continue;
            };
            match self.open(full(generation), None).await {
                Ok(file) => usable.push(file),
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

        let mut usable = usable.into_iter().map(|full| Snapshot {
            full,
            additions: None,
        });
        let (mut active, previous) = (usable.next(), usable.next().map(Arc::new));
        if let (Some(active), Some(generation)) = (&mut active, additions) {
            let id = Id {
                kind: Kind::Additions,
                generation,
            };
            // Without them the full one works, and the next look brings them back.
            match self.open(id, Some(&active.full)).await {
                Ok(additions) => active.additions = Some(additions),
                Err(e) => warn!("The additions {generation} cannot be opened: {e}"),
            }
        }
        let active = active.map(Arc::new);
        let ids = |of: &Option<Arc<Snapshot>>| of.as_ref().map(|s| s.ids());
        let is_new = ids(&active) != ids(&self.active());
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
    async fn open_unnamed(&self, named: &[Option<Generation>]) -> Option<Arc<CatalogFile>> {
        let installing = self.setting(keys::CATALOG_INSTALLING).await.ok()?;
        let installing = installing.and_then(|saved| saved.parse().ok());
        let mut kept = self.withdrawn();
        kept.extend(named.iter().copied().chain([installing]).flatten());
        let kept: Vec<_> = kept.into_iter().map(full).collect();
        let store = self.store.clone();
        let mut others = (blocking(move || Ok(store.others(&kept))).await).ok()?;
        others.retain(|other| other.kind == Kind::Full);
        others.sort_unstable_by_key(|other| other.generation);
        while let Some(newest) = others.pop() {
            if let Ok(file) = self.open(newest, None).await {
                return Some(file);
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
        let ids = Kind::ALL.map(|kind| Id { kind, generation });
        if let Some(id) = ids.into_iter().find(|id| self.store.folder(*id).exists()) {
            // It was checked before it was moved there.
            let of = self.store.installed(id).ok().and_then(|entry| entry.base);
            let switched = match self.is_good(id, of) {
                Ok(()) => self.switch_to(id).await,
                withdrawn => withdrawn,
            };
            if let Err(trouble) = switched {
                self.give_up(generation, trouble).await;
            }
            return;
        }
        if self.withdrawn().contains(&generation) {
            return self.give_up(generation, Trouble::Withdrawn).await;
        }
        let staged = (self.store.staged().zip(self.source().ok()))
            .and_then(|((bytes, signature), source)| source.verified(bytes, signature).ok())
            .map(|signed| self.news(&signed))
            .filter(|news| (news.first()).is_some_and(|w| w.listed.generation == generation));
        match staged {
            Some(news) => {
                info!("Going on with the installation of the music catalog {generation}");
                self.show_run(&news[0]);
                claim.install(news).await;
            }
            None => {
                let trouble = Trouble::Unreachable("the server stopped".into());
                self.give_up(generation, trouble).await
            }
        }
    }
}

fn full(generation: Generation) -> Id {
    Id {
        kind: Kind::Full,
        generation,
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
