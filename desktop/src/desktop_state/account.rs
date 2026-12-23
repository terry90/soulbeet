//! Whose library, favorites and waiting changes this device shows.

use base64::prelude::{Engine, BASE64_URL_SAFE_NO_PAD};
use client_core::models::SoulbeetAuth;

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
    /// it is, that decides, see [`client_core::SoulbeetCore::init_for`].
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::DesktopAuthKind;
    use client_core::models::NavidromeCredentials;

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
