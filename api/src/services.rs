#[cfg(feature = "server")]
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, PoisonError},
};

#[cfg(feature = "server")]
use shared::backends::{BackendMeta, Switch};
#[cfg(feature = "server")]
use shared::failure::{
    Failure, FailureCode, RetryAdvice, Service, Stage, UserAction, UserActionCode,
};
#[cfg(feature = "server")]
use shared::system::{HealthIssue, HealthLevel, StorageHealth};
#[cfg(feature = "server")]
use soulbeet::{
    airdcpp::{AirdcppBackend, AirdcppError, Missing},
    archive::{ArchiveBackend, EngineCell, EngineSettings},
    beets::{BeetsImporter, BeetsSettings},
    gdstudio::GdStudioBackend,
    musicbrainz::lookups,
    slskd::{DownloadConfig, SoulseekClientBuilder},
    ytdlp::YtDlpBackend,
    BackendError, DownloadBackend, MusicImporter, NavidromeClient,
};
#[cfg(feature = "server")]
use tokio::sync::RwLock;

#[cfg(feature = "server")]
use crate::core::catalog_readers::OpenCatalog;
#[cfg(feature = "server")]
use crate::models::app_config::{keys, AppConfig};

pub mod providers {
    pub const MUSICBRAINZ: &str = "musicbrainz";
}

pub mod downloaders {
    pub const SLSKD: &str = shared::slskd::BACKEND_ID;
    pub const ARCHIVE: &str = shared::archive::BACKEND_ID;
    pub const YTDLP: &str = shared::ytdlp::BACKEND_ID;
    pub const GDSTUDIO: &str = shared::gdstudio::BACKEND_ID;
    pub const AIRDCPP: &str = shared::airdcpp::BACKEND_ID;
}

pub mod importers {
    pub const BEETS: &str = "beets";
}

#[cfg(feature = "server")]
static DOWNLOAD_BACKENDS: LazyLock<Built> = LazyLock::new(Built::default);

#[cfg(feature = "server")]
static MUSIC_IMPORTERS: LazyLock<RwLock<HashMap<String, Arc<dyn MusicImporter>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

#[cfg(feature = "server")]
static NAVIDROME_CLIENTS: LazyLock<RwLock<HashMap<String, Arc<NavidromeClient>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

/// The music catalog on this server, when one is installed.
#[cfg(feature = "server")]
static LOCAL_CATALOG: std::sync::RwLock<Option<Arc<OpenCatalog>>> = std::sync::RwLock::new(None);

/// A request asks once and stays on what it got.
#[cfg(feature = "server")]
pub(crate) fn local_catalog() -> Option<Arc<OpenCatalog>> {
    let active = LOCAL_CATALOG.read();
    active.unwrap_or_else(PoisonError::into_inner).clone()
}

#[cfg(feature = "server")]
pub(crate) fn set_local_catalog(active: Option<Arc<OpenCatalog>>) {
    let mut held = LOCAL_CATALOG.write().unwrap_or_else(PoisonError::into_inner);
    *held = active;
}

#[cfg(feature = "server")]
type NavidromeAdminClient = (String, Arc<NavidromeClient>);

#[cfg(feature = "server")]
static NAVIDROME_ADMIN_CLIENT: tokio::sync::Mutex<Option<NavidromeAdminClient>> =
    tokio::sync::Mutex::const_new(None);

#[cfg(feature = "server")]
pub fn available_metadata_providers() -> Vec<(&'static str, &'static str)> {
    vec![(providers::MUSICBRAINZ, "MusicBrainz")]
}

/// A switch that cannot be read leaves its backend out. The database failure shows elsewhere.
#[cfg(feature = "server")]
pub async fn enabled_download_backends() -> Vec<&'static BackendMeta> {
    enabled_in(&crate::db::DB, shared::backends::ALL).await
}

#[cfg(feature = "server")]
pub(crate) async fn enabled_in(
    db: &sqlx::SqlitePool,
    all: &'static [BackendMeta],
) -> Vec<&'static BackendMeta> {
    let mut enabled = Vec::new();
    for meta in all {
        if switched_on(db, meta).await.is_ok() {
            enabled.push(meta);
        }
    }
    enabled
}

/// Ok when `meta`'s backend may be used.
#[cfg(feature = "server")]
pub(crate) async fn switched_on(
    db: &sqlx::SqlitePool,
    meta: &BackendMeta,
) -> Result<(), BackendLookupError> {
    match turned_on(db, meta).await {
        Ok(true) => Ok(()),
        Ok(false) => Err(BackendLookupError::Disabled(meta.name.to_string())),
        Err(e) => Err(BackendLookupError::Settings(e)),
    }
}

/// Older installs have no Soulseek switch. Only an explicit setup choice overrides that default.
#[cfg(feature = "server")]
pub(crate) async fn turned_on(db: &sqlx::SqlitePool, meta: &BackendMeta) -> Result<bool, String> {
    let on = AppConfig::get_in(db, &keys::backend_enabled(meta.id)).await?;
    Ok(on.map_or(meta.switch == Switch::AlwaysOn, |v| v == "true"))
}

#[cfg(feature = "server")]
pub fn available_importers() -> Vec<(&'static str, &'static str)> {
    vec![(importers::BEETS, "Beets")]
}

/// Why `download_backend` has no backend to give. Its Display is the text
/// the lookup always showed.
#[cfg(feature = "server")]
#[derive(Debug, Clone)]
pub enum BackendLookupError {
    /// The backend's settings could not be read from Soulful's database.
    Settings(String),
    /// The backend refused its settings; its own error says what is wrong.
    Backend(BackendError),
    /// No backend has this id.
    Unknown(String),
    /// The backend built for `id` goes by `named`, so nothing routed to `id` would reach it.
    Misnamed { id: String, named: &'static str },
    /// An admin has not turned on the backend with this name.
    Disabled(String),
}

#[cfg(feature = "server")]
impl std::fmt::Display for BackendLookupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BackendLookupError::Settings(e) => f.write_str(e),
            BackendLookupError::Backend(e) => write!(f, "{e}"),
            BackendLookupError::Unknown(id) => write!(f, "Unknown download backend: {id}"),
            BackendLookupError::Misnamed { id, named } => {
                write!(f, "Download backend {id} names itself {named}")
            }
            BackendLookupError::Disabled(name) => {
                write!(f, "{name} is turned off in {SWITCHES_AT}")
            }
        }
    }
}

#[cfg(feature = "server")]
impl BackendLookupError {
    /// This lookup error as the failure of `stage`, shown as `message`. The
    /// backend gives the code, cause and user action for its own settings.
    pub fn failure(&self, stage: Stage, message: impl Into<String>) -> Failure {
        match self {
            BackendLookupError::Backend(e) => e.failure(stage, message),
            BackendLookupError::Settings(e) => Failure::new(
                FailureCode::SettingsUnreadable,
                stage,
                RetryAdvice::SameSourceLater,
                message,
            )
            .with_cause(Service::Database, None, e.clone()),
            // The caller named a backend that does not exist, or that no backend answers to.
            BackendLookupError::Unknown(_) | BackendLookupError::Misnamed { .. } => Failure::new(
                FailureCode::InvalidInput,
                stage,
                RetryAdvice::NotRetryable,
                message,
            ),
            BackendLookupError::Disabled(name) => Failure::new(
                FailureCode::BackendNotConfigured,
                stage,
                RetryAdvice::NeedsUser,
                message,
            )
            .with_user_action(UserAction::new(
                UserActionCode::ConfigureBackend,
                format!("Turn on {name}"),
                SWITCHES_AT,
            )),
        }
    }
}

/// Where an admin turns download backends on and off.
#[cfg(feature = "server")]
pub const SWITCHES_AT: &str = "Settings > Connections";

#[cfg(feature = "server")]
async fn init_download_backend(id: &str) -> Result<Arc<dyn DownloadBackend>, BackendLookupError> {
    match id {
        downloaders::SLSKD => {
            let (url, api_key) = slskd_settings()
                .await
                .map_err(BackendLookupError::Settings)?;
            let client = SoulseekClientBuilder::from_settings(url, api_key)
                .and_then(|builder| {
                    builder
                        .search_inactivity_secs(crate::config::CONFIG.slskd_search_inactivity_secs())
                        .download_config(DownloadConfig {
                            batch_size: 3,
                            batch_delay_ms: 3000,
                            max_retries: 3,
                            retry_base_delay_ms: 1000,
                        })
                        .build()
                })
                .map_err(|e| BackendLookupError::Backend(e.into()))?;

            Ok(Arc::new(client))
        }
        downloaders::ARCHIVE => {
            archive_backend(&soulbeet::archive::ENGINE, archive_settings().await?).await
        }
        downloaders::YTDLP => {
            ytdlp_backend(&soulbeet::ytdlp::ENGINE, ytdlp_settings().await?).await
        }
        downloaders::GDSTUDIO => {
            gdstudio_backend(&soulbeet::gdstudio::ENGINE, gdstudio_settings().await?).await
        }
        downloaders::AIRDCPP => {
            let connection = airdcpp_connection().await?;
            let backend =
                airdcpp_backend(&soulbeet::airdcpp::ENGINE, airdcpp_settings(), connection).await?;
            Ok(backend)
        }
        _ => Err(BackendLookupError::Unknown(id.to_string())),
    }
}

/// What the Internet Archive engine runs on: this install's downloads folder, its id, the
/// transfer book, and where archive.org is.
#[cfg(feature = "server")]
async fn archive_settings() -> Result<EngineSettings, BackendLookupError> {
    Ok(EngineSettings {
        download_path: crate::config::CONFIG.download_path().clone(),
        instance: instance_id().await.map_err(BackendLookupError::Settings)?,
        book: transfer_book(),
        base_url: soulbeet::archive::base_url_from_env(),
    })
}

/// A handle on the engine of `cell`, started on the first build: a rebuilt handle shares the
/// transfers the engine runs.
#[cfg(feature = "server")]
async fn archive_backend(
    cell: &EngineCell,
    settings: EngineSettings,
) -> Result<Arc<dyn DownloadBackend>, BackendLookupError> {
    let engine =
        (cell.get_or_start(settings).await).map_err(|e| BackendLookupError::Backend(e.into()))?;
    Ok(Arc::new(ArchiveBackend::new(engine)))
}

/// What the YouTube Music engine runs on: this install's downloads folder, its id, and the
/// helper's programs.
#[cfg(feature = "server")]
async fn ytdlp_settings() -> Result<soulbeet::ytdlp::EngineSettings, BackendLookupError> {
    Ok(soulbeet::ytdlp::EngineSettings {
        download_path: crate::config::CONFIG.download_path().clone(),
        instance: instance_id().await.map_err(BackendLookupError::Settings)?,
        tools: crate::config::CONFIG.ytdlp_tools().clone(),
    })
}

/// A handle on the YouTube Music engine of `cell`, started on the first build: a rebuilt handle
/// shares the transfers the engine runs.
#[cfg(feature = "server")]
async fn ytdlp_backend(
    cell: &soulbeet::ytdlp::EngineCell,
    settings: soulbeet::ytdlp::EngineSettings,
) -> Result<Arc<dyn DownloadBackend>, BackendLookupError> {
    let engine =
        (cell.get_or_start(settings).await).map_err(|e| BackendLookupError::Backend(e.into()))?;
    Ok(Arc::new(YtDlpBackend::new(engine)))
}

/// What the GD Studio engine runs on: this install's downloads folder and its id, and the test
/// double `GDSTUDIO_HOST` names, if any.
#[cfg(feature = "server")]
async fn gdstudio_settings() -> Result<soulbeet::gdstudio::EngineSettings, BackendLookupError> {
    Ok(soulbeet::gdstudio::EngineSettings {
        download_path: crate::config::CONFIG.download_path().clone(),
        instance: instance_id().await.map_err(BackendLookupError::Settings)?,
        test_host: soulbeet::gdstudio::test_host_from_env(),
    })
}

/// A handle on the GD Studio engine of `cell`, started on the first build: a rebuilt handle
/// shares the transfers, searches and call budget the engine keeps.
#[cfg(feature = "server")]
async fn gdstudio_backend(
    cell: &soulbeet::gdstudio::EngineCell,
    settings: soulbeet::gdstudio::EngineSettings,
) -> Result<Arc<dyn DownloadBackend>, BackendLookupError> {
    let engine =
        (cell.get_or_start(settings).await).map_err(|e| BackendLookupError::Backend(e.into()))?;
    Ok(Arc::new(GdStudioBackend::new(engine)))
}

/// What the Direct Connect engine runs on: this install's downloads folder and the transfer
/// book.
#[cfg(feature = "server")]
fn airdcpp_settings() -> soulbeet::airdcpp::EngineSettings {
    soulbeet::airdcpp::EngineSettings {
        download_path: crate::config::CONFIG.download_path().clone(),
        book: transfer_book(),
    }
}

/// How Soulful signs in to the AirDC++ sidecar, as an admin stored it.
#[cfg(feature = "server")]
pub(crate) async fn airdcpp_connection() -> Result<soulbeet::airdcpp::Connection, BackendLookupError>
{
    airdcpp_connection_in(&crate::db::DB, crate::secret_key::current()).await
}

#[cfg(feature = "server")]
pub(crate) async fn airdcpp_connection_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
) -> Result<soulbeet::airdcpp::Connection, BackendLookupError> {
    use crate::core::direct_setup;
    // Keep the address and credentials in the same snapshot during a profile change.
    let mut tx = db
        .begin()
        .await
        .map_err(|e| BackendLookupError::Settings(e.to_string()))?;
    let url = AppConfig::get_in(&mut *tx, keys::AIRDCPP_URL)
        .await
        .map_err(BackendLookupError::Settings)?;
    let username = AppConfig::get_in(&mut *tx, keys::AIRDCPP_USERNAME)
        .await
        .map_err(BackendLookupError::Settings)?;
    if AppConfig::get_in(&mut *tx, direct_setup::MANAGED)
        .await
        .map_err(BackendLookupError::Settings)?
        .is_some()
        && !direct_setup::available_in(&mut tx)
            .await
            .map_err(BackendLookupError::Settings)?
    {
        return Err(BackendLookupError::Backend(
            AirdcppError::NotConfigured(Missing::Url).into(),
        ));
    }
    let password = match AppConfig::get_in(&mut *tx, keys::AIRDCPP_PASSWORD)
        .await
        .map_err(BackendLookupError::Settings)?
    {
        Some(stored) => Some(crate::crypto::decrypt(key, &stored).map_err(|_| {
            BackendLookupError::Backend(
                AirdcppError::NotConfigured(Missing::PasswordUnreadable).into(),
            )
        })?),
        None => None,
    };
    soulbeet::airdcpp::Connection::from_settings(url, username, password)
        .map_err(|e| BackendLookupError::Backend(e.into()))
}

/// A handle on the engine of `cell`, made on the first build, for the sidecar `connection`
/// names: a handle built after a settings save asks with the new ones.
#[cfg(feature = "server")]
async fn airdcpp_backend(
    cell: &soulbeet::airdcpp::EngineCell,
    settings: soulbeet::airdcpp::EngineSettings,
    connection: soulbeet::airdcpp::Connection,
) -> Result<Arc<AirdcppBackend>, BackendLookupError> {
    let sidecar = soulbeet::airdcpp::Sidecar::new(connection)
        .map_err(|e| BackendLookupError::Backend(e.into()))?;
    let engine = cell.get_or_start(settings).await;
    Ok(Arc::new(AirdcppBackend::new(engine, sidecar)))
}

/// What a check of the sidecar the stored settings name finds, whether Direct Connect is on or
/// not, so an admin can try the settings before turning it on.
#[cfg(feature = "server")]
pub async fn check_airdcpp() -> Result<shared::airdcpp::SidecarReport, Failure> {
    let failed = |e: BackendLookupError| e.failure(Stage::Input, e.to_string());
    let connection = airdcpp_connection().await.map_err(failed)?;
    let backend = airdcpp_backend(&soulbeet::airdcpp::ENGINE, airdcpp_settings(), connection)
        .await
        .map_err(failed)?;
    Ok(backend.check().await)
}

/// The backend `download_backend(None)` gives.
#[cfg(feature = "server")]
pub const DEFAULT_DOWNLOAD_BACKEND: &str = shared::backends::DEFAULT_ID;

/// Background jobs which require the default source must respect the same switch as searches.
#[cfg(feature = "server")]
pub(crate) async fn default_download_switch(
    db: &sqlx::SqlitePool,
) -> Result<(), BackendLookupError> {
    let meta = shared::backends::meta(DEFAULT_DOWNLOAD_BACKEND)
        .ok_or_else(|| BackendLookupError::Unknown(DEFAULT_DOWNLOAD_BACKEND.into()))?;
    switched_on(db, meta).await
}

#[cfg(feature = "server")]
pub async fn download_backend(
    id: Option<&str>,
) -> Result<Arc<dyn DownloadBackend>, BackendLookupError> {
    let requested = id.unwrap_or(DEFAULT_DOWNLOAD_BACKEND);
    DOWNLOAD_BACKENDS
        .get_or_build(requested, || async {
            if let Some(meta) = shared::backends::meta(requested) {
                switched_on(&crate::db::DB, meta).await?;
            }
            answering_to(requested, init_download_backend(requested).await?)
        })
        .await
}

/// The backends built so far, each id in a slot of its own.
#[cfg(feature = "server")]
#[derive(Default)]
struct Built(RwLock<HashMap<String, Slot>>);

/// One id's backend, once built. Built while the slot is locked, so concurrent first lookups
/// share one backend and a `forget` waits for a build in flight.
#[cfg(feature = "server")]
type Slot = Arc<tokio::sync::Mutex<Option<Arc<dyn DownloadBackend>>>>;

#[cfg(feature = "server")]
impl Built {
    async fn slot(&self, id: &str) -> Slot {
        if let Some(slot) = self.0.read().await.get(id) {
            return slot.clone();
        }
        self.0
            .write()
            .await
            .entry(id.to_string())
            .or_default()
            .clone()
    }

    /// The backend kept under `id`, else the one `build` gives, kept. A slow build holds up
    /// only lookups of its own id, and a `forget` that returns before a lookup starts is never
    /// undone by it.
    async fn get_or_build<F, Fut>(
        &self,
        id: &str,
        build: F,
    ) -> Result<Arc<dyn DownloadBackend>, BackendLookupError>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<Arc<dyn DownloadBackend>, BackendLookupError>>,
    {
        let slot = self.slot(id).await;
        let mut kept = slot.lock().await;
        if let Some(backend) = &*kept {
            return Ok(backend.clone());
        }
        let backend = build().await?;
        *kept = Some(backend.clone());
        Ok(backend)
    }

    /// Drops the backend kept under `id`, once any build of it in flight has finished.
    async fn forget(&self, id: &str) {
        let slot = self.0.read().await.get(id).cloned();
        if let Some(slot) = slot {
            *slot.lock().await = None;
        }
    }
}

/// Drops the backend kept under `id`, so the next lookup builds it again from its settings and
/// its switch. The other backends stay.
#[cfg(feature = "server")]
pub async fn reload_download_backend(id: &str) {
    DOWNLOAD_BACKENDS.forget(id).await;
    if id == downloaders::SLSKD {
        invalidate_storage_health_cache().await;
    }
}

/// Stops everything the backend `id` runs in this process: its searches, and its unfinished
/// transfers, whose partial files it deletes and whose transfer book entries it forgets. Entries
/// of finished transfers stay. Runs after the backend was dropped from the registry, so no new
/// lookup gets it; a handle taken earlier must then be refused `download` and `start_search`
/// until the backend is built again. Each backend that can be turned off adds its arm.
#[cfg(feature = "server")]
pub(crate) async fn stop_backend(id: &str) {
    match id {
        downloaders::ARCHIVE => {
            let engine = &soulbeet::archive::ENGINE;
            if engine.stop().await {
                return;
            }
            let forgotten = match archive_settings().await {
                Ok(settings) => {
                    (engine.forget_unfinished(settings).await).map_err(|e| e.to_string())
                }
                Err(e) => Err(e.to_string()),
            };
            if let Err(e) = forgotten {
                tracing::warn!("Could not forget the unfinished Internet Archive transfers: {e}");
            }
        }
        downloaders::YTDLP => {
            let engine = &soulbeet::ytdlp::ENGINE;
            if engine.stop().await {
                return;
            }
            let forgotten = match ytdlp_settings().await {
                Ok(settings) => {
                    (engine.forget_unfinished(settings).await).map_err(|e| e.to_string())
                }
                Err(e) => Err(e.to_string()),
            };
            if let Err(e) = forgotten {
                tracing::warn!("Could not delete what YouTube Music left unfinished: {e}");
            }
        }
        downloaders::GDSTUDIO => {
            let engine = &soulbeet::gdstudio::ENGINE;
            if engine.stop().await {
                return;
            }
            let cleared = match gdstudio_settings().await {
                Ok(settings) => (engine.clear_left(settings).await).map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            if let Err(e) = cleared {
                tracing::warn!("Could not delete the partial files GD Studio left: {e}");
            }
        }
        downloaders::AIRDCPP => {
            // Without usable settings the unfinished bundles stay recorded for the next stop.
            let sidecar = (airdcpp_connection().await.ok())
                .and_then(|c| soulbeet::airdcpp::Sidecar::new(c).ok());
            (soulbeet::airdcpp::ENGINE)
                .stop(airdcpp_settings(), sidecar.as_ref())
                .await;
        }
        _ => {}
    }
}

/// This install's id, made and stored on first use.
#[cfg(feature = "server")]
pub async fn instance_id() -> Result<String, String> {
    instance_id_in(&crate::db::DB).await
}

#[cfg(feature = "server")]
pub(crate) async fn instance_id_in(db: &sqlx::SqlitePool) -> Result<String, String> {
    sqlx::query("INSERT INTO app_config (key, value) VALUES (?, ?) ON CONFLICT(key) DO NOTHING")
        .bind(keys::INSTANCE_ID)
        .bind(uuid::Uuid::new_v4().to_string())
        .execute(db)
        .await
        .map_err(|e| e.to_string())?;
    AppConfig::get_in(db, keys::INSTANCE_ID)
        .await?
        .ok_or_else(|| "the instance id was not stored".to_string())
}

/// The transfer records a backend keeps across restarts, in Soulful's database.
#[cfg(feature = "server")]
pub fn transfer_book() -> Arc<dyn soulbeet::TransferBook> {
    Arc::new(crate::ledger::transfer_book::SqliteTransferBook::new(
        (*crate::db::DB).clone(),
    ))
}

/// `backend`, built for `id`, when it goes by `id`: a backend is kept only under its own id.
#[cfg(feature = "server")]
fn answering_to(
    id: &str,
    backend: Arc<dyn DownloadBackend>,
) -> Result<Arc<dyn DownloadBackend>, BackendLookupError> {
    match backend.id() {
        named if named == id => Ok(backend),
        named => Err(BackendLookupError::Misnamed {
            id: id.to_string(),
            named,
        }),
    }
}

/// Where download backends are looked up by id, so tests answer with stubs.
#[cfg(feature = "server")]
#[async_trait::async_trait]
pub trait Backends: Send + Sync {
    async fn get(&self, id: &str) -> Result<Arc<dyn DownloadBackend>, BackendLookupError>;
}

/// The backends the server is configured with.
#[cfg(feature = "server")]
pub struct Registry;

#[cfg(feature = "server")]
#[async_trait::async_trait]
impl Backends for Registry {
    async fn get(&self, id: &str) -> Result<Arc<dyn DownloadBackend>, BackendLookupError> {
        download_backend(Some(id)).await
    }
}

/// Backends looked up through `backends`, each id once: a later call for the same id gets the
/// first answer, error included.
#[cfg(feature = "server")]
pub struct BackendCache<'a> {
    backends: &'a dyn Backends,
    found: HashMap<String, Result<Arc<dyn DownloadBackend>, BackendLookupError>>,
}

#[cfg(feature = "server")]
impl<'a> BackendCache<'a> {
    pub fn new(backends: &'a dyn Backends) -> Self {
        Self {
            backends,
            found: HashMap::new(),
        }
    }

    pub async fn get(&mut self, id: &str) -> Result<Arc<dyn DownloadBackend>, BackendLookupError> {
        if let Some(found) = self.found.get(id) {
            return found.clone();
        }
        let found = self.backends.get(id).await;
        self.found.insert(id.to_string(), found.clone());
        found
    }
}

/// Starts what imports ask in place of MusicBrainz. Without it beets asks MusicBrainz itself.
#[cfg(feature = "server")]
fn answer_imports() -> Option<SocketAddr> {
    let started = lookups::start(Box::new(|| local_catalog().map(|held| held as _)));
    started
        .inspect_err(|e| tracing::warn!("Imports ask MusicBrainz themselves: {e}"))
        .ok()
}

#[cfg(feature = "server")]
fn init_importer(id: &str) -> Result<Arc<dyn MusicImporter>, String> {
    match id {
        importers::BEETS => {
            // Named in full: `AppConfig` here is the database-backed settings.
            let config = &crate::config::CONFIG;
            Ok(Arc::new(BeetsImporter::new(BeetsSettings {
                config: config.beets_config().clone(),
                config_overlay: config.beets_config_overlay().map(Path::to_path_buf),
                beet: config.beet_bin().to_path_buf(),
                python: config.beets_python().map(Path::to_path_buf),
                libraries: beets_libraries(config.database_url())?,
                limits: Default::default(),
                musicbrainz: answer_imports(),
            })))
        }
        _ => Err(format!("Unknown importer: {}", id)),
    }
}

/// The folder of the beets library databases: `beets-libraries` next to the
/// database file `database_url` names, as `secret.key` is, so they sit with
/// Soulbeet's own data and not on the music's disk, often a network share
/// that SQLite cannot lock. A relative database path is read against the
/// working directory.
#[cfg(feature = "server")]
fn beets_libraries(database_url: &str) -> Result<PathBuf, String> {
    crate::db::database_file(database_url)
        .and_then(Path::parent)
        .map(|dir| dir.join("beets-libraries"))
        .ok_or_else(|| {
            format!(
                "DATABASE_URL '{database_url}' names no database file to keep the beets \
                 libraries next to"
            )
        })
}

#[cfg(feature = "server")]
pub async fn music_importer(id: Option<&str>) -> Result<Arc<dyn MusicImporter>, String> {
    let requested = id.unwrap_or(importers::BEETS);

    if let Some(importer) = MUSIC_IMPORTERS.read().await.get(requested) {
        return Ok(importer.clone());
    }

    // Built under the write lock, so concurrent first callers share one
    // instance and its health.
    let mut importers = MUSIC_IMPORTERS.write().await;
    if let Some(importer) = importers.get(requested) {
        return Ok(importer.clone());
    }
    let importer = init_importer(requested)?;
    importers.insert(requested.to_string(), importer.clone());
    Ok(importer)
}

/// Why no Navidrome client could be made for a user.
#[cfg(feature = "server")]
#[derive(Debug)]
pub enum NavidromeLookupError {
    /// Soulful's database could not be read.
    Database(String),
    /// The user row is gone.
    UserNotFound,
    /// No Navidrome password is stored for this user.
    NotLinked,
    /// The stored password cannot be decrypted (SECRET_KEY changed).
    PasswordUnreadable,
    /// NAVIDROME_URL is not set.
    NoServer,
    Client(soulbeet::NavidromeError),
}

#[cfg(feature = "server")]
impl std::fmt::Display for NavidromeLookupError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NavidromeLookupError::Database(e) => f.write_str(e),
            NavidromeLookupError::UserNotFound => f.write_str("User not found"),
            NavidromeLookupError::NotLinked => f.write_str("Navidrome not configured for user"),
            NavidromeLookupError::PasswordUnreadable => f.write_str(STORED_PASSWORD_UNREADABLE),
            NavidromeLookupError::NoServer => {
                f.write_str("NAVIDROME_URL environment variable not set")
            }
            NavidromeLookupError::Client(e) => write!(f, "{e}"),
        }
    }
}

#[cfg(feature = "server")]
impl From<NavidromeLookupError> for String {
    fn from(e: NavidromeLookupError) -> String {
        e.to_string()
    }
}

#[cfg(feature = "server")]
impl NavidromeLookupError {
    /// This lookup error as the failure of `stage`, shown as `message`.
    pub fn failure(&self, stage: Stage, message: impl Into<String>) -> Failure {
        let not_linked = |message: String, action| {
            Failure::new(
                FailureCode::NavidromeNotLinked,
                stage,
                RetryAdvice::NeedsUser,
                message,
            )
            .with_user_action(action)
        };
        let message = message.into();
        match self {
            NavidromeLookupError::Database(e) => Failure::new(
                FailureCode::SettingsUnreadable,
                stage,
                RetryAdvice::SameSourceLater,
                message,
            )
            .with_cause(Service::Database, None, e.clone()),
            NavidromeLookupError::UserNotFound
            | NavidromeLookupError::NotLinked
            | NavidromeLookupError::PasswordUnreadable => {
                not_linked(message, soulbeet::navidrome::relink_navidrome())
            }
            NavidromeLookupError::NoServer => {
                not_linked(message, soulbeet::navidrome::configure_navidrome())
            }
            NavidromeLookupError::Client(e) => e.failure(stage, message),
        }
    }
}

#[cfg(feature = "server")]
pub(crate) async fn build_navidrome_client_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    user: &crate::models::user::User,
    url: Option<&str>,
    proxy_user_header: Option<&str>,
) -> Result<NavidromeClient, NavidromeLookupError> {
    let url = url.ok_or(NavidromeLookupError::NoServer)?;
    let proxy_header = proxy_user_header.map(str::trim).filter(|h| !h.is_empty());
    let password = match stored_password_in(db, key, user).await {
        Ok(password) => Some(password),
        Err(NavidromeLookupError::NotLinked) if proxy_header.is_some() => None,
        Err(e) => return Err(e),
    };

    crate::server_fns::auth::build_navidrome_client_for_user(
        url,
        &user.username,
        password.as_deref(),
        proxy_header,
    )
    .map_err(NavidromeLookupError::Client)
}

#[cfg(feature = "server")]
pub async fn navidrome_client_for_user(
    user_id: &str,
) -> Result<Arc<NavidromeClient>, NavidromeLookupError> {
    // Check cache first
    if let Some(client) = NAVIDROME_CLIENTS.read().await.get(user_id) {
        return Ok(client.clone());
    }

    let user = crate::models::user::User::find_by_id(user_id)
        .await
        .map_err(NavidromeLookupError::Database)?
        .ok_or(NavidromeLookupError::UserNotFound)?;

    let mut client = build_navidrome_client_in(
        &crate::db::DB,
        crate::secret_key::current(),
        &user,
        crate::config::CONFIG.navidrome_url(),
        crate::config::CONFIG.navidrome_proxy_user_header(),
    )
    .await?;

    // Keep service account changes and listener cache insertion in the same order.
    let mut service = NAVIDROME_ADMIN_CLIENT.lock().await;
    if let Err(e) = load_navidrome_admin_client(&mut service).await {
        tracing::warn!("Could not load the Navidrome library lookup account: {e}");
        return Ok(Arc::new(client));
    }
    if let Some((_, lookup)) = service.as_ref() {
        client = client
            .with_library_lookup(lookup.clone())
            .map_err(NavidromeLookupError::Client)?;
    }
    let mut clients = NAVIDROME_CLIENTS.write().await;
    Ok(clients
        .entry(user_id.to_string())
        .or_insert_with(|| Arc::new(client))
        .clone())
}

#[cfg(feature = "server")]
pub(crate) async fn build_navidrome_admin_client_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    url: Option<&str>,
) -> Result<Option<(String, NavidromeClient)>, NavidromeLookupError> {
    let username = AppConfig::get_in(db, keys::NAVIDROME_ADMIN_USERNAME)
        .await
        .map_err(NavidromeLookupError::Database)?
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let encrypted = AppConfig::get_in(db, keys::NAVIDROME_ADMIN_PASSWORD)
        .await
        .map_err(NavidromeLookupError::Database)?
        .filter(|s| !s.trim().is_empty());
    let (Some(username), Some(encrypted)) = (username, encrypted) else {
        return Ok(None);
    };
    let url = url.ok_or(NavidromeLookupError::NoServer)?;
    let password = crate::crypto::decrypt(key, &encrypted)
        .map_err(|_| NavidromeLookupError::PasswordUnreadable)?;
    let client = soulbeet::NavidromeClientBuilder::new()
        .base_url(url)
        .username(&username)
        .password(&password)
        .build()
        .map_err(NavidromeLookupError::Client)?;
    Ok(Some((username, client)))
}

#[cfg(feature = "server")]
pub async fn navidrome_admin_client_in(
    db: &sqlx::SqlitePool,
) -> Result<Option<(String, Arc<NavidromeClient>)>, NavidromeLookupError> {
    build_navidrome_admin_client_in(
        db,
        crate::secret_key::current(),
        crate::config::CONFIG.navidrome_url(),
    )
    .await
    .map(|opt| opt.map(|(u, c)| (u, Arc::new(c))))
}

#[cfg(feature = "server")]
pub async fn navidrome_admin_client(
) -> Result<Option<(String, Arc<NavidromeClient>)>, NavidromeLookupError> {
    let mut service = NAVIDROME_ADMIN_CLIENT.lock().await;
    load_navidrome_admin_client(&mut service).await?;
    Ok(service.clone())
}

#[cfg(feature = "server")]
async fn load_navidrome_admin_client(
    service: &mut Option<NavidromeAdminClient>,
) -> Result<(), NavidromeLookupError> {
    if service.is_none() {
        bootstrap_navidrome_admin_from_env().await;
        *service = navidrome_admin_client_in(&crate::db::DB).await?;
    }
    Ok(())
}

#[cfg(feature = "server")]
pub async fn evict_navidrome_admin_client() {
    // Listener clients retain the service account and catalogs retain resolved roots.
    let mut service = NAVIDROME_ADMIN_CLIENT.lock().await;
    *service = None;
    NAVIDROME_CLIENTS.write().await.clear();
    crate::core::catalog::invalidate_all_user_catalog_caches();
}

#[cfg(feature = "server")]
pub const STORED_PASSWORD_UNREADABLE: &str = "The stored Navidrome password cannot be decrypted, probably because SECRET_KEY changed. Enter it again under Connect Navidrome in Settings > Account.";

/// The user's stored Navidrome password. One that cannot be decrypted
/// (SECRET_KEY changed) marks the user to enter it again, once: a user
/// already marked is not marked or logged again.
#[cfg(feature = "server")]
pub(crate) async fn stored_password_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    user: &crate::models::user::User,
) -> Result<String, NavidromeLookupError> {
    let encrypted = user
        .navidrome_token
        .as_deref()
        .ok_or(NavidromeLookupError::NotLinked)?;
    if let Ok(password) = crate::crypto::decrypt(key, encrypted) {
        return Ok(password);
    }
    if user.navidrome_status != shared::system::NavidromeStatus::InvalidCredentials.as_str() {
        tracing::warn!(
            "Stored Navidrome password of user {} cannot be decrypted; they are asked to enter it again",
            user.id
        );
        if let Err(e) = mark_password_unreadable(db, &user.id, encrypted).await {
            tracing::warn!(
                "Could not mark user {} to enter their Navidrome password again: {e}",
                user.id
            );
        }
    }
    Err(NavidromeLookupError::PasswordUnreadable)
}

/// Stores again under the key in use every Navidrome password that only an
/// earlier key reads: one an install stored without `SECRET_KEY` (under the
/// built-in key) or under a `SECRET_KEY` too short to be used now. Those keys
/// sign nothing any more, so this keeps every user linked without keeping a
/// weakness: anyone who could read the database could already read these.
/// Run at startup, before anything reads a stored password.
#[cfg(feature = "server")]
pub async fn store_passwords_under_the_current_key() {
    let key = crate::secret_key::current();
    match passwords_under_current_key_in(&crate::db::DB, key, crate::secret_key::earlier()).await {
        Ok(0) => {}
        Ok(n) => {
            tracing::info!("Stored {n} Navidrome password(s) again under the secret key in use")
        }
        Err(e) => tracing::warn!(
            "Could not store Navidrome passwords again under the secret key in use: {e}"
        ),
    }
    bootstrap_slskd_from_env().await;
    bootstrap_navidrome_admin_from_env().await;
    log_data_storage_warning_once();
}

/// `store_passwords_under_the_current_key` on `db`: how many it stored again.
#[cfg(feature = "server")]
pub(crate) async fn passwords_under_current_key_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    earlier: &[crate::secret_key::SecretKey],
) -> Result<usize, String> {
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT id, navidrome_token FROM users WHERE navidrome_token IS NOT NULL")
            .fetch_all(db)
            .await
            .map_err(|e| e.to_string())?;
    let mut stored = 0;
    for (id, token) in rows {
        if crate::crypto::decrypt(key, &token).is_ok() {
            continue;
        }
        let Some(password) = earlier
            .iter()
            .find_map(|old| crate::crypto::decrypt(old, &token).ok())
        else {
            continue;
        };
        let again = crate::crypto::encrypt(key, &password)?;
        // Only the token read: a sign-in meanwhile stored a newer one.
        sqlx::query("UPDATE users SET navidrome_token = ? WHERE id = ? AND navidrome_token = ?")
            .bind(&again)
            .bind(&id)
            .bind(&token)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?;
        stored += 1;
    }
    if let Some(admin_cipher) = AppConfig::get_in(db, keys::NAVIDROME_ADMIN_PASSWORD).await? {
        if crate::crypto::decrypt(key, &admin_cipher).is_err() {
            if let Some(password) = earlier
                .iter()
                .find_map(|old| crate::crypto::decrypt(old, &admin_cipher).ok())
            {
                let again = crate::crypto::encrypt(key, &password)?;
                sqlx::query("UPDATE app_config SET value = ? WHERE key = ? AND value = ?")
                    .bind(&again)
                    .bind(keys::NAVIDROME_ADMIN_PASSWORD)
                    .bind(&admin_cipher)
                    .execute(db)
                    .await
                    .map_err(|e| e.to_string())?;
                stored += 1;
            }
        }
    }
    if let Some(slskd_cipher) = AppConfig::get_in(db, keys::SLSKD_API_KEY).await? {
        if crate::crypto::decrypt(key, &slskd_cipher).is_err() {
            if let Some(api_key) = earlier
                .iter()
                .find_map(|old| crate::crypto::decrypt(old, &slskd_cipher).ok())
            {
                let again = crate::crypto::encrypt(key, &api_key)?;
                sqlx::query("UPDATE app_config SET value = ? WHERE key = ? AND value = ?")
                    .bind(&again)
                    .bind(keys::SLSKD_API_KEY)
                    .bind(&slskd_cipher)
                    .execute(db)
                    .await
                    .map_err(|e| e.to_string())?;
                stored += 1;
            }
        }
    }
    if let Some(vapid_cipher) = AppConfig::get_in(db, keys::WEB_PUSH_VAPID_PRIVATE_KEY).await? {
        if crate::crypto::decrypt(key, &vapid_cipher).is_err() {
            if let Some(pem) = earlier
                .iter()
                .find_map(|old| crate::crypto::decrypt(old, &vapid_cipher).ok())
            {
                let again = crate::crypto::encrypt(key, &pem)?;
                sqlx::query("UPDATE app_config SET value = ? WHERE key = ? AND value = ?")
                    .bind(&again)
                    .bind(keys::WEB_PUSH_VAPID_PRIVATE_KEY)
                    .bind(&vapid_cipher)
                    .execute(db)
                    .await
                    .map_err(|e| e.to_string())?;
                stored += 1;
            }
        }
    }
    Ok(stored)
}

/// Keeps the undecryptable token and asks the user to enter their Navidrome
/// password again.
#[cfg(feature = "server")]
pub(crate) async fn mark_password_unreadable(
    db: &sqlx::SqlitePool,
    user_id: &str,
    encrypted_token: &str,
) -> Result<(), String> {
    crate::models::user::User::update_navidrome_token_in(
        db,
        user_id,
        Some(encrypted_token),
        shared::system::NavidromeStatus::InvalidCredentials.as_str(),
    )
    .await?;
    crate::models::user_settings::UserSettings::reset_navidrome_banner_in(db, user_id).await
}

#[cfg(feature = "server")]
pub async fn evict_navidrome_client(user_id: &str) {
    NAVIDROME_CLIENTS.write().await.remove(user_id);
    crate::core::catalog::invalidate_user_catalog_cache(user_id);
}

#[cfg(feature = "server")]
pub async fn reload_providers() {
    // The form saved changes only slskd's settings: the other backends keep running.
    reload_download_backend(downloaders::SLSKD).await;
    // MUSIC_IMPORTERS stays: importers are built from the environment only,
    // and dropping one would drop its cached health.
    evict_navidrome_admin_client().await;
}

#[cfg(feature = "server")]
async fn slskd_settings() -> Result<(Option<String>, Option<String>), String> {
    bootstrap_slskd_from_env().await;
    // Read the URL and key from the same version of the connection during setup changes.
    let mut tx = crate::db::DB.begin().await.map_err(|e| e.to_string())?;
    let url = AppConfig::get_in(&mut *tx, keys::SLSKD_URL).await?;
    let api_key = AppConfig::get_in(&mut *tx, keys::SLSKD_API_KEY)
        .await?
        .map(|stored| {
            crate::server_fns::settings::decrypt_slskd_api_key(
                crate::secret_key::current(),
                &stored,
            )
        });
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok((url, api_key))
}

#[cfg(feature = "server")]
async fn configured_slskd() -> Option<(String, String)> {
    let (url, key) = slskd_settings().await.ok()?;
    let (url, key) = (url?, key?);
    (!url.trim().is_empty() && !key.trim().is_empty()).then_some((url, key))
}

/// Client bootstrap advertises acquisition when any enabled source has its settings.
#[cfg(feature = "server")]
pub async fn can_acquire_and_play() -> bool {
    for meta in enabled_download_backends().await {
        let configured = match meta.id {
            downloaders::SLSKD => configured_slskd().await.is_some(),
            downloaders::AIRDCPP => airdcpp_connection().await.is_ok(),
            _ => true,
        };
        if configured {
            return true;
        }
    }
    false
}

/// Serialize first setup against other requests and settings edits. Existing installs
/// keep their settings. A new install commits both fields and the marker together.
#[cfg(feature = "server")]
async fn begin_env_bootstrap(
    db: &sqlx::SqlitePool,
    primary: &str,
    marker: &str,
) -> Result<Option<sqlx::Transaction<'static, sqlx::Sqlite>>, String> {
    // Bootstrap also runs on ordinary reads. Avoid a writer lock after first setup.
    if AppConfig::get_in(db, marker).await?.as_deref() == Some("true") {
        return Ok(None);
    }

    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;
    if AppConfig::get_in(&mut *tx, marker).await?.as_deref() == Some("true") {
        return Ok(None);
    }
    if AppConfig::get_in(&mut *tx, primary)
        .await?
        .is_some_and(|v| !v.trim().is_empty())
    {
        AppConfig::set_in(&mut *tx, marker, "true").await?;
        tx.commit().await.map_err(|e| e.to_string())?;
        return Ok(None);
    }
    Ok(Some(tx))
}

/// Sentinel key tracking whether `SLSKD_URL` / `SLSKD_API_KEY` env bootstrap has run.
#[cfg(feature = "server")]
pub(crate) const SLSKD_ENV_BOOTSTRAPPED_KEY: &str = "slskd_env_bootstrapped";

/// Bootstraps initial `slskd_url` (and optional `slskd_api_key`) into `app_config`
/// from `SLSKD_URL` / `SLSKD_API_KEY` environment variables when `slskd_url` is not
/// yet configured. Runs at most once per database so admins can edit or clear the
/// values in Settings afterwards.
#[cfg(feature = "server")]
pub async fn bootstrap_slskd_from_env() {
    let env_url = std::env::var("SLSKD_URL").ok();
    let env_api_key = std::env::var("SLSKD_API_KEY").ok();
    if let Err(e) = bootstrap_slskd_from_env_in(
        &crate::db::DB,
        crate::secret_key::current(),
        env_url.as_deref(),
        env_api_key.as_deref(),
    )
    .await
    {
        tracing::warn!("Could not bootstrap slskd settings from environment: {e}");
    }
}

#[cfg(feature = "server")]
pub(crate) async fn bootstrap_slskd_from_env_in(
    db: &sqlx::SqlitePool,
    secret_key: &crate::secret_key::SecretKey,
    env_url: Option<&str>,
    env_api_key: Option<&str>,
) -> Result<bool, String> {
    let url = env_url.map(str::trim).filter(|s| !s.is_empty());
    let api_key = env_api_key.map(str::trim).filter(|s| !s.is_empty());
    let Some(url) = url else {
        return Ok(false);
    };

    let Some(mut tx) = begin_env_bootstrap(db, keys::SLSKD_URL, SLSKD_ENV_BOOTSTRAPPED_KEY).await?
    else {
        return Ok(false);
    };

    // A typo on first launch must not consume the one-time setup. Validate
    // only when seeding, so an old environment cannot break saved settings.
    let url = crate::server_fns::settings::validate_slskd_url(url)?;
    AppConfig::set_in(&mut *tx, keys::SLSKD_URL, &url).await?;
    if let Some(key) = api_key {
        let existing_key = AppConfig::get_in(&mut *tx, keys::SLSKD_API_KEY).await?;
        if existing_key.as_deref().is_none_or(|v| v.trim().is_empty()) {
            let encrypted = crate::crypto::encrypt(secret_key, key)?;
            AppConfig::set_in(&mut *tx, keys::SLSKD_API_KEY, &encrypted).await?;
        }
    }
    AppConfig::set_in(&mut *tx, SLSKD_ENV_BOOTSTRAPPED_KEY, "true").await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    tracing::info!(
        "Bootstrapped slskd connection from SLSKD_URL environment variable (editable in Settings > Connections)"
    );
    Ok(true)
}

/// Sentinel key tracking whether `NAVIDROME_ADMIN_USER` / `NAVIDROME_ADMIN_PASSWORD` env
/// bootstrap has run.
#[cfg(feature = "server")]
pub(crate) const NAVIDROME_ADMIN_ENV_BOOTSTRAPPED_KEY: &str = "navidrome_admin_env_bootstrapped";

/// Bootstraps initial Navidrome admin service credentials into `app_config` from
/// `NAVIDROME_ADMIN_USER` / `NAVIDROME_ADMIN_PASSWORD` when not yet configured.
/// Runs at most once per database so admins can edit or clear the values in Settings afterwards.
#[cfg(feature = "server")]
pub async fn bootstrap_navidrome_admin_from_env() {
    let env_user = std::env::var("NAVIDROME_ADMIN_USER").ok();
    let env_password = std::env::var("NAVIDROME_ADMIN_PASSWORD").ok();
    if let Err(e) = bootstrap_navidrome_admin_from_env_in(
        &crate::db::DB,
        crate::secret_key::current(),
        env_user.as_deref(),
        env_password.as_deref(),
    )
    .await
    {
        tracing::warn!("Could not bootstrap Navidrome admin service account from environment: {e}");
    }
}

#[cfg(feature = "server")]
pub(crate) async fn bootstrap_navidrome_admin_from_env_in(
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    env_user: Option<&str>,
    env_password: Option<&str>,
) -> Result<bool, String> {
    let user = env_user.map(str::trim).filter(|s| !s.is_empty());
    let password = env_password.filter(|s| !s.is_empty());
    let (Some(user), Some(password)) = (user, password) else {
        return Ok(false);
    };

    let Some(mut tx) = begin_env_bootstrap(
        db,
        keys::NAVIDROME_ADMIN_USERNAME,
        NAVIDROME_ADMIN_ENV_BOOTSTRAPPED_KEY,
    )
    .await?
    else {
        return Ok(false);
    };

    let encrypted = crate::crypto::encrypt(key, password)?;
    AppConfig::set_in(&mut *tx, keys::NAVIDROME_ADMIN_USERNAME, user).await?;
    AppConfig::set_in(&mut *tx, keys::NAVIDROME_ADMIN_PASSWORD, &encrypted).await?;
    AppConfig::set_in(&mut *tx, NAVIDROME_ADMIN_ENV_BOOTSTRAPPED_KEY, "true").await?;
    tx.commit().await.map_err(|e| e.to_string())?;
    tracing::info!(
        "Bootstrapped Navidrome admin service account '{user}' from NAVIDROME_ADMIN_USER environment variable (editable in Settings > Connections)"
    );
    Ok(true)
}

/// Linux `statfs.f_type` magic numbers for network filesystems where SQLite locking
/// is unreliable.
#[cfg(feature = "server")]
pub const NFS_SUPER_MAGIC: u64 = 0x6969;
#[cfg(feature = "server")]
pub const SMB_SUPER_MAGIC: u64 = 0x517b;
#[cfg(feature = "server")]
pub const CIFS_SUPER_MAGIC: u64 = 0xff53_4d42;
#[cfg(feature = "server")]
pub const SMB2_SUPER_MAGIC: u64 = 0xfe53_4d42;
#[cfg(feature = "server")]
pub const FUSE_SUPER_MAGIC: u64 = 0x6573_5546;

/// Whether a data directory filesystem is safe for SQLite (`Local`) or backed by
/// network storage (`Network`).
#[cfg(feature = "server")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DataFsKind {
    Local,
    Network(&'static str),
}

/// Classifies a Linux `statfs.f_type` magic value (and optional `/proc/mounts`
/// filesystem type for FUSE mounts) as local or network storage.
#[cfg(feature = "server")]
pub fn classify_data_fs(f_type: u64, mount_fstype: Option<&str>) -> DataFsKind {
    match f_type & 0xffff_ffff {
        NFS_SUPER_MAGIC => DataFsKind::Network("NFS"),
        SMB_SUPER_MAGIC => DataFsKind::Network("SMB"),
        CIFS_SUPER_MAGIC => DataFsKind::Network("CIFS/SMB"),
        SMB2_SUPER_MAGIC => DataFsKind::Network("SMB2/3"),
        FUSE_SUPER_MAGIC => {
            if let Some(fstype) = mount_fstype {
                let lower = fstype.to_ascii_lowercase();
                let is_remote = [
                    "sshfs",
                    "rclone",
                    "s3fs",
                    "gcsfuse",
                    "gluster",
                    "ceph",
                    "davfs",
                    "cifs",
                    "smb",
                    "nfs",
                    "ftp",
                    "curlftpfs",
                    "webdav",
                    "afp",
                ]
                .iter()
                .any(|needle| lower.contains(needle));
                if is_remote {
                    return DataFsKind::Network("remote FUSE");
                }
            }
            DataFsKind::Local
        }
        _ => DataFsKind::Local,
    }
}

/// Unescapes octal sequences (`\040`, `\011`, `\012`, `\134`) used in `/proc/mounts`.
#[cfg(feature = "server")]
fn unescape_proc_mount_path(raw: &str) -> String {
    raw.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

/// Returns the filesystem type string from `/proc/mounts` for the deepest mountpoint
/// containing `path`.
#[cfg(feature = "server")]
pub(crate) fn mount_fstype_from_proc_mounts(proc_mounts: &str, path: &Path) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for line in proc_mounts.lines() {
        let mut fields = line.split_whitespace();
        let Some(_source) = fields.next() else {
            continue;
        };
        let Some(raw_mount) = fields.next() else {
            continue;
        };
        let Some(fstype) = fields.next() else {
            continue;
        };
        let mount_path = PathBuf::from(unescape_proc_mount_path(raw_mount));
        if path == mount_path || path.starts_with(&mount_path) {
            let len = mount_path.as_os_str().len();
            if best.as_ref().is_none_or(|(best_len, _)| len > *best_len) {
                best = Some((len, fstype.to_string()));
            }
        }
    }
    best.map(|(_, fstype)| fstype)
}

/// Inspects the filesystem backing `dir` using Linux `statfs` and `/proc/mounts`.
#[cfg(all(feature = "server", target_os = "linux"))]
pub(crate) fn inspect_data_dir_fs(dir: &Path) -> Option<(DataFsKind, String)> {
    let stat = rustix::fs::statfs(dir).ok()?;
    let magic = (stat.f_type as u64) & 0xffff_ffff;
    let canonical = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let mount_fstype = std::fs::read_to_string("/proc/mounts")
        .ok()
        .and_then(|content| mount_fstype_from_proc_mounts(&content, &canonical));
    let kind = classify_data_fs(magic, mount_fstype.as_deref());
    let label = mount_fstype.unwrap_or_else(|| format!("0x{magic:x}"));
    Some((kind, label))
}

#[cfg(all(feature = "server", not(target_os = "linux")))]
pub(crate) fn inspect_data_dir_fs(_dir: &Path) -> Option<(DataFsKind, String)> {
    None
}

/// Directory containing Soulbeet's SQLite database and `beets-libraries`.
#[cfg(feature = "server")]
pub(crate) fn data_dir_for_database_url(database_url: &str) -> Option<PathBuf> {
    let file = crate::db::database_file(database_url)?;
    let parent = file.parent()?;
    if parent.as_os_str().is_empty() {
        Some(PathBuf::from("."))
    } else {
        Some(parent.to_path_buf())
    }
}

/// Logs an actionable startup warning once if the `/data` directory sits on NFS/SMB
/// or remote FUSE storage.
#[cfg(feature = "server")]
pub fn log_data_storage_warning_once() {
    static LOGGED: std::sync::Once = std::sync::Once::new();
    LOGGED.call_once(|| {
        let Some(dir) = data_dir_for_database_url(crate::config::CONFIG.database_url()) else {
            return;
        };
        if let Some((DataFsKind::Network(label), raw_fstype)) = inspect_data_dir_fs(&dir) {
            tracing::warn!(
                "Soulbeet data directory {} is mounted on {} ({}). SQLite databases (soulbeet.db and beets libraries) risk locking errors or corruption on NFS/SMB shares. Move /data to a local disk; your /music folder can stay on network storage.",
                dir.display(),
                label,
                raw_fstype
            );
        }
    });
}

#[cfg(feature = "server")]
const STORAGE_HEALTH_TTL: std::time::Duration = std::time::Duration::from_secs(60);

#[cfg(feature = "server")]
static STORAGE_HEALTH_CACHE: LazyLock<RwLock<Option<(std::time::Instant, StorageHealth)>>> =
    LazyLock::new(|| RwLock::new(None));

#[cfg(feature = "server")]
static STORAGE_HEALTH_REFRESH: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));

#[cfg(feature = "server")]
async fn invalidate_storage_health_cache() {
    let _refresh_guard = STORAGE_HEALTH_REFRESH.lock().await;
    *STORAGE_HEALTH_CACHE.write().await = None;
}

/// RAII guard for the temporary probe folder created inside `DOWNLOAD_PATH`.
/// Ensures the folder is removed on drop (including task cancellation) if async
/// cleanup has not already succeeded.
#[cfg(feature = "server")]
struct ProbeDirGuard(Option<PathBuf>);

#[cfg(feature = "server")]
impl ProbeDirGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    async fn remove(mut self) {
        if let Some(path) = self.0.as_ref() {
            if tokio::fs::remove_dir(path).await.is_ok() {
                self.0 = None;
            }
        }
    }
}

#[cfg(feature = "server")]
impl Drop for ProbeDirGuard {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_dir(path);
        }
    }
}

#[cfg(feature = "server")]
async fn cached_storage_health_with<F, Fut>(
    cache: &RwLock<Option<(std::time::Instant, StorageHealth)>>,
    refresh_lock: &tokio::sync::Mutex<()>,
    ttl: std::time::Duration,
    probe: F,
) -> StorageHealth
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = StorageHealth>,
{
    {
        let cached = cache.read().await;
        if let Some((at, health)) = &*cached {
            if at.elapsed() < ttl {
                return health.clone();
            }
        }
    }

    let _refresh_guard = refresh_lock.lock().await;
    {
        let cached = cache.read().await;
        if let Some((at, health)) = &*cached {
            if at.elapsed() < ttl {
                return health.clone();
            }
        }
    }

    let health = probe().await;
    *cache.write().await = Some((std::time::Instant::now(), health.clone()));
    health
}

#[cfg(feature = "server")]
static STORAGE_HEALTH_HTTP_CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(5))
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .expect("storage health HTTP client")
});

/// Cached storage and mount diagnostics (`/data` filesystem, `DOWNLOAD_PATH` access,
/// and `slskd` download directory visibility).
#[cfg(feature = "server")]
pub async fn storage_health() -> StorageHealth {
    cached_storage_health_with(
        &STORAGE_HEALTH_CACHE,
        &STORAGE_HEALTH_REFRESH,
        STORAGE_HEALTH_TTL,
        || async {
            let connection = if switched_on(&crate::db::DB, &shared::backends::SLSKD)
                .await
                .is_ok()
            {
                configured_slskd().await
            } else {
                None
            };
            let slskd = connection
                .as_ref()
                .map(|(url, key)| (url.trim(), key.trim()));
            let data_dir = data_dir_for_database_url(crate::config::CONFIG.database_url());
            let download_path = crate::config::CONFIG.download_path().clone();

            probe_storage_health(data_dir.as_deref(), &download_path, slskd).await
        },
    )
    .await
}

/// Checks whether a slskd `GET /api/v0/files/downloads/directories` JSON response
/// contains `probe_name`. Returns `None` if the JSON shape is unrecognized so we
/// avoid false positives against older/custom slskd versions.
#[cfg(feature = "server")]
pub(crate) fn slskd_listing_contains_dir(
    json: &serde_json::Value,
    probe_name: &str,
) -> Option<bool> {
    let entries = json
        .as_array()
        .or_else(|| json.get("directories").and_then(serde_json::Value::as_array))?;

    let slash_suffix = format!("/{probe_name}");
    let backslash_suffix = format!("\\{probe_name}");
    let found = entries.iter().any(|entry| {
        entry.get("name").and_then(serde_json::Value::as_str) == Some(probe_name)
            || entry
                .get("fullName")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|full| {
                    full == probe_name
                        || full.ends_with(&slash_suffix)
                        || full.ends_with(&backslash_suffix)
                })
    });
    Some(found)
}

/// Runs storage probes against `data_dir`, `download_path`, and optionally a live
/// `slskd` server `(base_url, api_key)`.
#[cfg(feature = "server")]
pub(crate) async fn probe_storage_health(
    data_dir: Option<&Path>,
    download_path: &Path,
    slskd: Option<(&str, &str)>,
) -> StorageHealth {
    let mut issues = Vec::new();
    let mut facts = Vec::new();

    // 1. Check /data filesystem type on Linux.
    if let Some(dir) = data_dir {
        facts.push(("Data path".to_string(), dir.display().to_string()));
        if let Some((kind, raw_fstype)) = inspect_data_dir_fs(dir) {
            match kind {
                DataFsKind::Network(label) => {
                    facts.push((
                        "Data filesystem".to_string(),
                        format!("{raw_fstype} ({label})"),
                    ));
                    issues.push(HealthIssue {
                        severity: HealthLevel::Degraded,
                        title: format!("Data directory is on {label} network storage"),
                        detail: format!(
                            "{} is mounted on {label} ({raw_fstype}). SQLite databases (soulbeet.db and beets libraries) risk locking errors or corruption on network filesystems. Move /data to a local disk; your /music folder can stay on network storage.",
                            dir.display()
                        ),
                    });
                }
                DataFsKind::Local => {
                    facts.push(("Data filesystem".to_string(), raw_fstype));
                }
            }
        }
    }

    // 2. Check DOWNLOAD_PATH exists, is a directory, and is readable + writable.
    facts.push((
        "Download path".to_string(),
        download_path.display().to_string(),
    ));
    let mut probe_dir_created: Option<(String, ProbeDirGuard)> = None;
    match tokio::fs::metadata(download_path).await {
        Err(e) => {
            issues.push(HealthIssue {
                severity: HealthLevel::Broken,
                title: "DOWNLOAD_PATH is missing or unreachable".to_string(),
                detail: format!(
                    "Soulbeet cannot access DOWNLOAD_PATH at {} ({e}). Mount your downloads volume into the Soulbeet container.",
                    download_path.display()
                ),
            });
        }
        Ok(meta) if !meta.is_dir() => {
            issues.push(HealthIssue {
                severity: HealthLevel::Broken,
                title: "DOWNLOAD_PATH is not a directory".to_string(),
                detail: format!(
                    "DOWNLOAD_PATH ({}) points to a file instead of a directory.",
                    download_path.display()
                ),
            });
        }
        Ok(_) => {
            if let Err(e) = tokio::fs::read_dir(download_path).await {
                issues.push(HealthIssue {
                    severity: HealthLevel::Broken,
                    title: "DOWNLOAD_PATH is not readable".to_string(),
                    detail: format!(
                        "Soulbeet cannot read DOWNLOAD_PATH at {} ({e}). Check container volume permissions.",
                        download_path.display()
                    ),
                });
            } else {
                let probe_name = format!(".soulbeet-probe-{}", uuid::Uuid::new_v4().simple());
                let probe_path = download_path.join(&probe_name);
                match tokio::fs::create_dir(&probe_path).await {
                    Ok(()) => {
                        probe_dir_created = Some((probe_name, ProbeDirGuard::new(probe_path)));
                    }
                    Err(e) => {
                        issues.push(HealthIssue {
                            severity: HealthLevel::Broken,
                            title: "DOWNLOAD_PATH is not writable".to_string(),
                            detail: format!(
                                "Soulbeet cannot write to DOWNLOAD_PATH at {} ({e}). Check container volume permissions so downloads can be staged and cleaned up.",
                                download_path.display()
                            ),
                        });
                    }
                }
            }
        }
    }

    // 3. Check slskd's downloads directory visibility while the probe folder exists.
    if let (Some((probe_name, probe_guard)), Some((base_url, api_key))) =
        (probe_dir_created.take(), slskd)
    {
        let client = &*STORAGE_HEALTH_HTTP_CLIENT;
        let trimmed = base_url.trim_end_matches('/');
        let options_fut = async {
            let resp = client
                .get(format!("{trimmed}/api/v0/options"))
                .header("X-API-Key", api_key)
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let options = resp.json::<serde_json::Value>().await.ok()?;
            options["directories"]["downloads"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let dirs_fut = async {
            let resp = client
                .get(format!(
                    "{trimmed}/api/v0/files/downloads/directories?recursive=false"
                ))
                .header("X-API-Key", api_key)
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            resp.json::<serde_json::Value>().await.ok()
        };

        let (slskd_downloads_dir, dirs_listing) = tokio::join!(options_fut, dirs_fut);
        if let Some(dir) = &slskd_downloads_dir {
            facts.push(("slskd downloads dir".to_string(), dir.clone()));
        }
        if let Some(listing) = dirs_listing {
            match slskd_listing_contains_dir(&listing, &probe_name) {
                Some(true) => {
                    facts.push((
                        "slskd volume check".to_string(),
                        "Shared mount verified".to_string(),
                    ));
                }
                Some(false) => {
                    facts.push((
                        "slskd volume check".to_string(),
                        "Volume mismatch".to_string(),
                    ));
                    let slskd_clause = match &slskd_downloads_dir {
                        Some(dir) => format!(" (configured for {dir})"),
                        None => String::new(),
                    };
                    issues.push(HealthIssue {
                        severity: HealthLevel::Degraded,
                        title: "slskd downloads volume does not match DOWNLOAD_PATH".to_string(),
                        detail: format!(
                            "Soulbeet created a test folder in {}, but slskd{slskd_clause} did not see it in its downloads directory. Transfers will fail to import until both containers bind-mount the same host folder to Soulbeet's DOWNLOAD_PATH and slskd's downloads directory.",
                            download_path.display()
                        ),
                    });
                }
                None => {}
            }
        }
        probe_guard.remove().await;
    } else if let Some((_, probe_guard)) = probe_dir_created.take() {
        probe_guard.remove().await;
    }

    let level = if issues.iter().any(|i| i.severity == HealthLevel::Broken) {
        HealthLevel::Broken
    } else if issues.iter().any(|i| i.severity == HealthLevel::Degraded) {
        HealthLevel::Degraded
    } else {
        HealthLevel::Ready
    };

    StorageHealth {
        level,
        issues,
        facts,
    }
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::db::test_db;
    use crate::security::SEEDED_ADMIN_ID;
    use crate::server_fns::download::test_support::{StubBackend, StubBackends};
    use std::collections::HashSet;

    #[tokio::test]
    async fn an_unreadable_password_marks_the_user_and_resets_the_banner() {
        let db = test_db::migrated().await;
        sqlx::query("UPDATE users SET navidrome_token = 'cipher', navidrome_status = 'connected' WHERE id = ?")
            .bind(SEEDED_ADMIN_ID)
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO user_settings (user_id, navidrome_banner_dismissed) VALUES (?, 1) ON CONFLICT(user_id) DO UPDATE SET navidrome_banner_dismissed = 1",
        )
        .bind(SEEDED_ADMIN_ID)
        .execute(&db)
        .await
        .unwrap();

        mark_password_unreadable(&db, SEEDED_ADMIN_ID, "cipher")
            .await
            .unwrap();

        let user: (Option<String>, String) =
            sqlx::query_as("SELECT navidrome_token, navidrome_status FROM users WHERE id = ?")
                .bind(SEEDED_ADMIN_ID)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(
            user,
            (
                Some("cipher".to_string()),
                "invalid_credentials".to_string()
            )
        );
        let dismissed: i64 = sqlx::query_scalar(
            "SELECT navidrome_banner_dismissed FROM user_settings WHERE user_id = ?",
        )
        .bind(SEEDED_ADMIN_ID)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(dismissed, 0);
    }

    #[tokio::test]
    async fn a_password_stored_under_the_old_built_in_key_asks_for_a_new_sign_in_once() {
        use crate::models::user::User;
        use crate::secret_key::SecretKey;

        let db = test_db::migrated().await;
        let old = SecretKey::new("secret".into());
        let generated = crate::secret_key::resolve(
            None,
            tempfile::tempdir().unwrap().path(),
            "sqlite:soulbeet.db",
        )
        .unwrap()
        .key;
        let cipher = crate::crypto::encrypt(&old, "navidrome-pw").unwrap();
        sqlx::query(
            "UPDATE users SET navidrome_token = ?, navidrome_status = 'connected' WHERE id = ?",
        )
        .bind(&cipher)
        .bind(SEEDED_ADMIN_ID)
        .execute(&db)
        .await
        .unwrap();
        let user = || async {
            User::find_by_id_in(&db, SEEDED_ADMIN_ID)
                .await
                .unwrap()
                .unwrap()
        };

        assert_eq!(
            stored_password_in(&db, &old, &user().await).await.unwrap(),
            "navidrome-pw"
        );
        assert!(matches!(
            stored_password_in(&db, &generated, &user().await).await,
            Err(NavidromeLookupError::PasswordUnreadable)
        ));
        assert_eq!(user().await.navidrome_status, "invalid_credentials");

        // Already marked: the banner the user dismissed since stays dismissed.
        sqlx::query("UPDATE user_settings SET navidrome_banner_dismissed = 1 WHERE user_id = ?")
            .bind(SEEDED_ADMIN_ID)
            .execute(&db)
            .await
            .unwrap();
        assert!(stored_password_in(&db, &generated, &user().await)
            .await
            .is_err());
        let dismissed: i64 = sqlx::query_scalar(
            "SELECT navidrome_banner_dismissed FROM user_settings WHERE user_id = ?",
        )
        .bind(SEEDED_ADMIN_ID)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(dismissed, 1);
    }

    #[tokio::test]
    async fn passwords_only_an_earlier_key_reads_are_stored_again_under_the_current_one() {
        use crate::secret_key::SecretKey;

        let db = test_db::migrated().await;
        let current = SecretKey::new("c".repeat(64));
        let earlier = [
            SecretKey::new("change-me-in-production".into()),
            SecretKey::new("secret".into()),
        ];
        let add = |id: &'static str, token: Option<String>| {
            let db = db.clone();
            async move {
                sqlx::query("INSERT INTO users (id, username, password_hash, navidrome_token) VALUES (?, ?, 'x', ?)")
                    .bind(id)
                    .bind(id)
                    .bind(token)
                    .execute(&db)
                    .await
                    .unwrap();
            }
        };
        let current_token = crate::crypto::encrypt(&current, "pw-current").unwrap();
        add(
            "built-in",
            Some(crate::crypto::encrypt(&earlier[1], "pw-built-in").unwrap()),
        )
        .await;
        add(
            "short",
            Some(crate::crypto::encrypt(&earlier[0], "pw-short").unwrap()),
        )
        .await;
        add("current", Some(current_token.clone())).await;
        add(
            "other",
            Some(crate::crypto::encrypt(&SecretKey::new("o".repeat(40)), "pw").unwrap()),
        )
        .await;
        add("unlinked", None).await;

        assert_eq!(
            passwords_under_current_key_in(&db, &current, &earlier).await,
            Ok(2)
        );

        let token = |id: &'static str| {
            let db = db.clone();
            async move {
                sqlx::query_scalar::<_, Option<String>>(
                    "SELECT navidrome_token FROM users WHERE id = ?",
                )
                .bind(id)
                .fetch_one(&db)
                .await
                .unwrap()
            }
        };
        for (id, password) in [("built-in", "pw-built-in"), ("short", "pw-short")] {
            let stored = token(id).await.unwrap();
            assert_eq!(crate::crypto::decrypt(&current, &stored).unwrap(), password);
        }
        assert_eq!(token("current").await, Some(current_token));
        assert!(crate::crypto::decrypt(&current, &token("other").await.unwrap()).is_err());
        assert_eq!(token("unlinked").await, None);
        // Nothing is left to store again.
        assert_eq!(
            passwords_under_current_key_in(&db, &current, &earlier).await,
            Ok(0)
        );
    }

    #[tokio::test]
    async fn a_user_without_a_stored_token_is_not_linked() {
        use crate::models::user::User;

        let db = test_db::migrated().await;
        sqlx::query("UPDATE users SET navidrome_token = NULL WHERE id = ?")
            .bind(SEEDED_ADMIN_ID)
            .execute(&db)
            .await
            .unwrap();
        let user = User::find_by_id_in(&db, SEEDED_ADMIN_ID)
            .await
            .unwrap()
            .unwrap();
        let key = crate::secret_key::SecretKey::new("secret".into());

        assert!(matches!(
            stored_password_in(&db, &key, &user).await,
            Err(NavidromeLookupError::NotLinked)
        ));
    }

    #[test]
    fn a_navidrome_lookup_error_names_what_to_fix() {
        use shared::failure::UserActionCode;

        let cases = [
            (
                NavidromeLookupError::Database("database is locked".into()),
                "database is locked",
                FailureCode::SettingsUnreadable,
                None,
            ),
            (
                NavidromeLookupError::UserNotFound,
                "User not found",
                FailureCode::NavidromeNotLinked,
                Some(UserActionCode::RelinkNavidrome),
            ),
            (
                NavidromeLookupError::NotLinked,
                "Navidrome not configured for user",
                FailureCode::NavidromeNotLinked,
                Some(UserActionCode::RelinkNavidrome),
            ),
            (
                NavidromeLookupError::PasswordUnreadable,
                STORED_PASSWORD_UNREADABLE,
                FailureCode::NavidromeNotLinked,
                Some(UserActionCode::RelinkNavidrome),
            ),
            (
                NavidromeLookupError::NoServer,
                "NAVIDROME_URL environment variable not set",
                FailureCode::NavidromeNotLinked,
                Some(UserActionCode::ConfigureNavidrome),
            ),
            (
                NavidromeLookupError::Client(soulbeet::NavidromeError::CircuitOpen),
                "Navidrome appears unavailable (circuit breaker open)",
                FailureCode::NavidromeCircuitOpen,
                None,
            ),
        ];
        for (e, text, code, action) in cases {
            assert_eq!(e.to_string(), text);
            let f = e.failure(Stage::LibraryCheck, "m");
            assert_eq!(f.code, code, "{e:?}");
            assert_eq!(f.user_action.map(|a| a.code), action, "{e:?}");
        }
    }

    /// An unreadable password gives one instruction, and one that works for an
    /// account made through single sign-on, where signing in again stores
    /// nothing.
    #[test]
    fn an_unreadable_password_points_where_its_user_action_does() {
        let e = NavidromeLookupError::PasswordUnreadable;
        let text = e.to_string();
        let action = e.failure(Stage::LibraryCheck, text.clone()).user_action;
        assert_eq!(
            action.map(|a| a.what),
            Some("Enter your current Navidrome password under Connect Navidrome".to_string())
        );
        assert!(
            text.contains("under Connect Navidrome in Settings > Account"),
            "{text}"
        );
        assert!(!text.contains("Sign in again"), "{text}");
    }

    #[test]
    fn the_beets_libraries_sit_next_to_the_database() {
        assert_eq!(
            beets_libraries("sqlite:/data/soulbeet.db"),
            Ok(PathBuf::from("/data/beets-libraries"))
        );
        assert_eq!(
            beets_libraries("sqlite:soulbeet.db"),
            Ok(PathBuf::from("beets-libraries"))
        );
        assert!(beets_libraries("sqlite::memory:").is_err());
    }

    /// Each lookup error fails at the caller's stage: an unreadable settings
    /// database keeps sqlx's text, an unknown id is the caller's input.
    #[test]
    fn a_lookup_error_fails_at_the_callers_stage() {
        let locked = BackendLookupError::Settings(
            "error returned from database: (code: 5) database is locked".into(),
        );
        let unknown = BackendLookupError::Unknown("nicotine".into());
        for stage in [Stage::SourceSearch, Stage::Enqueue, Stage::Transfer] {
            let f = locked.failure(stage, "m");
            assert_eq!(
                (f.code, f.stage, f.retry),
                (
                    FailureCode::SettingsUnreadable,
                    stage,
                    RetryAdvice::SameSourceLater
                )
            );
            let cause = f.cause.unwrap();
            assert_eq!(
                (cause.service, cause.raw.as_str()),
                (
                    Service::Database,
                    "error returned from database: (code: 5) database is locked"
                )
            );
            let f = unknown.failure(stage, "Unknown download backend: nicotine");
            assert_eq!(
                (f.code, f.stage, f.retry),
                (FailureCode::InvalidInput, stage, RetryAdvice::NotRetryable)
            );
        }
    }

    #[test]
    fn a_backend_is_kept_only_under_its_own_id() {
        let stub: Arc<dyn DownloadBackend> = StubBackend::new(vec![]);
        let own = stub.id();
        assert_eq!(answering_to(own, stub.clone()).unwrap().id(), own);
        let Err(e) = answering_to(downloaders::SLSKD, stub) else {
            panic!("kept under another backend's id");
        };
        assert_eq!(
            e.to_string(),
            format!("Download backend slskd names itself {own}")
        );
        let f = e.failure(Stage::Enqueue, "m");
        assert_eq!(
            (f.code, f.stage, f.retry),
            (
                FailureCode::InvalidInput,
                Stage::Enqueue,
                RetryAdvice::NotRetryable
            )
        );
    }

    #[tokio::test]
    async fn a_backend_cache_asks_each_id_once() {
        let stub = StubBackend::new(vec![]);
        let backends = StubBackends::default().with("a", stub.clone());
        backends.fail("b", BackendLookupError::Unknown("b".into()));
        let mut cache = BackendCache::new(&backends);
        for _ in 0..2 {
            assert_eq!(cache.get("a").await.unwrap().id(), stub.id());
            let Err(e) = cache.get("b").await else {
                panic!("b was found");
            };
            assert_eq!(e.to_string(), "Unknown download backend: b");
        }
        assert_eq!(backends.asked(), ["a", "b"]);
    }

    /// The backend an admin turns on.
    const SWITCHED: BackendMeta = shared::backends::ARCHIVE;
    static METAS: &[BackendMeta] = shared::backends::ALL;

    #[tokio::test]
    async fn a_backend_turned_off_is_disabled_and_says_where_to_turn_it_on() {
        use shared::failure::UserActionCode;
        let db = test_db::migrated().await;
        let Err(e) = switched_on(&db, &SWITCHED).await else {
            panic!("a backend never turned on is on");
        };
        assert_eq!(
            e.to_string(),
            "Internet Archive is turned off in Settings > Connections"
        );
        let f = e.failure(Stage::Enqueue, e.to_string());
        assert_eq!(
            (f.code, f.stage, f.retry),
            (
                FailureCode::BackendNotConfigured,
                Stage::Enqueue,
                RetryAdvice::NeedsUser
            )
        );
        let action = f.user_action.unwrap();
        assert_eq!(
            (action.code, action.what.as_str(), action.where_.as_str()),
            (
                UserActionCode::ConfigureBackend,
                "Turn on Internet Archive",
                "Settings > Connections"
            )
        );
        AppConfig::set_in(&db, "archive_enabled", "true")
            .await
            .unwrap();
        assert!(switched_on(&db, &SWITCHED).await.is_ok());
        AppConfig::set_in(&db, "archive_enabled", "false")
            .await
            .unwrap();
        assert!(switched_on(&db, &SWITCHED).await.is_err());
        assert!(switched_on(&db, &shared::backends::SLSKD).await.is_ok());
    }

    #[tokio::test]
    async fn the_enabled_backends_are_the_ones_always_on_and_the_ones_turned_on() {
        let db = test_db::migrated().await;
        let ids = |metas: Vec<&BackendMeta>| metas.iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(enabled_in(&db, METAS).await), ["slskd"]);
        AppConfig::set_in(&db, &keys::backend_enabled("archive"), "true")
            .await
            .unwrap();
        assert_eq!(ids(enabled_in(&db, METAS).await), ["slskd", "archive"]);
        AppConfig::delete_in(&db, "archive_enabled").await.unwrap();
        assert_eq!(ids(enabled_in(&db, METAS).await), ["slskd"]);

        // A switch that cannot be read leaves its backend out.
        AppConfig::set_in(&db, &keys::backend_enabled("archive"), "true")
            .await
            .unwrap();
        sqlx::query("DROP TABLE app_config")
            .execute(&db)
            .await
            .unwrap();
        assert!(enabled_in(&db, METAS).await.is_empty());
        assert!(matches!(
            switched_on(&db, &SWITCHED).await,
            Err(BackendLookupError::Settings(_))
        ));
    }

    #[tokio::test]
    async fn reloading_one_backend_keeps_the_others_built() {
        let built = Built::default();
        let (a, b) = (StubBackend::new(vec![]), StubBackend::new(vec![]));
        let builds = std::sync::atomic::AtomicUsize::new(0);
        let build = |stub: Arc<StubBackend>| {
            builds.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async move { Ok(stub as Arc<dyn DownloadBackend>) }
        };
        built.get_or_build("a", || build(a.clone())).await.unwrap();
        built.get_or_build("b", || build(b.clone())).await.unwrap();

        built.forget("a").await;

        let kept = built
            .get_or_build("b", || async {
                Err(BackendLookupError::Unknown("b was built again".into()))
            })
            .await
            .unwrap();
        assert_eq!(kept.id(), b.id());
        let again = built.get_or_build("a", || build(a.clone())).await.unwrap();
        assert_eq!(again.id(), a.id());
        assert_eq!(builds.load(std::sync::atomic::Ordering::SeqCst), 3);

        // A lookup that fails keeps nothing.
        let refused = built
            .get_or_build("c", || async {
                Err(BackendLookupError::Disabled("Internet Archive".into()))
            })
            .await;
        assert!(refused.is_err());
        let c = StubBackend::new(vec![]);
        built.get_or_build("c", || build(c.clone())).await.unwrap();
        assert_eq!(builds.load(std::sync::atomic::Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn a_build_in_flight_holds_up_only_its_own_id_and_a_forget_waits_for_it() {
        let built = Arc::new(Built::default());
        let (a, b) = (StubBackend::new(vec![]), StubBackend::new(vec![]));
        let (release, hold) = tokio::sync::oneshot::channel::<()>();
        let (started, building) = tokio::sync::oneshot::channel::<()>();
        let slow = tokio::spawn({
            let (built, a) = (built.clone(), a.clone());
            async move {
                built
                    .get_or_build("a", || async move {
                        started.send(()).unwrap();
                        hold.await.unwrap();
                        Ok(a as Arc<dyn DownloadBackend>)
                    })
                    .await
            }
        });
        building.await.unwrap();

        // Another id builds while "a" is still building.
        let other = built
            .get_or_build("b", || async { Ok(b.clone() as Arc<dyn DownloadBackend>) })
            .await
            .unwrap();
        assert_eq!(other.id(), b.id());

        // The turn-off that drops "a" waits for the build, then removes what it kept.
        let forget = tokio::spawn({
            let built = built.clone();
            async move { built.forget("a").await }
        });
        tokio::task::yield_now().await;
        assert!(!forget.is_finished());
        release.send(()).unwrap();
        slow.await.unwrap().unwrap();
        forget.await.unwrap();
        let again = built
            .get_or_build("a", || async {
                Err(BackendLookupError::Disabled("Internet Archive".into()))
            })
            .await;
        assert!(again.is_err(), "the forget kept the build in flight");
    }

    #[tokio::test]
    async fn an_install_keeps_one_instance_id_of_its_own() {
        let (one, other) = (test_db::migrated().await, test_db::migrated().await);
        let id = instance_id_in(&one).await.unwrap();
        assert_eq!(instance_id_in(&one).await.unwrap(), id);
        assert!(uuid::Uuid::parse_str(&id).is_ok(), "{id}");
        assert_ne!(instance_id_in(&other).await.unwrap(), id);
    }

    #[tokio::test]
    async fn the_importer_and_its_health_survive_a_provider_reload() {
        let first = music_importer(None).await.unwrap();
        reload_providers().await;
        let second = music_importer(None).await.unwrap();
        assert!(Arc::ptr_eq(&first, &second));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_callers_share_one_importer() {
        let callers: Vec<_> = (0..16)
            .map(|_| tokio::spawn(music_importer(None)))
            .collect();
        let mut importers = Vec::new();
        for caller in callers {
            importers.push(caller.await.unwrap().unwrap());
        }
        assert!(importers.iter().all(|i| Arc::ptr_eq(i, &importers[0])));
    }
    /// archive.org as a test answers it: each connection gets `200` and the next of `bodies`,
    /// and once they are all sent a connection is held open with no answer.
    fn archive_double(bodies: Vec<Vec<u8>>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut bodies = bodies.into_iter();
            let mut held = Vec::new();
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                match bodies.next() {
                    Some(body) => {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        stream.write_all(head.as_bytes()).unwrap();
                        stream.write_all(&body).unwrap();
                    }
                    None => held.push(stream),
                }
            }
        });
        base
    }

    /// The search item of the file `name` of `identifier`, whose bytes are `bytes`.
    fn archive_item(
        identifier: &str,
        name: &str,
        bytes: &[u8],
    ) -> shared::download::DownloadableItem {
        let file = shared::archive::ArchiveFile {
            identifier: identifier.into(),
            name: name.into(),
            size: bytes.len() as u64,
            md5: format!("{:x}", md5::compute(bytes)),
        };
        shared::download::DownloadableItem {
            id: format!("{identifier}/{name}"),
            backend: downloaders::ARCHIVE.into(),
            source: identifier.into(),
            title: "Moon Age".into(),
            artist: "Duster".into(),
            album: "Stratosphere".into(),
            size: Some(bytes.len() as u64),
            duration: None,
            quality: "mp3".into(),
            quality_score: 0.75,
            backend_data: Some(serde_json::to_string(&file).unwrap()),
            match_score: 1.0,
            below_floor: false,
            facts: Default::default(),
        }
    }

    /// A downloads folder and a transfer book on a test database, archive.org at `base`.
    async fn archive_settings_at(
        base: &str,
    ) -> (tempfile::TempDir, sqlx::SqlitePool, EngineSettings) {
        let root = tempfile::tempdir().unwrap();
        let db = test_db::migrated().await;
        let settings = EngineSettings {
            download_path: root.path().to_path_buf(),
            instance: instance_id_in(&db).await.unwrap(),
            book: Arc::new(crate::ledger::transfer_book::SqliteTransferBook::new(
                db.clone(),
            )),
            base_url: base.to_string(),
        };
        (root, db, settings)
    }

    fn partial_files(settings: &EngineSettings) -> Vec<PathBuf> {
        let dir = settings
            .download_path
            .join(soulbeet::partial::PARTIAL_FOLDER)
            .join(&settings.instance)
            .join(downloaders::ARCHIVE);
        std::fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    async fn sent_to(
        backend: &Arc<dyn DownloadBackend>,
        item: shared::download::DownloadableItem,
        destination: &str,
    ) -> shared::download::QueuedDownload {
        let mut queued = backend
            .download(vec![item], destination, "r1", "u1")
            .await
            .unwrap();
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].status, shared::download::EnqueueStatus::Enqueued);
        queued.remove(0)
    }

    async fn ended(
        backend: &Arc<dyn DownloadBackend>,
        queued: &shared::download::QueuedDownload,
    ) -> shared::download::DownloadProgress {
        use shared::download::DownloadState::*;
        for _ in 0..500 {
            let row = backend
                .get_download(&queued.source, &queued.id)
                .await
                .unwrap();
            if let Some(row) = row.filter(|r| matches!(r.state, Completed | Failed(_))) {
                return row;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("transfer {} never ended", queued.id);
    }

    #[tokio::test]
    async fn a_rebuilt_archive_handle_still_lists_the_transfer_the_old_one_sent() {
        let base = archive_double(vec![]);
        let (_root, db, settings) = archive_settings_at(&base).await;
        let cell = EngineCell::new();
        let first = archive_backend(&cell, settings.clone()).await.unwrap();
        let bytes = vec![7u8; 4096];
        let queued = sent_to(
            &first,
            archive_item("duster", "01 Moon Age.mp3", &bytes),
            "Stratosphere [aaaa1111]",
        )
        .await;

        // The registry drops the handle (a turn-on, a settings save, a failed lookup) and
        // builds it again around the same engine.
        let rebuilt = archive_backend(&cell, settings.clone()).await.unwrap();
        let row = rebuilt
            .get_download("duster", &queued.id)
            .await
            .unwrap()
            .expect("the rebuilt handle lists the running transfer");
        assert_eq!(row.request.as_deref(), Some("r1"));
        let book = crate::ledger::transfer_book::SqliteTransferBook::new(db);
        let entries = soulbeet::TransferBook::all(&book, downloaders::ARCHIVE)
            .await
            .unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].transfer_id.as_deref(), Some(queued.id.as_str()));
        cell.stop().await;
    }

    #[tokio::test]
    async fn turning_the_archive_off_leaves_no_part_file_and_no_unfinished_entry() {
        let done = vec![3u8; 2048];
        let base = archive_double(vec![done.clone()]);
        let (root, db, settings) = archive_settings_at(&base).await;
        let cell = EngineCell::new();
        let backend = archive_backend(&cell, settings.clone()).await.unwrap();
        let finished = sent_to(
            &backend,
            archive_item("duster", "01 Moon Age.mp3", &done),
            "Stratosphere [aaaa1111]",
        )
        .await;
        ended(&backend, &finished).await;
        let running = sent_to(
            &backend,
            archive_item("duster", "02 Heading for the Door.mp3", &[5u8; 4096]),
            "Stratosphere [aaaa1111]",
        )
        .await;
        for _ in 0..500 {
            if !partial_files(&settings).is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(partial_files(&settings).len(), 1);

        assert!(cell.stop().await);

        assert!(partial_files(&settings).is_empty());
        let book = crate::ledger::transfer_book::SqliteTransferBook::new(db);
        let entries = soulbeet::TransferBook::all(&book, downloaders::ARCHIVE)
            .await
            .unwrap();
        let kept: Vec<&str> = entries.iter().map(|e| e.key.as_str()).collect();
        assert_eq!(kept, [finished.id.as_str()]);
        assert!(backend
            .get_download("duster", &running.id)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            std::fs::read(root.path().join("Stratosphere [aaaa1111]/01 Moon Age.mp3")).unwrap(),
            done
        );
        // The handle taken before the stop is refused until the backend is built again.
        let refused = backend
            .download(
                vec![archive_item("duster", "03.mp3", &done)],
                "Stratosphere [aaaa1111]",
                "r2",
                "u1",
            )
            .await
            .unwrap_err();
        assert_eq!(
            refused.failure(Stage::Enqueue, refused.to_string()).code,
            FailureCode::BackendNotConfigured
        );
        let spec = shared::download::SearchSpec::of(None, vec![]);
        assert!(backend.start_search(&spec).await.is_err());
    }

    /// The bundle removals a double got: each one's path and body.
    type Removals = Arc<std::sync::Mutex<Vec<(String, String)>>>;

    /// An AirDC++ sidecar as the stop asks it: `bundles` listed, no transfer, and each bundle
    /// removal answered 204 and recorded with its body.
    fn airdcpp_double(bundles: serde_json::Value) -> (String, Removals) {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let removed = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = removed.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                let mut length = 0;
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap() > 2 {
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                    line.clear();
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let target = request
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                let (status, answer) = if target.ends_with("/remove") {
                    let body = String::from_utf8(body).unwrap();
                    recorded.lock().unwrap().push((target, body));
                    ("204 No Content", String::new())
                } else if target.starts_with("/api/v1/queue/bundles/") {
                    ("200 OK", bundles.to_string())
                } else {
                    ("200 OK", "[]".to_string())
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    answer.len()
                );
                stream.write_all(head.as_bytes()).unwrap();
                stream.write_all(answer.as_bytes()).unwrap();
            }
        });
        (base, removed)
    }

    /// A Direct Connect book entry bound to the bundle `id`, whose file is `target` in AirDC++.
    fn airdcpp_entry(id: u64, target: &str) -> soulbeet::BookEntry {
        soulbeet::BookEntry {
            backend: downloaders::AIRDCPP.into(),
            key: format!("key-{id}"),
            transfer_id: Some(id.to_string()),
            file_id: None,
            source: "HDHIYJMY23IYPTC75NB6OHBKAU3UTCU5HRMXYPQ@nmdcs://hub-one.example:411".into(),
            item: "/music/Slint/1991 – Spiderland/04 - Washer.flac".into(),
            request: "r1".into(),
            target: "Spiderland [ab12cd34]".into(),
            data: serde_json::json!({"name": "04 - Washer.flac", "sidecar_target": target,
                "size": 10, "tth": "V55EZ7R7EDJ7JTMFVF7DQJRVYB5P3UP65DKBSZY"}),
            created_at: chrono::Utc::now().timestamp(),
        }
    }

    #[tokio::test]
    async fn turning_direct_connect_off_removes_each_unfinished_bundle_and_no_finished_file() {
        use soulbeet::TransferBook;
        let bundle = |id: u64, target: &str, state: &str| {
            serde_json::json!({"id": id, "target": target, "downloaded_bytes": 0, "speed": 0,
                "status": {"id": state, "str": ""}, "sources": {"online": 1}})
        };
        let (running, done) = (
            "/downloads/Spiderland [ab12cd34]/04 - Washer.flac",
            "/downloads/Spiderland [ab12cd34]/05 - For Dinner....flac",
        );
        let (base, removed) = airdcpp_double(serde_json::json!([
            bundle(1, running, "queued"),
            bundle(2, done, "completed"),
        ]));
        let root = tempfile::tempdir().unwrap();
        let db = test_db::migrated().await;
        let book = Arc::new(crate::ledger::transfer_book::SqliteTransferBook::new(
            db.clone(),
        ));
        book.put(&airdcpp_entry(1, running)).await.unwrap();
        book.put(&airdcpp_entry(2, done)).await.unwrap();
        let settings = soulbeet::airdcpp::EngineSettings {
            download_path: root.path().to_path_buf(),
            book: book.clone(),
        };
        let connection = soulbeet::airdcpp::Connection {
            url: base,
            username: "soulbeet".into(),
            password: "pw".into(),
        };
        let cell = soulbeet::airdcpp::EngineCell::new();
        let backend = airdcpp_backend(&cell, settings.clone(), connection.clone())
            .await
            .unwrap();
        let sidecar = soulbeet::airdcpp::Sidecar::new(connection).unwrap();
        cell.stop(settings, Some(&sidecar)).await;

        assert_eq!(
            *removed.lock().unwrap(),
            [(
                "/api/v1/queue/bundles/1/remove".to_string(),
                r#"{"remove_finished":false}"#.to_string()
            )]
        );
        let kept: Vec<String> = book
            .all(downloaders::AIRDCPP)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.key)
            .collect();
        assert_eq!(kept, ["key-2"]);
        let spec = shared::download::SearchSpec::of(None, vec![]);
        let refused = backend.start_search(&spec).await.unwrap_err();
        assert_eq!(
            refused.failure(Stage::SourceSearch, "m").code,
            FailureCode::BackendNotConfigured
        );
    }

    #[tokio::test]
    async fn a_direct_connect_file_whose_queue_answer_was_lost_is_bound_to_its_bundle_in_sqlite() {
        use soulbeet::{DownloadBackend, TransferBook};
        let target = "/downloads/Spiderland [ab12cd34]/04 - Washer.flac";
        let (base, _) = airdcpp_double(serde_json::json!([{"id": 7, "target": target,
            "downloaded_bytes": 0, "speed": 0, "status": {"id": "queued", "str": ""},
            "sources": {"online": 1}}]));
        let db = test_db::migrated().await;
        let book = Arc::new(crate::ledger::transfer_book::SqliteTransferBook::new(
            db.clone(),
        ));
        let mut pending = airdcpp_entry(7, target);
        pending.transfer_id = None;
        book.put(&pending).await.unwrap();
        let root = tempfile::tempdir().unwrap();
        let settings = soulbeet::airdcpp::EngineSettings {
            download_path: root.path().to_path_buf(),
            book: book.clone(),
        };
        let connection = soulbeet::airdcpp::Connection {
            url: base,
            username: "soulbeet".into(),
            password: "pw".into(),
        };
        let cell = soulbeet::airdcpp::EngineCell::new();
        let backend = airdcpp_backend(&cell, settings, connection).await.unwrap();

        let rows = backend
            .get_downloads_for(std::slice::from_ref(&pending.source))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "7");
        let bound = book
            .by_transfer(downloaders::AIRDCPP, "7")
            .await
            .unwrap()
            .expect("bound in the database");
        assert_eq!(bound.key, pending.key);
        // The unique index keeps a second entry off the same bundle.
        let mut other = airdcpp_entry(8, target);
        other.transfer_id = None;
        book.put(&other).await.unwrap();
        assert!(book
            .bind(downloaders::AIRDCPP, &other.key, "7", None)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn a_file_airdcpp_is_still_writing_is_neither_found_nor_imported() {
        use crate::server_fns::download::utils::{file_id, resolve_in_destination};
        let root = tempfile::tempdir().unwrap();
        let destination = "Spiderland [ab12cd34]";
        let folder = root.path().join(destination);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("04 - Washer.flac.dctmp"), b"fLaC partial").unwrap();
        let remote = "/music/Slint/1991 – Spiderland/04 - Washer.flac";
        assert!(resolve_in_destination(remote, root.path(), destination, &HashSet::new()).is_err());
        assert_eq!(
            soulbeet::audio::count_audio_files(&[folder.as_path()]).await,
            0
        );

        // The names the backend queues under, the plain one and a ticks copy, are each found.
        let copy = shared::download::ticks_copy("04 - Washer.flac", 638_999_999_999_999_999);
        std::fs::write(folder.join("04 - Washer.flac"), b"one").unwrap();
        std::fs::write(folder.join(&copy), b"two").unwrap();
        let mut claimed = HashSet::new();
        let mut found = Vec::new();
        for _ in 0..2 {
            let path = resolve_in_destination(remote, root.path(), destination, &claimed).unwrap();
            claimed.insert(file_id(&path).unwrap());
            found.push(std::fs::read(&path).unwrap());
        }
        assert_eq!(found, [b"one".to_vec(), b"two".to_vec()]);
        assert_eq!(
            soulbeet::audio::count_audio_files(&[folder.as_path()]).await,
            2
        );
    }

    #[tokio::test]
    async fn an_archive_file_lands_where_the_monitor_looks_for_it_under_any_of_its_names() {
        use crate::server_fns::download::utils::{file_id, resolve_in_destination};
        let bodies = vec![vec![1u8; 1500], vec![2u8; 1700], vec![3u8; 1900]];
        let base = archive_double(bodies.clone());
        let (root, _db, settings) = archive_settings_at(&base).await;
        let cell = EngineCell::new();
        let backend = archive_backend(&cell, settings).await.unwrap();
        let destination = "Stratosphere [aaaa1111]";
        let mut rows = Vec::new();
        for (identifier, bytes) in [
            "duster-stratosphere_202403",
            "a0165062421_10",
            "1998-duster-stratosphere",
        ]
        .into_iter()
        .zip(&bodies)
        {
            let queued = sent_to(
                &backend,
                archive_item(
                    identifier,
                    "[1998] Stratosphere/01 Moon Age: Live?.mp3",
                    bytes,
                ),
                destination,
            )
            .await;
            rows.push(ended(&backend, &queued).await);
        }
        let mut claimed = HashSet::new();
        let mut found = Vec::new();
        for (row, bytes) in rows.iter().zip(&bodies) {
            let path =
                resolve_in_destination(&row.item, root.path(), destination, &claimed).unwrap();
            assert_eq!(&std::fs::read(&path).unwrap(), bytes);
            claimed.insert(file_id(&path).unwrap());
            found.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
        assert_eq!(found[0], "01 Moon Age_ Live_.mp3");
        assert_eq!(found[1], "01 Moon Age: Live?.mp3");
        assert!(
            shared::download::is_ticks_copy(&found[2], "01 Moon Age_ Live_.mp3"),
            "{}",
            found[2]
        );
        cell.stop().await;
    }

    /// A downloads folder and a test database's install id; the helper runs the python3 on
    /// PATH on site-packages that hold none of its modules.
    async fn ytdlp_settings_at() -> (tempfile::TempDir, soulbeet::ytdlp::EngineSettings) {
        let root = tempfile::tempdir().unwrap();
        let db = test_db::migrated().await;
        let settings = soulbeet::ytdlp::EngineSettings {
            download_path: root.path().join("downloads"),
            instance: instance_id_in(&db).await.unwrap(),
            tools: soulbeet::ytdlp::Tools {
                python: soulbeet::beets::resolve_on_path("python3").expect("python3 on PATH"),
                site_packages: root.path().join("site-packages"),
                deno: root.path().join("deno"),
                ffmpeg: None,
            },
        };
        (root, settings)
    }

    #[tokio::test]
    async fn a_rebuilt_youtube_handle_shares_the_engine_and_an_image_without_the_tools_says_so() {
        let (_root, settings) = ytdlp_settings_at().await;
        let cell = soulbeet::ytdlp::EngineCell::new();
        let first = ytdlp_backend(&cell, settings.clone()).await.unwrap();
        assert_eq!(
            answering_to(downloaders::YTDLP, first.clone())
                .map(|b| b.id())
                .ok(),
            Some("ytdlp")
        );
        let failure = first.health_check().await.unwrap_err();
        assert_eq!(failure.code, FailureCode::BackendNotConfigured);
        assert!(
            failure
                .message
                .starts_with("Not in this image: use the :full image"),
            "{}",
            failure.message
        );
        // A rebuild while the engine runs keeps it, and what it knows.
        let rebuilt = ytdlp_backend(&cell, settings).await.unwrap();
        assert_eq!(rebuilt.health_check().await.unwrap_err(), failure);
        assert!(cell.stop().await);
    }

    #[tokio::test]
    async fn turning_youtube_off_with_no_engine_deletes_what_a_previous_run_left() {
        let (_root, settings) = ytdlp_settings_at().await;
        let partial = settings
            .download_path
            .join(soulbeet::partial::PARTIAL_FOLDER)
            .join(&settings.instance)
            .join(downloaders::YTDLP);
        std::fs::create_dir_all(partial.join("a-transfer")).unwrap();
        std::fs::write(partial.join("a-transfer").join("x.webm.part"), b"x").unwrap();
        let cell = soulbeet::ytdlp::EngineCell::new();
        assert!(!cell.stop().await);
        cell.forget_unfinished(settings).await.unwrap();
        assert!(!partial.join("a-transfer").exists());
    }

    #[tokio::test]
    async fn a_youtube_track_lands_where_the_monitor_looks_for_it() {
        use crate::server_fns::download::utils::resolve_in_destination;
        let root = tempfile::tempdir().unwrap();
        let destination = "Spiderland [bbbb2222]";
        for title in [
            "What's Next to the Moon?",
            "AC/DC: Live\\Wire",
            &"Long ".repeat(80),
        ] {
            let id = soulbeet::ytdlp::item_name("Slint", title, "gBfoQjJ7guk");
            let part = root.path().join("part");
            std::fs::write(&part, title.as_bytes()).unwrap();
            // As the engine lands it, under the item id.
            soulbeet::partial::land(&part, root.path(), destination, &id).unwrap();
            let path =
                resolve_in_destination(&id, root.path(), destination, &HashSet::new()).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(), title.as_bytes());
            assert_eq!(path.file_name().unwrap().to_string_lossy(), id);
        }
    }

    /// GD Studio and NetEase's servers as a test answers them: the n-th URL call names the
    /// n-th of `files` on this server, as an MP3 named by its MD5; a file request gets the
    /// file, or with `hold`, half of it and then nothing, its connection held open.
    fn gdstudio_double(files: Vec<Vec<u8>>, hold: bool) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let here = base.clone();
        std::thread::spawn(move || {
            let by_md5: HashMap<String, Vec<u8>> = (files.iter())
                .map(|f| (format!("{:x}", md5::compute(f)), f.clone()))
                .collect();
            let mut named = files.into_iter();
            let mut held = Vec::new();
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let target = line
                    .split_whitespace()
                    .nth(1)
                    .unwrap_or_default()
                    .to_string();
                let mut header = String::new();
                while reader.read_line(&mut header).unwrap() > 2 {
                    header.clear();
                }
                let reply = |stream: &mut std::net::TcpStream, length: usize, body: &[u8]| {
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(body).unwrap();
                };
                if let Some(name) = target.strip_prefix("/cdn/") {
                    let md5 = name.split('.').next().unwrap_or_default();
                    let file = by_md5.get(md5).cloned().unwrap_or_default();
                    if hold {
                        reply(&mut stream, file.len(), &file[..file.len() / 2]);
                        held.push(stream);
                    } else {
                        reply(&mut stream, file.len(), &file);
                    }
                } else if let Some(file) = named.next() {
                    let md5 = format!("{:x}", md5::compute(&file));
                    let body = serde_json::json!({
                        "url": format!("{here}/cdn/{md5}.mp3"), "br": 128, "size": file.len()
                    })
                    .to_string();
                    reply(&mut stream, body.len(), body.as_bytes());
                }
            }
        });
        base
    }

    /// Silent MPEG-1 Layer III frames, `seed` in the last byte so each file differs.
    fn silent_mp3(frames: usize, seed: u8) -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..frames {
            let mut frame = vec![0u8; 417];
            frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
            out.extend(frame);
        }
        *out.last_mut().unwrap() = seed;
        out
    }

    /// The search item of NetEase track `track`, the wanted `title`, whose file is `bytes`.
    fn gdstudio_item(track: &str, title: &str, bytes: &[u8]) -> shared::download::DownloadableItem {
        let data = shared::gdstudio::GdTrack {
            track_id: track.into(),
            ext: "mp3".into(),
            size: bytes.len() as u64,
            md5: format!("{:x}", md5::compute(bytes)),
            tags: shared::gdstudio::GdTags {
                title: title.into(),
                artist: "Duster".into(),
                album: "Stratosphere".into(),
                album_artist: "Duster".into(),
                ..Default::default()
            },
        };
        let name = shared::download::sanitize_filename(&format!("01 - {title} [{track}].mp3"));
        shared::download::DownloadableItem {
            id: format!("{track}/{name}"),
            backend: downloaders::GDSTUDIO.into(),
            source: shared::gdstudio::SOURCE.into(),
            title: title.into(),
            artist: "Duster".into(),
            album: "Stratosphere".into(),
            size: Some(bytes.len() as u64),
            duration: Some(1),
            quality: "mp3".into(),
            quality_score: 0.55,
            backend_data: Some(serde_json::to_string(&data).unwrap()),
            match_score: 1.0,
            below_floor: false,
            facts: Default::default(),
        }
    }

    /// A downloads folder and this install's id on a test database, GD Studio at `base`.
    async fn gdstudio_settings_at(
        base: &str,
    ) -> (tempfile::TempDir, soulbeet::gdstudio::EngineSettings) {
        let root = tempfile::tempdir().unwrap();
        let db = test_db::migrated().await;
        let settings = soulbeet::gdstudio::EngineSettings {
            download_path: root.path().to_path_buf(),
            instance: instance_id_in(&db).await.unwrap(),
            test_host: Some(base.trim_start_matches("http://").to_string()),
        };
        (root, settings)
    }

    fn gdstudio_parts(settings: &soulbeet::gdstudio::EngineSettings) -> Vec<PathBuf> {
        let dir = settings
            .download_path
            .join(soulbeet::partial::PARTIAL_FOLDER)
            .join(&settings.instance)
            .join(downloaders::GDSTUDIO);
        std::fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }

    async fn transferring(
        backend: &Arc<dyn DownloadBackend>,
        queued: &shared::download::QueuedDownload,
    ) {
        for _ in 0..500 {
            let row = backend
                .get_download(&queued.source, &queued.id)
                .await
                .unwrap();
            if row.is_some_and(|r| r.transferred > 0) {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("transfer {} never started", queued.id);
    }

    #[tokio::test]
    async fn gd_studio_is_off_until_turned_on_and_says_where_to_turn_it_on() {
        let db = test_db::migrated().await;
        let gd = &shared::backends::GDSTUDIO;
        let Err(e) = switched_on(&db, gd).await else {
            panic!("GD Studio is on before an admin turned it on");
        };
        assert_eq!(
            e.to_string(),
            "NetEase (GD Studio) is turned off in Settings > Connections"
        );
        let f = e.failure(Stage::SourceSearch, e.to_string());
        assert_eq!(
            (f.code, f.retry, f.user_action.map(|a| a.what)),
            (
                FailureCode::BackendNotConfigured,
                RetryAdvice::NeedsUser,
                Some("Turn on NetEase (GD Studio)".to_string())
            )
        );
        let ids = |metas: Vec<&BackendMeta>| metas.iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(ids(enabled_in(&db, METAS).await), ["slskd"]);
        AppConfig::set_in(&db, &keys::backend_enabled("gdstudio"), "true")
            .await
            .unwrap();
        assert_eq!(ids(enabled_in(&db, METAS).await), ["slskd", "gdstudio"]);
        assert!(switched_on(&db, gd).await.is_ok());
    }

    #[tokio::test]
    async fn a_rebuilt_gdstudio_handle_still_lists_the_transfer_the_old_one_sent() {
        let file = silent_mp3(400, 1);
        let base = gdstudio_double(vec![file.clone()], true);
        let (_root, settings) = gdstudio_settings_at(&base).await;
        let cell = soulbeet::gdstudio::EngineCell::new();
        let first = gdstudio_backend(&cell, settings.clone()).await.unwrap();
        let queued = sent_to(
            &first,
            gdstudio_item("17455800", "Moon Age", &file),
            "Stratosphere [aaaa1111]",
        )
        .await;
        transferring(&first, &queued).await;

        // Saving another backend's settings, or turning this one on again, builds a new handle.
        let rebuilt = gdstudio_backend(&cell, settings).await.unwrap();
        let row = rebuilt
            .get_download(&queued.source, &queued.id)
            .await
            .unwrap()
            .expect("the rebuilt handle lists the running transfer");
        assert_eq!(row.request.as_deref(), Some("r1"));
        cell.stop().await;
    }

    #[tokio::test]
    async fn turning_gdstudio_off_leaves_no_part_file_and_refuses_the_older_handle() {
        let file = silent_mp3(400, 2);
        let base = gdstudio_double(vec![file.clone()], true);
        let (_root, settings) = gdstudio_settings_at(&base).await;
        let cell = soulbeet::gdstudio::EngineCell::new();
        let backend = gdstudio_backend(&cell, settings.clone()).await.unwrap();
        let queued = sent_to(
            &backend,
            gdstudio_item("17455800", "Moon Age", &file),
            "Stratosphere [aaaa1111]",
        )
        .await;
        transferring(&backend, &queued).await;
        assert_eq!(gdstudio_parts(&settings).len(), 1);

        assert!(cell.stop().await);

        assert!(gdstudio_parts(&settings).is_empty());
        assert!(backend
            .get_download(&queued.source, &queued.id)
            .await
            .unwrap()
            .is_none());
        let refused = backend
            .download(
                vec![gdstudio_item("2", "Heading for the Door", &file)],
                "Stratosphere [aaaa1111]",
                "r2",
                "u1",
            )
            .await
            .unwrap_err();
        assert_eq!(
            refused.failure(Stage::Enqueue, refused.to_string()).code,
            FailureCode::BackendNotConfigured
        );
        let spec = shared::download::SearchSpec::of(None, vec![]);
        assert!(backend.start_search(&spec).await.is_err());
    }

    #[tokio::test]
    async fn a_gdstudio_file_lands_where_the_monitor_looks_for_it() {
        use crate::server_fns::download::utils::{file_id, resolve_in_destination};
        let files = vec![silent_mp3(30, 3), silent_mp3(30, 4)];
        let base = gdstudio_double(files.clone(), false);
        let (root, settings) = gdstudio_settings_at(&base).await;
        let cell = soulbeet::gdstudio::EngineCell::new();
        let backend = gdstudio_backend(&cell, settings).await.unwrap();
        let destination = "Stratosphere [aaaa1111]";
        let mut claimed = HashSet::new();
        let mut found = Vec::new();
        for (track, file) in ["1", "2"].into_iter().zip(&files) {
            let queued = sent_to(
                &backend,
                gdstudio_item(track, "Moon Age: Live?", file),
                destination,
            )
            .await;
            let row = ended(&backend, &queued).await;
            assert_eq!(
                row.state,
                shared::download::DownloadState::Completed,
                "{row:?}"
            );
            let path =
                resolve_in_destination(&row.item, root.path(), destination, &claimed).unwrap();
            claimed.insert(file_id(&path).unwrap());
            found.push(path.file_name().unwrap().to_string_lossy().into_owned());
        }
        assert_eq!(
            found,
            [
                "01 - Moon Age_ Live_ [1].mp3",
                "01 - Moon Age_ Live_ [2].mp3"
            ]
        );
        cell.stop().await;
    }

    #[tokio::test]
    async fn interrupted_env_bootstrap_rolls_back_both_fields_and_retries() {
        let secret = crate::secret_key::SecretKey::new("k".repeat(32));
        for (primary, encrypted, marker) in [
            (
                keys::SLSKD_URL,
                keys::SLSKD_API_KEY,
                SLSKD_ENV_BOOTSTRAPPED_KEY,
            ),
            (
                keys::NAVIDROME_ADMIN_USERNAME,
                keys::NAVIDROME_ADMIN_PASSWORD,
                NAVIDROME_ADMIN_ENV_BOOTSTRAPPED_KEY,
            ),
        ] {
            for rejected in [encrypted, marker] {
                let db = test_db::migrated().await;
                let bootstrap = || async {
                    if primary == keys::SLSKD_URL {
                        bootstrap_slskd_from_env_in(
                            &db,
                            &secret,
                            Some("http://slskd"),
                            Some("test"),
                        )
                        .await
                    } else {
                        bootstrap_navidrome_admin_from_env_in(
                            &db,
                            &secret,
                            Some("svc"),
                            Some("test"),
                        )
                        .await
                    }
                };
                sqlx::query(&format!(
                    "CREATE TRIGGER interrupt_setup BEFORE INSERT ON app_config
                     WHEN NEW.key = '{rejected}' BEGIN SELECT RAISE(FAIL, 'interrupted'); END"
                ))
                .execute(&db)
                .await
                .unwrap();
                assert!(bootstrap().await.unwrap_err().contains("interrupted"));
                for key in [primary, encrypted, marker] {
                    assert_eq!(AppConfig::get_in(&db, key).await.unwrap(), None, "{key}");
                }

                sqlx::query("DROP TRIGGER interrupt_setup")
                    .execute(&db)
                    .await
                    .unwrap();
                assert_eq!(bootstrap().await, Ok(true));
                assert!(AppConfig::get_in(&db, primary).await.unwrap().is_some());
                let value = AppConfig::get_in(&db, encrypted).await.unwrap().unwrap();
                assert_eq!(crate::crypto::decrypt(&secret, &value).unwrap(), "test");
                assert_eq!(bootstrap().await, Ok(false));
            }
        }
    }

    #[tokio::test]
    async fn slskd_env_bootstrap_seeds_once_and_respects_user_edits() {
        let db = test_db::migrated().await;
        let secret = crate::secret_key::SecretKey::new("k".repeat(32));

        // Blank env does nothing.
        assert_eq!(
            bootstrap_slskd_from_env_in(&db, &secret, Some("   "), Some("k")).await,
            Ok(false)
        );

        // First bootstrap seeds both URL and encrypted API key.
        assert_eq!(
            bootstrap_slskd_from_env_in(&db, &secret, Some("http://slskd:5030"), Some("secret-key"))
                .await,
            Ok(true)
        );
        assert_eq!(
            AppConfig::get_in(&db, keys::SLSKD_URL).await.unwrap(),
            Some("http://slskd:5030".to_string())
        );
        let stored_key = AppConfig::get_in(&db, keys::SLSKD_API_KEY)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(stored_key, "secret-key");
        assert_eq!(
            crate::crypto::decrypt(&secret, &stored_key).unwrap(),
            "secret-key"
        );

        // Subsequent runs never overwrite admin changes in Settings.
        AppConfig::set_in(&db, keys::SLSKD_URL, "http://custom:5030")
            .await
            .unwrap();
        assert_eq!(
            bootstrap_slskd_from_env_in(&db, &secret, Some("http://slskd:5030"), Some("other"))
                .await,
            Ok(false)
        );
        assert_eq!(
            AppConfig::get_in(&db, keys::SLSKD_URL).await.unwrap(),
            Some("http://custom:5030".to_string())
        );

        // Clearing URL in Settings after initial bootstrap does not re-seed it.
        AppConfig::delete_in(&db, keys::SLSKD_URL).await.unwrap();
        assert_eq!(
            bootstrap_slskd_from_env_in(&db, &secret, Some("http://slskd:5030"), Some("other"))
                .await,
            Ok(false)
        );
        assert_eq!(AppConfig::get_in(&db, keys::SLSKD_URL).await.unwrap(), None);
    }

    #[tokio::test]
    async fn invalid_slskd_environment_does_not_consume_first_setup() {
        let db = test_db::migrated().await;
        let secret = crate::secret_key::SecretKey::new("k".repeat(32));
        let bad = || bootstrap_slskd_from_env_in(&db, &secret, Some("slskd"), Some("key"));
        assert!(bad().await.is_err());
        for field in [
            keys::SLSKD_URL,
            keys::SLSKD_API_KEY,
            SLSKD_ENV_BOOTSTRAPPED_KEY,
        ] {
            assert_eq!(AppConfig::get_in(&db, field).await.unwrap(), None);
        }
        let url = "http://slskd:5030";
        assert_eq!(
            bootstrap_slskd_from_env_in(&db, &secret, Some(url), Some("key")).await,
            Ok(true)
        );
        assert_eq!(bad().await, Ok(false));
        assert_eq!(
            AppConfig::get_in(&db, keys::SLSKD_URL)
                .await
                .unwrap()
                .as_deref(),
            Some(url)
        );
    }

    #[tokio::test]
    async fn slskd_env_bootstrap_allows_url_only_without_api_key() {
        let db = test_db::migrated().await;
        let secret = crate::secret_key::SecretKey::new("k".repeat(32));
        assert_eq!(
            bootstrap_slskd_from_env_in(&db, &secret, Some("http://slskd:5030"), None).await,
            Ok(true)
        );
        assert_eq!(
            AppConfig::get_in(&db, keys::SLSKD_URL).await.unwrap(),
            Some("http://slskd:5030".to_string())
        );
        assert_eq!(
            AppConfig::get_in(&db, keys::SLSKD_API_KEY).await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn slskd_env_bootstrap_records_sentinel_on_existing_install_and_settings_clear() {
        use crate::server_fns::settings::{apply_app_config_update_in, AppConfigValues};

        // Case 1: Upgraded DB already has slskd_url configured, no sentinel yet.
        let db = test_db::migrated().await;
        let secret = crate::secret_key::SecretKey::new("k".repeat(32));
        AppConfig::set_in(&db, keys::SLSKD_URL, "http://existing:5030")
            .await
            .unwrap();
        assert_eq!(
            AppConfig::get_in(&db, SLSKD_ENV_BOOTSTRAPPED_KEY)
                .await
                .unwrap(),
            None
        );

        // Startup runs bootstrap -> returns false and records sentinel.
        assert_eq!(
            bootstrap_slskd_from_env_in(&db, &secret, Some("http://slskd:5030"), Some("env-key"))
                .await,
            Ok(false)
        );
        assert_eq!(
            AppConfig::get_in(&db, SLSKD_ENV_BOOTSTRAPPED_KEY)
                .await
                .unwrap(),
            Some("true".to_string())
        );

        // Admin clears slskd_url -> second bootstrap call does NOT resurrect SLSKD_URL.
        AppConfig::delete_in(&db, keys::SLSKD_URL).await.unwrap();
        assert_eq!(
            bootstrap_slskd_from_env_in(&db, &secret, Some("http://slskd:5030"), Some("env-key"))
                .await,
            Ok(false)
        );
        assert_eq!(AppConfig::get_in(&db, keys::SLSKD_URL).await.unwrap(), None);

        // Case 2: Admin explicitly clears slskd_url in Settings before any env bootstrap ran.
        let db2 = test_db::migrated().await;
        AppConfig::set_in(&db2, keys::SLSKD_URL, "http://existing:5030")
            .await
            .unwrap();
        apply_app_config_update_in(
            &db2,
            &secret,
            &AppConfigValues {
                slskd_url: Some(String::new()),
                slskd_api_key: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(AppConfig::get_in(&db2, keys::SLSKD_URL).await.unwrap(), None);
        assert_eq!(
            AppConfig::get_in(&db2, SLSKD_ENV_BOOTSTRAPPED_KEY)
                .await
                .unwrap(),
            Some("true".to_string())
        );
        assert_eq!(
            bootstrap_slskd_from_env_in(&db2, &secret, Some("http://slskd:5030"), Some("env-key"))
                .await,
            Ok(false)
        );
        assert_eq!(AppConfig::get_in(&db2, keys::SLSKD_URL).await.unwrap(), None);
    }

    #[test]
    fn data_fs_classifier_flags_nfs_smb_and_remote_fuse() {
        assert_eq!(
            classify_data_fs(NFS_SUPER_MAGIC, Some("nfs4")),
            DataFsKind::Network("NFS")
        );
        assert_eq!(
            classify_data_fs(SMB_SUPER_MAGIC, Some("smbfs")),
            DataFsKind::Network("SMB")
        );
        assert_eq!(
            classify_data_fs(CIFS_SUPER_MAGIC, Some("cifs")),
            DataFsKind::Network("CIFS/SMB")
        );
        assert_eq!(
            classify_data_fs(SMB2_SUPER_MAGIC, Some("smb3")),
            DataFsKind::Network("SMB2/3")
        );
        assert_eq!(
            classify_data_fs(FUSE_SUPER_MAGIC, Some("fuse.sshfs")),
            DataFsKind::Network("remote FUSE")
        );
        assert_eq!(
            classify_data_fs(FUSE_SUPER_MAGIC, Some("fuse.rclone")),
            DataFsKind::Network("remote FUSE")
        );
        assert_eq!(
            classify_data_fs(FUSE_SUPER_MAGIC, Some("fuseblk")),
            DataFsKind::Local
        );
        assert_eq!(classify_data_fs(FUSE_SUPER_MAGIC, None), DataFsKind::Local);
        // ext4 magic (0xef53) is local
        assert_eq!(classify_data_fs(0xef53, Some("ext4")), DataFsKind::Local);
    }

    #[test]
    fn proc_mounts_parser_picks_deepest_matching_mountpoint() {
        let sample = "\
/dev/nvme0n1p2 / ext4 rw,relatime 0 0
192.168.1.10:/tank/data /data nfs4 rw,relatime 0 0
sshfs#user@host:/mnt /data/remote\\040dir fuse.sshfs rw 0 0
";
        assert_eq!(
            mount_fstype_from_proc_mounts(sample, Path::new("/data/soulbeet.db")),
            Some("nfs4".to_string())
        );
        assert_eq!(
            mount_fstype_from_proc_mounts(sample, Path::new("/data/remote dir/db")),
            Some("fuse.sshfs".to_string())
        );
        assert_eq!(
            mount_fstype_from_proc_mounts(sample, Path::new("/var/lib/other")),
            Some("ext4".to_string())
        );

        // Blank or whitespace-only lines must not abort parsing before /data.
        let with_blanks = "\n   \n/dev/nvme0n1p2 / ext4 rw 0 0\n\n\t\n192.168.1.10:/tank/data /data nfs4 rw 0 0\n";
        assert_eq!(
            mount_fstype_from_proc_mounts(with_blanks, Path::new("/data/soulbeet.db")),
            Some("nfs4".to_string())
        );
    }

    #[test]
    fn slskd_listing_matcher_handles_array_and_object_shapes() {
        let arr = serde_json::json!([
            {"name": "album", "fullName": "/app/downloads/album"},
            {"name": ".soulbeet-probe-123", "fullName": "/app/downloads/.soulbeet-probe-123"}
        ]);
        assert_eq!(
            slskd_listing_contains_dir(&arr, ".soulbeet-probe-123"),
            Some(true)
        );
        assert_eq!(
            slskd_listing_contains_dir(&arr, ".soulbeet-probe-999"),
            Some(false)
        );

        let obj = serde_json::json!({
            "directories": [
                {"name": "other", "fullName": "/app/downloads/.soulbeet-probe-abc"}
            ]
        });
        assert_eq!(
            slskd_listing_contains_dir(&obj, ".soulbeet-probe-abc"),
            Some(true)
        );
        assert_eq!(
            slskd_listing_contains_dir(&serde_json::json!({"unexpected": true}), "x"),
            None
        );
    }

    async fn start_mock_slskd(
        options_body: serde_json::Value,
        dirs_status: axum::http::StatusCode,
        dirs_root: Option<PathBuf>,
    ) -> (String, tokio::task::JoinHandle<()>) {
        use axum::{routing::get, Json, Router};

        let app = Router::new()
            .route(
                "/api/v0/options",
                get(move || {
                    let body = options_body.clone();
                    async move { Json(body) }
                }),
            )
            .route(
                "/api/v0/files/downloads/directories",
                get(move || {
                    let root = dirs_root.clone();
                    async move {
                        if !dirs_status.is_success() {
                            return (dirs_status, Json(serde_json::json!([])));
                        }
                        let mut entries = Vec::new();
                        if let Some(dir) = root {
                            if let Ok(read) = std::fs::read_dir(&dir) {
                                for entry in read.flatten() {
                                    if entry.path().is_dir() {
                                        let name = entry.file_name().to_string_lossy().to_string();
                                        let full = entry.path().display().to_string();
                                        entries.push(serde_json::json!({
                                            "name": name,
                                            "fullName": full
                                        }));
                                    }
                                }
                            }
                        }
                        (dirs_status, Json(serde_json::Value::Array(entries)))
                    }
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn storage_probe_detects_missing_matching_and_mismatched_download_volumes() {
        // 1. Missing DOWNLOAD_PATH is Broken.
        let missing = probe_storage_health(None, Path::new("/nonexistent/soulbeet-test-path"), None)
            .await;
        assert_eq!(missing.level, HealthLevel::Broken);
        assert!(missing.issues[0].title.contains("DOWNLOAD_PATH"));

        // 2. Shared volume between Soulbeet and slskd is Ready and leaves no probe folder behind.
        let shared_dir = tempfile::tempdir().unwrap();
        let (url, server) = start_mock_slskd(
            serde_json::json!({"directories": {"downloads": "/app/downloads"}}),
            axum::http::StatusCode::OK,
            Some(shared_dir.path().to_path_buf()),
        )
        .await;
        let ok = probe_storage_health(None, shared_dir.path(), Some((&url, "test-key"))).await;
        assert_eq!(ok.level, HealthLevel::Ready, "{ok:?}");
        assert!(ok.issues.is_empty());
        assert!(ok
            .facts
            .iter()
            .any(|(k, v)| k == "slskd downloads dir" && v == "/app/downloads"));
        assert!(ok
            .facts
            .iter()
            .any(|(k, v)| k == "slskd volume check" && v == "Shared mount verified"));
        assert_eq!(std::fs::read_dir(shared_dir.path()).unwrap().count(), 0);
        server.abort();

        // 3. Mismatched volume (slskd looks at a different folder) surfaces a Degraded warning.
        let soulbeet_dir = tempfile::tempdir().unwrap();
        let slskd_other_dir = tempfile::tempdir().unwrap();
        let (url, server) = start_mock_slskd(
            serde_json::json!({"directories": {"downloads": "/app/downloads"}}),
            axum::http::StatusCode::OK,
            Some(slskd_other_dir.path().to_path_buf()),
        )
        .await;
        let mismatch =
            probe_storage_health(None, soulbeet_dir.path(), Some((&url, "test-key"))).await;
        assert_eq!(mismatch.level, HealthLevel::Degraded, "{mismatch:?}");
        assert_eq!(mismatch.issues.len(), 1);
        assert!(mismatch.issues[0].title.contains("volume does not match"));
        assert!(mismatch.issues[0].detail.contains("/app/downloads"));
        assert_eq!(std::fs::read_dir(soulbeet_dir.path()).unwrap().count(), 0);
        server.abort();

        // 4. Non-200 on files listing does not create a false positive mismatch.
        let (url, server) = start_mock_slskd(
            serde_json::json!({"directories": {"downloads": "/app/downloads"}}),
            axum::http::StatusCode::FORBIDDEN,
            None,
        )
        .await;
        let forbidden =
            probe_storage_health(None, soulbeet_dir.path(), Some((&url, "test-key"))).await;
        assert_eq!(forbidden.level, HealthLevel::Ready, "{forbidden:?}");
        assert!(forbidden.issues.is_empty());
        server.abort();
    }

    #[tokio::test]
    async fn storage_probe_guard_cleans_up_on_drop_and_task_cancellation() {
        use axum::{routing::get, Json, Router};

        // Direct guard drop removes directory without async remove().
        let direct_dir = tempfile::tempdir().unwrap();
        let direct_probe = direct_dir.path().join(".soulbeet-probe-direct");
        std::fs::create_dir(&direct_probe).unwrap();
        {
            let _guard = ProbeDirGuard::new(direct_probe.clone());
            assert!(direct_probe.exists());
        }
        assert!(!direct_probe.exists());

        // Cancelling probe_storage_health mid-flight (stalled slskd) removes the probe folder via Drop.
        let stall_dir = tempfile::tempdir().unwrap();
        let hit_notify = Arc::new(tokio::sync::Notify::new());
        let hit_clone = hit_notify.clone();
        let app = Router::new()
            .route(
                "/api/v0/options",
                get(|| async {
                    tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                    Json(serde_json::json!({}))
                }),
            )
            .route(
                "/api/v0/files/downloads/directories",
                get(move || {
                    let n = hit_clone.clone();
                    async move {
                        n.notify_one();
                        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                        Json(serde_json::json!([]))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let dir_path = stall_dir.path().to_path_buf();
        let url = format!("http://{addr}");
        let probe_task = tokio::spawn(async move {
            probe_storage_health(None, &dir_path, Some((&url, "test-key"))).await
        });

        tokio::time::timeout(std::time::Duration::from_secs(5), hit_notify.notified())
            .await
            .expect("stalled slskd endpoint was not reached");
        // Probe folder exists while the slskd probe is in flight.
        assert_eq!(std::fs::read_dir(stall_dir.path()).unwrap().count(), 1);

        probe_task.abort();
        let _ = probe_task.await;
        assert_eq!(std::fs::read_dir(stall_dir.path()).unwrap().count(), 0);
        server.abort();
    }

    #[tokio::test]
    async fn storage_health_coalesces_concurrent_cold_refreshes() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let cache = Arc::new(RwLock::new(None::<(std::time::Instant, StorageHealth)>));
        let lock = Arc::new(tokio::sync::Mutex::new(()));
        let probes = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(tokio::sync::Barrier::new(8));

        let mut handles = Vec::new();
        for _ in 0..8 {
            let cache = cache.clone();
            let lock = lock.clone();
            let probes = probes.clone();
            let barrier = barrier.clone();
            handles.push(tokio::spawn(async move {
                barrier.wait().await;
                cached_storage_health_with(
                    &cache,
                    &lock,
                    std::time::Duration::from_secs(60),
                    || {
                        let probes = probes.clone();
                        async move {
                            probes.fetch_add(1, Ordering::SeqCst);
                            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                            StorageHealth {
                                level: HealthLevel::Ready,
                                issues: vec![],
                                facts: vec![("probe".into(), "ok".into())],
                            }
                        }
                    },
                )
                .await
            }));
        }

        for h in handles {
            let res = h.await.unwrap();
            assert_eq!(res.level, HealthLevel::Ready);
        }
        assert_eq!(probes.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn navidrome_client_falls_back_to_proxy_user_header_when_not_linked() {
        use axum::http::HeaderMap;
        use axum::routing::get;
        use crate::models::user::User;

        let db = test_db::migrated().await;
        sqlx::query("UPDATE users SET navidrome_token = NULL WHERE id = ?")
            .bind(SEEDED_ADMIN_ID)
            .execute(&db)
            .await
            .unwrap();
        let user = User::find_by_id_in(&db, SEEDED_ADMIN_ID)
            .await
            .unwrap()
            .unwrap();
        let key = crate::secret_key::SecretKey::new("secret".into());

        // Without NAVIDROME_URL, an unlinked user fails with NoServer (local-only install).
        let err = build_navidrome_client_in(&db, &key, &user, None, None)
            .await
            .err()
            .expect("missing server url should fail with NoServer");
        assert!(matches!(err, NavidromeLookupError::NoServer), "{err:?}");

        // Without NAVIDROME_PROXY_USER_HEADER, an unlinked user fails with NotLinked.
        let err = build_navidrome_client_in(
            &db,
            &key,
            &user,
            Some("http://127.0.0.1:4533"),
            None,
        )
        .await
        .err()
        .expect("unlinked user without proxy header should fail");
        assert!(matches!(err, NavidromeLookupError::NotLinked), "{err:?}");

        // With NAVIDROME_PROXY_USER_HEADER, an unlinked user falls back to proxy-header auth.
        let seen_user = Arc::new(tokio::sync::Mutex::new(None::<String>));
        let seen_clone = seen_user.clone();
        let app = axum::Router::new().route(
            "/rest/ping",
            get(move |headers: HeaderMap| {
                let seen = seen_clone.clone();
                async move {
                    let val = headers
                        .get("remote-user")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string);
                    *seen.lock().await = val;
                    axum::Json(serde_json::json!({
                        "subsonic-response": {
                            "status": "ok",
                            "version": "1.16.1"
                        }
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let client = build_navidrome_client_in(
            &db,
            &key,
            &user,
            Some(&format!("http://{addr}")),
            Some("Remote-User"),
        )
        .await
        .expect("proxy-header fallback client should build");
        client.ping().await.expect("proxy-header ping should succeed");
        assert_eq!(seen_user.lock().await.as_deref(), Some(user.username.as_str()));
        server.abort();

        // An unreadable stored password still fails with PasswordUnreadable rather than silently falling back.
        sqlx::query("UPDATE users SET navidrome_token = 'corrupt-ciphertext' WHERE id = ?")
            .bind(SEEDED_ADMIN_ID)
            .execute(&db)
            .await
            .unwrap();
        let corrupt_user = User::find_by_id_in(&db, SEEDED_ADMIN_ID)
            .await
            .unwrap()
            .unwrap();
        let err = build_navidrome_client_in(
            &db,
            &key,
            &corrupt_user,
            Some("http://127.0.0.1:4533"),
            Some("Remote-User"),
        )
        .await
        .err()
        .expect("corrupt stored password should fail");
        assert!(
            matches!(err, NavidromeLookupError::PasswordUnreadable),
            "{err:?}"
        );
    }
}
