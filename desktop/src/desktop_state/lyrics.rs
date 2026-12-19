use std::future::Future;

use client_core::models::SoulbeetAuth;
use dioxus::prelude::*;
use shared::client::TrackLyrics;
use ui::{DrawerTab, PlayerContext, PlayerState, Translator};

use super::{DesktopConfig, DesktopStudio};

#[derive(Clone, PartialEq)]
struct LyricsRequest {
    song_id: String,
    artist: String,
    title: String,
    base: Option<String>,
    auth: Option<SoulbeetAuth>,
    offline: bool,
}

impl LyricsRequest {
    fn current(state: &PlayerState, config: &DesktopConfig) -> Option<Self> {
        let track = state.current_track.as_ref().filter(|t| !t.id.is_empty())?;
        Some(Self {
            song_id: track.id.clone(),
            artist: track.artist.clone(),
            title: track.title.clone(),
            base: config.soulbeet_base_url.clone(),
            auth: config.soulbeet_auth(),
            offline: config.offline_only,
        })
    }

    async fn fetch(&self, client: &reqwest::Client) -> Result<Vec<TrackLyrics>, LyricsError> {
        if self.offline {
            return Err(LyricsError::Offline);
        }
        let base = self
            .base
            .as_deref()
            .filter(|url| !url.trim().is_empty())
            .ok_or(LyricsError::Disconnected)?;
        let mut req = client
            .get(format!("{}/api/client/lyrics", base.trim_end_matches('/')))
            .query(&[("song_id", &self.song_id)]);
        for (name, value) in [("artist", &self.artist), ("title", &self.title)] {
            if !value.trim().is_empty() {
                req = req.query(&[(name, value)]);
            }
        }
        if let Some(auth) = &self.auth {
            let (key, value) = auth.header_name_and_value();
            req = req.header(key, value);
        }
        req.send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(LyricsError::Request)?
            .json()
            .await
            .map_err(LyricsError::Request)
    }
}

enum LyricsError {
    Offline,
    Disconnected,
    Request(reqwest::Error),
}

impl LyricsError {
    fn message(&self, t: Translator) -> String {
        match self {
            Self::Offline => t.discover_offline_only_active(),
            Self::Disconnected => t.discover_connect_server_first(),
            Self::Request(err) if err.status() == Some(reqwest::StatusCode::UNAUTHORIZED) => {
                t.errors_session_expired()
            }
            Self::Request(err) if err.is_connect() || err.is_timeout() => {
                t.errors_server_unreachable()
            }
            Self::Request(_) => t.errors_try_again(),
        }
        .to_string()
    }
}

pub(crate) struct DesktopLyrics {
    pub lines: Vec<TrackLyrics>,
    pub loading: bool,
    pub fetched: bool,
    pub error: Option<String>,
    pub refresh: Callback<()>,
}

pub(crate) fn use_desktop_lyrics(studio: DesktopStudio, player: PlayerContext) -> DesktopLyrics {
    use_lyrics(
        player.state_signal(),
        studio.config,
        studio.active_drawer,
        move |request| async move { request.fetch(&studio.http_client()).await },
    )
}

fn use_lyrics<F>(
    state: Signal<PlayerState>,
    config: Signal<DesktopConfig>,
    drawer: Signal<Option<DrawerTab>>,
    fetch: impl Fn(LyricsRequest) -> F + Copy + 'static,
) -> DesktopLyrics
where
    F: Future<Output = Result<Vec<TrackLyrics>, LyricsError>> + 'static,
{
    let t = ui::use_i18n();
    let current = use_memo(move || LyricsRequest::current(&state.read(), &config.read()));
    let mut requested = use_signal(|| None::<LyricsRequest>);
    use_effect(move || {
        let visible = *drawer.read() == Some(DrawerTab::Lyrics);
        let track = current();
        // Keep a completed request when the drawer closes, but never start a hidden lookup.
        if *requested.peek() != track && (visible || requested.peek().is_some()) {
            requested.set(track.filter(|_| visible));
        }
    });

    // Dioxus cancels the previous request on track change, refresh and shell unmount.
    let mut response = use_resource(move || async move {
        let request = requested()?;
        let result = fetch(request.clone()).await;
        Some((request, result))
    });
    let refresh = use_callback(move |()| {
        response.clear();
        response.restart();
    });
    let track = current.read();
    let data = response.read();
    // A resource keeps its previous value while its replacement is pending.
    let result = data
        .as_ref()
        .and_then(Option::as_ref)
        .filter(|(request, _)| Some(request) == track.as_ref())
        .map(|(_, result)| result);
    DesktopLyrics {
        lines: result
            .and_then(|r| r.as_ref().ok())
            .cloned()
            .unwrap_or_default(),
        loading: track.is_some() && result.is_none(),
        fetched: result.is_some(),
        error: result.and_then(|r| r.as_ref().err()).map(|e| e.message(t)),
        refresh,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::task::{Context, Waker};
    use tokio::sync::oneshot;
    use ui::{PlaybackStatus, PlayerCommand, PlayerTrack};

    fn settle(dom: &mut VirtualDom) {
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..16 {
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            if std::pin::pin!(dom.wait_for_work())
                .poll(&mut cx)
                .is_pending()
            {
                return;
            }
        }
        panic!("Lyrics did not settle");
    }

    #[test]
    fn lyrics_follow_skips_and_gapless_advance_and_cancel_stale_requests() {
        #[derive(Clone, Copy)]
        struct Probe {
            state: Signal<PlayerState>,
            drawer: Signal<Option<DrawerTab>>,
            requests: Signal<Vec<(String, oneshot::Sender<()>)>>,
            view: Signal<Option<DesktopLyrics>>,
        }

        let mut dom = VirtualDom::new(|| {
            let mut probe = use_context::<Probe>();
            let config = use_signal(DesktopConfig::default);
            let view = use_lyrics(
                probe.state,
                config,
                probe.drawer,
                move |request| async move {
                    let (tx, rx) = oneshot::channel();
                    let mut requests = probe.requests;
                    requests.write().push((request.song_id, tx));
                    rx.await.unwrap();
                    Ok(vec![])
                },
            );
            probe.view.set(Some(view));
            rsx! {}
        });
        let mut probe = dom.in_scope(ScopeId::ROOT, || {
            let mut state = PlayerState::default();
            let tracks = ["a", "b", "c"]
                .into_iter()
                .map(|id| PlayerTrack {
                    id: id.into(),
                    ..Default::default()
                })
                .collect();
            state.hydrate_restored_session(tracks, 0, PlaybackStatus::Playing);
            Probe {
                state: Signal::new(state),
                drawer: Signal::new(None),
                requests: Signal::new(vec![]),
                view: Signal::new(None),
            }
        });
        dom.provide_root_context(probe);
        dom.rebuild_in_place();
        settle(&mut dom);
        assert!(probe.requests.peek().is_empty());

        probe.drawer.set(Some(DrawerTab::Lyrics));
        settle(&mut dom);
        let (a, late_a) = probe.requests.write().pop().unwrap();
        assert_eq!(a, "a");
        probe
            .state
            .write()
            .apply_local_command(&PlayerCommand::Next, &mut 0., &mut 0.);
        settle(&mut dom);
        let (b, reply_b) = probe.requests.write().pop().unwrap();
        assert_eq!(b, "b");
        reply_b.send(()).unwrap();
        settle(&mut dom);
        assert!(late_a.send(()).is_err());
        assert!(probe.view.peek().as_ref().unwrap().fetched);

        probe.drawer.set(None);
        settle(&mut dom);
        probe.drawer.set(Some(DrawerTab::Lyrics));
        settle(&mut dom);
        assert!(probe.requests.peek().is_empty());

        probe
            .state
            .write()
            .apply_local_command(&PlayerCommand::TrackEnded, &mut 0., &mut 0.);
        settle(&mut dom);
        let (c, reply_c) = probe.requests.write().pop().unwrap();
        assert_eq!(c, "c");
        assert!(probe.view.peek().as_ref().unwrap().loading);
        probe
            .state
            .write()
            .apply_local_command(&PlayerCommand::ClearQueue, &mut 0., &mut 0.);
        settle(&mut dom);
        assert!(reply_c.send(()).is_err());
        assert!(!probe.view.peek().as_ref().unwrap().loading);
    }
}
