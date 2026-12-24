//! The buttons for a decision about a song, the same in every place: Drop, Favorite & keep and
//! Keep for a Discovery song, and in the same three places Remove, Favorite and Radio for a song
//! of the library. A seasonal song has Remove from mix, Add to library and Radio there.

use std::rc::Rc;

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    monotonic_ms, sleep_ms, ChangingWords, DecisionSong, Decisions, IconCheck, IconHeart,
    IconLoader, IconPlus, IconRadio, IconSkipForward, IconThumbsDown, IconTrash2, SongDecision,
    WordForm, NEXT_SONG_LOCK_MS,
};

use super::{use_decision_off, DecisionOff, MenuTone, StudioMenuItem};

/// How long "Kept" stands in the place of Keep.
const KEPT_MS: u32 = 2_000;
/// A second press of a double tap, on a place that has just begun to do something else.
const SAME_PLACE_MS: u64 = 500;
/// Added to the lock of Drop where Next stood before: a listener who skips songs presses there again.
const AFTER_NEXT_MS: u64 = 900;

/// Where the control stands. The gap is 8 px between all buttons in every size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecisionSize {
    /// Words over the whole width of the full player or of a card on a phone.
    Page,
    /// Words over the width of the details panel.
    Panel,
    /// Words at their own width at the end of a wide card, or below its text. `Page` on a phone.
    Card,
    /// Two circles of 40 px, Drop and Keep: the player bar and the rows of a phone.
    Finger,
    /// Circles of 32 px, 40 px on a touch screen, for the wide player bar. Without room for three
    /// the heart goes.
    Pointer { heart: bool },
    /// A row of a list: `Finger` on a phone, `Pointer` on a wide page. Its container is `row`.
    Row,
    /// Three circles of 28 px, for the mini player.
    Mini,
}

impl DecisionSize {
    fn has_words(self) -> bool {
        matches!(self, Self::Page | Self::Panel | Self::Card)
    }

    /// What a row shows in this window.
    fn resolve(self, decisions: Option<Decisions>) -> Self {
        match self {
            Self::Row if decisions.is_some_and(Decisions::on_phone) => Self::Finger,
            Self::Row => Self::Pointer { heart: true },
            Self::Card if decisions.is_some_and(Decisions::on_phone) => Self::Page,
            size => size,
        }
    }
}

/// What the control shows of a song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecisionStage {
    /// A Discovery song waits for its decision.
    Waiting,
    /// The server has not answered yet.
    Saving(SongDecision),
    /// Kept a moment ago, and it says so.
    Kept,
    /// Kept here. The circles hold their places until the song changes.
    KeptBefore,
    /// A seasonal song. It can be added, and nobody has to decide.
    Seasonal,
    /// A song of the library.
    Own,
}

impl DecisionStage {
    /// Nobody has to decide, so circles show nothing but the heart.
    fn has_only_a_heart(self) -> bool {
        matches!(
            self,
            Self::Own | Self::Seasonal | Self::Saving(SongDecision::AddToLibrary | SongDecision::Favorite(_))
        )
    }
}

/// What one of the three places shows and does. `None` for the decision: it only says something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Face {
    Drop,
    FavoriteAndKeep,
    Keep,
    Kept,
    Remove,
    RemoveFromMix,
    AddToLibrary,
    Heart { on: bool },
    Radio,
    Next,
}

impl From<SongDecision> for Face {
    fn from(decision: SongDecision) -> Self {
        match decision {
            SongDecision::Drop => Self::Drop,
            SongDecision::FavoriteAndKeep => Self::FavoriteAndKeep,
            SongDecision::Keep => Self::Keep,
            SongDecision::Remove => Self::Remove,
            SongDecision::RemoveFromMix => Self::RemoveFromMix,
            SongDecision::AddToLibrary => Self::AddToLibrary,
            SongDecision::Favorite(on) => Self::Heart { on: !on },
            SongDecision::Radio => Self::Radio,
        }
    }
}

impl Face {
    fn decision(self) -> Option<SongDecision> {
        Some(match self {
            Self::Drop => SongDecision::Drop,
            Self::FavoriteAndKeep => SongDecision::FavoriteAndKeep,
            Self::Keep => SongDecision::Keep,
            Self::Kept | Self::Next => return None,
            Self::Remove => SongDecision::Remove,
            Self::RemoveFromMix => SongDecision::RemoveFromMix,
            Self::AddToLibrary => SongDecision::AddToLibrary,
            Self::Heart { on } => SongDecision::Favorite(!on),
            Self::Radio => SongDecision::Radio,
        })
    }

    pub(super) fn word(self, t: Translator) -> &'static str {
        match self {
            Self::Drop => t.player_drop(),
            Self::FavoriteAndKeep => t.player_favorite_and_keep(),
            Self::Keep => t.player_keep(),
            Self::Kept => t.player_kept(),
            Self::Remove => t.player_remove(),
            Self::RemoveFromMix => t.player_remove_from_mix(),
            Self::AddToLibrary => t.player_add_to_library(),
            Self::Heart { on: false } => t.player_favorite_short(),
            Self::Heart { on: true } => t.player_favorited(),
            Self::Radio => t.player_radio(),
            Self::Next => t.player_next_track(),
        }
    }

    /// The key that does the same for the song that plays.
    pub(super) fn shortcut(self) -> Option<char> {
        match self {
            Self::Drop | Self::Remove | Self::RemoveFromMix => Some('X'),
            Self::FavoriteAndKeep | Self::Heart { .. } => Some('S'),
            Self::Keep => Some('P'),
            Self::Kept | Self::AddToLibrary | Self::Radio | Self::Next => None,
        }
    }

    fn surface(self) -> &'static str {
        match self {
            Self::Drop | Self::Remove | Self::RemoveFromMix => "bg-beet-surface-high border-beet-border-subtle hover:bg-beet-crimson-surface hover:border-beet-crimson-text active:bg-beet-crimson-surface active:border-beet-crimson-text",
            Self::FavoriteAndKeep | Self::AddToLibrary | Self::Heart { on: false } => "bg-beet-surface-high border-beet-border-subtle hover:bg-beet-accent-surface active:bg-beet-accent-surface",
            Self::Heart { on: true } => "bg-beet-accent-surface border-beet-accent/35",
            Self::Keep => "bg-beet-leaf-surface border-beet-leaf-solid/40 hover:border-beet-leaf-solid active:border-beet-leaf-solid",
            Self::Kept => "bg-beet-leaf-surface border-transparent",
            Self::Radio => "bg-beet-surface-high border-beet-border-subtle hover:bg-beet-surface-highest active:bg-beet-surface-highest",
            Self::Next => "border-transparent hover:bg-beet-surface-high active:bg-beet-surface-high",
        }
    }

    fn word_color(self) -> &'static str {
        match self {
            Self::Drop | Self::Remove | Self::RemoveFromMix => "text-beet-text-secondary group-hover/place:text-beet-crimson-text group-active/place:text-beet-crimson-text",
            Self::FavoriteAndKeep | Self::AddToLibrary | Self::Heart { on: false } | Self::Radio | Self::Next => "text-beet-text-primary",
            Self::Heart { on: true } => "text-beet-accent-text",
            Self::Keep | Self::Kept => "text-beet-leaf-text",
        }
    }

    fn icon_color(self) -> &'static str {
        match self {
            Self::Drop => "text-beet-crimson-text",
            Self::Remove | Self::RemoveFromMix => "text-beet-text-tertiary group-hover/place:text-beet-crimson-text group-active/place:text-beet-crimson-text",
            Self::FavoriteAndKeep | Self::Heart { on: true } => "text-beet-accent-text",
            Self::AddToLibrary | Self::Heart { on: false } | Self::Radio | Self::Next => "text-beet-text-secondary",
            Self::Keep | Self::Kept => "text-beet-leaf-text",
        }
    }

    pub(super) fn icon(self, size: u32, class: &str) -> Element {
        self.plain_icon(size, format!("{class} {}", self.icon_color()))
    }

    /// In the color of the text around it, for a menu.
    fn plain_icon(self, size: u32, class: String) -> Element {
        match self {
            Self::Drop => rsx! { IconThumbsDown { size, class } },
            Self::FavoriteAndKeep => rsx! { IconHeart { size, class } },
            Self::Heart { on } => rsx! { IconHeart { size, filled: on, class } },
            Self::Keep | Self::Kept => {
                rsx! { IconCheck { size, class: "{class} [stroke-width:2.5]" } }
            }
            Self::Remove | Self::RemoveFromMix => rsx! { IconTrash2 { size, class } },
            Self::AddToLibrary => rsx! { IconPlus { size, class } },
            Self::Radio => rsx! { IconRadio { size, class } },
            Self::Next => rsx! { IconSkipForward { size, class } },
        }
    }
}

type Faces = [Option<Face>; 3];

/// Which button stands in which place. A place never moves while the song stays.
fn faces(stage: DecisionStage, favorite: bool, size: DecisionSize) -> Faces {
    let heart = Some(Face::Heart { on: favorite });
    let three = matches!(size, DecisionSize::Pointer { heart: true } | DecisionSize::Mini);
    match stage {
        _ if !size.has_words() && stage.has_only_a_heart() => [None, None, heart],
        DecisionStage::Seasonal | DecisionStage::Saving(SongDecision::AddToLibrary | SongDecision::Favorite(_)) => {
            [Some(Face::RemoveFromMix), Some(Face::AddToLibrary), Some(Face::Radio)]
        }
        DecisionStage::Waiting | DecisionStage::Saving(_) => [
            Some(Face::Drop),
            (size.has_words() || three).then_some(Face::FavoriteAndKeep),
            Some(Face::Keep),
        ],
        DecisionStage::Kept if size.has_words() => {
            [Some(Face::Remove), heart, Some(Face::Kept)]
        }
        _ if size.has_words() => [Some(Face::Remove), heart, Some(Face::Radio)],
        DecisionStage::Kept | DecisionStage::KeptBefore if three => {
            [None, heart, Some(Face::Kept)]
        }
        DecisionStage::Kept => [None, None, Some(Face::Kept)],
        _ => [None, None, heart],
    }
}

/// Everything each place can ever say, so that it is as wide as the longest from the start.
fn place_words(t: Translator) -> [Vec<String>; 3] {
    [
        [t.player_drop(), t.player_remove()].map(String::from).to_vec(),
        [t.player_favorite_and_keep(), t.player_favorite_short(), t.player_favorited()]
            .map(String::from)
            .to_vec(),
        [t.player_keep(), t.player_kept(), t.player_radio()].map(String::from).to_vec(),
    ]
}

/// What the control remembers of the song it shows.
#[derive(Clone, Debug, Default)]
struct Shown {
    /// The other kind of song came, and with it other buttons. Until then none of them counts.
    locked_until: u64,
    song: DecisionSong,
    waiting: bool,
    seasonal: bool,
    /// The three choices stood here for this song.
    waited: bool,
    kept: bool,
    /// Counts the songs and their decisions.
    turn: u32,
}

/// The song a press on a group of buttons began on. Another one can come into their places before
/// the press ends.
#[derive(Clone, Copy)]
pub(super) struct PressedOn {
    song: CopyValue<Option<DecisionSong>>,
    decisions: Option<Decisions>,
}

pub(super) fn use_pressed_on() -> PressedOn {
    use_hook(|| PressedOn { song: CopyValue::new(None), decisions: try_consume_context() })
}

impl PressedOn {
    pub(super) fn begins(mut self, song: &DecisionSong) {
        self.song.set(Some(song.clone()));
    }

    /// A key that is held down is one press.
    pub(super) fn begins_by_key(self, evt: &KeyboardEvent, song: &DecisionSong) {
        if evt.key() != Key::Enter && evt.key() != Key::Character(" ".into()) {
            return;
        }
        if evt.is_auto_repeating() {
            evt.prevent_default();
        } else {
            self.begins(song);
        }
    }

    /// The press ends on the song that stands there now.
    fn ends_on(mut self, song: &DecisionSong) -> bool {
        self.song.take().is_none_or(|began| began.is(&song.ids))
    }

    /// Nor has another one just come.
    pub(super) fn counts_for(self, song: &DecisionSong) -> bool {
        self.ends_on(song) && !self.decisions.is_some_and(Decisions::is_locked)
    }
}

#[component]
pub fn DiscoveryDecision(
    /// The song this place shows. A press that began on another one does nothing.
    song: DecisionSong,
    size: DecisionSize,
    on_decide: EventHandler<SongDecision>,
    /// Puts Next where Drop stands, for a song that needs none. Nothing beside it moves then when
    /// the song changes.
    #[props(default)]
    on_next: Option<EventHandler<()>>,
    /// The song that plays: the tooltips name its keys.
    #[props(default)]
    shortcuts: bool,
    /// Only for a window without a player of its own.
    #[props(default)]
    off: Option<DecisionOff>,
    /// Answers a press while the device is away, where the notice of the player is not seen.
    #[props(default)]
    on_off: Option<EventHandler<()>>,
    #[props(default)] class: String,
    /// With the row of the buttons.
    #[props(default)]
    onmounted: EventHandler<MountedEvent>,
) -> Element {
    let off = use_decision_off(song.ids.clone()).or(off);
    let decisions = use_hook(try_consume_context::<Decisions>);
    let mut shown = use_hook(|| CopyValue::new(Shown::default()));
    let mut told = use_signal(|| 0u32);

    let running = decisions
        .and_then(|decisions| decisions.running(&song.ids))
        .filter(|decision| decision.keeps() || song.seasonal);
    let was_kept = decisions.is_some_and(|decisions| decisions.was_kept(&song.ids));
    let song = DecisionSong {
        discovery: song.discovery && !was_kept,
        seasonal: song.seasonal && !was_kept,
        ..song
    };
    let is_being_added = running.is_some_and(|decision| DecisionStage::Saving(decision).has_only_a_heart());
    let seasonal = song.seasonal || is_being_added;
    let waiting = song.discovery || running.is_some() && !is_being_added;
    let (kept, turn, locked_until) = {
        let mut shown = shown.write();
        if !shown.song.is(&song.ids) {
            if let Some(decisions) = decisions {
                decisions.place_changed(&shown.song, &song);
            }
            let other_kind = !shown.song.ids.is_empty()
                && (shown.waiting != waiting || size.has_words() && shown.seasonal != seasonal);
            *shown = Shown {
                turn: shown.turn + 1,
                locked_until: if other_kind { monotonic_ms() + NEXT_SONG_LOCK_MS } else { 0 },
                ..Default::default()
            };
        } else if shown.seasonal && !seasonal {
            // The heart stands where Add to library was pressed.
            shown.locked_until = monotonic_ms() + NEXT_SONG_LOCK_MS;
        }
        shown.waiting = waiting;
        shown.seasonal = seasonal;
        shown.song = song.clone();
        if waiting {
            // Refused after it was kept: the choices come back under the finger.
            if let Some(decisions) = decisions.filter(|_| shown.kept) {
                decisions.place_changed(&song, &song);
            }
            shown.waited = true;
            shown.kept = false;
        } else if std::mem::take(&mut shown.waited) {
            shown.kept = decisions.is_none_or(|decisions| decisions.decided_last(&song.ids));
            shown.turn += 1;
        }
        (shown.kept, shown.turn, shown.locked_until)
    };
    use_effect(use_reactive((&kept, &turn), move |(kept, turn)| {
        if kept {
            spawn(async move {
                sleep_ms(KEPT_MS).await;
                told.set(turn);
            });
        }
    }));

    let stage = match running {
        Some(decision) => DecisionStage::Saving(decision),
        None if song.discovery => DecisionStage::Waiting,
        None if song.seasonal => DecisionStage::Seasonal,
        None if kept && told() != turn => DecisionStage::Kept,
        None if kept => DecisionStage::KeptBefore,
        None => DecisionStage::Own,
    };

    rsx! {
        DecisionButtons {
            song,
            stage,
            size,
            on_decide,
            locked_until,
            on_next,
            shortcuts,
            off,
            on_off,
            class,
            onmounted,
        }
    }
}

/// The control as it looks in one stage.
#[component]
fn DecisionButtons(
    song: DecisionSong,
    stage: DecisionStage,
    size: DecisionSize,
    on_decide: EventHandler<SongDecision>,
    #[props(default)] locked_until: u64,
    #[props(default)] on_next: Option<EventHandler<()>>,
    #[props(default)] shortcuts: bool,
    #[props(default)] off: Option<DecisionOff>,
    #[props(default)] on_off: Option<EventHandler<()>>,
    #[props(default)] class: String,
    #[props(default)] onmounted: EventHandler<MountedEvent>,
) -> Element {
    let t = use_i18n();
    let decisions = use_hook(try_consume_context::<Decisions>);
    let pressed_on = use_pressed_on();
    let mut last_press = use_hook(|| CopyValue::new([0u64; 3]));
    let mut mounted = use_hook(|| CopyValue::new([None::<Rc<MountedData>>, None, None]));
    // The place with the focus, and when the focus went.
    let mut focus = use_hook(|| CopyValue::new(None::<(usize, Option<u64>)>));

    let in_row = size == DecisionSize::Row;
    let on_card = size == DecisionSize::Card;
    let size = size.resolve(decisions);
    let form = word_form(size, decisions);
    let words = size.has_words() && form != WordForm::Icons;
    let mut faces = faces(stage, song.favorite, size);
    if on_next.is_some() {
        faces[0] = faces[0].or(Some(Face::Next));
    }
    let places = faces.map(|face| face.is_some());

    // A place that goes takes the focus with it: it moves to the button that is left.
    use_effect(use_reactive((&places,), move |(places,)| {
        let Some((at, gone)) = *focus.peek() else {
            return;
        };
        let just_now = gone.is_none_or(|gone| monotonic_ms().saturating_sub(gone) < 100);
        if places[at] || !just_now {
            return;
        }
        if let Some(button) = (0..3).rev().find(|i| places[*i]).and_then(|i| mounted.peek()[i].clone()) {
            spawn(async move {
                let _ = button.set_focus(true).await;
            });
        }
    }));

    let press = use_callback({
        let song = song.clone();
        move |(at, face, quiet): (usize, Face, bool)| {
            let ends_here = pressed_on.ends_on(&song);
            let now = monotonic_ms();
            let before = std::mem::replace(&mut last_press.write()[at], now);
            if let (Some(DecisionOff::Away), Some(on_off)) = (off, on_off) {
                on_off.call(());
                return;
            }
            if let Some(on_next) = on_next.filter(|_| face == Face::Next) {
                if ends_here && now >= locked_until {
                    on_next.call(());
                }
                return;
            }
            let Some(decision) = face.decision().filter(|_| !quiet) else {
                return;
            };
            let was_next = locked_until > 0 && on_next.is_some() && face == Face::Drop;
            let locked_until = locked_until + if was_next { AFTER_NEXT_MS } else { 0 };
            if !ends_here
                || now < locked_until
                || decisions.is_some_and(|decisions| !decisions.takes(&song.ids, decision))
                || (decision == SongDecision::Radio && now.saturating_sub(before) < SAME_PLACE_MS)
            {
                return;
            }
            on_decide.call(decision);
        }
    });

    let row = row_class(size, form);
    let holds_places = matches!(stage, DecisionStage::Kept | DecisionStage::KeptBefore);
    // A narrow row shows two buttons, so that its title keeps some room.
    let leaves_first = if in_row { "@max-[560px]/row:hidden" } else { "" };
    let mut place_words = place_words(t);
    // The longer words of a seasonal song can need a second line. Every song keeps its room, so
    // that nothing moves when one comes. Discover shows none.
    if form == WordForm::Below && !on_card {
        for (words, word) in place_words.iter_mut().zip(seasonal_words(t)) {
            words.push(word.to_string());
        }
    }

    rsx! {
        div {
            class: "{row} {class}",
            role: "group",
            "data-decision": match stage {
                DecisionStage::Waiting => "waiting",
                DecisionStage::Saving(_) => "saving",
                DecisionStage::Kept => "kept",
                DecisionStage::Seasonal => "seasonal",
                DecisionStage::KeptBefore | DecisionStage::Own => "own",
            },
            onmounted: move |evt| onmounted.call(evt),
            onpointerdown: {
                let song = song.clone();
                move |_| pressed_on.begins(&song)
            },
            onkeydown: move |evt: KeyboardEvent| pressed_on.begins_by_key(&evt, &song),
            for (at, (face, says)) in faces.into_iter().zip(place_words).enumerate() {
                if let Some(face) = face {
                    {
                        let busy = matches!(stage, DecisionStage::Saving(_))
                            && is_running(stage, face, faces);
                        // Also a song that leaves can be skipped.
                        let off = off.filter(|off| face != Face::Next || *off == DecisionOff::Away);
                        let quiet = matches!(stage, DecisionStage::Saving(_))
                            || face == Face::Kept
                            || !DecisionOff::takes_a_press(off);
                        let off = quiet || off.is_some();
                        let word = match (stage, face) {
                            // No other button of this song says that it joins the library.
                            (DecisionStage::Seasonal | DecisionStage::Saving(_), Face::Heart { on: false }) => {
                                t.player_favorite_and_add()
                            }
                            _ => face.word(t),
                        };
                        let tooltip = match face.shortcut().filter(|_| shortcuts) {
                            Some(key) => format!("{word} ({key})"),
                            None => word.to_string(),
                        };
                        rsx! {
                            button {
                                key: "{at}",
                                r#type: "button",
                                title: "{tooltip}",
                                aria_label: (!words).then_some(word),
                                aria_pressed: match face {
                                    Face::Heart { on } => Some(if on { "true" } else { "false" }),
                                    _ => None,
                                },
                                aria_busy: busy.then_some("true"),
                                aria_disabled: off.then_some("true"),
                                class: "{button_class(size, form, stage, face)}",
                                class: if in_row && face == Face::FavoriteAndKeep { "@max-[560px]/row:hidden" },
                                class: if off { "cursor-default" } else { "cursor-pointer" },
                                class: if off && !busy && face != Face::Kept {
                                    "opacity-[0.42] [transition:opacity_0s_linear_300ms]"
                                },
                                onmounted: move |evt: MountedEvent| mounted.write()[at] = Some(evt.data()),
                                onfocus: move |_| focus.set(Some((at, None))),
                                onblur: move |_| focus.set(Some((at, Some(monotonic_ms())))),
                                onclick: move |evt: MouseEvent| {
                                    evt.stop_propagation();
                                    press.call((at, face, quiet));
                                },
                                Inside { face, size, form, busy, words: says, alone: stands_alone(size, stage) }
                            }
                        }
                    }
                } else if holds_places && at == 0 {
                    span { key: "{at}", class: "{circle_size(size)} {leaves_first}", aria_hidden: "true" }
                }
            }
        }
    }
}

/// As high as the control of a card, for one that still loads.
#[component]
pub(crate) fn DecisionPlaceholder() -> Element {
    let t = use_i18n();
    let decisions = use_hook(try_consume_context::<Decisions>);
    let size = DecisionSize::Card.resolve(decisions);
    let form = word_form(size, decisions);
    rsx! {
        div { class: row_class(size, form), aria_hidden: "true",
            for (at, words) in place_words(t).into_iter().enumerate() {
                match form {
                    WordForm::Icons => rsx! {
                        div { key: "{at}", class: "size-[40px] rounded-full bg-beet-surface-high" }
                    },
                    // With the room of its icon, so that it goes below the text when the real one does.
                    WordForm::Beside => rsx! {
                        div {
                            key: "{at}",
                            class: "h-[36px] flex-auto rounded-full bg-beet-surface-high text-[13px] font-semibold whitespace-nowrap",
                            class: if size == DecisionSize::Card { "pl-[35px] pr-[13px]" } else { "pl-[31px] pr-[9px]" },
                            span { class: "invisible", ChangingWords { words, showing: "" } }
                        }
                    },
                    WordForm::Below => rsx! {
                        div { key: "{at}", class: "min-w-0 flex flex-col gap-[6px]",
                            div { class: "h-[36px] rounded-full bg-beet-surface-high" }
                            span { class: "{WORD_BELOW} invisible", ChangingWords { words, showing: "" } }
                        }
                    },
                }
            }
        }
    }
}

/// One of the buttons of a song as an entry of its menu.
#[component]
pub(crate) fn DecisionMenuItem(
    ids: Vec<String>,
    decision: SongDecision,
    off: Option<DecisionOff>,
    on_decide: EventHandler<SongDecision>,
) -> Element {
    let t = use_i18n();
    let decisions = use_hook(try_consume_context::<Decisions>);
    let face = Face::from(decision);
    let takes_away = decision == SongDecision::RemoveFromMix;
    rsx! {
        StudioMenuItem {
            icon: face.plain_icon(16, String::new()),
            label: face.word(t),
            tone: if takes_away { MenuTone::Danger } else { MenuTone::Plain },
            disabled: decisions.is_some_and(|decisions| decisions.running(&ids).is_some()),
            says_why: off.is_some(),
            on_pick: move |()| {
                if DecisionOff::takes_a_press(off) {
                    on_decide.call(decision);
                }
            },
        }
    }
}

fn word_form(size: DecisionSize, decisions: Option<Decisions>) -> WordForm {
    match (size, decisions) {
        (DecisionSize::Page, Some(decisions)) => decisions.page_form(),
        (DecisionSize::Panel, Some(decisions)) => decisions.panel_form(),
        (DecisionSize::Card, Some(decisions)) => decisions.card_form(),
        _ => WordForm::Beside,
    }
}

fn row_class(size: DecisionSize, form: WordForm) -> &'static str {
    match (size.has_words(), form) {
        (true, WordForm::Below) => "grid grid-cols-3 gap-[8px] w-full",
        (true, WordForm::Icons) => "flex justify-center gap-[8px] w-full",
        (true, WordForm::Beside) if size == DecisionSize::Card => {
            "flex grow max-w-[420px] gap-[8px]"
        }
        (true, WordForm::Beside) => "flex gap-[8px] w-full",
        (false, _) => "inline-flex items-center justify-end gap-[8px] shrink-0",
    }
}

const WORD_BELOW: &str = "w-full text-center text-balance text-[12px] leading-[14px] font-semibold";

const ICON_GAP: &str = "mr-[6px]";

/// In the first two places of a seasonal song.
fn seasonal_words(t: Translator) -> [&'static str; 2] {
    [Face::RemoveFromMix, Face::AddToLibrary].map(|face| face.word(t))
}

/// The button that turns. Without a heart Keep turns for it.
fn is_running(stage: DecisionStage, face: Face, faces: Faces) -> bool {
    match stage {
        _ if stage.has_only_a_heart() => matches!(face, Face::AddToLibrary | Face::Heart { .. }),
        DecisionStage::Saving(SongDecision::FavoriteAndKeep)
            if faces.contains(&Some(Face::FavoriteAndKeep)) =>
        {
            face == Face::FavoriteAndKeep
        }
        DecisionStage::Saving(_) => face == Face::Keep,
        _ => false,
    }
}

/// The heart of a library song in the mini player, with nothing beside it: larger, and its ink ends
/// where the other buttons end.
fn stands_alone(size: DecisionSize, stage: DecisionStage) -> bool {
    size == DecisionSize::Mini && stage.has_only_a_heart()
}

fn circle_size(size: DecisionSize) -> &'static str {
    match size {
        DecisionSize::Pointer { .. } => "size-[32px] pointer-coarse:size-[40px]",
        DecisionSize::Mini => "size-[28px]",
        _ => "size-[40px]",
    }
}

fn button_class(size: DecisionSize, form: WordForm, stage: DecisionStage, face: Face) -> String {
    // The target reaches past the button, sideways only to the middle of the gap.
    const REACH: &str = "relative before:absolute before:content-[''] before:-inset-x-[5px]";
    match (size.has_words(), form) {
        (true, WordForm::Below) => {
            "group/place min-w-0 flex flex-col items-center gap-[6px] focus-visible:shadow-none"
                .to_string()
        }
        (true, WordForm::Beside) => {
            let sides = if size == DecisionSize::Card { "px-[12px]" } else { "px-[8px]" };
            format!(
                "group/place {REACH} before:-inset-y-[5px] h-[36px] flex-auto {sides} inline-flex items-center justify-center rounded-full border text-[13px] leading-[18px] font-semibold whitespace-nowrap transition-colors {}",
                face.surface()
            )
        }
        _ => {
            let circle = circle_size(size);
            let reach = match size {
                DecisionSize::Mini => "before:-inset-y-[4px]",
                _ => "before:-inset-y-[3px]",
            };
            // Without a decision to make they need no circle.
            let bare = stage.has_only_a_heart()
                || matches!(stage, DecisionStage::Kept | DecisionStage::KeptBefore);
            let surface = match face {
                _ if size.has_words() => face.surface(),
                Face::Next => face.surface(),
                Face::Heart { .. } if bare => "border-transparent hover:bg-beet-accent-surface active:bg-beet-accent-surface",
                _ if bare => "border-transparent",
                _ => face.surface(),
            };
            // The shared ring would be cut off by the edge of the window.
            let alone = if stands_alone(size, stage) {
                "-me-[6px] focus-visible:shadow-[inset_0_0_0_2px_var(--beet-leaf-solid)]"
            } else {
                ""
            };
            format!(
                "group/place {REACH} {reach} {circle} {alone} shrink-0 inline-grid place-items-center rounded-full border transition-colors {surface}"
            )
        }
    }
}

#[component]
fn Inside(
    face: Face,
    size: DecisionSize,
    form: WordForm,
    busy: bool,
    words: Vec<String>,
    alone: bool,
) -> Element {
    let t = use_i18n();
    let color = face.word_color();
    let (px, class) = match size {
        DecisionSize::Pointer { .. } => (16, "pointer-coarse:size-[18px]"),
        DecisionSize::Mini if alone => (16, ""),
        DecisionSize::Mini => (14, ""),
        DecisionSize::Finger => (18, ""),
        _ if form == WordForm::Beside => (16, ""),
        _ => (18, ""),
    };
    let icon = rsx! {
        span { class: "inline-grid place-items-center",
            span {
                class: "col-start-1 row-start-1 inline-grid",
                class: if busy { "beet-wait-out" },
                {face.icon(px, class)}
            }
            if busy {
                span { class: "col-start-1 row-start-1 inline-grid beet-wait-in",
                    IconLoader { size: px, class: "{class} {face.icon_color()}" }
                }
            }
        }
    };
    if !size.has_words() || form == WordForm::Icons {
        return icon;
    }
    if form == WordForm::Beside {
        let breaks = matches!(face, Face::RemoveFromMix | Face::AddToLibrary);
        return rsx! {
            span { class: "contents {color}",
                ChangingWords {
                    words,
                    showing: if breaks { "" } else { face.word(t) },
                    icon: icon.clone(),
                    icon_gap: ICON_GAP,
                }
                // Longer than the words of other songs: it takes a second line, not more width.
                if breaks {
                    span { class: "absolute inset-0 px-[8px] grid place-items-center text-center text-balance leading-[15px] whitespace-normal",
                        ChangingWords { words: Vec::new(), showing: face.word(t), icon, icon_gap: ICON_GAP }
                    }
                }
            }
        };
    }
    rsx! {
        span { class: "w-full h-[36px] inline-grid place-items-center rounded-full border transition-colors group-focus-visible/place:shadow-[var(--beet-focus-ring)] {face.surface()}",
            {icon}
        }
        span { class: "{WORD_BELOW} {color}",
            ChangingWords { words, showing: face.word(t), align: "place-items-start justify-items-center" }
        }
    }
}

/// Measures the words where they never show, and says what was decided. Stands once in a client.
#[component]
pub(crate) fn DecisionRuler() -> Element {
    let t = use_i18n();
    let Some(decisions) = use_hook(try_consume_context::<Decisions>) else {
        return rsx! {};
    };
    let width = |e: &Event<ResizeData>| e.get_border_box_size().ok().map(|size| size.width);
    let (count, said) = decisions.said();
    let places = place_words(t);
    rsx! {
        div {
            class: "fixed left-0 top-0 w-screen h-0 overflow-hidden invisible pointer-events-none",
            aria_hidden: "true",
            // Nothing measured stands in another one: the desktop app tells a size to all around it.
            div { class: "h-px", onresize: move |e| decisions.measure(|m| m.window = width(&e)) }
            // The room in the card on Discover: 14 beside the card, its line and 14 inside. The full
            // player on its side has less beside the cover, and never more than 600 with its sides.
            div { class: "safe-x",
                div {
                    class: "mx-[29px] max-w-[558px] max-sm:landscape:ml-0 max-sm:landscape:w-[calc((100%-40px)*0.62-2px)] h-px",
                    onresize: move |e| decisions.measure(|m| m.page = width(&e)),
                }
            }
            // And in the details panel.
            div {
                class: "w-[min(320px,92vw)] px-[30px] h-px",
                div {
                    class: "h-px",
                    onresize: move |e| decisions.measure(|m| m.panel = width(&e)),
                }
            }
            div {
                class: "flex w-max gap-[8px]",
                onresize: move |e| decisions.measure(|m| m.beside = width(&e)),
                for (at, words) in places.iter().enumerate() {
                    span { key: "{at}", class: "px-[8px] border text-[13px] font-semibold whitespace-nowrap",
                        ChangingWords {
                            words: words.clone(),
                            showing: "",
                            icon: rsx! {},
                            icon_gap: ICON_GAP,
                        }
                    }
                }
            }
            // The widest word there is, for three equal places. In plain lines, as WebKit finds no
            // smallest width for words in a grid. A low phone on its side has no height for them.
            div {
                class: "w-min max-sm:landscape:[@media(max-height:360px)]:min-w-[100vw] text-[12px] font-semibold",
                onresize: move |e| decisions.measure(|m| m.below = width(&e).map(|word| 3.0 * word + 16.0)),
                for (at, word) in places.iter().flatten().map(String::as_str).chain(seasonal_words(t)).enumerate() {
                    div { key: "{at}", "{word}" }
                }
            }
        }
        span { class: "sr-only", role: "status", aria_live: "polite",
            for word in [said] {
                span { key: "{count}", "{word}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use dioxus::core::ElementId;
    use dioxus::html::Code;

    use super::*;
    use crate::components::simple::testing;
    use crate::{
        monotonic_ms, use_decisions_provider, Locale, LocaleProvider, PlayerTrack, NEXT_SONG_LOCK_MS,
    };

    const SIZES: [DecisionSize; 7] = [
        DecisionSize::Page,
        DecisionSize::Panel,
        DecisionSize::Card,
        DecisionSize::Finger,
        DecisionSize::Pointer { heart: true },
        DecisionSize::Pointer { heart: false },
        DecisionSize::Mini,
    ];
    const STAGES: [DecisionStage; 6] = [
        DecisionStage::Waiting,
        DecisionStage::Saving(SongDecision::Keep),
        DecisionStage::Saving(SongDecision::FavoriteAndKeep),
        DecisionStage::Kept,
        DecisionStage::KeptBefore,
        DecisionStage::Own,
    ];

    #[derive(Clone, PartialEq)]
    struct Fixture {
        stage: DecisionStage,
        size: DecisionSize,
        favorite: bool,
        locale: Locale,
        /// What the window has room for: words beside the icon, below it, or icons.
        room: f64,
    }

    impl Default for Fixture {
        fn default() -> Self {
            Self {
                stage: DecisionStage::Waiting,
                size: DecisionSize::Page,
                favorite: false,
                locale: Locale::En,
                room: 332.0,
            }
        }
    }

    fn render(fixture: Fixture) -> String {
        let mut dom = VirtualDom::new_with_props(
            |fixture: Fixture| {
                let decisions = use_decisions_provider();
                use_hook(|| {
                    decisions.measure(|m| {
                        m.page = Some(fixture.room);
                        m.panel = Some(fixture.room);
                        m.card = Some(fixture.room + 24.0);
                        m.beside = Some(318.0);
                        m.below = Some(214.0);
                    })
                });
                rsx! {
                    LocaleProvider {
                        initial_locale: fixture.locale,
                        initial_preference: Some(fixture.locale),
                        DecisionButtons {
                            song: DecisionSong {
                                ids: vec!["song".into()],
                                discovery: true,
                                favorite: fixture.favorite,
                                ..Default::default()
                            },
                            stage: fixture.stage,
                            size: fixture.size,
                            on_decide: |_| {},
                            shortcuts: true,
                        }
                    }
                }
            },
            fixture,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// The opening tags of the buttons.
    fn buttons(html: &str) -> Vec<&str> {
        html.split("<button")
            .skip(1)
            .map(|rest| rest.split_once('>').unwrap().0)
            .collect()
    }

    fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
        let rest = tag.split_once(&format!(" {name}=\""))?.1;
        Some(rest.split_once('"').unwrap().0)
    }

    fn tooltips(html: &str) -> Vec<String> {
        buttons(html)
            .iter()
            .map(|tag| {
                let title = attr(tag, "title").unwrap().replace("&#38;", "&");
                title.replace('\u{a0}', " ")
            })
            .collect()
    }

    #[test]
    fn the_order_and_the_gap_are_the_same_in_every_size() {
        for size in SIZES {
            let html = render(Fixture { size, ..Default::default() });
            let expected: &[&str] = match size {
                DecisionSize::Finger | DecisionSize::Pointer { heart: false } => {
                    &["Drop (X)", "Keep (P)"]
                }
                _ => &["Drop (X)", "Favorite & keep (S)", "Keep (P)"],
            };
            assert_eq!(tooltips(&html), expected, "{size:?}");
            assert_eq!(html.matches("gap-[8px]").count(), 1, "{size:?}: {html}");
        }
    }

    #[test]
    fn a_library_song_has_its_three_buttons_in_the_same_places() {
        for (stage, favorite, expected) in [
            (DecisionStage::Kept, false, ["Remove (X)", "Favorite (S)", "Kept"]),
            (DecisionStage::KeptBefore, false, ["Remove (X)", "Favorite (S)", "Radio"]),
            (DecisionStage::Own, true, ["Remove (X)", "Favorited (S)", "Radio"]),
        ] {
            let html = render(Fixture { stage, favorite, ..Default::default() });
            assert_eq!(tooltips(&html), expected);
            assert_eq!(attr(buttons(&html)[1], "aria-pressed"), Some(if favorite { "true" } else { "false" }));
        }
    }

    fn shows(track: &PlayerTrack, size: DecisionSize, locale: Locale, room: f64) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(song, size, locale, room): (DecisionSong, DecisionSize, Locale, f64)| {
                let decisions = use_decisions_provider();
                use_hook(|| {
                    decisions.measure(|m| {
                        (m.page, m.panel) = (Some(room), Some(room));
                        (m.beside, m.below) = (Some(318.0), Some(214.0));
                    })
                });
                rsx! {
                    LocaleProvider { initial_locale: locale, initial_preference: Some(locale),
                        DiscoveryDecision { song, size, shortcuts: true, on_decide: |_| {} }
                    }
                }
            },
            (DecisionSong::from(track), size, locale, room),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_seasonal_song_is_added_or_taken_out_and_never_kept_or_dropped() {
        let own = PlayerTrack { id: "a".into(), ..Default::default() };
        let waiting = PlayerTrack { is_discovery: true, ..own.clone() };
        let seasonal = PlayerTrack { is_seasonal: true, ..waiting.clone() };
        let added = PlayerTrack { is_seasonal: true, ..own.clone() };
        for (track, buttons, circles) in [
            (&waiting, ["Drop (X)", "Favorite & keep (S)", "Keep (P)"], &["Drop (X)", "Keep (P)"][..]),
            (&seasonal, ["Remove from mix (X)", "Add to library", "Radio"], &["Add to favorites and library (S)"][..]),
            (&added, ["Remove (X)", "Favorite (S)", "Radio"], &["Favorite (S)"][..]),
            (&own, ["Remove (X)", "Favorite (S)", "Radio"], &["Favorite (S)"][..]),
        ] {
            for size in [DecisionSize::Page, DecisionSize::Panel] {
                assert_eq!(tooltips(&shows(track, size, Locale::En, 332.0)), buttons, "{size:?}");
            }
            let html = shows(track, DecisionSize::Finger, Locale::En, 332.0);
            assert_eq!(tooltips(&html), circles);
        }
    }

    #[test]
    fn every_place_holds_all_its_words_in_every_stage() {
        for stage in STAGES {
            for room in [332.0, 262.0] {
                let html = render(Fixture { stage, room, ..Default::default() });
                for word in ["Drop", "Remove", "Favorite", "Favorited", "Keep", "Kept", "Radio"] {
                    assert_eq!(
                        html.matches(&format!("{word}</span>")).count(),
                        1,
                        "{word}, {stage:?}, {room}: {html}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_words_go_below_and_then_away_but_never_get_smaller_or_cut() {
        let beside = render(Fixture::default());
        let below = render(Fixture { room: 262.0, ..Default::default() });
        let icons = render(Fixture { room: 190.0, ..Default::default() });
        assert!(beside.contains("flex gap-[8px] w-full"), "{beside}");
        assert!(below.contains("grid grid-cols-3 gap-[8px]"), "{below}");
        assert!(below.contains("text-[12px] leading-[14px]"), "{below}");
        assert_eq!(icons.matches("size-[40px]").count(), 3, "{icons}");
        for (html, named) in [(&beside, false), (&below, false), (&icons, true)] {
            assert!(!html.contains("truncate") && !html.contains("line-clamp"), "{html}");
            for tag in buttons(html) {
                assert_eq!(attr(tag, "aria-label").is_some(), named, "{tag}");
            }
        }
    }

    #[test]
    fn a_line_breaks_only_before_the_middle_word() {
        for locale in [Locale::En, Locale::De, Locale::Fr, Locale::Es, Locale::Ru] {
            let words = Translator(locale).player_favorite_and_keep();
            assert_eq!(words.matches(' ').count(), 1, "{words}");
            for word in place_words(Translator(locale)).concat() {
                assert!(word == words || !word.contains(' '), "{word}");
            }
        }
    }

    #[test]
    fn while_saving_only_the_pressed_button_turns_and_none_can_be_pressed() {
        for size in SIZES {
            for (decision, turns) in [
                (SongDecision::Keep, "Keep"),
                (SongDecision::FavoriteAndKeep, "Favorite & keep"),
            ] {
                let html = render(Fixture {
                    stage: DecisionStage::Saving(decision),
                    size,
                    ..Default::default()
                });
                let tags = buttons(&html);
                assert!(tags.iter().all(|tag| attr(tag, "aria-disabled") == Some("true")), "{html}");
                assert!(!html.contains(" disabled"), "the focus stays: {html}");
                let busy: Vec<_> = tags.iter().filter(|tag| attr(tag, "aria-busy").is_some()).collect();
                assert_eq!(busy.len(), 1, "{size:?}: {html}");
                let two = tags.len() == 2;
                let title = attr(busy[0], "title").unwrap().replace("&#38;", "&").replace('\u{a0}', " ");
                assert!(title.starts_with(if two { "Keep" } else { turns }), "{size:?}: {title}");
                assert_eq!(html.matches("opacity-[0.42]").count(), tags.len() - 1, "{html}");
                assert_eq!(html.matches("animate-spin").count(), 1, "{html}");
                assert_eq!(html.matches("beet-wait-in").count(), 1, "{html}");
            }
        }
    }

    #[test]
    fn circles_hold_their_places_after_keep() {
        for size in [DecisionSize::Pointer { heart: true }, DecisionSize::Mini] {
            for stage in [DecisionStage::Kept, DecisionStage::KeptBefore] {
                let html = render(Fixture { stage, size, favorite: true, ..Default::default() });
                assert_eq!(tooltips(&html), ["Favorited (S)", "Kept"], "{size:?}");
                let empty = html.find("<span class=\"size-").expect("the place of Drop");
                assert!(empty < html.find("<button").unwrap(), "{html}");
            }
        }
        for size in [DecisionSize::Finger, DecisionSize::Pointer { heart: false }] {
            let kept = render(Fixture { stage: DecisionStage::Kept, size, ..Default::default() });
            assert_eq!(tooltips(&kept), ["Kept"], "{size:?}");
            let then = render(Fixture { stage: DecisionStage::KeptBefore, size, ..Default::default() });
            assert_eq!(tooltips(&then), ["Favorite (S)"], "{size:?}");
            for html in [kept, then] {
                assert!(html.contains("<span class=\"size-"), "{html}");
            }
        }
    }

    /// The desktop app tells a size to the elements around the measured one too.
    #[test]
    fn a_wide_window_stays_wide_when_the_words_are_measured() {
        let mut dom = VirtualDom::new(|| {
            let decisions = use_decisions_provider();
            rsx! {
                LocaleProvider {
                    initial_locale: Locale::En,
                    initial_preference: Some(Locale::En),
                    DecisionRuler {}
                    if decisions.on_phone() { "a phone" }
                }
            }
        });
        let measured = testing::listeners(&mut dom, "resize");
        let widths = [1360.0, 1302.0, 260.0, 310.0, 250.0];
        assert_eq!(measured.len(), widths.len());
        for (at, width) in measured.into_iter().zip(widths) {
            testing::resize(&mut dom, at, width);
        }
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("a phone"), "{html}");
    }

    #[test]
    fn a_song_that_was_always_in_the_library_shows_only_its_heart_in_circles() {
        for size in SIZES.into_iter().filter(|size| !size.has_words()) {
            let html = render(Fixture { stage: DecisionStage::Own, size, ..Default::default() });
            assert_eq!(tooltips(&html), ["Favorite (S)"], "{size:?}");
        }
    }

    type Asked = Rc<RefCell<Vec<(String, SongDecision)>>>;

    /// A control whose song and running decisions a test changes.
    struct Place {
        dom: VirtualDom,
        buttons: Vec<ElementId>,
        asked: Asked,
        song: Signal<DecisionSong>,
        decisions: Decisions,
        skipped: Rc<Cell<u32>>,
    }

    fn pick(id: &str) -> DecisionSong {
        DecisionSong {
            ids: vec![id.to_string()],
            discovery: true,
            ..Default::default()
        }
    }

    impl Place {
        async fn new(size: DecisionSize) -> Self {
            // The clock counts from its first use, which may be later than the start of this test.
            while monotonic_ms() == 0 {
                tokio::time::advance(std::time::Duration::from_millis(50)).await;
            }
            type Handles = Rc<RefCell<Option<(Signal<DecisionSong>, Decisions)>>>;
            let (asked, handles, skipped) = (Asked::default(), Handles::default(), Rc::<Cell<u32>>::default());
            let mut dom = VirtualDom::new_with_props(
                |(size, asked, handles, skipped): (DecisionSize, Asked, Handles, Rc<Cell<u32>>)| {
                    let decisions = use_decisions_provider();
                    let song = use_signal(|| pick("a"));
                    use_hook(|| *handles.borrow_mut() = Some((song, decisions)));
                    let next = use_callback(move |()| skipped.set(skipped.get() + 1));
                    rsx! {
                        LocaleProvider {
                            initial_locale: Locale::En,
                            initial_preference: Some(Locale::En),
                            DiscoveryDecision {
                                song: song(),
                                size,
                                on_next: (size == DecisionSize::Finger).then_some(next),
                                on_decide: move |decision| {
                                    asked.borrow_mut().push((song.peek().ids[0].clone(), decision));
                                },
                            }
                        }
                    }
                },
                (size, asked.clone(), handles.clone(), skipped.clone()),
            );
            let buttons = testing::listeners(&mut dom, "click");
            testing::settle(&mut dom);
            let (song, decisions) = handles.take().unwrap();
            Self { dom, buttons, asked, song, decisions, skipped }
        }

        fn change<T>(&mut self, change: impl FnOnce(Signal<DecisionSong>, Decisions) -> T) -> T {
            let (song, decisions) = (self.song, self.decisions);
            let done = self.dom.in_scope(ScopeId::ROOT, || change(song, decisions));
            testing::settle(&mut self.dom);
            done
        }

        fn shows(&mut self, next: DecisionSong) {
            self.change(|mut song, _| song.set(next));
        }

        fn click(&mut self, at: usize) {
            testing::click(&mut self.dom, self.buttons[at]);
        }

        fn html(&self) -> String {
            dioxus_ssr::render(&self.dom)
        }

        fn asked(&self) -> Vec<(String, SongDecision)> {
            self.asked.take()
        }

        async fn wait(&mut self, ms: u64) {
            tokio::time::advance(std::time::Duration::from_millis(ms)).await;
            testing::settle(&mut self.dom);
        }
    }

    #[tokio::test]
    async fn switched_off_the_buttons_stay_and_only_a_device_that_is_away_answers_a_press() {
        let asked = Asked::default();
        let mut html = Vec::new();
        for (off, asks) in [(None, 1), (Some(DecisionOff::Leaving), 0), (Some(DecisionOff::Away), 1)] {
            for size in SIZES {
                let mut dom = VirtualDom::new_with_props(
                    |(size, off, asked): (DecisionSize, Option<DecisionOff>, Asked)| {
                        use_decisions_provider();
                        rsx! {
                            LocaleProvider {
                                initial_locale: Locale::En,
                                initial_preference: Some(Locale::En),
                                DiscoveryDecision {
                                    song: pick("a"),
                                    size,
                                    off,
                                    on_decide: move |decision| asked.borrow_mut().push(("a".into(), decision)),
                                }
                            }
                        }
                    },
                    (size, off, asked.clone()),
                );
                let buttons = testing::listeners(&mut dom, "click");
                let drawn = dioxus_ssr::render(&dom);
                assert_eq!(drawn.matches("aria-disabled=\"true\"").count(), if off.is_some() { buttons.len() } else { 0 });
                testing::click(&mut dom, buttons[0]);
                assert_eq!(asked.take().len(), asks, "{size:?} {off:?}");
                html.push(tooltips(&drawn));
            }
        }
        for off in html.chunks(SIZES.len()) {
            assert_eq!(off, &html[..SIZES.len()], "the same buttons in the same places");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn after_a_decision_the_next_song_takes_no_press_for_a_moment() {
        let mut place = Place::new(DecisionSize::Page).await;
        place.click(0);
        assert_eq!(place.asked(), [("a".to_string(), SongDecision::Drop)]);
        assert!(place.change(|_, decisions| decisions.begin(&["a".into()], SongDecision::Drop)));

        place.shows(pick("b"));
        place.click(0);
        place.click(2);
        assert_eq!(place.asked(), []);

        place.wait(NEXT_SONG_LOCK_MS).await;
        place.click(2);
        assert_eq!(place.asked(), [("b".to_string(), SongDecision::Keep)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_press_that_began_on_the_song_before_does_nothing() {
        let mut place = Place::new(DecisionSize::Finger).await;
        testing::finger_down(&mut place.dom, place.buttons[0]);
        place.shows(pick("b"));
        place.click(0);
        assert_eq!(place.asked(), []);

        testing::finger_down(&mut place.dom, place.buttons[0]);
        place.click(0);
        assert_eq!(place.asked(), [("b".to_string(), SongDecision::Drop)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_key_that_is_held_down_presses_once() {
        let mut place = Place::new(DecisionSize::Page).await;
        let key = |place: &mut Place, repeats| {
            testing::key_down(&mut place.dom, place.buttons[0], Key::Enter, Code::Enter, repeats)
        };
        assert!(key(&mut place, false));
        assert!(!key(&mut place, true));
    }

    #[tokio::test(start_paused = true)]
    async fn kept_says_so_for_two_seconds_and_gives_its_place_to_radio() {
        let mut place = Place::new(DecisionSize::Page).await;
        place.change(|_, decisions| decisions.begin(&["a".into()], SongDecision::Keep));
        assert_eq!(tooltips(&place.html()), ["Drop", "Favorite & keep", "Keep"]);
        place.click(0);
        assert_eq!(place.asked(), [], "nothing else while the answer is out");

        place.change(|mut song, decisions| {
            decisions.end_kept(&["a".into()]);
            song.write().favorite = false;
        });
        assert_eq!(tooltips(&place.html()), ["Remove", "Favorite", "Kept"], "before the list knows it");
        place.change(|mut song, _| song.write().discovery = false);
        assert_eq!(tooltips(&place.html()), ["Remove", "Favorite", "Kept"]);
        place.wait(1_900).await;
        assert_eq!(tooltips(&place.html()), ["Remove", "Favorite", "Kept"]);
        place.click(2);
        place.wait(200).await;
        assert_eq!(tooltips(&place.html()), ["Remove", "Favorite", "Radio"]);

        place.click(2);
        assert_eq!(place.asked(), [], "the second press of a double tap on Kept");
        place.wait(500).await;
        place.click(2);
        assert_eq!(place.asked(), [("a".to_string(), SongDecision::Radio)]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_brings_the_three_choices_back() {
        let mut place = Place::new(DecisionSize::Page).await;
        for _ in 0..2 {
            assert!(place.change(|_, d| d.begin(&["a".into()], SongDecision::FavoriteAndKeep)));
            assert!(place.html().contains("aria-busy"));
            place.change(|_, decisions| decisions.end_refused(&["a".into()]));
            assert_eq!(tooltips(&place.html()), ["Drop", "Favorite & keep", "Keep"]);
            assert!(!place.html().contains("aria-disabled"));
            place.wait(NEXT_SONG_LOCK_MS).await;
        }
        place.click(1);
        assert_eq!(place.asked(), [("a".to_string(), SongDecision::FavoriteAndKeep)]);
    }

    #[tokio::test(start_paused = true)]
    async fn choices_that_come_back_later_take_no_press_for_a_moment() {
        let mut place = Place::new(DecisionSize::Page).await;
        place.change(|_, decisions| decisions.begin(&["a".into()], SongDecision::Keep));
        place.change(|mut song, decisions| {
            decisions.end_kept(&["a".into()]);
            song.write().discovery = false;
        });
        place.wait(3_000).await;
        assert_eq!(tooltips(&place.html()), ["Remove", "Favorite", "Radio"]);

        place.change(|mut song, decisions| {
            decisions.end_refused(&["a".into()]);
            song.write().discovery = true;
        });
        assert_eq!(tooltips(&place.html()), ["Drop", "Favorite & keep", "Keep"]);
        place.click(0);
        assert_eq!(place.asked(), [], "Remove stood here a moment ago");
        place.wait(NEXT_SONG_LOCK_MS).await;
        place.click(2);
        assert_eq!(place.asked(), [("a".to_string(), SongDecision::Keep)]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_buttons_of_the_other_kind_of_song_take_no_press_for_a_moment() {
        let mut place = Place::new(DecisionSize::Page).await;
        let own = |id: &str| DecisionSong { discovery: false, ..pick(id) };
        place.shows(own("b"));
        place.click(0);
        place.click(1);
        assert_eq!(place.asked(), [], "Drop stood where Remove is now");
        place.wait(NEXT_SONG_LOCK_MS).await;
        place.click(1);
        assert_eq!(place.asked(), [("b".to_string(), SongDecision::Favorite(true))]);

        place.shows(own("c"));
        place.click(1);
        assert_eq!(place.asked(), [("c".to_string(), SongDecision::Favorite(true))]);
        assert!(!place.change(|_, decisions| decisions.is_locked()), "only this place waits");
    }

    #[tokio::test(start_paused = true)]
    async fn next_stands_in_the_place_of_drop_which_waits_longer_there() {
        let mut place = Place::new(DecisionSize::Finger).await;
        let own = |id: &str| DecisionSong { discovery: false, ..pick(id) };
        place.shows(own("b"));
        assert_eq!(tooltips(&place.html()), ["Next track", "Favorite"]);
        place.click(0);
        assert_eq!(place.skipped.get(), 0, "Drop stood here a moment ago");
        place.wait(NEXT_SONG_LOCK_MS).await;
        place.click(0);
        place.shows(own("c"));
        place.click(0);
        assert_eq!(place.skipped.get(), 2, "own songs can be skipped one after the other");

        place.shows(pick("d"));
        place.wait(NEXT_SONG_LOCK_MS).await;
        place.click(0);
        assert_eq!(place.asked(), [], "the listener meant Next");
        place.click(1);
        assert_eq!(place.asked(), [("d".to_string(), SongDecision::Keep)]);
        place.wait(AFTER_NEXT_MS).await;
        place.click(0);
        assert_eq!(place.asked(), [("d".to_string(), SongDecision::Drop)]);
        assert_eq!(place.skipped.get(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_song_that_another_device_kept_becomes_an_own_song_without_a_word() {
        let mut place = Place::new(DecisionSize::Page).await;
        place.shows(DecisionSong { discovery: false, ..pick("a") });
        assert_eq!(tooltips(&place.html()), ["Remove", "Favorite", "Radio"]);
    }
}
