//! Whose library, favorites and waiting changes this device shows.

use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use client_core::error::CoreResult;
use client_core::models::{ClientConfig, SoulbeetAuth};
use client_core::{OpenedLibrary, SoulbeetCore};
use shared::client::ClientBootstrap;

use super::DesktopConfig;

/// The user a session belongs to. Every new session of the same user names them again.
fn user(token: &str) -> Option<String> {
    let claims = BASE64_URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
    let claims: serde_json::Value = serde_json::from_slice(&claims).ok()?;
    claims["sub"].as_str().map(str::to_string)
}

fn server(url: &str) -> String {
    let url = url.trim();
    let url = url::Url::parse(url).map_or_else(|_| url.to_string(), String::from);
    url.trim_end_matches('/').to_string()
}

impl DesktopConfig {
    /// Names the account that is signed in by the address of its server. Where the server says who
    /// it is, that decides, see [`SoulbeetCore::init_for`].
    pub(super) fn account(&self) -> String {
        let soulbeet = (self.soulbeet_base_url.as_deref()).filter(|url| !url.trim().is_empty());
        if let (Some(url), Some(auth)) = (soulbeet, self.soulbeet_auth()) {
            let (SoulbeetAuth::Bearer(token) | SoulbeetAuth::SessionCookie(token)) = auth;
            return format!("soulbeet {} {}", server(url), user(&token).unwrap_or(token));
        }
        self.navidrome.as_ref().map_or_else(String::new, |music| {
            format!("music {} {}", server(&music.base_url), music.username.trim().to_lowercase())
        })
    }

    /// What the notes of this account are filed under: what the server calls it, which is the same
    /// at every address, and the address, where notes from before the server said so are.
    pub(super) fn names(&self, told: Option<&ClientBootstrap>) -> Vec<String> {
        let on_server = self.account_key.as_ref().or_else(|| told?.account_key.as_ref());
        let on_server = on_server.map(|key| format!("account {key}"));
        on_server.into_iter().chain([self.account()]).collect()
    }

    /// A new session, with what the server calls its account. Both are saved together, so that a
    /// start after a sign-in that was cut short opens the same library.
    pub(super) fn signed_in(mut self, told: &ClientBootstrap) -> Self {
        self.account_key = told.account_key.clone();
        self.library = None;
        self
    }

    pub(super) async fn open_library(
        &self,
        client: ClientConfig,
    ) -> CoreResult<(SoulbeetCore, OpenedLibrary)> {
        let on_server = self.account_key.as_deref();
        SoulbeetCore::init_for(client, &self.account(), on_server, self.library.as_ref()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::DesktopAuthKind;
    use crate::waiting_removals::RemovalFile;
    use client_core::models::{NavidromeCredentials, OutboxMutation};
    use ui::{PendingDropItem, Removal};

    fn session(user: &str, id: &str) -> String {
        let claims = format!(r#"{{"sub":"{user}","ver":1,"jti":"{id}","iat":1,"exp":2}}"#);
        format!("e30.{}.c2ln", BASE64_URL_SAFE_NO_PAD.encode(claims))
    }

    fn signed_in(url: &str, token: &str, auth_kind: DesktopAuthKind) -> String {
        DesktopConfig {
            soulbeet_base_url: Some(url.into()),
            auth_token: Some(token.into()),
            auth_kind,
            ..Default::default()
        }
        .account()
    }

    #[test]
    fn an_account_is_the_server_and_the_user_whatever_the_session() {
        let first = session("anna", "1");
        let anna = signed_in("https://music.example", &first, DesktopAuthKind::SessionCookie);
        for (url, token, kind) in [
            ("https://music.example/", session("anna", "2"), DesktopAuthKind::Bearer),
            ("https://Music.Example:443", format!("auth_token={first}"), DesktopAuthKind::SessionCookie),
        ] {
            assert_eq!(signed_in(url, &token, kind), anna);
        }
        for (url, user) in [
            ("https://music.example", "ben"),
            // The first user has the same id on every server.
            ("https://other.example", "anna"),
            ("https://music.example/two", "anna"),
        ] {
            assert_ne!(signed_in(url, &session(user, "1"), DesktopAuthKind::Bearer), anna);
        }
        let unknown = ["one", "two"]
            .map(|token| signed_in("https://music.example", token, DesktopAuthKind::Bearer));
        assert_ne!(unknown[0], unknown[1], "a session nobody can read is never shared");
    }

    fn told(account_key: Option<&str>) -> ClientBootstrap {
        serde_json::from_value(serde_json::json!({
            "user_id": "1", "username": "listener", "is_admin": false, "navidrome": null,
            "capabilities": shared::client::ServerCapabilities::default(), "promote_threshold": 3,
            "auto_delete_enabled": false, "discovery_enabled": false, "account_key": account_key,
        }))
        .unwrap()
    }

    /// As the next start reads it from the disk.
    fn saved(config: &DesktopConfig) -> DesktopConfig {
        serde_json::from_str(&serde_json::to_string(config).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn only_a_saved_session_from_before_the_upgrade_can_adopt_the_old_library() {
        for signed_in in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.json");
            let mut old = serde_json::json!({
                "db_path": dir.path().join("client.db"),
                "cache_dir": dir.path().join("audio"),
                "cover_art_dir": dir.path().join("covers"),
                "offline_only": true,
            });
            if signed_in {
                old["soulbeet_base_url"] = "https://music.example".into();
                old["auth_token"] = session("anna", "1").into();
            }
            std::fs::write(&path, old.to_string()).unwrap();
            let mut cfg = DesktopConfig::load_from_path(&path).unwrap();
            let legacy = SoulbeetCore::init(cfg.to_client_config()).await.unwrap();
            legacy.enqueue_mutation(OutboxMutation::Star {
                song_id: "s1".into(),
                starred: true,
                discovery_track_id: None,
            }).await.unwrap();
            legacy.pool().close().await;
            if !signed_in {
                cfg.soulbeet_base_url = Some("https://music.example".into());
                cfg.auth_token = Some(session("ben", "2"));
                cfg = cfg.signed_in(&told(None));
            }
            // The first save precedes opening the library, even if the app stops there.
            for _ in 0..3 {
                cfg.save_to_path(&path).unwrap();
                cfg = DesktopConfig::load_from_path(&path).unwrap();
                let (core, opened) = cfg.open_library(cfg.to_client_config()).await.unwrap();
                assert_eq!(core.local_paths().0 == dir.path().join("client.db"), signed_in);
                assert_eq!(core.pending_outbox().await.unwrap().len(), usize::from(signed_in));
                cfg.library = Some(opened);
                core.pool().close().await;
            }
        }
    }

    #[tokio::test]
    async fn a_sign_in_that_was_cut_short_opens_the_same_library_at_every_start() {
        let dir = tempfile::tempdir().unwrap();
        let session_at = |url: &str, user: &str| DesktopConfig {
            soulbeet_base_url: Some(url.into()),
            auth_token: Some(session(user, "1")),
            db_path: Some(dir.path().join("client.db")),
            cache_dir: Some(dir.path().join("audio")),
            cover_art_dir: Some(dir.path().join("covers")),
            ..Default::default()
        };
        let mut at_home = session_at("http://192.0.2.1:9765", "anna").signed_in(&told(Some("anna's")));
        let (core, library) = at_home.open_library(at_home.to_client_config()).await.unwrap();
        at_home.library = Some(library);
        core.enqueue_mutation(OutboxMutation::Star {
            song_id: "s1".into(),
            starred: true,
            discovery_track_id: None,
        })
        .await
        .unwrap();
        drop(core);

        // The app ends before it could note the library of the new session.
        let sign_in = |user: &str, key: Option<&str>| {
            saved(&DesktopConfig {
                library: at_home.library.clone(),
                account_key: at_home.account_key.clone(),
                ..session_at("https://music.example", user)
            }
            .signed_in(&told(key)))
        };
        let mut anna = sign_in("anna", Some("anna's"));
        for start in 0..3 {
            let (core, library) = anna.open_library(anna.to_client_config()).await.unwrap();
            assert_eq!(core.pending_outbox().await.unwrap().len(), 1, "start {start}");
            if start > 0 {
                anna.library = Some(library);
                anna = saved(&anna);
            }
        }
        for key in [Some("ben's"), None] {
            let ben = sign_in("ben", key);
            let (core, _) = ben.open_library(ben.to_client_config()).await.unwrap();
            assert!(core.pending_outbox().await.unwrap().is_empty(), "{key:?}");
        }
    }

    #[test]
    fn a_song_that_waits_to_leave_is_found_at_the_new_address_of_the_server() {
        let dir = tempfile::tempdir().unwrap();
        let file = RemovalFile::beside(&dir.path().join("config.json"));
        let song = |id: &str| PendingDropItem {
            song_id: id.into(),
            discovery_track_id: None,
            title: id.into(),
        };
        let sign_in = |url: &str, user: &str, key: Option<&str>| {
            let session = DesktopConfig {
                soulbeet_base_url: Some(url.into()),
                auth_token: Some(session(user, "1")),
                ..Default::default()
            };
            session.signed_in(&told(key))
        };
        let notes = |config: &DesktopConfig| file.of(config.names(None));
        let (home, moved) = ("http://192.0.2.1:9765", "https://music.example");
        // Written down before the server said who the listener is, in the file as it was then.
        let old = serde_json::json!([{
            "user_id": sign_in(home, "anna", None).account(),
            "item": song("old"), "due_ms": 1, "removal": "delete",
        }]);
        std::fs::write(dir.path().join("waiting-removals.json"), old.to_string()).unwrap();

        let at_home = sign_in(home, "anna", Some("anna's"));
        assert_eq!(notes(&at_home).all(), [(song("old"), Removal::Delete)]);
        notes(&at_home).remember(&song("new"), Removal::Delete);

        let anna = notes(&sign_in(moved, "anna", Some("anna's")));
        assert_eq!(anna.all(), [(song("new"), Removal::Delete)]);
        for (url, key) in [(home, "ben's"), (moved, "ben's")] {
            let ben = notes(&sign_in(url, "ben", Some(key)));
            assert!(ben.all().is_empty() && !ben.forget(&song("new")), "{url}");
        }
        // A session from before learns it with the next answer of the server.
        let told = told(Some("anna's"));
        let session = sign_in(home, "anna", None);
        assert_eq!(file.of(session.names(Some(&told))).all().len(), 2);

        assert!(anna.forget(&song("new")));
        notes(&at_home).remember(&song("old"), Removal::Drop);
        assert_eq!(notes(&at_home).all(), [(song("old"), Removal::Drop)], "each song is noted once");
        assert!(notes(&at_home).forget(&song("old")));
        assert!(!dir.path().join("waiting-removals.json").exists());
    }

    #[test]
    fn without_a_soulbeet_server_the_music_server_names_the_account() {
        let listener = |url: &str, name: &str| {
            DesktopConfig {
                navidrome: Some(NavidromeCredentials {
                    base_url: url.into(),
                    username: name.into(),
                    subsonic_salt: "salt".into(),
                    subsonic_token: "token".into(),
                    api_version: "1.16.1".into(),
                    client_name: "Soulbeet".into(),
                }),
                ..Default::default()
            }
            .account()
        };
        let anna = listener("https://music.example", "Anna");
        assert_eq!(listener("https://music.example/", "anna"), anna);
        assert_ne!(listener("https://music.example", "ben"), anna);
    }
}
