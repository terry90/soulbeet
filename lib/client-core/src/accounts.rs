//! One local library for every account, so that nothing of one is shown to another or sent for it.

use std::path::Path;

use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

use crate::db::{now_unix, open_pool};
use crate::error::{CoreError, CoreResult};
use crate::models::ClientConfig;
use crate::SoulbeetCore;

const FOLDER: &str = "accounts";
/// The row of `sync_cursor` that says whose library a database holds.
const OWNER: &str = "account";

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

/// The library at the places of `config` is from before accounts had their own. It stays with the
/// first account that opens it, also after a restart.
async fn open(config: ClientConfig, account: &str) -> CoreResult<(ClientConfig, SqlitePool)> {
    let key = key(account);
    let own = apart(&config, &key)?;
    if !tokio::fs::try_exists(&own.db_path).await? {
        let pool = open_pool(&config.db_path).await?;
        if claim(&pool, &key).await? {
            return Ok((config, pool));
        }
        pool.close().await;
    }
    let pool = open_pool(&own.db_path).await?;
    Ok((own, pool))
}

impl SoulbeetCore {
    /// Like [`SoulbeetCore::init`], with the library of `account` and of nobody else. The account
    /// has to name the server too, because every server starts with the same first user.
    pub async fn init_for(config: ClientConfig, account: &str) -> CoreResult<Self> {
        let (config, pool) = open(config, account).await?;
        Self::with_pool(config, pool).await
    }

    /// Where the library and the downloaded songs of this account are.
    pub fn local_paths(&self) -> (&Path, &Path) {
        (&self.config.db_path, &self.config.cache_dir)
    }
}
