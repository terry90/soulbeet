use std::collections::HashMap;

use crate::{
    format_duration, use_i18n, ArtFallbackKind, CoverImage, DiscState, InPlayer,
    PlayDiscButton, PlaybackFailure, PlaybackStatus, PlayerContext, PlaylistArtwork, Source,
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

/// Where every song was when its place was last saved from here.
static SAVED: GlobalSignal<HashMap<String, u64>> = Signal::global(HashMap::new);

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
            SAVED.write().insert(point.song_id.clone(), point.position_ms);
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
        if !self.current(player) {
            return false;
        }
        let position = self.point.position_ms as f64 / 1000.0;
        if player.song_in_player(&self.point.song_id) == InPlayer::Paused
            && !player.is_remote_controlled()
            && position > 0.0
            && (position - player.position_secs()).abs() > 1.0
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

    /// Whether a press pauses this card or goes on with it, on this device or on the one under control.
    pub fn current(&self, player: PlayerContext) -> bool {
        let signal = player.state_signal();
        let state = signal.read();
        let Some(song) = state.current_track.as_ref() else {
            return false;
        };
        let point = &self.point;
        let source = Source::of(&state);
        let is_known = if point.playlist {
            match &source.playlist {
                Some(id) => *id == point.collection_id,
                None => self.slug.is_some() && self.slug == source.mix,
            }
        } else {
            source.album.as_ref() == Some(&point.collection_id)
        };
        if is_known && state.status.is_active() {
            return true;
        }
        let is_song = !point.song_id.is_empty() && song.id == point.song_id;
        // Here the player went on since the place was saved: the first seconds of a song and the songs
        // of Endless have none. Nothing at all is saved for a queue on another device.
        let went_on = !is_song && SAVED.read().get(&point.song_id) == Some(&point.position_ms);
        if is_known && (state.remote_device_id.is_some() || went_on) {
            return player.can_go_on();
        }
        // Listened to elsewhere since: then the card goes on from there.
        let fits = is_known
            || !point.playlist
                && source.playlist.is_none()
                && source.mix.is_none()
                && state.source_album_id.is_none();
        let index = point.index as usize;
        let is_elsewhere = state.queue_index != Some(index)
            && state.queue.get(index).is_some_and(|song| song.id == point.song_id);
        fits && is_song
            && !is_elsewhere
            && !point.finishing()
            && (state.status.is_active() || state.status == PlaybackStatus::Paused)
    }
}

#[component]
pub fn ResumeCard(card: Card, on_play: EventHandler<()>, children: Element) -> Element {
    let t = use_i18n();
    let player = crate::use_player();
    let active = card.current(player) && InPlayer::of(&player.status()).pauses();
    let point = &card.point;
    let resume = point.position_ms > 0 && !point.finishing();
    let time = format_duration((point.position_ms / 1000) as u32);
    let label = resume.then(|| {
        format!("{} · {} · {} · {}", t.activity_resume(), card.title, card.subtitle, time)
    });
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
            PlayDiscButton {
                name: card.title.clone(),
                label,
                state: if active { DiscState::Pause } else { DiscState::Play },
                class: "relative z-10",
                onclick: move |()| on_play.call(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::testing::settle;
    use crate::{PlayerCommand, PlayerState, PlayerTrack};
    use std::cell::Cell;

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

    fn songs(ids: &[&str]) -> Vec<PlayerTrack> {
        let song = |id: &&str| PlayerTrack {
            id: (*id).into(),
            album_id: Some("lanterns".into()),
            duration_secs: Some(180),
            ..Default::default()
        };
        ids.iter().map(song).collect()
    }

    fn place(song: &str, position_ms: u64) -> ResumePoint {
        ResumePoint {
            collection_id: "lanterns".into(),
            song_id: song.into(),
            position_ms,
            ..Default::default()
        }
    }

    /// The card of an album with the songs a, b and c.
    #[derive(Clone, Copy)]
    struct Home {
        player: PlayerContext,
        card: Signal<Card>,
    }

    impl Home {
        fn new(point: ResumePoint) -> Self {
            let mut state = Signal::new(PlayerState::default());
            let (mut pos, mut dur) = (Signal::new(0.0), Signal::new(0.0));
            let apply = Callback::new(move |command: PlayerCommand| {
                let (mut at, mut end) = (*pos.peek(), *dur.peek());
                state.write().apply_local_command(&command, &mut at, &mut end);
                pos.set(at);
                dur.set(end);
            });
            let card = Card {
                point,
                title: "Paper Lanterns".into(),
                subtitle: String::new(),
                cover: None,
                slug: None,
            };
            Self {
                player: PlayerContext::new(state, pos, dur, Memo::new(|| false), apply),
                card: Signal::new(card),
            }
        }

        fn press(self) {
            let card = self.card.peek().clone();
            if !card.toggle_current(self.player) {
                self.player.resume_collection(songs(&["a", "b", "c"]), &card.point);
                self.player.set_album_source(Some(card.point.collection_id));
            }
        }

        fn plays_at(self, position: f64) {
            self.player.seek(position);
            self.player.state_signal().write().status = PlaybackStatus::Playing;
        }

        fn now(self) -> (String, f64, bool) {
            let song = self.player.current_track().map(|song| song.id).unwrap_or_default();
            (song, self.player.position_secs(), self.player.status().is_active())
        }
    }

    #[test]
    fn a_card_goes_on_where_the_device_under_control_is() {
        for point in [place("a", 42_000), place("", 0)] {
            let dom = VirtualDom::new(|| rsx! {});
            dom.in_scope(ScopeId::ROOT, || {
                let home = Home::new(point.clone());
                let mut state = home.player.state_signal();
                state.write().remote_device_id = Some("kitchen".into());
                home.press();
                home.plays_at(90.0);
                home.press();
                assert_eq!(home.now(), ("a".into(), 90.0, false));
                home.press();
                assert_eq!(home.now(), ("a".into(), 90.0, true), "{point:?}");

                home.player.next();
                home.plays_at(30.0);
                home.press();
                home.press();
                assert_eq!(home.now(), ("b".into(), 30.0, true), "{point:?}");

                home.player.next();
                home.plays_at(180.0);
                home.press();
                home.press();
                let begins = point.position_ms as f64 / 1000.0;
                assert_eq!(home.now(), ("a".into(), begins, true), "it was over");
            });
        }
    }

    #[test]
    fn a_song_that_joined_an_album_still_has_its_own_card() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let home = Home::new(ResumePoint { collection_id: "pines".into(), ..place("x", 20_000) });
            home.player.play_queue(songs(&["a", "b", "c"]), 0);
            home.player.set_album_source(Some("lanterns".into()));
            home.player.enqueue_next(songs(&["x"]).remove(0));
            home.player.next();
            home.plays_at(20.0);
            home.press();
            assert_eq!(home.now(), ("x".into(), 20.0, false));
            home.press();
            assert_eq!(home.now(), ("x".into(), 20.0, true));
            assert_eq!(home.player.queue_len(), 4, "the album is still there");
        });
    }

    #[test]
    fn a_card_goes_on_with_a_song_that_has_no_saved_place() {
        thread_local!(static HOME: Cell<Option<Home>> = const { Cell::new(None) });
        let mut dom = VirtualDom::new(|| {
            let home = use_hook(|| Home::new(place("a", 42_000)));
            let mut card = home.card;
            use_listens(home.player, move |point| card.write().point = point);
            HOME.set(Some(home));
            rsx! {}
        });
        dom.rebuild_in_place();
        let home = HOME.get().unwrap();
        let mut then = |act: &dyn Fn()| {
            dom.in_scope(ScopeId::APP, act);
            settle(&mut dom);
        };
        let pause_and_go_on = |then: &mut dyn FnMut(&dyn Fn())| {
            then(&|| home.press());
            then(&|| home.press());
        };

        then(&|| home.press());
        then(&|| home.plays_at(50.0));
        then(&|| home.player.next());
        then(&|| home.plays_at(1.5));
        pause_and_go_on(&mut then);
        then(&|| assert_eq!(home.now(), ("b".into(), 1.5, true)));

        then(&|| {
            let mut similar = songs(&["similar"]);
            similar[0].origin = QueueItemOrigin::Endless;
            home.player.state_signal().write().queue.extend(similar);
            home.player.select_queue_index(3);
        });
        then(&|| home.plays_at(60.0));
        pause_and_go_on(&mut then);
        then(&|| assert_eq!(home.now(), ("similar".into(), 60.0, true)));

        // Another device has played on since.
        then(&|| home.press());
        then(&|| {
            let mut card = home.card;
            card.write().point = place("c", 70_000);
        });
        then(&|| home.press());
        then(&|| assert_eq!(home.now(), ("c".into(), 70.0, true)));
    }
}
