//! Management of a *fresh, bundled* slskd. Never send its administrator key
//! to an address from the editable connection settings.
mod client;
mod config;
mod export;
#[cfg(test)]
mod tests;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::models::app_config::{keys, AppConfig};
use crate::models::user::User;
use crate::server_fns::source_setup::SoulseekSetupStatus;
use client::{connected, Slskd};
use config::{Config, Login, FILE};
use tokio::sync::{Mutex, Notify};
use tokio::time::Instant;

const URL: &str = "http://slskd:5030/api/v0";
static UPDATE: Mutex<Option<Scan>> = Mutex::const_new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);
static CHANGED: Notify = Notify::const_new();

struct Scan {
    grant: uuid::Uuid,
    files: u64,
    submitted: bool,
}

impl Scan {
    fn confirmed(&self, count: Option<u64>) -> bool {
        self.submitted && count == Some(self.files)
    }
}

pub(crate) fn reserved_segment(name: &str) -> bool {
    name.starts_with('.')
        || name.contains('\\')
        || name.chars().any(char::is_control)
        || ["_default", "Discovery", "downloads", "incomplete"]
            .iter()
            .any(|excluded| name.eq_ignore_ascii_case(excluded))
}

/// Called by Compose init, before starting slskd.
pub fn initialize() -> Result<(), String> {
    config::init(Path::new(FILE))
}

pub fn api_key() -> Option<String> {
    Config::read(Path::new(FILE)).map(|c| c.key().into())
}

async fn managed() -> Result<Config, String> {
    if !crate::first_owner::bundled_slskd()
        || AppConfig::get("setup_bundled")
            .await
            .map_err(|_| "storage")?
            .as_deref()
            != Some("true")
    {
        return Err("storage".into());
    }
    Config::read(Path::new(FILE)).ok_or_else(|| "storage".into())
}

pub async fn status() -> SoulseekSetupStatus {
    let mut status = SoulseekSetupStatus::default();
    let Ok(config) = managed().await else {
        return status;
    };
    if config.login.username.is_empty() {
        return status;
    }
    status.username = Some(config.login.username.clone());
    status.sharing = config.grant.is_some();
    let Ok(client) = Slskd::new(URL, &config) else {
        return status;
    };
    if let Ok((state, options)) = tokio::try_join!(client.get("application"), client.get("options"))
    {
        if config.loaded(&options) {
            status.connected = connected(&state, &config.login.username);
            let count = client.files(&config, &state).await;
            if let Ok(mut pending) = UPDATE.try_lock() {
                if let Some(scan) = &*pending {
                    if config.grant.as_ref().is_none_or(|g| g.id != scan.grant)
                        || !scan.confirmed(count)
                    {
                        return status;
                    }
                    if export::scanned(scan.grant).is_ok() {
                        *pending = None;
                    }
                }
                status.shared_files = count;
            }
        }
    }
    status
}

/// Revoke locally even when slskd is unavailable. The old paths then cease
/// working immediately and the next boot has neither the login nor the share.
async fn revoke(config: &mut Config, client: &Slskd, logout: bool) -> Result<(), String> {
    ACTIVE.store(false, Ordering::Release);
    let disconnect = if logout {
        client.disconnect().await
    } else {
        Ok(())
    };
    let grant = config.grant.take();
    if logout {
        config.login = Login::default();
    }
    let saved = config.save(Path::new(FILE));
    let removed = match &grant {
        Some(grant) => export::revoke(grant).await,
        None => Ok(()),
    };
    saved?;
    client.wait_loaded(config).await?;
    if grant.is_some() {
        client.scan(true).await?;
    }
    removed?;
    disconnect
}

pub async fn disable() -> Result<(), String> {
    let mut pending = UPDATE.lock().await;
    let mut config = managed().await?;
    let client = Slskd::new(URL, &config)?;
    *pending = None;
    revoke(&mut config, &client, true).await
}

pub async fn configure(
    owner_id: &str,
    username: &str,
    password: &str,
    share: bool,
) -> Result<(), String> {
    let mut pending = UPDATE.lock().await;
    let mut config = managed().await?;
    let client = Slskd::new(URL, &config)?;
    if config.grant.as_ref().is_some_and(|g| {
        !share
            || g.owner != owner_id
            || (!username.is_empty() && username.trim() != config.login.username)
    }) {
        *pending = None;
        revoke(&mut config, &client, false).await?;
    }
    let login = Login::new(username, password, &config.login)?;
    with_login(
        &mut config,
        &client,
        Path::new(FILE),
        login,
        async |config| {
            if share {
                enable_share(config, &client, owner_id, &mut pending).await?;
            }
            Ok(())
        },
    )
    .await
}

async fn with_login(
    config: &mut Config,
    client: &Slskd,
    path: &Path,
    login: Login,
    apply: impl AsyncFnOnce(&mut Config) -> Result<(), String>,
) -> Result<(), String> {
    let previous = if login != config.login {
        let reconnect = !config.login.username.is_empty()
            && connected(&client.get("application").await?, &config.login.username);
        // Stop the retry loop before changing either half of the pair.
        client.disconnect().await?;
        let previous = std::mem::replace(&mut config.login, login);
        config.save(path)?;
        Some((previous, reconnect))
    } else {
        None
    };
    let result = async {
        client.wait_loaded(config).await?;
        client.connect(&config.login.username).await?;
        apply(config).await
    }
    .await;
    if let Err(e) = result {
        if let Some((previous, reconnect)) = previous {
            // Restore only the login. A revoked grant stays revoked.
            let disconnected = client.disconnect().await;
            config.login = previous;
            config.save(path)?;
            disconnected?;
            client.wait_loaded(config).await?;
            if reconnect {
                client.connect(&config.login.username).await?;
            }
        }
        return Err(e);
    }
    Ok(())
}

async fn enable_share(
    config: &mut Config,
    client: &Slskd,
    owner_id: &str,
    pending: &mut Option<Scan>,
) -> Result<(), String> {
    if config.grant.is_some() {
        return refresh(config, client, pending, false).await;
    }
    let grant = export::select(owner_id).await?;
    let result = async {
        let snapshot = export::refresh(&grant).await?;
        config.grant = Some(grant.clone());
        config.save(Path::new(FILE))?;
        Ok(snapshot)
    }
    .await;
    let snapshot = match result {
        Ok(s) => s,
        Err(e) => {
            config.grant = None;
            let _ = export::revoke(&grant).await;
            return Err(e);
        }
    };
    ACTIVE.store(true, Ordering::Release);
    if client.wait_loaded(config).await.is_err() || client.scan(false).await.is_err() {
        let _ = revoke(config, client, false).await;
        return Err("sharing".into());
    }
    *pending = Some(Scan {
        grant: grant.id,
        files: snapshot.files,
        submitted: true,
    });
    Ok(())
}

async fn refresh(
    config: &mut Config,
    client: &Slskd,
    pending: &mut Option<Scan>,
    check_cache: bool,
) -> Result<(), String> {
    let Some(grant) = &config.grant else {
        return Ok(());
    };
    let snapshot = match export::refresh(grant).await {
        Ok(snapshot) => snapshot,
        Err(e) => {
            // Path changed, grant lost or unreadable tree. Never keep serving
            // a stale copy after the original library is no longer authorized.
            revoke(config, client, false).await?;
            return Err(e);
        }
    };
    if snapshot.changed || check_cache || (snapshot.pending && pending.is_none()) {
        *pending = Some(Scan {
            grant: grant.id,
            files: snapshot.files,
            submitted: !snapshot.pending,
        });
    }
    advance(config, client, pending).await
}

// A successful PUT only queues the scan. Verify it on a status read or
// the next tick, without walking the library again during a long scan.
async fn advance(
    config: &Config,
    client: &Slskd,
    pending: &mut Option<Scan>,
) -> Result<(), String> {
    let Some(scan) = pending else { return Ok(()) };
    if config.grant.as_ref().is_none_or(|g| g.id != scan.grant) {
        *pending = None;
        return Ok(());
    }
    let state = client.get("application").await?;
    if state["shares"]["scanning"] == true {
        return Ok(());
    }
    if scan.submitted {
        let count = client.files(config, &state).await;
        if scan.confirmed(count) {
            export::scanned(scan.grant).map_err(|_| "storage")?;
            *pending = None;
            return Ok(());
        }
        // A missing status response alone doesn't warrant a full rescan.
        if count.is_none()
            && !["faulted", "cancelled", "scanPending"]
                .iter()
                .any(|key| state["shares"][*key] == true)
        {
            return Ok(());
        }
    }
    client.wait_loaded(config).await?;
    client.scan(false).await?;
    scan.submitted = true;
    Ok(())
}

pub fn library_changed() {
    if ACTIVE.load(Ordering::Acquire) {
        CHANGED.notify_one();
    }
}

async fn owner_present(config: &Config) -> Result<bool, String> {
    let Some(owner) = AppConfig::get("setup_owner_id").await? else {
        return Ok(false);
    };
    if config.grant.as_ref().is_some_and(|g| g.owner != owner) {
        return Ok(false);
    }
    Ok(User::find_by_id(&owner)
        .await?
        .is_some_and(|u| u.role.is_admin()))
}

/// Folder and role mutations do not always produce a Library event. Revoke
/// before returning to the caller, without traversing any music directories.
pub(crate) async fn policy_changed() {
    if !Path::new(FILE).is_file() {
        return;
    }
    let _guard = UPDATE.lock().await;
    let Ok(mut config) = managed().await else {
        return;
    };
    if config.login.username.is_empty() {
        return;
    }
    let logout = !owner_present(&config).await.unwrap_or(false);
    if !logout {
        let Some(grant) = &config.grant else { return };
        if export::authorized(grant).await {
            return;
        }
    }
    if let Ok(client) = Slskd::new(URL, &config) {
        if revoke(&mut config, &client, logout).await.is_err() {
            tracing::warn!("Could not verify removal of a revoked public share");
        }
    }
}

pub fn start() {
    if !Path::new(FILE).is_file() {
        return;
    }
    tokio::spawn(async {
        // External edits to bind-mounted music have no Library event. Reconcile
        // active grants on a slower cadence than the local restart check.
        const RECONCILE: Duration = Duration::from_secs(10 * 60);
        let mut next_reconcile = Instant::now() + RECONCILE;
        let mut timer = tokio::time::interval(Duration::from_secs(30));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut boot = true;
        loop {
            let changed = tokio::select! {
                _ = timer.tick() => false,
                _ = CHANGED.notified() => {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    true
                }
            };
            let mut pending = UPDATE.lock().await;
            let Ok(mut config) = managed().await else {
                break;
            };
            ACTIVE.store(config.grant.is_some(), Ordering::Release);
            if config.login.username.is_empty() {
                boot = false;
                *pending = None;
                continue;
            }
            let Ok(client) = Slskd::new(URL, &config) else {
                continue;
            };
            // The Compose services can begin booting at the same time.
            if boot {
                let _ = client.wait_loaded(&config).await;
            }
            let resume = !changed
                && client
                    .get("application")
                    .await
                    .is_ok_and(|s| client::just_started(&s));
            let due = config.grant.is_some() && Instant::now() >= next_reconcile;
            if !boot && !resume && !changed && !due {
                let _ = advance(&config, &client, &mut pending).await;
                continue;
            }
            let check_cache = boot || resume;
            boot = false;
            if resume
                && AppConfig::get(&keys::backend_enabled(shared::backends::SLSKD.id))
                    .await
                    .ok()
                    .flatten()
                    .as_deref()
                    != Some("true")
            {
                continue;
            }
            if !owner_present(&config).await.unwrap_or(false) {
                let _ = revoke(&mut config, &client, true).await;
                continue;
            }
            if refresh(&mut config, &client, &mut pending, check_cache)
                .await
                .is_err()
            {
                continue;
            }
            next_reconcile = Instant::now() + RECONCILE;
            if resume && client.wait_loaded(&config).await.is_ok() {
                let _ = client.connect(&config.login.username).await;
            }
        }
    });
}
