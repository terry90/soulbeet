//! Play and Pause, drawn once for every page: the disc, the pill, and the signs of a song in a list.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{try_use_player, ChangingWords, IconLoader, IconPause, IconPlay, InPlayer, PlayingBars};

/// The player, main action, and the item that is playing.
pub(crate) const SOLID: &str = "bg-beet-leaf-solid text-beet-leaf-ink";
/// The same button, switched off.
const OFF: &str = "opacity-40";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiscSize {
    /// Rows and cards use the same disc and hit target, regardless of what they play.
    #[default]
    Item,
    /// The player in its own small window.
    Mini,
    /// The bar of the player.
    Bar,
    /// The bar of the player under a finger.
    Finger,
    /// The full player.
    Full,
}

impl DiscSize {
    /// The disc, in px: the root size is smaller on phones.
    pub(crate) fn disc(self) -> &'static str {
        match self {
            Self::Item | Self::Mini => "size-[32px]",
            Self::Bar => "size-[40px]",
            Self::Finger => "size-[44px]",
            Self::Full => "size-[64px]",
        }
    }

    pub(crate) fn sign(self) -> u32 {
        match self {
            Self::Item | Self::Mini => 14,
            Self::Bar | Self::Finger => 18,
            Self::Full => 26,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiscState {
    #[default]
    Play,
    Pause,
    /// Its songs are being fetched.
    Loading,
    /// Nothing is there to play.
    Off,
}

impl From<InPlayer> for DiscState {
    fn from(now: InPlayer) -> Self {
        if now.pauses() { Self::Pause } else { Self::Play }
    }
}

/// The sign in a disc. The triangle stands a little to the right, where the eye sees the middle.
#[component]
pub(crate) fn DiscSign(state: DiscState, size: u32) -> Element {
    match state {
        DiscState::Pause => rsx! { IconPause { size, filled: true } },
        DiscState::Loading => rsx! { IconLoader { size } },
        DiscState::Play | DiscState::Off => rsx! { IconPlay { size, filled: true, class: "ml-[2px]" } },
    }
}

/// The disc alone, for a button that is larger than it. That button is a `group/play`.
#[component]
pub fn PlayDisc(
    #[props(default)] size: DiscSize,
    #[props(default)] state: DiscState,
    #[props(default)] class: &'static str,
) -> Element {
    let colours = match (size, state) {
        (DiscSize::Item, DiscState::Off) => "bg-beet-play-idle text-beet-leaf-text",
        (DiscSize::Item, DiscState::Play) => "bg-beet-play-idle text-beet-leaf-text group-hover/play:bg-beet-leaf-solid group-hover/play:text-beet-leaf-ink group-focus-visible/play:bg-beet-leaf-solid group-focus-visible/play:text-beet-leaf-ink",
        _ => SOLID,
    };
    rsx! {
        span {
            class: "{size.disc()} shrink-0 rounded-full inline-flex items-center justify-center transition-[color,background-color,filter] duration-150 {colours} {class}",
            class: if state == DiscState::Off { "{OFF}" } else { "group-hover/play:brightness-105" },
            DiscSign { state, size: size.sign() }
        }
    }
}

/// A round Play button. The disc stands in the middle of 44 px for the finger.
#[component]
pub fn PlayDiscButton(
    /// What it plays.
    #[props(into)]
    name: String,
    /// What a press starts, where "Play" and the name do not say enough.
    #[props(default, into)]
    label: Option<String>,
    #[props(default)] state: DiscState,
    #[props(default, into)] class: String,
    onclick: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let label = match (state, label) {
        (DiscState::Pause, _) => t.mix_card_pause_aria(&name),
        (_, Some(label)) => label,
        (_, None) => t.mix_card_play_aria(&name),
    };
    let off = state == DiscState::Off;
    rsx! {
        button {
            r#type: "button",
            aria_label: "{label}",
            title: "{label}",
            aria_busy: (state == DiscState::Loading).then_some("true"),
            disabled: off,
            class: "group/play size-[44px] shrink-0 rounded-full inline-flex items-center justify-center {class}",
            class: if off { "cursor-default" } else { "cursor-pointer" },
            onclick: move |evt| {
                evt.stop_propagation();
                onclick.call(());
            },
            PlayDisc { state }
        }
    }
}

/// Play on the cover or the card of an album or a playlist, which is a `group`: under the mouse and
/// with the keyboard on it.
#[component]
pub fn HoverPlay(
    #[props(into)] name: String,
    now: InPlayer,
    /// Nothing else on the card plays it, so a finger finds it there too.
    #[props(default)]
    alone: bool,
    class: &'static str,
    on_play: EventHandler<()>,
) -> Element {
    let player = try_use_player();
    let touch = if alone { "[@media(hover:none)]:opacity-100" } else { "max-md:hidden [@media(hover:none)]:hidden" };
    rsx! {
        PlayDiscButton {
            name,
            state: now.into(),
            class: "z-10 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 {touch} transition-opacity {class}",
            onclick: move |()| now.press(player, || on_play.call(())),
        }
    }
}

/// In the corner of a cover, 8 px from both sides.
pub const ON_COVER: &str = "absolute right-[4px] bottom-[4px] drop-shadow-[0_2px_6px_rgb(0_0_0/0.5)]";

/// Play on the card of a mix. It pauses and goes on while the queue comes from that mix.
#[component]
pub fn MixPlay(
    #[props(into)] slug: String,
    /// The mix, as the card calls it.
    #[props(into)]
    name: String,
    /// The mix has no songs yet.
    #[props(default)]
    empty: bool,
    #[props(default, into)] class: String,
    on_play: EventHandler<String>,
) -> Element {
    let player = try_use_player();
    let now = player.map(|player| player.mix_in_player(&slug)).unwrap_or_default();
    rsx! {
        PlayDiscButton {
            name,
            state: if empty && !now.is_here() { DiscState::Off } else { now.into() },
            class,
            onclick: move |()| now.press(player, || on_play.call(slug.clone())),
        }
    }
}

/// The main Play of a page, a sheet or a wide card.
#[component]
pub fn PlayPill(
    #[props(into)] word: String,
    /// What it plays, where the page around it does not say so.
    #[props(default, into)]
    name: Option<String>,
    /// For a card that shows when its own mix plays.
    #[props(default)]
    now: Option<InPlayer>,
    #[props(default)] disabled: bool,
    /// The press was heard and its songs are on the way.
    #[props(default)]
    loading: bool,
    #[props(default)] title: Option<&'static str>,
    #[props(default, into)] class: String,
    onclick: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let pauses = now.is_some_and(InPlayer::pauses);
    let label = name.map(|name| if pauses { t.mix_card_pause_aria(&name) } else { t.mix_card_play_aria(&name) });
    rsx! {
        button {
            r#type: "button",
            disabled,
            aria_disabled: loading.then_some("true"),
            aria_busy: loading.then_some("true"),
            aria_label: label,
            title,
            class: "{PLAY_PILL} {SOLID} {class}",
            class: if loading {
                "cursor-default"
            } else {
                "cursor-pointer hover:brightness-105 disabled:brightness-100 disabled:opacity-40 disabled:cursor-default"
            },
            onclick: move |_| {
                if !loading {
                    onclick.call(());
                }
            },
            if loading {
                IconLoader { size: 16 }
                span { class: "min-w-0 truncate", "{word}" }
            } else if now.is_some() {
                ChangingWords {
                    words: vec![word.clone(), t.player_pause().to_string()],
                    showing: if pauses { t.player_pause().to_string() } else { word },
                    icon: rsx! {
                        if pauses {
                            IconPause { size: 16, filled: true }
                        } else {
                            IconPlay { size: 16, filled: true }
                        }
                    },
                }
            } else {
                PlayWord { word }
            }
        }
    }
}

/// The shape of the main Play, also of a copy that is only measured.
pub(crate) const PLAY_PILL: &str = "shrink-0 inline-flex items-center justify-center gap-[8px] h-[44px] md:h-[40px] px-[16px] rounded-full text-[14px] leading-[20px] font-semibold whitespace-nowrap transition-[color,background-color,filter]";

#[component]
pub(crate) fn PlayWord(word: String) -> Element {
    rsx! {
        IconPlay { size: 16, filled: true }
        span { class: "min-w-0 truncate", "{word}" }
    }
}

/// The song of the player in a list: bars while it plays, a triangle while it waits.
#[component]
pub fn NowSign(now: InPlayer) -> Element {
    match now {
        InPlayer::No => rsx! {},
        InPlayer::Paused => rsx! { IconPlay { size: 14, filled: true, class: "text-beet-leaf-text" } },
        InPlayer::Loading | InPlayer::Playing => rsx! {
            PlayingBars { bar: "w-[3px]", class: "gap-[2px] h-[14px]", still: now == InPlayer::Loading }
        },
    }
}

/// On the cover of a song. The row is a `group`: under the mouse it shows that a press plays.
#[component]
pub fn CoverSign(now: InPlayer, can_play: bool) -> Element {
    if !now.is_here() && !can_play {
        return rsx! {};
    }
    rsx! {
        span {
            class: "absolute inset-0 bg-beet-canvas/60 flex items-center justify-center",
            class: if !now.is_here() { "opacity-0 group-hover:opacity-100 transition-opacity duration-150" },
            aria_hidden: "true",
            if now.is_here() {
                NowSign { now }
            } else {
                IconPlay { size: 16, filled: true, class: "text-beet-text-primary ml-[2px]" }
            }
        }
    }
}

/// In the column of the number of a song, or of its rank, which is in `children`. The row is a
/// `group`: under the mouse the triangle takes the place of the number.
#[component]
pub fn NumberSign(
    now: InPlayer,
    can_play: bool,
    /// Where the column has its number.
    #[props(default = "justify-center")]
    align: &'static str,
    children: Element,
) -> Element {
    rsx! {
        span { class: "relative w-full flex items-center {align}", aria_hidden: "true",
            if now.is_here() {
                NowSign { now }
            } else {
                span { class: if can_play { "inline-flex group-hover:invisible" } else { "inline-flex" }, {children} }
                if can_play {
                    span { class: "absolute inset-0 hidden group-hover:flex items-center {align}",
                        IconPlay { size: 14, filled: true, class: "text-beet-text-primary" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
