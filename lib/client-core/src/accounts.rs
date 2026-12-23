//! One local library for every account, so that nothing of one is shown to another or sent for it.

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::sqlite::SqliteConnectOptions;
use sqlx::{ConnectOptions, Connection, SqlitePool};

use crate::db::{now_unix, open_pool, set_cursor};
use crate::error::{CoreError, CoreResult};
use crate::models::ClientConfig;
use crate::SoulbeetCore;

const FOLDER: &str = "accounts";
/// The row of `sync_cursor` that says which account opened a database first.
const OWNER: &str = "account";
/// The row of `sync_cursor` with the name the server has for the account, at every address.
const ON_SERVER: &str = "account_on_server";

/// Which library a session opened. Kept with the session, so that a start without a connection
/// opens the same one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenedLibrary {
    account: String,
    /// None for the library from before accounts had their own.
    folder: Option<String>,
    #[serde(default)]
    upgrading: bool,
}

impl OpenedLibrary {
    /// Only for a session that was already signed in before libraries were separated.
    pub fn from_legacy_session(account: &str) -> Self {
        Self { account: key(account), folder: None, upgrading: true }
    }
}

fn key(account: &str) -> String {
    Sha256::digest(account)
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The same places in a folder of the account. Clearing up a folder leaves the folders in it alone.
fn apart(config: &ClientConfig, key: &str) -> CoreResult<ClientConfig> {
    let name = (config.db_path.file_name())
        .ok_or_else(|| CoreError::InvalidInput("The local library needs a file".into()))?;
    let below = Path::new(FOLDER).join(key);
    Ok(ClientConfig {
        db_path: config.db_path.with_file_name(&below).join(name),
        cache_dir: config.cache_dir.join(&below),
        cover_art_dir: config.cover_art_dir.join(&below),
        ..config.clone()
    })
}

fn places(config: &ClientConfig, folder: Option<&str>) -> CoreResult<ClientConfig> {
    folder.map_or_else(|| Ok(config.clone()), |key| apart(config, key))
}

/// Whether the library belongs to `key`. One without an owner does from now on.
async fn claim(pool: &SqlitePool, key: &str) -> CoreResult<bool> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let owner: Option<String> = sqlx::query_scalar("SELECT value FROM sync_cursor WHERE key = ?")
        .bind(OWNER)
        .fetch_optional(&mut *tx)
        .await?;
    if owner.is_none() {
        sqlx::query("INSERT INTO sync_cursor (key, value, updated_at) VALUES (?, ?, ?)")
            .bind(OWNER)
            .bind(key)
            .bind(now_unix())
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(owner.is_none_or(|owner| owner == key))
}

/// Notes what the server calls the account of an open library. What is there already stays.
pub(crate) async fn learn(pool: &SqlitePool, on_server: &str) -> CoreResult<()> {
    sqlx::query(
        "INSERT INTO sync_cursor (key, value, updated_at)
         SELECT ?, ?, ? WHERE EXISTS (SELECT 1 FROM sync_cursor WHERE key = ?)
         ON CONFLICT(key) DO NOTHING",
    )
    .bind(ON_SERVER)
    .bind(on_server)
    .bind(now_unix())
    .bind(OWNER)
    .execute(pool)
    .await?;
    Ok(())
}

/// A library on this device, read without changing or upgrading it.
struct Library {
    folder: Option<String>,
    owner: Option<String>,
    on_server: Option<String>,
    /// Changes wait in it for the server.
    has_changes: bool,
    /// The listener keeps songs in it on this device.
    has_pins: bool,
    used_at: i64,
}

async fn look(db_path: &Path, folder: Option<String>) -> CoreResult<Library> {
    let mut db = SqliteConnectOptions::new()
        .filename(db_path)
        .read_only(true)
        .busy_timeout(Duration::from_secs(5))
        .connect()
        .await?;
    let named = "SELECT value FROM sync_cursor WHERE key = ?";
    let library = Library {
        folder,
        owner: sqlx::query_scalar(named)
            .bind(OWNER)
            .fetch_optional(&mut db)
            .await?,
        on_server: sqlx::query_scalar(named)
            .bind(ON_SERVER)
            .fetch_optional(&mut db)
            .await?,
        has_changes: sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM mutation_outbox WHERE dead_letter = 0)",
        )
        .fetch_one(&mut db)
        .await?,
        has_pins: sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM offline_pins)
                 OR EXISTS (SELECT 1 FROM offline_downloads WHERE pinned = 1)",
        )
        .fetch_one(&mut db)
        .await?,
        used_at: sqlx::query_scalar("SELECT COALESCE(MAX(updated_at), 0) FROM sync_cursor")
            .fetch_one(&mut db)
            .await?,
    };
    db.close().await?;
    Ok(library)
}

async fn folders(config: &ClientConfig) -> CoreResult<Vec<Option<String>>> {
    let mut found = vec![None];
    let below = config.db_path.with_file_name(FOLDER);
    if tokio::fs::try_exists(&below).await? {
        let mut entries = tokio::fs::read_dir(below).await?;
        while let Some(entry) = entries.next_entry().await? {
            found.extend(entry.file_name().into_string().ok().map(Some));
        }
    }
    Ok(found)
}

/// A new sign-in must never inherit an unidentified library left behind at sign-out.
async fn by_address(config: &ClientConfig, key: &str, upgrading: bool) -> CoreResult<Option<String>> {
    if !tokio::fs::try_exists(&apart(config, key)?.db_path).await?
        && tokio::fs::try_exists(&config.db_path).await?
    {
        if upgrading {
            let pool = open_pool(&config.db_path).await?;
            let is_own = claim(&pool, key).await?;
            pool.close().await;
            if is_own {
                return Ok(None);
            }
        } else if look(&config.db_path, None).await?.owner.as_deref() == Some(key) {
            return Ok(None);
        }
    }
    Ok(Some(key.to_string()))
}

/// The library of the account that the server calls `on_server`, whatever address it had when it
/// was used last. Of several the one that would be missed, and of several of these the one of this
/// address, so that each can be opened somewhere, then one with changes that wait. Else the last one
/// used. The one that the session has open already stays, see `again`.
async fn by_server(
    config: &ClientConfig,
    key: &str,
    on_server: &str,
    again: Option<&OpenedLibrary>,
) -> CoreResult<Option<String>> {
    let mut libraries = Vec::new();
    for folder in folders(config).await? {
        let path = places(config, folder.as_deref())?.db_path;
        if tokio::fs::try_exists(&path).await? {
            match look(&path, folder).await {
                Ok(library) => libraries.push(library),
                Err(err) => tracing::warn!("A local library could not be read: {err}"),
            }
        }
    }
    let is_of_address =
        |of: &Library| of.folder.as_deref() == Some(key) || of.owner.as_deref() == Some(key);
    let own = (libraries.iter())
        .filter(|of| match &of.on_server {
            Some(name) => name == on_server,
            None => is_of_address(of),
        })
        .max_by_key(|of| {
            let is_open = again.is_some_and(|again| again.folder == of.folder);
            let is_needed = of.has_changes || of.has_pins;
            (is_open, is_needed, is_needed && is_of_address(of), of.has_changes, of.used_at)
        });
    if let Some(own) = own {
        return Ok(own.folder.clone());
    }
    // Another server may have been at this address before.
    if libraries.iter().any(is_of_address) {
        return Ok(Some(self::key(on_server)));
    }
    Ok(Some(key.to_string()))
}

impl SoulbeetCore {
    /// Like [`SoulbeetCore::init`], with the library of the account and of nobody else.
    ///
    /// `account` has to name the address of the server too, because every server starts with the
    /// same first user. `on_server` is the name the server gave at the sign-in, if it did, and has
    /// to come with every later start of the session. `opened` is what this returned for the session
    /// before, and nothing at a sign-in.
    pub async fn init_for(
        config: ClientConfig,
        account: &str,
        on_server: Option<&str>,
        opened: Option<&OpenedLibrary>,
    ) -> CoreResult<(Self, OpenedLibrary)> {
        let account = key(account);
        let again = opened.filter(|opened| opened.account == account);
        let folder = match (on_server, again) {
            (Some(on_server), again) => by_server(&config, &account, on_server, again).await?,
            (None, Some(again)) if !again.upgrading && folders(&config).await?.contains(&again.folder) => {
                again.folder.clone()
            }
            _ => by_address(&config, &account, again.is_some_and(|session| session.upgrading)).await?,
        };
        let config = places(&config, folder.as_deref())?;
        let pool = open_pool(&config.db_path).await?;
        claim(&pool, &account).await?;
        if let Some(on_server) = on_server {
            set_cursor(&pool, ON_SERVER, on_server).await?;
        }
        let core = Self::with_pool(config, pool).await?;
        Ok((core, OpenedLibrary { account, folder, upgrading: false }))
    }

    /// Where the library and the downloaded songs of this account are.
    pub fn local_paths(&self) -> (&Path, &Path) {
        (&self.config.db_path, &self.config.cache_dir)
    }
}
