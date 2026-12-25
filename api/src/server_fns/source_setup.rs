//! The Compose installer's two short-lived commands and the owner's source settings.
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

#[cfg(feature = "server")]
use crate::AdminSession;

#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
pub enum SetupMode {
    External,
    ExternalSources,
    FirstRun,
    Owner,
    Managed,
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct SourceSetupState {
    pub pending: bool,
    pub enabled: Vec<String>,
    pub youtube_available: bool,
    pub direct_available: bool,
    pub soulseek: SoulseekSetupStatus,
    pub direct: DirectSetupStatus,
    pub error: Option<String>,
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct SoulseekSetupStatus {
    pub username: Option<String>,
    pub connected: bool,
    pub sharing: bool,
    pub shared_files: Option<u64>,
}

#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct DirectSetupStatus {
    pub nickname: Option<String>,
    pub hub: Option<String>,
    pub connected: bool,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SourceSetupRequest {
    pub enabled: Vec<String>,
    pub username: String,
    pub password: String,
    pub share: bool,
    #[serde(default)]
    pub expected_username: Option<String>,
    #[serde(default)]
    pub expected_sharing: bool,
    pub nickname: String,
    pub hub: String,
}

impl std::fmt::Debug for SourceSetupRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SourceSetupRequest")
            .field("enabled", &self.enabled)
            .field("share", &self.share)
            .finish_non_exhaustive()
    }
}

#[get("/api/setup/mode", auth: AdminSession)]
pub async fn get_setup_mode() -> Result<SetupMode, ServerFnError> {
    server::mode(&auth.0.user_id).await
}

#[get("/api/setup/sources", auth: AdminSession)]
pub async fn get_source_setup() -> Result<Option<SourceSetupState>, ServerFnError> {
    match server::mode(&auth.0.user_id).await? {
        SetupMode::FirstRun => server::state(true).await.map(Some),
        SetupMode::Owner => server::state(false).await.map(Some),
        _ => Ok(None),
    }
}

#[post("/api/setup/sources", auth: AdminSession)]
pub async fn save_source_setup(
    request: SourceSetupRequest,
) -> Result<SourceSetupState, ServerFnError> {
    server::save(&auth.0, request).await
}

#[cfg(feature = "server")]
pub(super) use server::is_managed;
#[cfg(feature = "server")]
pub use server::prepare;

#[cfg(feature = "server")]
mod server {
    use super::*;
    use crate::auth::UserCtx;
    use crate::core::{backends, direct_setup, soulseek_setup};
    use crate::models::app_config::AppConfig;
    use crate::server_fns::{failure_error, forbidden_error, server_error, settings};
    use shared::backends::{AIRDCPP, ARCHIVE, GDSTUDIO, SLSKD, YTDLP};
    use std::path::Path;

    const PENDING: &str = "setup_sources_pending";

    /// Runs without network access, before either sidecar creates its own files.
    pub fn prepare(arg: Option<&str>) -> Option<Result<(), String>> {
        match arg {
            Some("--prepare-sources")
                if std::env::var("EXTERNAL_NAVIDROME_ADMIN").as_deref() == Ok("true") =>
            {
                Some(Ok(()))
            }
            Some("--prepare-sources") => Some(prepare_in(
                Path::new("/data-managed/first-run"),
                &[
                    Path::new("/data/soulbeet.db"),
                    Path::new("/navidrome/navidrome.db"),
                    Path::new("/slskd/slskd.yml"),
                ],
                || {
                    if crate::first_owner::bundled_slskd() {
                        soulseek_setup::initialize()
                    } else {
                        Ok(())
                    }
                },
            )),
            Some("--init-direct") => Some(direct_setup::initialize()),
            _ => None,
        }
    }

    fn prepare_in(
        marker: &Path,
        existing: &[&Path],
        init: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        // Never rotate a key or take ownership of an existing installation on restart.
        for file in std::iter::once(&marker).chain(existing) {
            if file
                .try_exists()
                .map_err(|_| "Cannot inspect service data")?
            {
                return Ok(());
            }
        }
        init()?;
        let mode = if crate::first_owner::bundled_slskd() {
            "managed"
        } else {
            "external"
        };
        std::fs::write(marker, mode).map_err(|_| "Cannot mark first setup".into())
    }

    pub(in crate::server_fns) async fn is_managed() -> Result<bool, ServerFnError> {
        Ok(AppConfig::get(PENDING)
            .await
            .map_err(server_error)?
            .is_some())
    }

    fn classify(pending: Option<&str>, owner: Option<&str>, user: &str) -> SetupMode {
        match pending {
            None if owner.is_some() => SetupMode::ExternalSources,
            None => SetupMode::External,
            Some(_) if owner != Some(user) => SetupMode::Managed,
            Some("true") => SetupMode::FirstRun,
            Some(_) => SetupMode::Owner,
        }
    }

    pub(super) async fn mode(user: &str) -> Result<SetupMode, ServerFnError> {
        let pending = AppConfig::get(PENDING).await.map_err(server_error)?;
        let owner = AppConfig::get("setup_owner_id")
            .await
            .map_err(server_error)?;
        Ok(classify(pending.as_deref(), owner.as_deref(), user))
    }

    pub(super) async fn state(pending: bool) -> Result<SourceSetupState, ServerFnError> {
        let tools = crate::config::CONFIG.ytdlp_tools();
        let youtube_available = tools.python.is_file()
            && tools.site_packages.join("yt_dlp").is_dir()
            && tools.deno.is_file()
            && tools.ffmpeg.as_ref().is_some_and(|p| p.is_file());
        let direct_available = direct_setup::available().await;
        let enabled = backends::enabled()
            .await
            .map_err(failure_error)?
            .into_iter()
            .filter(|m| m.id != AIRDCPP.id || direct_available)
            .map(|m| m.id.to_owned())
            .collect();
        let (soulseek, direct) = tokio::join!(soulseek_setup::status(), async {
            if direct_available {
                direct_setup::status().await
            } else {
                DirectSetupStatus::default()
            }
        });
        Ok(SourceSetupState {
            pending,
            enabled,
            youtube_available,
            direct_available,
            soulseek,
            direct,
            error: None,
        })
    }

    fn validate(current: &SourceSetupState, request: &SourceSetupRequest) -> Result<(), String> {
        // A tab opened before a revoke or login change must not re-publish
        // the library (or disconnect a replacement login) on the next save.
        if request.expected_username != current.soulseek.username
            || request.expected_sharing != current.soulseek.sharing
        {
            return Err("changed".into());
        }
        for (index, id) in request.enabled.iter().enumerate() {
            let allowed = [SLSKD.id, ARCHIVE.id, GDSTUDIO.id].contains(&id.as_str())
                || id == AIRDCPP.id && current.direct_available
                || id == YTDLP.id && (current.youtube_available || current.enabled.contains(id));
            if !allowed || request.enabled[..index].contains(id) {
                return Err("unavailable".into());
            }
        }
        if request.enabled.iter().any(|id| id == SLSKD.id)
            && (request.username.trim().is_empty() != request.password.is_empty()
                || request.username.trim().is_empty() && current.soulseek.username.is_none())
        {
            return Err("missing_login".into());
        }
        Ok(())
    }

    async fn apply(
        ctx: &UserCtx,
        current: &SourceSetupState,
        request: &SourceSetupRequest,
    ) -> Result<(), String> {
        validate(current, request)?;
        let want = |id: &str| request.enabled.iter().any(|s| s == id);
        let had = |id: &str| current.enabled.iter().any(|s| s == id);

        // A failure connecting another source must never prevent revoking a share.
        if !want(SLSKD.id) && (had(SLSKD.id) || current.soulseek.username.is_some()) {
            let disabled = soulseek_setup::disable().await;
            backends::set_soulseek_enabled(ctx, false)
                .await
                .map_err(|_| "storage")?;
            disabled?;
        }
        if want(SLSKD.id) {
            let username = if request.username.trim().is_empty() {
                current
                    .soulseek
                    .username
                    .as_deref()
                    .ok_or("missing_login")?
            } else {
                request.username.trim()
            };
            if !had(SLSKD.id)
                || !current.soulseek.connected
                || !request.password.is_empty()
                || current.soulseek.sharing != request.share
            {
                soulseek_setup::configure(&ctx.user_id, username, &request.password, request.share)
                    .await?;
                settings::save_app_config_in(
                    &crate::db::DB,
                    crate::secret_key::current(),
                    &settings::AppConfigUpdate {
                        slskd_url: Some("http://slskd:5030".into()),
                        slskd_api_key: Some(soulseek_setup::api_key().ok_or("storage")?),
                        clear_slskd_api_key: false,
                    },
                )
                .await
                .map_err(|_| "storage")?;
                if had(SLSKD.id) {
                    crate::services::reload_download_backend(SLSKD.id).await;
                }
                backends::set_soulseek_enabled(ctx, true)
                    .await
                    .map_err(|_| "storage")?;
            }
        }
        if current.direct_available
            && !want(AIRDCPP.id)
            && (had(AIRDCPP.id) || current.direct.nickname.is_some())
        {
            direct_setup::disable().await?;
            backends::set_enabled(ctx, AIRDCPP.id, false)
                .await
                .map_err(|_| "storage")?;
        }
        if want(AIRDCPP.id)
            && (!current.direct.connected
                || current.direct.nickname.as_deref() != Some(request.nickname.trim())
                || current.direct.hub.as_deref() != Some(request.hub.trim()))
        {
            direct_setup::configure(request.nickname.trim(), request.hub.trim()).await?;
        }
        for source in [AIRDCPP, YTDLP, ARCHIVE, GDSTUDIO] {
            if want(source.id) != had(source.id) {
                backends::set_enabled(ctx, source.id, want(source.id))
                    .await
                    .map_err(|_| "storage")?;
            }
        }
        if current.pending {
            AppConfig::set(PENDING, "false")
                .await
                .map_err(|_| "storage")?;
        }
        Ok(())
    }

    pub(super) async fn save(
        ctx: &UserCtx,
        request: SourceSetupRequest,
    ) -> Result<SourceSetupState, ServerFnError> {
        static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let _guard = LOCK.lock().await;
        let pending = match mode(&ctx.user_id).await? {
            SetupMode::FirstRun => true,
            SetupMode::Owner => false,
            _ => {
                return Err(forbidden_error(
                    "Only the owner can configure bundled sources.",
                ))
            }
        };
        let current = state(pending).await?;
        let error = apply(ctx, &current, &request)
            .await
            .err()
            .map(|error| match error.as_str() {
                "changed" | "missing_login" | "unavailable" | "login" | "connection" | "sharing"
                | "storage" | "direct" | "direct_hub" => error,
                _ => "source".into(),
            });
        let mut updated = state(pending && error.is_some()).await?;
        updated.error = error;
        Ok(updated)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn source_setup_mode_is_owner_only() {
            assert_eq!(classify(None, None, "a"), SetupMode::External);
            assert_eq!(classify(None, Some("a"), "a"), SetupMode::ExternalSources);
            assert_eq!(classify(Some("true"), None, "a"), SetupMode::Managed);
            assert_eq!(classify(Some("true"), Some("b"), "a"), SetupMode::Managed);
            assert_eq!(classify(Some("true"), Some("a"), "a"), SetupMode::FirstRun);
            assert_eq!(classify(Some("false"), Some("a"), "a"), SetupMode::Owner);
        }

        #[test]
        fn installer_ignores_existing_data_and_keeps_keys_on_restart() {
            let dir = tempfile::tempdir().unwrap();
            let marker = dir.path().join("first-run");
            let db = dir.path().join("database");
            std::fs::write(&db, b"old").unwrap();
            prepare_in(&marker, &[&db], || panic!()).unwrap();
            assert!(!marker.exists());
            assert!(prepare_in(&marker, &[], || Err("failed".into())).is_err());
            assert!(!marker.exists());
            prepare_in(&marker, &[], || Ok(())).unwrap();
            assert!(marker.exists());
            prepare_in(&marker, &[], || panic!()).unwrap();
        }

        #[test]
        fn accepts_local_only_and_refuses_unavailable_or_duplicate_sources() {
            let mut current = SourceSetupState::default();
            let mut request = SourceSetupRequest::default();
            assert!(validate(&current, &request).is_ok());
            for id in ["other", AIRDCPP.id, YTDLP.id, SLSKD.id] {
                request.enabled = vec![id.to_owned()];
                assert!(validate(&current, &request).is_err());
            }
            current.soulseek.username = Some("listener".into());
            request.expected_username = current.soulseek.username.clone();
            assert!(validate(&current, &request).is_ok());
            request.enabled = vec![ARCHIVE.id.into(), ARCHIVE.id.into()];
            assert!(validate(&current, &request).is_err());
        }

        #[test]
        fn a_stale_form_cannot_republish_or_replace_another_login() {
            let mut current = SourceSetupState::default();
            current.soulseek.username = Some("listener".into());
            let mut request = SourceSetupRequest {
                enabled: vec![SLSKD.id.into()],
                share: true,
                expected_username: current.soulseek.username.clone(),
                expected_sharing: true,
                ..Default::default()
            };
            assert_eq!(validate(&current, &request).unwrap_err(), "changed");
            request.expected_sharing = false;
            assert!(validate(&current, &request).is_ok());
            current.soulseek.username = Some("different".into());
            assert_eq!(validate(&current, &request).unwrap_err(), "changed");
            request.enabled.clear();
            assert_eq!(validate(&current, &request).unwrap_err(), "changed");
        }
    }
}
