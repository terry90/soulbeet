//! The imports of folders into the library: how far each one is, what arrived, and the songs that
//! need their listener.

use std::collections::HashMap;
use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use shared::download::ImportChoice;
use shared::import_card::{first_cards, ImportCard, ImportControl, ImportRefusal, OpenKind};
use shared::import_list::{ImportsLoad, ImportsView};
use shared::library_import::LibraryImportBatchStatus as Status;
use soulbeet_i18n::use_i18n;

mod fitting;
mod menu;
mod open_songs;
#[cfg(test)]
mod tests;
mod words;
use fitting::{own_width, FittingButton, MeasuredButton};
use menu::ImportMenu;
use open_songs::{Loading, OpenHead, OpenSong};
pub use words::{
    import_finished_text, import_reason_text, import_refusal_text, library_import_refusal,
};

use crate::components::downloads::{focus, Request, HELD_LOOK, WIDE_LIST_PX};
use crate::{
    button_classes, ButtonShape, ButtonSize, ButtonVariant, ConfirmModal, IconAlertCircle,
    IconArrowRight, IconLoader, IconPause, IconPlay, IconPlus, IconRefreshCw, ImportButtonRoom,
    LiveDetails, Notices, RowDetails,
};

const LINE: &str = "text-[13px] leading-[1.5]";
/// The least room for the name of an import beside its button.
const NAME_PX: f64 = 160.0;

/// What the cards ask of whoever holds the list. The answers say why the server refused.
#[derive(Clone, Copy, PartialEq)]
pub struct ImportHandlers {
    pub refresh: Callback<()>,
    pub control: Callback<(String, ImportControl), Request>,
    /// An import, one of its songs and what to import it as.
    pub import: Callback<(String, String, ImportChoice), Request>,
    /// Takes a song off the list. No file is touched.
    pub remove: Callback<(String, String), Request>,
    pub show_kind: Callback<(String, OpenKind)>,
    /// To the song after the one shown, or the one before it.
    pub turn: Callback<(String, bool)>,
    /// Reads the songs of an import that could not be loaded.
    pub read_again: Callback<String>,
    /// The clock of the list, in milliseconds.
    pub clock: Callback<(), u64>,
}

/// What a card was refused, while its import is still where it was then.
type Refusals = Signal<HashMap<String, (Status, String)>>;

#[component]
pub fn LibraryImports(
    view: ReadSignal<ImportsView>,
    handlers: ImportHandlers,
    /// Opens the window of a new import.
    on_new: EventHandler,
) -> Element {
    let t = use_i18n();
    let mut width = use_signal(|| None::<f64>);
    let mut pill = use_signal(|| 0.0);
    let mut new_pill = use_signal(|| 0.0);
    let mut heading = use_signal(|| 0.0);
    let mut shows_all = use_signal(|| false);
    let refusals: Refusals = use_signal(HashMap::new);

    let view = view.read();
    let held = view.is_held.then(|| t.downloads_reconnecting());
    let is_first_load = view.load == ImportsLoad::Loading && !view.is_offline;
    let room = width().unwrap_or(0.0);
    let wide = room >= WIDE_LIST_PX;
    // Its margins and border, the dots, and 12 px to the button.
    let is_circle = !wide && room - 72.0 - pill() < NAME_PX;
    // New import ends where the buttons of the cards end.
    let refresh_gap = if wide { "ml-[3px]" } else { "ml-[1px]" };
    // Refresh stands 44 px wide at the end of the line.
    let is_new_circle = room - 45.0 - 12.0 - new_pill() < heading();
    let first = first_cards(&view.cards);
    let has_more = first.len() < view.cards.len();
    let cards = match shows_all() {
        true => view.cards.clone(),
        false => first,
    };
    let control_words = vec![t.activity_pause(), t.activity_resume()];
    rsx! {
        section {
            aria_label: t.activity_library_imports(),
            class: "relative space-y-[12px]",
            // Not seen before it is known how wide it is.
            class: if width().is_none() { "invisible" },
            onresize: move |e: Event<ResizeData>| {
                let own = own_width(&e);
                if own.is_some() && own != *width.peek() {
                    width.set(own);
                }
            },
            div { class: "absolute inset-x-0 top-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                MeasuredButton { words: control_words.clone(), on_width: move |px| pill.set(px) }
                MeasuredButton { words: vec![t.activity_new_import()], has_icon: true, on_width: move |px| new_pill.set(px) }
                span {
                    class: "{HEADING} inline-block w-max whitespace-nowrap",
                    onresize: move |e: Event<ResizeData>| {
                        if let Some(width) = own_width(&e) {
                            heading.set(width);
                        }
                    },
                    "{t.activity_library_imports()}"
                }
            }
            div { class: "flex items-center",
                h2 { class: "{HEADING} flex-1 min-w-0 mr-[12px] [overflow-wrap:anywhere]", "{t.activity_library_imports()}" }
                FittingButton {
                    icon: rsx! { IconPlus { size: 16 } },
                    word: t.activity_new_import(),
                    words: vec![t.activity_new_import()],
                    name: t.activity_new_import(),
                    is_circle: is_new_circle,
                    has_icon: true,
                    held: held.filter(|_| !is_first_load),
                    onclick: on_new,
                }
                RefreshIcon {
                    class: refresh_gap,
                    name: t.activity_refresh_library_imports(),
                    busy: view.is_refreshing && view.load != ImportsLoad::Loading,
                    held,
                    onclick: move |()| handlers.refresh.call(()),
                }
            }
            p {
                role: "status",
                class: if view.refresh_failed && !view.is_offline { "{LINE} text-beet-text-secondary -mt-[6px]" } else { "sr-only" },
                if view.refresh_failed && !view.is_offline {
                    "{t.activity_refresh_failed()}"
                }
            }
            match view.load {
                ImportsLoad::Loading => rsx! {
                    ImportsMessage { text: t.activity_loading_imports(), loading: true }
                },
                ImportsLoad::Failed(refusal) => rsx! {
                    LoadFailed {
                        wide,
                        refusal,
                        busy: view.is_refreshing,
                        on_again: move |()| handlers.refresh.call(()),
                    }
                },
                ImportsLoad::Known if cards.is_empty() => rsx! {
                    ImportsMessage { text: t.activity_no_imports() }
                },
                ImportsLoad::Known => rsx! {
                    for card in cards {
                        ImportCardView {
                            key: "{card.id}",
                            card,
                            wide,
                            is_circle,
                            is_offline: view.is_offline,
                            held,
                            refusals,
                            handlers,
                        }
                    }
                    if has_more {
                        button {
                            r#type: "button",
                            // The target is taller than the line it is on.
                            class: "-my-[8px] -ml-[8px] inline-flex items-center min-h-[44px] px-[8px] rounded-[8px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                            aria_expanded: shows_all(),
                            onclick: move |_| shows_all.toggle(),
                            if shows_all() {
                                "{t.activity_show_fewer()}"
                            } else {
                                "{t.activity_show_all_imports(view.cards.len())}"
                            }
                        }
                    }
                },
            }
        }
    }
}

const HEADING: &str =
    "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary";
const CARD: &str = "rounded-[12px] bg-beet-surface border border-beet-border-subtle";

/// Loads a list again. The icon ends on the edge of the cards below it.
#[component]
pub fn RefreshIcon(
    name: &'static str,
    busy: bool,
    /// Why it cannot be pressed now.
    held: Option<&'static str>,
    #[props(default)] class: &'static str,
    onclick: EventHandler,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "shrink-0 w-[44px] h-[44px] inline-flex items-center justify-end rounded-[8px] text-beet-text-secondary not-aria-disabled:hover:text-beet-text-primary transition-colors cursor-pointer {class}",
            class: if held.is_some() { "{HELD_LOOK}" } else if busy { "cursor-wait" },
            title: held.unwrap_or(name),
            aria_label: name,
            aria_busy: busy,
            aria_disabled: busy || held.is_some(),
            onclick: move |_| {
                if !busy && held.is_none() {
                    onclick.call(());
                }
            },
            IconRefreshCw { size: 18, class: if busy { "animate-spin motion-reduce:animate-none" } else { "" } }
        }
    }
}

/// Stands where the list would.
#[component]
pub fn ImportsMessage(text: &'static str, #[props(default)] loading: bool) -> Element {
    rsx! {
        p {
            role: "status",
            class: "{CARD} flex items-center gap-[10px] px-[14px] sm:px-[16px] py-[14px] text-[13px] leading-[20px] text-beet-text-secondary",
            if loading {
                IconLoader { size: 16 }
            }
            span { class: "min-w-0", "{text}" }
        }
    }
}

#[component]
fn LoadFailed(wide: bool, refusal: ImportRefusal, busy: bool, on_again: EventHandler) -> Element {
    let t = use_i18n();
    rsx! {
        div {
            class: "{CARD} py-[14px] flex",
            class: if wide { "px-[16px] items-center gap-[12px]" } else { "px-[14px] flex-col gap-[14px]" },
            p { role: "alert", class: "flex-1 min-w-0 flex items-center gap-[10px] text-[13px] leading-[20px] text-beet-text-primary",
                IconAlertCircle { size: 16, class: "text-beet-crimson-text" }
                span { class: "min-w-0", {import_refusal_text(t, refusal)} }
            }
            AgainButton { wide, busy, on_again }
        }
    }
}

#[component]
fn AgainButton(
    wide: bool,
    #[props(default)] busy: bool,
    /// Why it cannot be pressed now.
    #[props(default)]
    held: Option<&'static str>,
    on_again: EventHandler,
) -> Element {
    let t = use_i18n();
    let look = button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill);
    let word = t.downloads_try_again();
    rsx! {
        button {
            r#type: "button",
            class: "{look} font-semibold",
            class: if wide { "shrink-0 min-w-[192px]" } else { "w-full" },
            class: if held.is_some() { "{HELD_LOOK}" } else if busy { "cursor-wait" },
            title: held,
            aria_busy: busy,
            aria_disabled: busy || held.is_some(),
            onclick: move |_| {
                if !busy && held.is_none() {
                    on_again.call(());
                }
            },
            span { class: "grid",
                span { class: "col-start-1 row-start-1 inline-flex items-center justify-center gap-[8px]",
                    if busy {
                        IconLoader { size: 16 }
                    }
                    "{word}"
                }
                if wide {
                    ImportButtonRoom {}
                }
            }
        }
    }
}

#[component]
fn ImportCardView(
    card: ImportCard,
    wide: bool,
    /// Pause and Resume stand without their words.
    is_circle: bool,
    is_offline: bool,
    /// Why nothing can be changed now.
    held: Option<&'static str>,
    refusals: Refusals,
    handlers: ImportHandlers,
) -> Element {
    let t = use_i18n();
    let notices = try_use_context::<Notices>();
    let mut shows_details = use_signal(|| false);
    let mut asks_cancel = use_signal(|| false);
    let mut has_focus = use_hook(|| CopyValue::new(false));
    let mut on_switch = use_hook(|| CopyValue::new(false));
    let mut name = use_signal(|| None::<Rc<MountedData>>);
    let mut songs = use_signal(|| None::<Rc<MountedData>>);
    let mut turn = use_hook(|| CopyValue::new(card.turn));
    let mut said = use_signal(String::new);
    let batch = card.id.clone();
    let id = use_memo(use_reactive!(|(batch,)| batch));

    let arrived = words::arrived(t, &card).join(" · ");
    // A song that was dealt with goes, and the keyboard focus with it.
    let is_turned = *turn.peek() != card.turn;
    if is_turned {
        turn.set(card.turn);
    }
    let has_open = card.open.is_some();
    let now = (card.open.as_ref())
        .filter(|open| open.total() > 1)
        .map_or_else(
            || arrived.clone(),
            |open| {
                format!(
                    "{arrived} · {}",
                    t.activity_place_of(open.place, open.total())
                )
            },
        );
    let takes_focus = is_turned && *has_focus.peek();
    let turns = card.turn;
    use_effect(use_reactive!(|(turns, takes_focus, now)| {
        if turns > 0 && takes_focus {
            focus(if has_open {
                songs.peek().clone()
            } else {
                name.peek().clone()
            });
        }
        if turns > 0 && *said.peek() != now {
            said.set(now);
        }
    }));

    let ask = use_callback(move |control: ImportControl| {
        let id = id.peek().clone();
        let mut refusals = refusals;
        refusals.write().remove(&id);
        let request = handlers.control.call((id.clone(), control));
        let status = card.status;
        // Its listener hears the answer also after leaving the list.
        spawn_forever(async move {
            let Err(reason) = request.await else {
                return;
            };
            match (refusals.try_write(), notices) {
                (Ok(mut refusals), _) => {
                    refusals.insert(id, (status, reason));
                }
                (Err(_), Some(notices)) => notices.show(match control {
                    ImportControl::Pause => t.activity_err_pause_import(reason),
                    ImportControl::Resume => t.activity_err_resume_import(reason),
                    ImportControl::Cancel => t.activity_err_cancel_import(reason),
                }),
                (Err(_), None) => {}
            }
        });
    });
    let refusal = (refusals.read().get(&card.id))
        .filter(|(status, _)| *status == card.status)
        .map(|(_, reason)| reason.clone());
    let is_refused = refusal.is_some();
    let margins = if wide { "px-[16px]" } else { "px-[14px]" };
    let has_failed = card.status == Status::Failed;
    let asked = card.asked;
    let moves = card.bar.is_some_and(|bar| bar.moves) && !is_offline;
    let folder = card.from.clone();
    rsx! {
        article {
            aria_label: "{card.from}",
            class: CARD,
            onfocusin: move |_| has_focus.set(true),
            onfocusout: move |_| has_focus.set(false),
            div {
                class: "pt-[14px] {margins}",
                // The row of the song has its own.
                class: if !has_open { "pb-[14px]" },
                div { class: "flex items-center gap-[12px] min-h-[44px]",
                    div { class: "flex-1 min-w-0",
                        h3 {
                            class: "text-[15px] font-semibold leading-[1.35] text-beet-text-primary [overflow-wrap:anywhere] outline-none",
                            tabindex: "-1",
                            onmounted: move |e| name.set(Some(e.data())),
                            "{card.from}"
                            if let Some(to) = &card.to {
                                // It stays with the folder it leads to.
                                " "
                                span { class: "inline-block",
                                    IconArrowRight { size: 14, class: "inline-block align-[-2px] ml-[2px] mr-[6px] text-beet-text-secondary" }
                                    "{to}"
                                }
                            }
                        }
                        p { class: "{LINE} text-beet-text-secondary [overflow-wrap:anywhere]",
                            if has_failed {
                                IconAlertCircle { size: 14, class: "inline-block align-[-2px] mr-[6px] text-beet-crimson-text" }
                            }
                            {words::status_text(t, &card, is_offline)}
                        }
                        if has_failed {
                            p { class: "{LINE} text-beet-text-primary", "{t.activity_import_stopped()}" }
                        }
                        if card.bar.is_none() && !arrived.is_empty() {
                            p { class: "{LINE} text-beet-text-primary", "{arrived}" }
                        }
                    }
                    if let Some(control) = card.control() {
                        ControlButton {
                            control,
                            is_circle,
                            wide,
                            busy: asked == Some(control),
                            held: held.or((asked == Some(ImportControl::Cancel)).then(|| t.activity_cancel_remaining_confirm())),
                            onclick: move |()| ask.call(control),
                        }
                    }
                    ImportMenu {
                        folder: folder.clone(),
                        can_cancel: card.can_cancel(),
                        held,
                        busy: asked.is_some(),
                        on_details: move |()| shows_details.set(true),
                        on_cancel: move |()| asks_cancel.set(true),
                    }
                }
                p {
                    role: "status",
                    class: if is_refused { "mt-[10px] {LINE} text-beet-crimson-text" } else { "sr-only" },
                    {refusal}
                }
                if let Some(bar) = card.bar {
                    div {
                        role: "progressbar",
                        aria_label: t.activity_progress_aria(),
                        aria_valuemin: "0",
                        aria_valuemax: "100",
                        aria_valuenow: "{bar.percent}",
                        class: "mt-[14px] h-[4px] rounded-full overflow-hidden bg-beet-surface-highest",
                        div {
                            class: "h-full rounded-full transition-[width] duration-300 motion-reduce:transition-none",
                            class: if moves { "bg-beet-leaf-solid" } else { "bg-beet-text-tertiary" },
                            style: "width: {bar.percent}%",
                        }
                    }
                    if !arrived.is_empty() {
                        p { class: "mt-[10px] {LINE} text-beet-text-primary", "{arrived}" }
                    }
                }
                if let Some(open) = card.open.clone() {
                    OpenHead {
                        batch: id,
                        from: folder.clone(),
                        open,
                        is_register_only: card.is_register_only,
                        wide,
                        takes_focus: *on_switch.peek(),
                        on_focus: move |is_on| on_switch.set(is_on),
                        handlers,
                    }
                }
            }
            if let Some(open) = &card.open {
                div {
                    id: "import-{id}-songs",
                    role: if open.has_both() { "tabpanel" } else { "group" },
                    aria_labelledby: open.has_both().then(|| format!("import-{id}-tab-{:?}", open.kind)),
                    class: "outline-none",
                    tabindex: "-1",
                    onmounted: move |e| songs.set(Some(e.data())),
                    if let Some(song) = open.song.clone() {
                        OpenSong { key: "{song.id}", batch: id, kind: open.kind, song, wide, held, handlers }
                    } else {
                        Loading {
                            wide,
                            refusal: open.load_refused,
                            held,
                            on_again: move |()| handlers.read_again.call(id.peek().clone()),
                        }
                    }
                }
            }
            p { role: "status", class: "sr-only", "{said}" }
        }
        if shows_details() {
            LiveDetails { details: import_details(t, &card), on_close: move |()| shows_details.set(false) }
        }
        if asks_cancel() && card.can_cancel() {
            ConfirmModal {
                title: t.activity_cancel_remaining_from(&card.from),
                message: t.activity_cancel_remaining_text().to_string(),
                keep_label: match card.status {
                    Status::Paused => t.activity_keep_paused(),
                    _ => t.activity_keep_importing(),
                },
                confirm_label: t.activity_cancel_remaining_confirm(),
                danger: true,
                held: held.is_some(),
                on_confirm: move |()| {
                    asks_cancel.set(false);
                    ask.call(ImportControl::Cancel);
                },
                on_cancel: move |()| asks_cancel.set(false),
            }
        }
    }
}

#[component]
fn ControlButton(
    control: ImportControl,
    is_circle: bool,
    wide: bool,
    busy: bool,
    held: Option<&'static str>,
    onclick: EventHandler,
) -> Element {
    let t = use_i18n();
    let (icon, word, name) = match control {
        ImportControl::Resume => (
            rsx! { IconPlay { size: 16 } },
            t.activity_resume(),
            t.activity_resume_import(),
        ),
        _ => (
            rsx! { IconPause { size: 16 } },
            t.activity_pause(),
            t.activity_pause_import(),
        ),
    };
    rsx! {
        FittingButton {
            icon,
            word,
            words: vec![t.activity_pause(), t.activity_resume()],
            name,
            is_circle,
            wide,
            busy,
            held,
            onclick,
        }
    }
}

fn import_details(t: soulbeet_i18n::Translator, card: &ImportCard) -> RowDetails {
    let details = &card.details;
    let number = |value| soulbeet_i18n::format::format_number(t.0, value);
    RowDetails {
        title: card.from.clone(),
        results: details.error.iter().cloned().collect(),
        facts: vec![
            (
                t.activity_label_mode(),
                words::mode_label(t, details.mode).to_string(),
            ),
            (
                t.activity_label_started(),
                words::started_text(t, &details.started),
            ),
            (t.activity_label_units(), number(details.units)),
            (t.activity_label_files(), number(details.files)),
            (t.activity_label_from(), details.from.clone()),
            (t.activity_label_to(), details.to.clone()),
            (t.activity_label_import_id(), card.id.clone()),
        ],
        ..RowDetails::default()
    }
}
