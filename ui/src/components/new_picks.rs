//! New songs from Discovery, one at a time, the same on the website and on desktop.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::studio::discovery_decision::DecisionPlaceholder;
use super::studio::{ArtFallbackKind, CoverImage, DecisionSize, DiscoveryDecision};
use crate::{
    use_player, DecisionSong, Decisions, IconDiscover, IconPause, IconPlay, IconSkipForward,
    PlayerTrack, SongDecision, UndoHost,
};

/// A Discovery song that waits for its decision.
#[derive(Clone, Debug, PartialEq)]
pub struct NewPick {
    pub track: PlayerTrack,
    /// The name of the mix it was found for.
    pub mix: Option<String>,
}

/// The pick on the card.
#[derive(Clone, Debug, Default, PartialEq)]
struct Shown {
    at: usize,
    ids: Vec<String>,
    /// The last one that was decided. It comes back to the card after Undo or a refusal.
    decided: Option<Vec<String>>,
}

impl Shown {
    /// Where the card stands in `picks` now.
    fn follow(&mut self, picks: &[DecisionSong]) -> usize {
        let find = |ids: &[String]| picks.iter().position(|pick| pick.is(ids));
        let back = self.decided.as_deref().and_then(find);
        if back.is_some() {
            self.decided = None;
        }
        self.at = back
            .or_else(|| find(&self.ids))
            .unwrap_or(if self.at < picks.len() { self.at } else { 0 });
        self.ids = picks.get(self.at).map(|pick| pick.ids.clone()).unwrap_or_default();
        self.at
    }
}

#[component]
pub fn NewPicks(
    picks: Vec<NewPick>,
    #[props(default)] loading: bool,
    /// Plays the pick, `true` when a press on the one that plays is to end or pause it.
    on_play: EventHandler<(PlayerTrack, bool)>,
    on_decide: EventHandler<(PlayerTrack, SongDecision)>,
    /// What stands here while there is no pick.
    children: Element,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let mut shown = use_hook(|| CopyValue::new(Shown::default()));
    let mut skips = use_signal(|| 0u32);
    skips();

    let songs: Vec<_> = picks.iter().map(|pick| DecisionSong::from(&pick.track)).collect();
    let at = shown.write().follow(&songs);
    // A list without any reason keeps no room for one, and once it was kept it stays.
    let mut reasons = use_hook(|| CopyValue::new(false));
    if picks.iter().any(|pick| reason(&pick.track).is_some()) {
        reasons.set(true);
    }
    let reasons = reasons();
    let count = picks.len();
    let pick = picks.get(at).cloned();
    let playing = pick
        .as_ref()
        .is_some_and(|pick| !pick.track.id.is_empty() && player.is_track_playing(&pick.track.id));
    let ends = playing && player.state_signal().read().plays_only_picks();
    let next = picks.get((at + 1) % count.max(1)).map(|pick| pick.track.clone());

    rsx! {
        section { class: "min-w-0", aria_labelledby: "new-picks",
            div { class: "h-[44px] flex items-center justify-between gap-[16px]",
                h2 {
                    id: "new-picks",
                    class: "min-w-0 truncate text-[17px] leading-[24px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                    "{t.discover_new_picks_heading()}"
                }
                if count > 0 {
                    div { class: "shrink-0 flex items-center gap-[16px] text-[13px] leading-[18px] font-medium text-beet-text-secondary",
                        span { class: "tabular-nums", "{t.discover_pick_of(at + 1, count)}" }
                        button {
                            r#type: "button",
                            disabled: count < 2,
                            class: "relative before:absolute before:content-[''] before:-inset-x-[8px] before:inset-y-0 h-[44px] inline-flex items-center gap-[8px] whitespace-nowrap font-semibold hover:text-beet-text-primary disabled:opacity-[0.42] disabled:pointer-events-none cursor-pointer transition-colors",
                            onclick: move |_| {
                                let at = (at + 1) % count.max(1);
                                shown.set(Shown {
                                    at,
                                    ids: songs.get(at).map(|song| song.ids.clone()).unwrap_or_default(),
                                    decided: None,
                                });
                                skips += 1;
                                if let Some(next) = next.clone().filter(|_| playing) {
                                    on_play.call((next, false));
                                }
                            },
                            IconSkipForward { size: 16 }
                            "{t.discover_triage_skip()}"
                        }
                    }
                }
            }
            if let Some(NewPick { track, mix }) = pick {
                PickCard {
                    playing,
                    ends,
                    mix,
                    reasons,
                    on_play: {
                        let track = track.clone();
                        move |()| on_play.call((track.clone(), true))
                    },
                    on_decide: {
                        let track = track.clone();
                        move |decision| {
                            shown.write().decided = Some(DecisionSong::from(&track).ids);
                            on_decide.call((track.clone(), decision));
                        }
                    },
                    track,
                }
            } else if loading {
                PickPlaceholder {}
            } else {
                {children}
            }
        }
    }
}

const CARD: &str = "p-[14px] md:p-[16px] rounded-[14px] bg-beet-surface border border-beet-border-default flex flex-wrap items-center gap-[16px]";
/// The text keeps 200 px beside the cover, else the buttons go below it.
const SONG: &str = "grow-[99999] shrink basis-[276px] md:basis-[292px] min-w-0 flex items-start md:items-center gap-[12px] md:gap-[16px]";
const COVER: &str = "size-[64px] md:size-[76px] shrink-0 rounded-[10px]";
const TAG: &str = "h-[20px] px-[8px] inline-flex items-center rounded-full border text-[11px] font-semibold whitespace-nowrap";

/// Why the song was picked, if that is known.
fn reason(track: &PlayerTrack) -> Option<&str> {
    track.reason_label.as_deref().map(str::trim).filter(|reason| !reason.is_empty())
}

#[component]
fn PickCard(
    track: PlayerTrack,
    mix: Option<String>,
    playing: bool,
    /// Keeps the line of the reason, also for a song without one.
    reasons: bool,
    /// A press brings back the queue that waits.
    ends: bool,
    on_play: EventHandler<()>,
    on_decide: EventHandler<SongDecision>,
) -> Element {
    let t = use_i18n();
    let decisions = use_hook(try_consume_context::<Decisions>);
    let undo = use_hook(try_consume_context::<UndoHost>);
    use_drop(move || {
        if let Some(undo) = undo {
            undo.keep_free(None);
        }
    });
    let reason = reason(&track);
    let album = track
        .album
        .as_deref()
        .map(str::trim)
        .filter(|album| !album.is_empty() && !album.eq_ignore_ascii_case(&track.title));
    let line = match album {
        Some(album) => format!("{} · {album}", track.artist),
        None => track.artist.clone(),
    };
    let expiring = track.days_remaining.is_some_and(|days| days <= 1);

    rsx! {
        div {
            class: CARD,
            onresize: move |evt| {
                if let (Some(decisions), Ok(size)) = (decisions, evt.get_content_box_size()) {
                    decisions.measure(|m| m.card = Some(size.width));
                }
            },
            div { class: SONG,
                button {
                    r#type: "button",
                    aria_label: if ends {
                        t.discover_preview_stop().to_string()
                    } else if playing {
                        t.mix_card_pause_aria(&track.title)
                    } else {
                        t.mix_card_play_aria(&track.title)
                    },
                    class: "{COVER} relative overflow-hidden bg-beet-surface-low cursor-pointer group",
                    onclick: move |_| on_play.call(()),
                    CoverImage {
                        src: track.cover_art_url.clone(),
                        alt: "",
                        kind: ArtFallbackKind::Track,
                        icon_size: 24,
                    }
                    span { class: "absolute inset-0 grid place-items-center",
                        span {
                            class: "size-[30px] rounded-full grid place-items-center transition-colors",
                            class: if playing {
                                "bg-beet-leaf-solid text-beet-leaf-ink"
                            } else {
                                "bg-black/65 text-white group-hover:bg-beet-leaf-solid group-hover:text-beet-leaf-ink"
                            },
                            if playing {
                                IconPause { size: 14 }
                            } else {
                                IconPlay { size: 14, filled: true, class: "ml-[2px]" }
                            }
                        }
                    }
                }
                div { class: "min-w-0 flex-1",
                    // One line of tags and two of the reason, on a wide page one, always, so that
                    // the buttons stay where they are when the next song comes. On a wide page the four
                    // lines are as high as the cover: 20, 22, 16 and 18.
                    div { class: "h-[20px] mb-[6px] md:mb-0 flex items-center gap-[6px] overflow-hidden",
                        if expiring {
                            span { class: "{TAG} shrink-0 bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text",
                                "{t.discover_expiring_soon()}"
                            }
                        } else if reason.is_none() {
                            span { class: "{TAG} shrink-0 bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text",
                                "{t.discover_picked_for_you()}"
                            }
                        }
                        if let Some(mix) = mix {
                            span { class: "{TAG} min-w-0 bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary",
                                span { class: "truncate", "{mix}" }
                            }
                        }
                    }
                    p { class: "text-[16px] leading-[22px] font-semibold text-beet-text-primary truncate", title: "{track.title}",
                        "{track.title}"
                    }
                    p { class: "text-[13px] leading-[18px] md:leading-[16px] text-beet-text-secondary truncate", title: "{line}",
                        "{line}"
                    }
                    if reasons {
                        p { class: "mt-[4px] md:mt-0 min-h-[36px] md:min-h-[18px] flex items-start gap-[6px] text-[13px] leading-[18px] text-beet-text-secondary",
                            if let Some(reason) = reason {
                                IconDiscover { size: 14, class: "mt-[2px] shrink-0 text-beet-accent-text" }
                                span { class: "min-w-0 wrap-anywhere line-clamp-2 md:line-clamp-1", title: "{reason}", "{reason}" }
                            }
                        }
                    }
                }
            }
            DiscoveryDecision {
                song: DecisionSong::from(&track),
                size: DecisionSize::Card,
                on_decide,
                onmounted: move |evt: MountedEvent| {
                    if let Some(undo) = undo {
                        undo.keep_free(Some(evt.data()));
                    }
                },
            }
        }
    }
}

/// Says why there is no pick. Stands in the place of the card.
#[component]
pub fn NoNewPicks(#[props(into)] title: String, #[props(into, default)] line: String) -> Element {
    rsx! {
        div { class: "{CARD} !flex-nowrap",
            span { class: "size-[40px] shrink-0 rounded-full bg-beet-surface-high grid place-items-center text-beet-text-tertiary",
                IconDiscover { size: 18 }
            }
            div { class: "min-w-0",
                p { class: "text-[14px] leading-[20px] font-semibold text-beet-text-primary", "{title}" }
                if !line.is_empty() {
                    p { class: "text-[13px] leading-[18px] text-beet-text-secondary", "{line}" }
                }
            }
        }
    }
}

/// As high as the card, so that the page stays still when the first pick comes.
#[component]
fn PickPlaceholder() -> Element {
    let t = use_i18n();
    rsx! {
        div {
            role: "status",
            aria_label: "{t.discover_loading_triage_aria()}",
            class: "{CARD} animate-pulse motion-reduce:animate-none",
            div { class: SONG,
                div { class: "{COVER} bg-beet-surface-high" }
                div { class: "h-[106px] md:h-[76px] min-w-0 flex-1 pt-[28px] md:pt-[23px] space-y-[8px]",
                    div { class: "h-[16px] w-[180px] max-w-[65%] rounded bg-beet-surface-high" }
                    div { class: "h-[12px] w-[130px] max-w-[45%] rounded bg-beet-surface-high/70" }
                }
            }
            DecisionPlaceholder {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::components::simple::testing;
    use crate::{use_decisions_provider, Locale, LocalPlayerProvider, LocaleProvider};

    fn picks(ids: &[&str]) -> Vec<DecisionSong> {
        ids.iter()
            .map(|id| DecisionSong {
                ids: vec![id.to_string()],
                discovery: true,
                ..Default::default()
            })
            .collect()
    }

    #[test]
    fn the_next_pick_takes_the_place_of_a_decided_one_and_gives_it_back() {
        let mut shown = Shown { at: 1, ..Default::default() };
        assert_eq!(shown.follow(&picks(&["a", "b", "c"])), 1);

        shown.decided = Some(vec!["b".into()]);
        assert_eq!(shown.follow(&picks(&["a", "c"])), 1);
        assert_eq!(shown.ids, ["c"]);
        assert_eq!(shown.follow(&picks(&["a", "b", "c"])), 1, "undone or refused");
        assert_eq!(shown.ids, ["b"]);
        assert_eq!(shown.follow(&picks(&["new", "a", "b", "c"])), 2, "stays on its song");
    }

    #[test]
    fn after_the_last_pick_the_first_one_comes() {
        let mut shown = Shown { at: 2, ..Default::default() };
        shown.follow(&picks(&["a", "b", "c"]));
        shown.decided = Some(vec!["c".into()]);
        assert_eq!(shown.follow(&picks(&["a", "b"])), 0);
        assert_eq!(shown.follow(&[]), 0);
        assert_eq!(shown.follow(&picks(&["a", "b", "c"])), 2);
    }

    type Asked = Rc<RefCell<Vec<(String, SongDecision)>>>;
    type List = Signal<Vec<&'static str>>;

    /// With a queue behind the picks a press on the one that plays ends the preview.
    #[test]
    fn the_button_of_the_pick_that_plays_says_what_a_press_does() {
        for (behind, added, name) in [
            (false, false, "Pause Song a"),
            (true, false, "Stop preview"),
            (true, true, "Pause Song a"),
        ] {
            let mut dom = VirtualDom::new_with_props(
                |(behind, added): (bool, bool)| {
                    rsx! {
                        LocaleProvider { initial_locale: Locale::En, initial_preference: Some(Locale::En),
                            LocalPlayerProvider { Playing { behind, added } }
                        }
                    }
                },
                (behind, added),
            );
            dom.rebuild_in_place();
            testing::settle(&mut dom);
            let html = dioxus_ssr::render(&dom);
            assert!(html.contains(&format!("aria-label=\"{name}\"")), "{name}: {html}");
        }
    }

    #[component]
    fn Playing(behind: bool, added: bool) -> Element {
        let player = use_player();
        let song = |id: &str| PlayerTrack {
            id: id.into(),
            title: format!("Song {id}"),
            ..Default::default()
        };
        use_hook(|| {
            if behind {
                player.play_queue(vec![song("b")], 0);
            }
            player.preview(|| player.play_queue(vec![song("a")], 0));
            if added {
                player.enqueue_last(song("n"));
            }
            player.state_signal().write().status = crate::PlaybackStatus::Playing;
        });
        rsx! {
            NewPicks {
                picks: vec![NewPick { track: song("a"), mix: None }],
                on_play: |_| {},
                on_decide: |_| {},
            }
        }
    }

    #[test]
    fn the_card_decides_about_its_own_song_and_goes_on_to_the_next() {
        let (asked, handle) = (Asked::default(), Rc::new(RefCell::new(None::<List>)));
        let mut dom = VirtualDom::new_with_props(
            |(asked, handle): (Asked, Rc<RefCell<Option<List>>>)| {
                let list = use_signal(|| vec!["a", "b", "c"]);
                use_hook(|| *handle.borrow_mut() = Some(list));
                use_decisions_provider();
                rsx! {
                    LocaleProvider { initial_locale: Locale::En, initial_preference: Some(Locale::En),
                        LocalPlayerProvider {
                            NewPicks {
                                picks: list()
                                    .iter()
                                    .map(|id| NewPick {
                                        track: PlayerTrack {
                                            id: id.to_string(),
                                            title: format!("Song {id}"),
                                            is_discovery: true,
                                            ..Default::default()
                                        },
                                        mix: None,
                                    })
                                    .collect::<Vec<_>>(),
                                on_play: |_| {},
                                on_decide: move |(track, decision): (PlayerTrack, SongDecision)| {
                                    asked.borrow_mut().push((track.id, decision));
                                },
                                NoNewPicks { title: "All caught up" }
                            }
                        }
                    }
                }
            },
            (asked.clone(), handle.clone()),
        );
        // The cover, Drop, Favorite & keep, Keep and, built last, Skip.
        let buttons = testing::listeners(&mut dom, "click");
        testing::settle(&mut dom);
        let mut list = handle.take().unwrap();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Song a") && html.contains("1\u{a0}of\u{a0}3"), "{html}");

        testing::click(&mut dom, buttons[4]);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Song b") && html.contains("2\u{a0}of\u{a0}3"), "{html}");

        testing::click(&mut dom, buttons[3]);
        assert_eq!(asked.take(), [("b".to_string(), SongDecision::Keep)]);
        dom.in_scope(ScopeId::ROOT, || list.set(vec!["a", "c"]));
        testing::settle(&mut dom);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Song c") && html.contains("2\u{a0}of\u{a0}2"), "{html}");

        dom.in_scope(ScopeId::ROOT, || list.set(vec!["a"]));
        testing::settle(&mut dom);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Song a"), "{html}");
        assert!(testing::opening_tag(&html, "whitespace-nowrap font-semibold").contains("disabled"), "{html}");

        dom.in_scope(ScopeId::ROOT, || list.set(Vec::new()));
        testing::settle(&mut dom);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("All caught up") && !html.contains("Skip"), "{html}");
    }

    #[test]
    fn only_a_list_that_had_a_reason_keeps_room_for_one() {
        type Reasons = Signal<Vec<Option<&'static str>>>;
        let handle = Rc::new(RefCell::new(None::<Reasons>));
        let mut dom = VirtualDom::new_with_props(
            |handle: Rc<RefCell<Option<Reasons>>>| {
                let reasons = use_signal(|| vec![None, None]);
                use_hook(|| *handle.borrow_mut() = Some(reasons));
                use_decisions_provider();
                let picks = reasons()
                    .iter()
                    .enumerate()
                    .map(|(at, reason)| NewPick {
                        track: PlayerTrack {
                            id: at.to_string(),
                            is_discovery: true,
                            reason_label: reason.map(str::to_string),
                            ..Default::default()
                        },
                        mix: None,
                    })
                    .collect::<Vec<_>>();
                rsx! {
                    LocaleProvider { initial_locale: Locale::En, initial_preference: Some(Locale::En),
                        LocalPlayerProvider {
                            NewPicks { picks, on_play: |_| {}, on_decide: |_| {},
                                NoNewPicks { title: "All caught up" }
                            }
                        }
                    }
                }
            },
            handle.clone(),
        );
        dom.rebuild_in_place();
        let mut reasons = handle.borrow_mut().take().expect("the card is drawn");
        let room = "md:min-h-[18px]";
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains(room), "{html}");

        // The song on the card is still one without a reason.
        dom.in_scope(ScopeId::ROOT, || reasons.set(vec![None, Some("Because of Avery Lane")]));
        testing::settle(&mut dom);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains(room) && !html.contains("Avery Lane"), "{html}");
        dom.in_scope(ScopeId::ROOT, || reasons.set(vec![None]));
        testing::settle(&mut dom);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains(room), "the buttons stay where they are: {html}");
    }
}
