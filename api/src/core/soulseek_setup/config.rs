//! slskd watches the mounted directory for atomic replacements. JSON flow
//! mappings are YAML, including when a password contains YAML punctuation.
//! The header records the original grant, which is never inferred on restart.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

const HEADER: &str = "# Soulbeet v1 ";
pub(super) const FILE: &str = "/data-managed/slskd.yml";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Grant {
    pub id: Uuid,
    pub owner: String,
    pub folder: String,
    pub path: PathBuf,
}

impl Grant {
    pub fn share_path(&self) -> String {
        format!("/public/{}/Music", self.id)
    }
}

#[derive(Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Login {
    pub username: String,
    pub password: String,
}

impl Login {
    pub fn new(username: &str, password: &str, saved: &Login) -> Result<Self, String> {
        let username = if username.is_empty() && password.is_empty() {
            &saved.username
        } else {
            username.trim()
        };
        let password = if password.is_empty() && saved.username == username {
            &saved.password
        } else {
            password
        };
        // YamlConfigurationProvider treats even quoted '~' and 'null' as unset.
        for value in [username, password] {
            if value.trim().is_empty()
                || value.len() > 255
                || value == "~"
                || value.eq_ignore_ascii_case("null")
                || value.contains(['\u{2028}', '\u{2029}'])
                || value.chars().any(char::is_control)
            {
                return Err("login".into());
            }
        }
        Ok(Self {
            username: username.into(),
            password: password.into(),
        })
    }
}

#[derive(Deserialize, Serialize)]
struct Authentication {
    username: String,
    password: String,
    api_key: String,
}

pub(super) struct Config {
    auth: Authentication,
    pub login: Login,
    pub grant: Option<Grant>,
}

fn random() -> String {
    Uuid::new_v4().simple().to_string()
}

impl Config {
    fn new() -> Self {
        Self {
            auth: Authentication {
                username: random(),
                password: random(),
                api_key: random(),
            },
            login: Login::default(),
            grant: None,
        }
    }

    pub fn key(&self) -> &str {
        &self.auth.api_key
    }

    fn directories(&self) -> Vec<String> {
        self.grant
            .iter()
            .map(|g| format!("[Music]{}", g.share_path()))
            .collect()
    }

    fn body(&self) -> Value {
        json!({
            // Let Soulbeet revalidate the owner and grant before reconnecting.
            "flags": { "no_connect": true },
            "remote_configuration": false,
            "web": { "authentication": self.auth },
            "soulseek": self.login,
            "shares": { "directories": self.directories() },
        })
    }

    pub fn loaded(&self, options: &Value) -> bool {
        // Credentials are redacted. A unique web username per revision lets us
        // distinguish a password-only change from a stale options snapshot.
        let username = options["soulseek"]["username"].as_str().unwrap_or_default();
        options["web"]["authentication"]["username"] == self.auth.username
            && username == self.login.username
            && options["shares"]["directories"] == json!(self.directories())
    }

    pub fn read(path: &Path) -> Option<Self> {
        if !fs::symlink_metadata(path).ok()?.is_file() {
            return None;
        }
        let raw = fs::read_to_string(path).ok()?;
        let (header, body) = raw.split_once('\n')?;
        let body: Value = serde_json::from_str(body).ok()?;
        let config = Self {
            grant: serde_json::from_str(header.strip_prefix(HEADER)?).ok()?,
            auth: serde_json::from_value(body["web"]["authentication"].clone()).ok()?,
            login: serde_json::from_value(body["soulseek"].clone()).ok()?,
        };
        // Never take over an operator's hand-edited configuration.
        (config.body() == body && !config.key().is_empty()).then_some(config)
    }

    fn write(&self, path: &Path, replace: bool) -> io::Result<()> {
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let tmp = parent.join(format!(".{}.tmp", random()));
        let mut file = OpenOptions::new()
            .write(true)
            .mode(0o600)
            .create_new(true)
            .open(&tmp)?;
        let result = (|| {
            writeln!(file, "{HEADER}{}", serde_json::to_string(&self.grant)?)?;
            serde_json::to_writer_pretty(&file, &self.body())?;
            file.sync_all()?;
            if replace {
                fs::rename(&tmp, path)?;
            } else {
                // Initializers racing on first boot must agree on one key.
                fs::hard_link(&tmp, path)?;
            }
            File::open(parent)?.sync_all()
        })();
        let _ = fs::remove_file(tmp);
        result
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        if !Self::read(path).is_some_and(|c| c.auth.username == self.auth.username) {
            return Err("storage".into());
        }
        self.auth.username = random();
        self.write(path, true).map_err(|_| "storage".into())
    }
}

pub(super) fn init(path: &Path) -> Result<(), String> {
    if !path.try_exists().map_err(|_| "storage")? {
        if let Err(e) = Config::new().write(path, false) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err("storage".into());
            }
        }
    }
    Config::read(path)
        .map(|_| ())
        .ok_or_else(|| "storage".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn provision_once_then_reload_credentials_together() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slskd.yml");
        init(&path).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let mut cfg = Config::read(&path).unwrap();
        assert!(cfg.login.username.is_empty());
        assert_ne!(cfg.auth.api_key, cfg.auth.password);
        assert!(cfg.grant.is_none());
        let password = format!("{}' # Ψ: \"! ", random());
        cfg.login = Login::new("listener", &password, &cfg.login).unwrap();
        cfg.save(&path).unwrap();
        let prior = cfg.body();
        init(&path).unwrap();
        let mut saved = Config::read(&path).unwrap();
        assert!(saved.login == cfg.login);
        assert!(saved.key() == cfg.key());
        assert!(saved.loaded(&prior));
        assert!(Login::new("listener", "", &saved.login).unwrap() == saved.login);
        assert!(Login::new("", "", &saved.login).unwrap() == saved.login);
        for bad in ["", " ", "~", "NULL", "x\ny"] {
            assert!(Login::new("another", bad, &saved.login).is_err());
        }
        saved.login.password = random();
        saved.save(&path).unwrap();
        assert!(!saved.loaded(&prior));
        assert!(cfg.save(&path).is_err(), "stale writer");
        saved.login = Login::default();
        saved.save(&path).unwrap();
        assert!(Config::read(&path).unwrap().login == Login::default());
    }

    #[test]
    fn operator_file_is_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("slskd.yml");
        let custom = "soulseek:\n  username: external";
        fs::write(&path, custom).unwrap();
        assert!(init(&path).is_err());
        assert!(Config::new().save(&path).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), custom);
    }
}
