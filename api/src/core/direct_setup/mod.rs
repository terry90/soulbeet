//! Manage only the private Compose profile on a new, bundled installation.
//! An existing external AirDC++ configuration always takes precedence.

mod init;

use crate::db::DB;
use crate::models::app_config::{keys, AppConfig};
use crate::server_fns::source_setup::DirectSetupStatus;
pub use init::initialize;
use init::{Credentials, MANAGER, SETUP, WORKER};
use soulbeet::airdcpp::{AirdcppError, Connection, Sidecar, BUNDLED_URL};
use sqlx::SqliteConnection;
use std::path::Path;
use std::time::Duration;

pub(crate) const MANAGED: &str = "airdcpp_managed";

fn profile() -> bool {
    Path::new(SETUP).join("enabled").is_file() && Path::new(SETUP).join("credentials").is_file()
}

async fn eligible(db: &mut SqliteConnection) -> Result<bool, String> {
    if AppConfig::get_in(&mut *db, "setup_bundled")
        .await?
        .as_deref()
        != Some("true")
    {
        return Ok(false);
    }
    let url = AppConfig::get_in(&mut *db, keys::AIRDCPP_URL).await?;
    let user = AppConfig::get_in(&mut *db, keys::AIRDCPP_USERNAME).await?;
    if AppConfig::get_in(&mut *db, MANAGED).await?.as_deref() == Some("true") {
        return Ok(url.as_deref() == Some(BUNDLED_URL) && user.as_deref() == Some(WORKER));
    }
    Ok(url.is_none()
        && user.is_none()
        && AppConfig::get_in(db, keys::AIRDCPP_PASSWORD)
            .await?
            .is_none())
}

pub(crate) async fn available_in(db: &mut SqliteConnection) -> Result<bool, String> {
    Ok(profile() && eligible(db).await?)
}

pub async fn available() -> bool {
    if !profile() {
        return false;
    }
    let Ok(mut tx) = DB.begin().await else {
        return false;
    };
    eligible(&mut tx).await.unwrap_or(false)
}

fn client(user: &str, password: String) -> Result<Sidecar, String> {
    Sidecar::new(Connection {
        url: BUNDLED_URL.into(),
        username: user.into(),
        password,
    })
    .map_err(|_| "direct".into())
}

async fn manager() -> Result<Sidecar, String> {
    if !available().await
        || AppConfig::get(MANAGED)
            .await
            .map_err(|_| "storage")?
            .as_deref()
            != Some("true")
    {
        return Err("direct".into());
    }
    client(
        MANAGER,
        Credentials::read(Path::new(SETUP))
            .map_err(|_| "direct")?
            .setup,
    )
}

pub async fn status() -> DirectSetupStatus {
    let Ok(sidecar) = manager().await else {
        return DirectSetupStatus::default();
    };
    let Ok(Ok(Some(hub))) =
        tokio::time::timeout(Duration::from_secs(3), sidecar.managed_hub()).await
    else {
        return DirectSetupStatus::default();
    };
    DirectSetupStatus {
        nickname: Some(hub.nick),
        hub: Some(hub.url),
        connected: hub.connected,
    }
}

fn valid(nick: &str, hub: &str) -> bool {
    !nick.is_empty()
        && nick.len() <= 35
        && !nick
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "|$<>".contains(c))
        && hub.len() <= 512
        && !hub
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || "@%\\|".contains(c))
        && url::Url::parse(hub).is_ok_and(|url| {
            matches!(url.scheme(), "adc" | "adcs" | "dchub" | "nmdc" | "nmdcs")
                && url.host().is_some()
                && url.port() != Some(0)
                && url.username().is_empty()
                && url.password().is_none()
                && matches!(url.path(), "" | "/")
                && url.query().is_none()
                && url.fragment().is_none()
                && url.as_str() == hub
        })
}

pub async fn configure(nickname: &str, hub: &str) -> Result<(), String> {
    if !valid(nickname, hub) {
        return Err("direct_hub".into());
    }
    // Reserve ownership before any network request, serialized with legacy credential edits.
    let mut tx = DB
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|_| "storage")?;
    if !available_in(&mut tx).await.map_err(|_| "storage")? {
        return Err("direct".into());
    }
    let credentials = Credentials::read(Path::new(SETUP)).map_err(|_| "direct")?;
    let encrypted = crate::crypto::encrypt(crate::secret_key::current(), &credentials.downloader)
        .map_err(|_| "storage")?;
    for (name, value) in [
        (MANAGED, "true"),
        (keys::AIRDCPP_URL, BUNDLED_URL),
        (keys::AIRDCPP_USERNAME, WORKER),
        (keys::AIRDCPP_PASSWORD, encrypted.as_str()),
    ] {
        AppConfig::set_in(&mut *tx, name, value)
            .await
            .map_err(|_| "storage")?;
    }
    tx.commit().await.map_err(|_| "storage")?;
    soulbeet::airdcpp::forget_refusals();
    crate::services::reload_download_backend(shared::backends::AIRDCPP.id).await;
    client(WORKER, credentials.downloader)?
        .check_bundled_downloads(crate::config::CONFIG.download_path())
        .await
        .map_err(|e| match e {
            AirdcppError::OtherFolder { .. } | AirdcppError::FolderNotWritable { .. } => "storage",
            _ => "direct",
        })?;
    client(MANAGER, credentials.setup)?
        .configure_managed_hub(nickname, hub.trim_end_matches('/'))
        .await
        .map_err(|e| match e {
            AirdcppError::NoHub | AirdcppError::Status { .. } => "direct_hub".into(),
            _ => "direct".into(),
        })
}

pub async fn disable() -> Result<(), String> {
    manager()
        .await?
        .disable_managed_hub()
        .await
        .map_err(|_| "direct".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_db;
    use crate::secret_key::SecretKey;
    use crate::server_fns::airdcpp::{stored, SidecarSettingsUpdate};

    #[test]
    fn only_a_nickname_and_a_plain_hub_address_are_accepted() {
        for hub in [
            "adc://host",
            "adcs://hub.example.org:411",
            "dchub://host:411/",
            "nmdcs://host",
        ] {
            assert!(valid("listener", hub), "{hub}");
        }
        for hub in [
            "http://host",
            "adcs://",
            "adc://user@host",
            "adc://host/a",
            "adc://host#tag",
            "adc://host?key=value",
            "dchub://host:0",
            "adc://host%2fother",
            "adcs://host\nother",
            "adc://host|other",
        ] {
            assert!(!valid("listener", hub), "{hub}");
        }
        for nick in ["", "a b", "a|b", "$name", "a\nb", "<listener>"] {
            assert!(!valid(nick, "adc://host"));
        }
    }

    #[tokio::test]
    async fn an_external_install_stays_external_even_if_the_address_matches() {
        let db = test_db::migrated().await;
        let mut tx = db.begin().await.unwrap();
        assert!(!eligible(&mut tx).await.unwrap());
        AppConfig::set_in(&mut *tx, "setup_bundled", "true")
            .await
            .unwrap();
        assert!(eligible(&mut tx).await.unwrap());
        AppConfig::set_in(&mut *tx, keys::AIRDCPP_URL, BUNDLED_URL)
            .await
            .unwrap();
        AppConfig::set_in(&mut *tx, keys::AIRDCPP_USERNAME, WORKER)
            .await
            .unwrap();
        assert!(!eligible(&mut tx).await.unwrap());
        AppConfig::set_in(&mut *tx, MANAGED, "true").await.unwrap();
        assert!(eligible(&mut tx).await.unwrap());
        AppConfig::set_in(&mut *tx, keys::AIRDCPP_URL, "http://elsewhere")
            .await
            .unwrap();
        assert!(!eligible(&mut tx).await.unwrap());
    }

    #[tokio::test]
    async fn changing_to_an_external_url_never_carries_over_a_managed_password() {
        let db = test_db::migrated().await;
        let key = SecretKey::new("k".repeat(40));
        AppConfig::set_in(&db, MANAGED, "true").await.unwrap();
        AppConfig::set_in(&db, keys::AIRDCPP_PASSWORD, "opaque")
            .await
            .unwrap();
        let update = SidecarSettingsUpdate {
            url: "http://external:5600".into(),
            username: "external".into(),
            password: None,
        };
        stored::store_in(&db, &key, &update).await.unwrap();
        assert!(!stored::read_in(&db).await.unwrap().password_set);
        assert!(AppConfig::get_in(&db, MANAGED).await.unwrap().is_none());
    }
}
