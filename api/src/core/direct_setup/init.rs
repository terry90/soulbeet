//! Run before the optional Compose sidecar starts. Only this process mounts both volumes.

use crate::oauth::secrets::new_secret;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::io::{self, Write};
use std::path::Path;

pub(super) const SETUP: &str = "/direct-setup";
pub(super) const WORKER: &str = "soulbeet";
pub(super) const MANAGER: &str = "setup";

const SETTINGS: &str = r#"<DCPlusPlus>
    <Settings>
        <DownloadDirectory type="string">/Downloads/</DownloadDirectory>
        <AutoDetectIncomingConnection type="int">0</AutoDetectIncomingConnection>
        <AutoDetectIncomingConnection6 type="int">0</AutoDetectIncomingConnection6>
        <IncomingConnections type="int">2</IncomingConnections>
        <IncomingConnections6 type="int">2</IncomingConnections6>
        <UsePartialSharing type="int">0</UsePartialSharing>
        <AutoFollow type="int">0</AutoFollow>
        <MinimumSearchInterval type="int">20</MinimumSearchInterval>
    </Settings>
</DCPlusPlus>"#;

#[derive(Serialize, Deserialize)]
pub(super) struct Credentials {
    pub setup: String,
    pub downloader: String,
}

impl Credentials {
    pub fn read(dir: &Path) -> io::Result<Self> {
        let saved: Self = serde_json::from_slice(&fs::read(dir.join("credentials"))?)?;
        if saved.setup.len() != 43
            || saved.downloader.len() != 43
            || saved.setup == saved.downloader
        {
            return Err(io::Error::other("Invalid Direct Connect credentials"));
        }
        Ok(saved)
    }

    fn users(&self) -> serde_json::Value {
        // AirDC++ hashes these on first save. Neither account can add shares or edit settings.
        json!({"version":1, "settings":{"users":[
            {"username":MANAGER, "password":self.setup, "last_login":0,
             "permissions":["hubs_view","hubs_edit","favorite_hubs_view","favorite_hubs_edit"]},
            {"username":WORKER, "password":self.downloader, "last_login":0,
             "permissions":soulbeet::airdcpp::PERMISSIONS}
        ]}})
    }
}

/// Publish a complete file without following a symlink or replacing an existing configuration.
fn create(path: &Path, contents: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(uuid::Uuid::new_v4().simple().to_string());
    let mut options = fs::OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.write(true).create_new(true).open(&tmp)?;
    file.write_all(contents)?;
    file.sync_all()?;
    fs::hard_link(&tmp, path)?;
    fs::remove_file(tmp)
}

#[cfg(target_os = "linux")]
fn prepare_downloads(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::{chown, MetadataExt, PermissionsExt};

    // Docker creates a missing bind mount as root:root 0755. Only grant the Compose
    // sidecar's group write access on a fresh, empty mount with those exact defaults.
    let m = path.symlink_metadata()?;
    if m.is_dir()
        && m.uid() == 0
        && m.gid() == 0
        && m.mode() & 0o7777 == 0o755
        && fs::read_dir(path)?.next().is_none()
    {
        chown(path, None, Some(1000))?;
        fs::set_permissions(path, fs::Permissions::from_mode(0o775))?;
    }
    Ok(())
}

fn seed(setup: &Path, data: &Path, downloads: &Path) -> io::Result<()> {
    let settings = data.join("DCPlusPlus.xml");
    let users = data.join("web-users.json");
    let enabled = setup.join("enabled").try_exists()?;
    let credentials = if setup.join("credentials").try_exists()? {
        Credentials::read(setup)?
    } else {
        if enabled || fs::read_dir(data)?.next().is_some() {
            return Err(io::Error::other(
                "Existing Direct Connect data without credentials",
            ));
        }
        #[cfg(target_os = "linux")]
        prepare_downloads(downloads)?;
        #[cfg(not(target_os = "linux"))]
        let _ = downloads;
        let credentials = Credentials {
            setup: new_secret(),
            downloader: new_secret(),
        };
        create(
            &setup.join("credentials"),
            &serde_json::to_vec(&credentials)?,
        )?;
        credentials
    };
    // AirDC++ owns and rewrites both files after startup. Never repair a damaged
    // volume with the image's defaults, which include a well-known admin password.
    if !enabled && !settings.try_exists()? {
        create(&settings, SETTINGS.as_bytes())?;
    }
    if !enabled && !users.try_exists()? {
        create(&users, &serde_json::to_vec(&credentials.users())?)?;
    }
    let config: serde_json::Value = serde_json::from_slice(&fs::read(users)?)?;
    let accounts = config["settings"]["users"].as_array();
    if !settings.is_file()
        || !accounts.is_some_and(|accounts| {
            accounts.len() == 2
                && [WORKER, MANAGER].iter().all(|name| {
                    accounts.iter().any(|a| {
                        a["username"] == *name
                            && a["permissions"]
                                .as_array()
                                .is_some_and(|grants| grants.iter().all(|p| p != "admin"))
                    })
                })
        })
    {
        return Err(io::Error::other("Unexpected Direct Connect configuration"));
    }
    Ok(())
}

pub fn initialize() -> Result<(), String> {
    seed(
        Path::new(SETUP),
        Path::new("/direct-data"),
        Path::new("/Downloads"),
    )
    .map_err(|e| format!("Failed to initialize Direct Connect: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn private_users_are_seeded_only_once_and_missing_volumes_fail_closed() {
        let (setup, data, downloads) = (tempdir().unwrap(), tempdir().unwrap(), tempdir().unwrap());
        let run = || seed(setup.path(), data.path(), downloads.path());
        run().unwrap();
        let credentials = setup.path().join("credentials");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                credentials.metadata().unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        let users = data.path().join("web-users.json");
        let saved = Credentials::read(setup.path()).unwrap();
        let mut seeded: serde_json::Value =
            serde_json::from_slice(&fs::read(&users).unwrap()).unwrap();
        assert!(seeded == saved.users());
        for user in seeded["settings"]["users"].as_array().unwrap() {
            assert_ne!(user["username"], "admin");
            assert!(user["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p != "admin" && p != "settings_edit" && p != "share_edit"));
        }
        assert!(!data.path().join("Favorites.xml").exists());
        fs::write(setup.path().join("enabled"), "").unwrap();
        seeded["settings"]["users"][0]["last_login"] = json!(123);
        fs::write(&users, serde_json::to_vec(&seeded).unwrap()).unwrap();
        run().unwrap();
        assert!(saved.setup == Credentials::read(setup.path()).unwrap().setup);
        assert!(fs::read(&users).unwrap() == serde_json::to_vec(&seeded).unwrap());
        seeded["settings"]["users"][0]["permissions"] = json!(["admin"]);
        fs::write(&users, serde_json::to_vec(&seeded).unwrap()).unwrap();
        assert!(run().is_err());
        fs::remove_file(&credentials).unwrap();
        assert!(run().is_err());
        assert!(!credentials.exists());
    }
}
