use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchChoices};
use shared::import_card::{ImportRefusal, ImportSong, OpenKind, OpenSongs, Sent};
use shared::transfers::{TransferAction, TransferSection};
use soulbeet_i18n::use_i18n;

use super::fitting::own_width;
use super::words::{import_reason_text, import_refusal_text, kind_label, song_line};
use super::{AgainButton, ImportHandlers};
use crate::components::downloads::{as_request, focus, refill};
use crate::{
    sleep_ms, IconAlertCircle, IconAlertTriangle, IconChevronLeft, IconChevronRight, IconLoader,
    ImportTarget, ListHandlers, ListRow, RowDetails, RowEnd, SingleRow,
};

/// Which songs of an import its listener looks at, and their place among them.
#[component]
pub(super) fn OpenHead(
    batch: ReadSignal<String>,
    /// The folder of the import.
    from: String,
    open: OpenSongs,
    is_register_only: bool,
    wide: bool,
    /// Takes the keyboard focus when it stands where a switch with the focus was.
    takes_focus: bool,
    /// Whether the switch has the keyboard focus.
    on_focus: EventHandler<bool>,
    handlers: ImportHandlers,
) -> Element {
    let t = use_i18n();
    let kind = open.kind;
    let label = |kind| kind_label(t, kind, is_register_only);
    let place = (open.total() > 1).then(|| {
        rsx! {
            Place {
                place: open.place,
                total: open.total(),
                turning: open.turning,
                on_turn: move |forward| handlers.turn.call((batch(), forward)),
            }
        }
    });
    rsx! {
        div {
            class: if wide { "flex items-center justify-between gap-[14px]" },
            if open.has_both() {
                div {
                    class: "mt-[14px] grow",
                    onfocusin: move |_| on_focus.call(true),
                    onfocusout: move |_| on_focus.call(false),
                    KindSwitch {
                        batch,
                        from,
                        kinds: OpenKind::ALL.map(|kind| (kind, label(kind), open.count(kind))),
                        current: kind,
                        wide,
                        on_pick: move |kind| handlers.show_kind.call((batch(), kind)),
                    }
                }
                {place}
            } else if wide {
                KindHeading { key: "{kind:?}", kind, label: label(kind), takes_focus }
                {place}
            } else {
                // The place gets a line of its own beside a long heading. The arrows are taller than
                // the line they are on.
                div { class: "flex flex-wrap items-center gap-x-[12px]",
                    KindHeading { key: "{kind:?}", kind, label: label(kind), takes_focus }
                    if let Some(place) = place {
                        div { class: "grow", {place} }
                    }
                }
            }
        }
    }
}

#[component]
fn KindHeading(kind: OpenKind, label: &'static str, takes_focus: bool) -> Element {
    rsx! {
        h4 {
            class: "mt-[14px] min-w-0 grow-[9999] flex items-center gap-[8px] text-[15px] font-semibold leading-[1.3] text-beet-text-primary outline-none",
            tabindex: "-1",
            onmounted: move |e| {
                if takes_focus {
                    focus(Some(e.data()));
                }
            },
            match kind {
                OpenKind::NeedsMatch => rsx! {
                    IconAlertTriangle { size: 18, class: "text-beet-gold" }
                },
                OpenKind::Failed => rsx! {
                    IconAlertCircle { size: 18, class: "text-beet-crimson-text" }
                },
            }
            "{label}"
        }
    }
}

/// How the two sides of the switch fit beside each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fit {
    Full,
    /// Smaller words, and the number without its pill.
    Small,
    /// Under each other.
    Stacked,
}

impl Fit {
    fn that_fits(room: f64, full: f64, small: f64) -> Self {
        // Sizes are rounded to fractions of a pixel.
        let fits = |needed: f64| needed <= room + 0.5;
        match () {
            () if fits(full) => Self::Full,
            () if fits(small) => Self::Small,
            () => Self::Stacked,
        }
    }

    /// Both sides are as wide, unless one needs more.
    fn columns(self) -> &'static str {
        match self {
            Self::Stacked => "grid-cols-1",
            _ => "grid-cols-[repeat(2,minmax(max-content,1fr))]",
        }
    }
}

const SIDE: &str = "h-[36px] px-[8px] rounded-[8px] border inline-flex items-center justify-center font-medium whitespace-nowrap";

#[component]
fn KindSwitch(
    batch: ReadSignal<String>,
    from: String,
    kinds: [(OpenKind, &'static str, u64); 2],
    current: OpenKind,
    wide: bool,
    on_pick: EventHandler<OpenKind>,
) -> Element {
    const BAR: &str = "grid gap-[4px] p-[4px] rounded-[12px] border";
    let mut room = use_signal(|| f64::INFINITY);
    let mut full = use_signal(|| 0.0);
    let mut small = use_signal(|| 0.0);
    let fit = use_memo(move || Fit::that_fits(room(), full(), small()));
    let mut sides = use_signal(HashMap::<OpenKind, Rc<MountedData>>::new);
    let measured = |shape: Fit| {
        rsx! {
            for (kind, label, count) in kinds {
                span { key: "{kind:?}", class: "{SIDE} border-transparent",
                    SideFace { label, count, fit: shape }
                }
            }
        }
    };
    rsx! {
        div {
            class: "relative",
            onresize: move |e: Event<ResizeData>| {
                if let Some(width) = own_width(&e) {
                    room.set(width);
                }
            },
            // What the first two take, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                div {
                    class: "{BAR} grid-cols-[auto_auto] w-max border-transparent",
                    onresize: move |e: Event<ResizeData>| {
                        if let Some(width) = own_width(&e) {
                            full.set(width);
                        }
                    },
                    {measured(Fit::Full)}
                }
                div {
                    class: "{BAR} grid-cols-[auto_auto] w-max border-transparent",
                    onresize: move |e: Event<ResizeData>| {
                        if let Some(width) = own_width(&e) {
                            small.set(width);
                        }
                    },
                    {measured(Fit::Small)}
                }
            }
            div {
                role: "tablist",
                aria_label: "{from}",
                class: "{BAR} {fit().columns()} bg-beet-surface-low border-beet-border-subtle",
                class: if wide { "w-max min-w-[320px] max-w-full" },
                for (nth, (kind, label, count)) in kinds.into_iter().enumerate() {
                    button {
                        key: "{kind:?}",
                        id: "import-{batch}-tab-{kind:?}",
                        r#type: "button",
                        role: "tab",
                        tabindex: if current == kind { "0" } else { "-1" },
                        aria_selected: if current == kind { "true" } else { "false" },
                        aria_controls: (current == kind).then(|| format!("import-{batch}-songs")),
                        aria_label: "{label}, {count}, {from}",
                        // The whole height of the strip can be pressed.
                        class: "relative before:absolute before:inset-x-0 before:-inset-y-[5px] {SIDE} transition-colors cursor-pointer",
                        class: if current == kind {
                            "bg-beet-surface-high border-beet-border-default text-beet-text-primary"
                        } else {
                            "border-transparent text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface/60"
                        },
                        onmounted: move |e| {
                            sides.write().insert(kind, e.data());
                        },
                        onclick: move |_| on_pick.call(kind),
                        onkeydown: move |e: Event<KeyboardData>| {
                            let next = match e.key() {
                                Key::ArrowLeft | Key::ArrowRight => 1 - nth,
                                Key::Home => 0,
                                Key::End => 1,
                                _ => return,
                            };
                            e.prevent_default();
                            on_pick.call(OpenKind::ALL[next]);
                            focus(sides.peek().get(&OpenKind::ALL[next]).cloned());
                        },
                        SideFace { label, count, fit: fit() }
                    }
                }
            }
        }
    }
}

#[component]
fn SideFace(label: &'static str, count: u64, fit: Fit) -> Element {
    let (words, number) = match fit {
        Fit::Small => ("gap-[6px] text-[12px]", "text-[12px]"),
        _ => (
            "gap-[8px] text-[13px]",
            "min-w-[20px] h-[20px] px-[6px] inline-flex items-center justify-center rounded-full border bg-beet-gold-surface border-beet-gold/35 text-[11px]",
        ),
    };
    rsx! {
        span { class: "inline-flex items-center {words}",
            "{label}"
            span { class: "{number} tabular-nums-mono font-semibold text-beet-gold", "{count}" }
        }
    }
}

/// `2 of 3`, and the ways to the songs beside it.
#[component]
fn Place(place: u64, total: u64, turning: Option<bool>, on_turn: EventHandler<bool>) -> Element {
    let t = use_i18n();
    let arrow = |name: &'static str, forward: bool, is_last: bool| {
        // The arrow that waits for its song keeps the keyboard focus.
        let is_off = is_last || turning.is_some();
        let waits = turning == Some(forward);
        rsx! {
            button {
                r#type: "button",
                class: "w-[44px] h-[44px] shrink-0 inline-flex items-center rounded-full transition-colors cursor-pointer aria-disabled:cursor-default",
                // The last one ends on the margin of the card, its target with the card.
                class: if forward { "pr-[7px] justify-end -mr-[14px]" } else { "justify-center" },
                class: if is_last { "text-beet-text-disabled" } else { "text-beet-text-primary" },
                title: name,
                aria_label: name,
                aria_disabled: is_off,
                aria_busy: waits,
                onclick: move |_| {
                    if !is_off {
                        on_turn.call(forward);
                    }
                },
                if waits {
                    IconLoader { size: 16, class: if forward { "mr-[2px]" } else { "" } }
                } else if forward {
                    IconChevronRight { size: 20 }
                } else {
                    IconChevronLeft { size: 20 }
                }
            }
        }
    };
    rsx! {
        div { class: "flex items-center justify-between gap-[12px] -mb-[14px]",
            p { class: "text-[13px] font-medium leading-[1.5] whitespace-nowrap text-beet-text-primary",
                "{t.activity_place_of(place, total)}"
            }
            div { class: "flex",
                {arrow(t.activity_previous_song(), false, place <= 1)}
                {arrow(t.activity_next_song(), true, place >= total)}
            }
        }
    }
}

/// The row of a song that needs its listener. Its picker opens inside the card.
#[component]
pub(super) fn OpenSong(
    batch: ReadSignal<String>,
    kind: OpenKind,
    song: ImportSong,
    wide: bool,
    /// Why nothing can be changed now.
    held: Option<&'static str>,
    on_details: EventHandler<RowDetails>,
    handlers: ImportHandlers,
) -> Element {
    let t = use_i18n();
    let id = song.id.clone();
    let import = use_callback(move |(_, choice): (String, ImportChoice)| {
        as_request(handlers.import.call((batch(), id.clone(), choice)))
    });
    let id = song.id.clone();
    let remove = use_callback(move |()| as_request(handlers.remove.call((batch(), id.clone()))));
    let choices = song.choices.clone();
    let load_choices = use_callback(
        move |_: String| -> Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>> {
            let choices = choices.clone();
            Box::pin(async move { Ok(choices) })
        },
    );
    let seconds = use_countdown(song.ready_at, handlers.clock);
    let reason = import_reason_text(t, song.reason).to_string();
    let details = RowDetails {
        title: song.title.clone(),
        results: [reason.clone()].into_iter().chain(song.said).collect(),
        file: Some(song.source_path),
        output: song.output,
        ..RowDetails::default()
    };
    let on_action = use_callback(move |(_, action): (String, TransferAction)| {
        if action == TransferAction::Details {
            on_details.call(details.clone());
        }
    });
    let target = ImportTarget {
        batch_label: song.is_album.then(|| song.title.clone()),
        item: song.id.clone(),
    };
    // What was refused is about the song as it was.
    let key = format!("import:{}:{:?}", song.id, song.reason);
    let (row_key, about, choices) = (key.clone(), target.clone(), song.choices);
    use_effect(use_reactive!(|(row_key, about, choices)| {
        refill(t, row_key, &about, choices);
    }));
    let row = ListRow {
        key,
        section: match kind {
            OpenKind::NeedsMatch => TransferSection::NeedsMatch,
            OpenKind::Failed => TransferSection::Failed,
        },
        artist: song_line(t, song.is_album, song.files),
        note: vec![reason],
        other_note: None,
        lossy: None,
        end: RowEnd::None,
        main: song.offer.main,
        menu: song.offer.menu,
        songs: vec![],
        import: Some(target),
        is_album: song.is_album,
        title: song.title,
        busy: song.sent.is_some(),
        check: None,
        stoppable: vec![],
        opens_details: false,
        is_own: false,
    };
    let handlers = ListHandlers {
        on_action,
        stop: None,
        check: None,
        load_choices,
        import,
        sources: None,
    };
    rsx! {
        SingleRow {
            row,
            wide,
            handlers,
            remove,
            removing: song.sent == Some(Sent::Remove),
            not_before: seconds,
            held,
        }
    }
}

/// Stands where the song will, or could not be loaded.
#[component]
pub(super) fn Loading(
    wide: bool,
    refusal: Option<ImportRefusal>,
    held: Option<&'static str>,
    on_again: EventHandler,
) -> Element {
    let t = use_i18n();
    rsx! {
        div {
            class: "py-[14px] flex min-h-[72px]",
            class: if wide { "px-[16px] items-center gap-[12px]" } else { "px-[14px] flex-col justify-center gap-[14px]" },
            p { role: "status", class: "flex-1 min-w-0 flex items-center gap-[10px] text-[13px] leading-[20px]",
                if let Some(refusal) = refusal {
                    IconAlertCircle { size: 16, class: "text-beet-crimson-text" }
                    span { class: "min-w-0 text-beet-text-primary", {import_refusal_text(t, refusal)} }
                } else {
                    IconLoader { size: 16 }
                    span { class: "text-beet-text-secondary", "{t.activity_loading_items()}" }
                }
            }
            if refusal.is_some() {
                AgainButton { wide, held, on_again }
            }
        }
    }
}

/// The seconds until `ready_at`, on the clock of the list.
fn use_countdown(ready_at: Option<u64>, clock: Callback<(), u64>) -> Option<u64> {
    let mut now = use_signal(|| clock.call(()));
    use_effect(use_reactive!(|(ready_at,)| {
        spawn(async move {
            while ready_at.is_some_and(|ready_at| clock.call(()) < ready_at) {
                sleep_ms(1_000).await;
                now.set(clock.call(()));
            }
        });
    }));
    let left = ready_at?.saturating_sub(now());
    (left > 0).then(|| left.div_ceil(1_000))
}
