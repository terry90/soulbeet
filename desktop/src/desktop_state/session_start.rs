//! What a session asks its server for first.

use client_core::error::CoreResult;
use client_core::{EndlessSettings, EndlessState, SoulbeetCore};

/// Has the list of transfers followed before anything else, which can take the server seconds, and
/// then brings the settings of Endless in line with the server.
pub(super) async fn start_with_transfers(
    core: &SoulbeetCore,
    follow_transfers: impl FnOnce(),
    settings: EndlessSettings,
) -> CoreResult<EndlessState> {
    follow_transfers();
    core.sync_endless_settings(settings, None, true, None).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::models::{CachePolicy, ClientConfig, DevicePlatform, SoulbeetAuth};
    use std::sync::Arc;
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::TcpListener;
    use tokio::sync::watch;

    /// A server that takes every request and answers none, and the paths it was asked for.
    async fn silent_server() -> (String, watch::Receiver<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (asked, paths) = watch::channel(Vec::new());
        tokio::spawn(async move {
            let mut open = Vec::new();
            while let Ok((socket, _)) = listener.accept().await {
                let mut socket = BufReader::new(socket);
                let mut line = String::new();
                socket.read_line(&mut line).await.unwrap();
                let path = line.split(' ').nth(1).unwrap_or_default().to_string();
                asked.send_modify(|paths| paths.push(path));
                open.push(socket);
            }
        });
        (base, paths)
    }

    #[tokio::test]
    async fn the_list_of_transfers_waits_for_no_other_answer() {
        let dir = tempfile::tempdir().unwrap();
        let (base, mut asked) = silent_server().await;
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("client.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(base),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("session".into())),
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        })
        .await
        .unwrap();
        let core = Arc::new(core);
        let list = Arc::clone(&core);
        let follow = move || {
            tokio::spawn(async move { list.connect_transfers_ws().await });
        };
        let started = start_with_transfers(&core, follow, EndlessSettings::default());
        let both = asked.wait_for(|paths| {
            let is_list = |path: &String| path.starts_with("/api/downloads/updates?");
            paths.iter().any(is_list) && !paths.iter().all(is_list)
        });
        tokio::select! {
            biased;
            both = both => assert!(both.is_ok()),
            _ = started => panic!("the settings had no answer, and nobody asked for the list"),
        }
    }
}
