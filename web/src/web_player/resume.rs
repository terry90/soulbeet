use super::WebStudioContext;
use dioxus::prelude::*;
use shared::resume::{merge, ResumePoint};
use ui::Auth;
use ui::PlayerContext;

#[derive(Clone, Copy)]
struct History(Signal<(String, Vec<ResumePoint>)>);

impl History {
    fn accept(mut self, uid: String, updates: Vec<ResumePoint>) {
        let mut state = self.0.write();
        if state.0 != uid {
            *state = (uid, Vec::new());
        }
        merge(&mut state.1, updates);
    }
}

pub(super) fn use_recorder(auth: Auth, studio: WebStudioContext, player: PlayerContext) {
    let history = use_context_provider(|| History(Signal::new(Default::default())));
    ui::resume::use_listens(player, move |mut point| {
        let Some(uid) = auth.peek_user_id() else {
            return;
        };
        if studio.triage_loaded_for.peek().as_ref() != Some(&uid)
            || studio.is_pending_discovery_song(&point.song_id)
        {
            return;
        }
        if let Some(slug) = point.collection_id.strip_prefix("mix:") {
            if let Some(id) = studio
                .contextual_mixes
                .peek()
                .iter()
                .find(|m| m.slug == slug)
                .and_then(|m| m.navidrome_playlist_id.clone())
            {
                point.collection_id = id;
            }
        }
        if !point.valid() {
            return;
        }
        history.accept(uid.clone(), vec![point.clone()]);
        if !player.offline_only() {
            spawn(async move {
                if let Ok(points) = auth
                    .call(api::save_resume_points(uid.clone(), vec![point]))
                    .await
                {
                    if auth.peek_user_id().as_ref() == Some(&uid) {
                        history.accept(uid, points);
                    }
                }
            });
        }
    });
}

pub fn use_home_history(auth: Auth, player: PlayerContext) -> Vec<ResumePoint> {
    let history = use_context::<History>();
    let _load = use_resource(move || async move {
        let Some(uid) = auth.user_id() else { return };
        if player.offline_only() {
            return;
        }
        if let Ok(points) = auth.call(api::get_resume_points(uid.clone())).await {
            if auth.peek_user_id().as_ref() == Some(&uid) {
                history.accept(uid, points);
            }
        }
    });
    #[cfg(feature = "web")]
    use_future(move || async move {
        let mut load = _load;
        loop {
            if crate::websocket::sleep_or_wake_on_foreground(3_600_000).await && !load.pending() {
                load.restart();
            }
        }
    });
    let state = history.0.read();
    if auth.user_id().as_ref() == Some(&state.0) {
        state.1.clone()
    } else {
        Vec::new()
    }
}
