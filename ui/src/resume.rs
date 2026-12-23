use crate::{
    format_duration, use_i18n, ArtFallbackKind, CoverImage, IconPause, IconPlay, PlaybackFailure,
    PlaybackStatus, PlayerContext, PlaylistArtwork,
};
use dioxus::prelude::*;
use shared::{endless::QueueItemOrigin, resume::ResumePoint};

#[derive(Default)]
struct Sampler {
    last: Option<ResumePoint>,
    saved_ms: i64,
}

impl Sampler {
    fn sample(&mut self, current: Option<ResumePoint>, playing: bool) -> Option<ResumePoint> {
        let previous = self.last.take();
        let same = previous
            .as_ref()
            .zip(current.as_ref())
            .is_some_and(|(a, b)| {
                a.same_collection(b) && a.song_id == b.song_id && a.index == b.index
            });
        let flushed = previous.filter(|p| p.position_ms >= 3000 && p.played_at_ms != self.saved_ms);
        if !same {
            self.saved_ms = 0;
        }
        let Some(point) = current.filter(|_| playing || same) else {
            return flushed;
        };
        let save = point.position_ms >= 3000
            && (self.saved_ms == 0
                || !playing
                || point.played_at_ms - self.saved_ms >= 15_000
                || point.finishing() && flushed.as_ref().is_some_and(|p| !p.finishing()));
        if save {
            self.saved_ms = point.played_at_ms;
        }
        if playing {
            self.last = Some(point.clone());
        }
        if save {
            Some(point)
        } else if !same {
            flushed
        } else {
            None
        }
    }
}

/// Observe actual local audio, including playback while Home is unmounted.
pub fn use_listens(player: PlayerContext, mut save: impl FnMut(ResumePoint) + 'static) {
    let mut sampler = use_signal(Sampler::default);
    use_effect(move || {
        let signal = player.state_signal();
        let state = signal.read();
        if matches!(
            state.status,
            PlaybackStatus::Buffering | PlaybackStatus::Recovering(_)
        ) {
            return;
        }
        let playing = state.status.is_playing();
        let point = state
            .current_track
            .as_ref()
            .filter(|t| {
                state.remote_device_id.is_none()
                    && !t.is_discovery
                    && t.origin != QueueItemOrigin::Endless
                    && (playing || state.status == PlaybackStatus::Paused)
            })
            .map(|t| {
                let playlist = state
                    .source_playlist_id
                    .clone()
                    .or_else(|| state.source_mix_slug.as_ref().map(|s| format!("mix:{s}")));
                ResumePoint {
                    playlist: playlist.is_some(),
                    collection_id: playlist
                        .or_else(|| state.source_album_id.clone())
                        .or_else(|| t.album_id.clone())
                        .unwrap_or_default(),
                    song_id: t.id.clone(),
                    song_title: t.title.clone(),
                    album: t.album.clone().unwrap_or_default(),
                    cover_art_id: t.cover_art_id.clone(),
                    index: state.queue_index.unwrap_or_default() as u32,
                    position_ms: (player.position_secs() * 1000.0).round() as u64,
                    duration_ms: (player.duration_secs() * 1000.0).round() as u64,
                    played_at_ms: chrono::Utc::now().timestamp_millis(),
                }
            });
        drop(state);
        let point = sampler.write().sample(point, playing);
        if let Some(point) = point {
            save(point);
        }
    });
}

/// Buttons whose songs have to be fetched before they play.
#[derive(Clone, Copy)]
pub struct LateStarts {
    player: PlayerContext,
    presses: Signal<u64>,
}

pub fn use_late_starts(player: PlayerContext) -> LateStarts {
    let presses = use_signal(|| 0);
    LateStarts { player, presses }
}

impl LateStarts {
    /// Call it at the press. The songs may play as long as the answer is yes: nobody pressed again
    /// here or chose other music meanwhile.
    pub fn press(mut self) -> impl Fn() -> bool {
        let press = self.presses.peek().wrapping_add(1);
        self.presses.set(press);
        let choice = self.player.music_choice();
        move || *self.presses.peek() == press && self.player.music_choice() == choice
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub point: ResumePoint,
    pub title: String,
    pub subtitle: String,
    pub cover: Option<String>,
    pub slug: Option<String>,
}

impl Card {
    pub fn toggle_current(&self, player: PlayerContext) -> bool {
        if self.point.finishing() || !self.current(player) {
            return false;
        }
        let position = self.point.position_ms as f64 / 1000.0;
        if !player.is_playing() && position > 0.0 && (position - player.position_secs()).abs() > 1.0
        {
            player.seek(position);
        }
        player.toggle_play_pause();
        true
    }

    /// There is nothing to go on with: the player just found out that this song was removed.
    pub fn removed(&self, player: PlayerContext) -> bool {
        let signal = player.state_signal();
        let state = signal.read();
        state.status == PlaybackStatus::Error(PlaybackFailure::Missing)
            && state
                .current_track
                .as_ref()
                .is_some_and(|t| t.id == self.point.song_id)
    }

    pub fn current(&self, player: PlayerContext) -> bool {
        let signal = player.state_signal();
        let state = signal.read();
        if self.point.song_id.is_empty()
            || state.remote_device_id.is_some()
            || (state.queue_index != Some(self.point.index as usize)
                && state
                    .queue
                    .get(self.point.index as usize)
                    .is_some_and(|t| t.id == self.point.song_id))
            || !matches!(
                state.status,
                PlaybackStatus::Playing | PlaybackStatus::Paused
            )
            || state
                .current_track
                .as_ref()
                .is_none_or(|t| t.id != self.point.song_id)
        {
            return false;
        }
        if self.point.playlist {
            match state.source_playlist_id.as_ref() {
                Some(id) => id == &self.point.collection_id,
                None => self.slug.is_some() && self.slug == state.source_mix_slug,
            }
        } else {
            state.source_playlist_id.is_none()
                && state.source_mix_slug.is_none()
                && state
                    .source_album_id
                    .as_ref()
                    .is_none_or(|id| id == &self.point.collection_id)
        }
    }
}

#[component]
pub fn ResumeCard(card: Card, on_play: EventHandler<()>, children: Element) -> Element {
    let t = use_i18n();
    let player = crate::use_player();
    let active = !card.point.finishing() && card.current(player) && player.is_playing();
    let point = &card.point;
    let resume = point.position_ms > 0 && !point.finishing();
    let time = format_duration((point.position_ms / 1000) as u32);
    let label = if active {
        format!("{} · {}", t.player_pause(), card.title)
    } else if resume {
        format!(
            "{} · {} · {} · {}",
            t.activity_resume(),
            card.title,
            card.subtitle,
            time
        )
    } else {
        t.mix_card_play_aria(&card.title)
    };
    let percent = if point.duration_ms > 0 {
        (100.0 * point.position_ms as f64 / point.duration_ms as f64).min(100.0)
    } else {
        0.0
    };
    rsx! {
        article {
            class: "relative isolate min-w-0 flex items-center gap-3 p-2.5 rounded-[14px] bg-beet-surface border border-beet-border-subtle hover:bg-beet-surface-high hover:border-beet-border-default transition-colors",
            div { aria_hidden: "true", class: "w-12 h-12 shrink-0 rounded-[8px] overflow-hidden bg-beet-surface-low flex items-center justify-center",
                if point.playlist {
                    PlaylistArtwork {
                        mix_slug: card.slug.clone(), cover_art_url: card.cover.clone(),
                        alt: card.title.clone(), svg_id_prefix: format!("resume-{}", point.collection_id),
                        icon_size: 20, is_active: active,
                    }
                } else {
                    CoverImage { src: card.cover.clone(), alt: card.title.clone(), kind: ArtFallbackKind::Album, icon_size: 20 }
                }
            }
            div { class: "min-w-0 flex-1",
                {children}
                div { class: "mt-0.5 flex items-center gap-2 text-[12px] text-beet-text-secondary",
                    span { class: "truncate", "{card.subtitle}" }
                    if resume {
                        span { class: "shrink-0 ml-auto tabular-nums text-beet-leaf-text", "{time}" }
                    }
                }
                if resume && percent > 0.0 {
                    div { class: "mt-1.5 h-[3px] rounded-full bg-beet-border-default overflow-hidden", aria_hidden: "true",
                        div { class: "h-full rounded-full bg-beet-leaf-solid", style: "width: {percent}%" }
                    }
                }
            }
            button {
                r#type: "button", title: label.clone(), aria_label: label,
                class: "relative z-10 shrink-0 w-11 h-11 min-w-[44px] min-h-[44px] flex items-center justify-center rounded-full cursor-pointer focus-visible:outline-2 focus-visible:outline-beet-leaf hover:brightness-110",
                onclick: move |_| on_play.call(()),
                span { class: if active { "w-9 h-9 rounded-full flex items-center justify-center bg-beet-leaf-solid text-beet-leaf-ink" } else { "w-9 h-9 rounded-full flex items-center justify-center bg-beet-leaf-surface text-beet-leaf-text" },
                    if active { IconPause { size: 15, filled: true } }
                    else { IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() } }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlayerState, PlayerTrack};

    #[test]
    fn a_removed_song_is_not_offered_again() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let card = |song: &str| Card {
                point: ResumePoint {
                    song_id: song.into(),
                    ..Default::default()
                },
                title: "Paper Lanterns".into(),
                subtitle: String::new(),
                cover: None,
                slug: None,
            };
            let mut failed = PlayerState::default();
            failed.current_track = Some(PlayerTrack {
                id: "gone".into(),
                ..Default::default()
            });
            failed.status = PlaybackStatus::Error(PlaybackFailure::Missing);
            let mut state = Signal::new(failed);
            let player = PlayerContext::new(
                state,
                Signal::new(0.0),
                Signal::new(0.0),
                Memo::new(|| false),
                Callback::new(|_| ()),
            );
            assert!(card("gone").removed(player));
            assert!(!card("other").removed(player));
            state.write().status = PlaybackStatus::Error(PlaybackFailure::Server);
            assert!(!card("gone").removed(player));
        });
    }

    #[test]
    fn only_a_real_play_can_save_a_pause_and_ticks_are_coalesced() {
        let mut sampler = Sampler::default();
        let at = |ms| {
            Some(ResumePoint {
                position_ms: ms,
                played_at_ms: ms as i64,
                ..Default::default()
            })
        };
        assert!(sampler.sample(at(12000), false).is_none());
        assert!(sampler.sample(at(200), true).is_none());
        assert!(sampler.sample(at(3300), true).is_some());
        assert!(sampler.sample(at(8500), true).is_none());
        assert_eq!(sampler.sample(at(8700), false).unwrap().position_ms, 8700);
        assert!(sampler.sample(at(8700), false).is_none());
    }

    #[test]
    fn a_late_start_waits_for_nobody_who_chose_other_music() {
        let song = |id: &str| crate::PlayerTrack {
            id: id.into(),
            ..Default::default()
        };
        let plays = |meanwhile: &dyn Fn(PlayerContext, LateStarts)| {
            let dom = VirtualDom::new(|| rsx! {});
            dom.in_scope(ScopeId::ROOT, || {
                let mut state = Signal::new(crate::PlayerState::default());
                let player = PlayerContext::new(
                    state,
                    Signal::new(0.0),
                    Signal::new(0.0),
                    Memo::new(|| false),
                    Callback::new(move |command: crate::PlayerCommand| {
                        state.write().apply_local_command(&command, &mut 0.0, &mut 0.0);
                    }),
                );
                player.play_queue(vec![song("a"), song("b")], 0);
                let late = LateStarts { player, presses: Signal::new(0) };
                let wanted = late.press();
                meanwhile(player, late);
                wanted()
            })
        };
        assert!(plays(&|_, _| {}));
        assert!(plays(&|player, _| player.track_ended()));
        assert!(plays(&|player, _| player.seek(12.0)));
        assert!(!plays(&|_, late| drop(late.press())));
        assert!(!plays(&|player, _| player.toggle_play_pause()));
        assert!(!plays(&|player, _| player.next()));
        assert!(!plays(&|player, _| player.enqueue_last(song("c"))));
        assert!(!plays(&|player, _| {
            player.state_signal().write().remote_device_id = Some("kitchen".into());
        }));
    }
}
