//! Management of a *fresh, bundled* slskd. Never send its administrator key
//! to an address from the editable connection settings.
mod client;
mod config;
mod export;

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
static UPDATE: Mutex<()> = Mutex::const_new(());
static ACTIVE: AtomicBool = AtomicBool::new(false);
static CHANGED: Notify = Notify::const_new();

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
            status.shared_files = client.files(&config, &state).await;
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
    let _guard = UPDATE.lock().await;
    let mut config = managed().await?;
    let client = Slskd::new(URL, &config)?;
    revoke(&mut config, &client, true).await
}

pub async fn configure(
    owner_id: &str,
    username: &str,
    password: &str,
    share: bool,
) -> Result<(), String> {
    let _guard = UPDATE.lock().await;
    let mut config = managed().await?;
    let client = Slskd::new(URL, &config)?;
    if config.grant.as_ref().is_some_and(|g| {
        !share
            || g.owner != owner_id
            || (!username.is_empty() && username.trim() != config.login.username)
    }) {
        revoke(&mut config, &client, false).await?;
    }
    let login = Login::new(username, password, &config.login)?;
    let previous = if login != config.login {
        // Stop the retry loop before changing either half of the pair.
        client.disconnect().await?;
        let previous = std::mem::replace(&mut config.login, login);
        config.save(Path::new(FILE))?;
        Some(previous)
    } else {
        None
    };
    let result = async {
        client.wait_loaded(&config).await?;
        client.connect(&config.login.username).await
    }
    .await;
    if let Err(e) = result {
        if let Some(previous) = previous {
            let _ = client.disconnect().await;
            config.login = previous;
            config.save(Path::new(FILE))?;
        }
        return Err(e);
    }
    if !share {
        return Ok(());
    }
    if config.grant.is_some() {
        return refresh(&mut config, &client, false).await;
    }
    let grant = export::select(owner_id).await?;
    let result = async {
        export::refresh(&grant).await?;
        config.grant = Some(grant.clone());
        config.save(Path::new(FILE))
    }
    .await;
    if let Err(e) = result {
        let _ = export::revoke(&grant).await;
        return Err(e);
    }
    ACTIVE.store(true, Ordering::Release);
    if client.wait_loaded(&config).await.is_err() || client.scan(false).await.is_err() {
        let _ = revoke(&mut config, &client, false).await;
        return Err("sharing".into());
    }
    Ok(())
}

async fn refresh(config: &mut Config, client: &Slskd, force_scan: bool) -> Result<(), String> {
    let Some(grant) = &config.grant else {
        return Ok(());
    };
    let changed = match export::refresh(grant).await {
        Ok(changed) => changed,
        Err(e) => {
            // Path changed, grant lost or unreadable tree. Never keep serving
            // a stale copy after the original library is no longer authorized.
            revoke(config, client, false).await?;
            return Err(e);
        }
    };
    if changed || force_scan {
        client.wait_loaded(config).await?;
        client.scan(false).await?;
    }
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
        let mut retry_scan = false;
        loop {
            let changed = tokio::select! {
                _ = timer.tick() => false,
                _ = CHANGED.notified() => {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    true
                }
            };
            let _guard = UPDATE.lock().await;
            let Ok(mut config) = managed().await else {
                break;
            };
            ACTIVE.store(config.grant.is_some(), Ordering::Release);
            if config.login.username.is_empty() {
                boot = false;
                retry_scan = false;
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
            if !boot && !resume && !retry_scan && !changed && !due {
                continue;
            }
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
            if refresh(&mut config, &client, retry_scan).await.is_err() {
                retry_scan = config.grant.is_some();
                continue;
            }
            next_reconcile = Instant::now() + RECONCILE;
            retry_scan = false;
            if resume && client.wait_loaded(&config).await.is_ok() {
                let _ = client.connect(&config.login.username).await;
            }
        }
    });
}
