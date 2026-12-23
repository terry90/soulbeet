use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchChoices, MatchKind};
use shared::matching::{ImportWay, MatchDraft};
use soulbeet_i18n::use_i18n;

use crate::{
    button_classes, show_whole, use_open_handler, use_press_place, ButtonShape, ButtonSize, ButtonVariant,
    ChangingWords, Disclosure, DisclosureLook, PressPlace, RowAction,
};

mod choices;
mod ways;
use choices::Choices;
pub(super) use choices::FactLine;
use ways::{missing_tags_text, FoldRow, OtherWays, WayForm};

/// Resolves to the matches of the row's item, or to why they did not load.
pub type ChoicesLoader =
    Callback<String, Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>>;

/// What the listener chose and typed, by kept import. The drawer and Activity show the same one,
/// and a row that is built anew finds it again.
static DRAFTS: GlobalSignal<HashMap<String, MatchDraft>> = Signal::global(HashMap::new);

/// Changes what is chosen for the kept import `item`, which a picker of it shows at once. Whoever
/// shows a picker fills its draft first.
pub fn edit_draft<T>(item: &str, edit: impl FnOnce(&mut MatchDraft) -> T) -> T {
    edit(DRAFTS.write().entry(item.to_string()).or_default())
}

/// The draft of `item`, without following its changes.
pub(super) fn peek_draft<T>(item: &str, look: impl FnOnce(&MatchDraft) -> T) -> Option<T> {
    DRAFTS.peek().get(item).map(look)
}

/// What decides about the height of an open picker.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shape {
    lead: ImportWay,
    shown: usize,
    open: Option<Option<ImportWay>>,
}

/// The picker of each kept import whose matches were found once, followed as they come and go.
pub(super) fn picker_shapes() -> HashMap<String, Shape> {
    let drafts = DRAFTS.read();
    let found = drafts.iter().filter(|(_, draft)| draft.found.is_some());
    found
        .map(|(item, draft)| {
            let shape = Shape {
                lead: draft.lead(),
                shown: draft.shown().len(),
                open: draft.ways_open.then_some(draft.open_way),
            };
            (item.clone(), shape)
        })
        .collect()
}

/// The import whose matches are in front of the listener, for a choice they make there.
pub(super) fn job_of(item: &str, choice: &ImportChoice) -> Option<String> {
    ImportWay::of(choice)?;
    peek_draft(item, |draft| draft.found.as_ref()?.job.clone())?
}

/// Forgets what was chosen for the imports that are over.
pub(super) fn forget_drafts(is_over: impl Fn(&str, &MatchDraft) -> bool) {
    if (DRAFTS.peek().iter()).any(|(item, draft)| is_over(item, draft)) {
        DRAFTS.write().retain(|item, draft| !is_over(item, draft));
    }
}

/// What keeps a picker from sending an import.
#[derive(Clone, Copy, Default, PartialEq)]
struct Locks {
    /// One is on its way, so nothing can be changed either.
    busy: bool,
    /// The connection is gone. What only chooses or types something still works.
    held_back: bool,
}

/// What stands above a button that imports, in words. Once it says something else, the button
/// stands somewhere else.
type Above = Vec<String>;

/// The place of a button that imports. A press right after it came there was meant for what stood
/// there before.
fn use_import_place(above: Above) -> PressPlace {
    let mut place = use_press_place();
    let mut stood = use_hook(|| CopyValue::new(None));
    if stood.peek().as_ref() != Some(&above) {
        stood.set(Some(above));
        place.press();
    }
    place
}

/// Why something was refused.
#[derive(Debug, Clone, PartialEq)]
pub struct Reason {
    pub text: String,
    /// Not where another list on the page has it read out.
    pub is_read_out: bool,
}

impl From<String> for Reason {
    fn from(text: String) -> Self {
        Self {
            text,
            is_read_out: true,
        }
    }
}

/// Why the matches in sight are not the newest, and what loads them again.
#[derive(Clone, PartialEq)]
pub struct Reload {
    pub reason: Reason,
    pub loading: bool,
    pub on_again: Callback<()>,
}

#[derive(Props, Clone, PartialEq)]
pub struct MatchPickerProps {
    pub item: String,
    /// An action of the row is running.
    pub busy: bool,
    pub on_load: ChoicesLoader,
    pub on_choose: Callback<ImportChoice>,
    /// Why the last load or pick failed. The picker sets it for loads.
    pub notice: Signal<Option<String>>,
    /// Optional human-readable batch label (album name) used to pre-fill album tags.
    #[props(default)]
    pub batch_label: Option<String>,
    pub more: Option<Element>,
    pub details: Option<Element>,
}

/// The match picker behind its own toggle.
#[component]
pub fn MatchPicker(props: MatchPickerProps) -> Element {
    let t = use_i18n();
    let on_load = props.on_load;
    let mut notice = props.notice;
    let item = props.item.clone();
    let batch_label = props.batch_label;
    let load = use_open_handler(move || {
        let item = item.clone();
        let batch_label = batch_label.clone();
        async move {
            match on_load.call(item.clone()).await {
                Ok(choices) => {
                    let is_gone = edit_draft(&item, |draft| {
                        draft.fill(choices, &item, batch_label.as_deref())
                    });
                    notice.set(is_gone.then(|| t.downloads_refused_match().to_string()));
                    true
                }
                // A failed reopen still shows the list it loaded before.
                Err(message) => {
                    notice.set(Some(message));
                    peek_draft(&item, |draft| draft.found.is_some()) == Some(true)
                }
            }
        }
    });

    let busy = props.busy;
    let on_choose = props.on_choose;
    let found = (DRAFTS.read().get(&props.item))
        .and_then(|draft| Some(draft.found.as_ref()?.candidates.len()));
    let label = match found {
        Some(count) => t.downloads_picker_matches_n(count),
        None => t.downloads_picker_matches().to_string(),
    };
    let item = props.item;

    rsx! {
        Disclosure {
            label, on_open: load, look: DisclosureLook::Prominent, busy,
            more: props.more.map(|extra| rsx! {
                div { class: "mt-2 border-t border-beet-border-subtle pt-2",
                    div { class: "flex flex-wrap gap-2 items-center",
                        RowAction { busy, onclick: move |_| on_choose.call(ImportChoice::Auto), "{t.downloads_match_again()}" }
                        RowAction { busy, onclick: move |_| on_choose.call(ImportChoice::AsIs), "{t.downloads_current_tags()}" }
                        {extra}
                    }
                    {props.details}
                }
            }),
            PickerBody { item, busy, wide: false, on_import: on_choose, on_change: move |()| notice.set(None) }
        }
        PickerNotice { reason: notice().map(Reason::from) }
    }
}

/// Whether the row itself asked, and not the same download on another list or an earlier visit.
#[derive(Clone, Copy)]
pub(super) struct AskedHere(pub CopyValue<bool>);

/// Why the last load or import failed. It is there before it has text, so it is read out. One that
/// was asked for in its row comes into view.
#[component]
pub(super) fn PickerNotice(
    reason: Option<Reason>,
    /// Nothing went wrong.
    #[props(default)]
    quiet: bool,
) -> Element {
    let asked_here = try_use_context::<AskedHere>();
    let id = use_hook(|| format!("transfer-notice-{}", dioxus::core::current_scope_id().0));
    let is_read_out = reason.as_ref().is_none_or(|reason| reason.is_read_out);
    let tone = match quiet {
        true => "text-beet-text-secondary",
        false => "text-beet-crimson-text",
    };
    rsx! {
        p {
            class: if reason.is_some() { "w-full mt-[10px] text-[13px] leading-[19.5px] {tone} break-words" } else { "sr-only" },
            role: is_read_out.then_some("status"),
            aria_live: if is_read_out { "polite" } else { "off" },
            if let Some(reason) = &reason {
                span {
                    id: "{id}",
                    class: "block scroll-mb-[14px]",
                    onmounted: move |_| {
                        if asked_here.is_none_or(|asked| *asked.0.peek()) {
                            show_whole(&id);
                        }
                    },
                    "{reason.text}"
                }
            }
        }
    }
}

/// The matches of one kept import, the button that imports the one picked, and the other ways.
/// Nothing shows before `edit_draft` filled the draft of `item`. It ends with the card it is in.
#[component]
pub fn PickerBody(
    item: String,
    /// An import of it is on its way, so nothing can be changed or sent.
    busy: bool,
    /// The connection is gone, so what sends something waits.
    #[props(default)]
    held_back: bool,
    /// Whether the list is wide enough for facts side by side.
    wide: bool,
    /// What the row says right above it, and can stop saying.
    #[props(default)]
    above: Option<String>,
    /// The matches could not be loaded again.
    #[props(default)]
    reload: Option<Reload>,
    /// Why the last import that was asked for in here was refused.
    #[props(default)]
    refusal: Option<Reason>,
    /// Its listener just opened it, so the first thing to choose takes the keyboard focus.
    #[props(default)]
    autofocus: bool,
    /// Whether something in it has the keyboard focus, for the row.
    #[props(default)]
    has_focus: Option<CopyValue<bool>>,
    on_import: Callback<ImportChoice>,
    /// Something else than what was refused is chosen or typed.
    on_change: Callback<()>,
) -> Element {
    let t = use_i18n();
    let locks = Locks { busy, held_back };
    let draft = DRAFTS.read().get(&item).cloned().unwrap_or_default();
    let mut focused = use_signal(|| autofocus.then_some(picked_place(&draft)));
    let send = {
        let item = item.clone();
        use_callback(move |way: ImportWay| {
            let choice = (DRAFTS.peek().get(&item)).and_then(|draft| draft.choice(way));
            if let Some(choice) = choice.filter(|_| locks == Locks::default()) {
                on_import.call(choice);
            }
        })
    };
    // Once a long list shows whole, one of its matches lies where the line to press was.
    let mut place = use_press_place();
    let mut has_grown = use_hook(|| CopyValue::new(false));
    let is_too_soon = use_callback(move |()| {
        let is_too_soon = *has_grown.peek() && !place.press();
        has_grown.set(is_too_soon);
        is_too_soon
    });
    // What loads the matches again goes once it worked, and one of them takes its focus.
    let mut again_has_focus = use_hook(|| CopyValue::new(false));
    let was_repeated = reload.is_none() && *again_has_focus.peek();
    if was_repeated {
        again_has_focus.set(false);
        focused.set(Some(picked_place(&draft)));
    }
    let Some(found) = draft.found.clone() else {
        return rsx! {};
    };

    let lead = draft.lead();
    let lost_refusal = refusal.clone().filter(|_| draft.has_lost_way());
    let working = busy.then(|| draft.working_way());
    let lead_refusal = refusal.clone().filter(|_| draft.asked == Some(lead));
    // A reason brings air of its own.
    let fold_class = match lead_refusal {
        Some(_) => "-mt-[5px]",
        None => "",
    };
    let line = match lead {
        ImportWay::Tags => missing_tags_text(t, found.kind),
        ImportWay::Match if found.kind == MatchKind::Album => t.downloads_picker_check_album(),
        ImportWay::Match => t.downloads_picker_check_song(),
        _ => t.downloads_picker_no_matches(),
    };
    let all = found.candidates.len();
    let shown = draft.shown().len();
    let mut above: Above = above.into_iter().collect();
    above.push(match &reload {
        Some(reload) => reload.reason.text.clone(),
        None => line.to_string(),
    });
    above.extend(lost_refusal.iter().map(|reason| reason.text.clone()));
    above.extend(draft.shown().iter().map(|candidate| candidate.id.clone()));
    let mut below_lead = above.clone();
    below_lead.extend(lead_refusal.iter().map(|reason| reason.text.clone()));
    let edit = |change: fn(&mut MatchDraft)| {
        let item = item.clone();
        move |()| edit_draft(&item, change)
    };

    rsx! {
        div {
            class: "flex flex-col min-w-0 -mb-[14px]",
            aria_busy: busy,
            onfocusin: move |_| {
                if let Some(mut has_focus) = has_focus {
                    has_focus.set(true);
                }
            },
            onfocusout: move |_| {
                if let Some(mut has_focus) = has_focus {
                    has_focus.set(false);
                }
            },
            PickerLine { text: line, reload, wide, held_back, has_focus: again_has_focus }
            // An answer about a way that is not here any more has no button to stand at.
            div {
                class: if lost_refusal.is_some() { "-mt-[9px] pb-[9px]" },
                PickerNotice { reason: lost_refusal.clone() }
            }
            if lead == ImportWay::Match {
                Choices {
                    kind: found.kind,
                    candidates: draft.shown().to_vec(),
                    names_source: draft.mixes_sources(),
                    picked: draft.picked.clone(),
                    locked: busy,
                    wide,
                    focused,
                    is_too_soon,
                    on_pick: {
                        let item = item.clone();
                        move |key| {
                            edit_draft(&item, |draft| draft.picked = Some(key));
                            on_change.call(());
                        }
                    },
                }
                if shown < all {
                    FoldRow {
                        label: t.downloads_picker_show_all(all),
                        open: None,
                        locked: busy,
                        onclick: {
                            let show_all = edit(|draft| draft.shows_all = true);
                            move |()| {
                                // The line goes, and the first match after it takes its focus.
                                focused.set(Some(shown));
                                has_grown.set(true);
                                place.press();
                                show_all(());
                            }
                        },
                    }
                }
                ImportButton {
                    word: match found.kind {
                        MatchKind::Album => t.downloads_picker_import_edition(),
                        MatchKind::Track => t.downloads_picker_import_song(),
                    },
                    leads: true,
                    ready: draft.choice(lead).is_some(),
                    locks,
                    working: working == Some(lead),
                    wide,
                    above,
                    class: match (shown < all, wide) {
                        (true, _) => "",
                        (false, false) => "mt-[14px]",
                        (false, true) => "mt-[16px]",
                    },
                    onclick: move |()| send.call(lead),
                }
                PickerNotice { reason: lead_refusal }
            } else {
                WayForm {
                    item: item.clone(),
                    way: lead,
                    draft: draft.clone(),
                    leads: true,
                    locks,
                    working: working == Some(lead),
                    wide,
                    above,
                    focused,
                    refusal: lead_refusal,
                    on_import: send,
                    on_change,
                }
            }
            FoldRow {
                label: t.downloads_picker_other_ways(),
                open: Some(draft.ways_open),
                locked: busy,
                class: fold_class,
                onclick: edit(MatchDraft::toggle_ways),
            }
            if draft.ways_open {
                OtherWays { item: item.clone(), draft, locks, working, wide, above: below_lead, refusal, on_import: send, on_change }
            }
        }
    }
}

/// Where the match that is chosen stands, else the first one.
fn picked_place(draft: &MatchDraft) -> usize {
    (draft.shown().iter())
        .position(|candidate| Some(candidate.key()) == draft.picked)
        .unwrap_or(0)
}

/// What to do, or why the matches below it are old.
#[component]
fn PickerLine(
    text: &'static str,
    reload: Option<Reload>,
    wide: bool,
    held_back: bool,
    /// Whether what loads the matches again has the keyboard focus.
    has_focus: CopyValue<bool>,
) -> Element {
    let t = use_i18n();
    let is_stale = reload.is_some();
    let is_read_out = (reload.as_ref()).is_none_or(|reload| reload.reason.is_read_out);
    let mut has_focus = has_focus;
    rsx! {
        div {
            class: "flex items-center gap-[12px] text-[13px] leading-[19px]",
            // As high as its button needs, so nothing moves in a wide list when it comes.
            class: if wide || is_stale { "min-h-[44px]" },
            p {
                role: is_read_out.then_some("status"),
                class: "min-w-0 flex-1 py-[9px] [overflow-wrap:anywhere]",
                class: if is_stale { "text-beet-crimson-text" } else { "text-beet-text-secondary" },
                if let Some(reload) = &reload { "{reload.reason.text}" } else { "{text}" }
            }
            if let Some(Reload { loading, on_again, .. }) = reload {
                button {
                    r#type: "button",
                    class: "self-stretch shrink-0 max-w-[45%] -ml-[12px] pl-[12px] text-right font-medium text-beet-text-primary cursor-pointer aria-disabled:cursor-wait",
                    class: if held_back { "aria-disabled:opacity-50" },
                    aria_busy: loading,
                    aria_disabled: loading || held_back,
                    onfocusin: move |_| has_focus.set(true),
                    onfocusout: move |_| has_focus.set(false),
                    onclick: move |_| {
                        if !loading && !held_back {
                            on_again.call(());
                        }
                    },
                    "{t.downloads_try_again()}"
                }
            }
        }
    }
}

/// Imports what one way holds. It says so itself while it does, and never changes its size.
#[component]
fn ImportButton(
    word: &'static str,
    /// The one that stands out.
    leads: bool,
    /// Whether everything it needs is chosen or typed.
    ready: bool,
    locks: Locks,
    working: bool,
    wide: bool,
    above: Above,
    class: &'static str,
    onclick: EventHandler,
) -> Element {
    let t = use_i18n();
    let mut place = use_import_place(above);
    let variant = match (ready || working, leads) {
        (false, _) => ButtonVariant::NotYet,
        (true, true) => ButtonVariant::Gold,
        (true, false) => ButtonVariant::Secondary,
    };
    let importing = t.downloads_importing();
    let is_off = locks != Locks::default() || !ready;
    rsx! {
        button {
            r#type: "button",
            class: format!(
                "{} font-semibold {} {} {} {class}",
                button_classes(variant, ButtonSize::Lg, ButtonShape::Pill),
                if wide { "self-start min-w-[192px]" } else { "w-full" },
                if locks.busy { "aria-disabled:cursor-wait" } else { "aria-disabled:cursor-default" },
                // What is not ready yet looks like it already.
                if locks.held_back && ready && !working { "aria-disabled:opacity-50" } else { "" },
            ),
            aria_busy: working,
            // It can be reached before it can be used, and keeps the focus while it works.
            aria_disabled: is_off,
            onclick: move |_| {
                if place.press() && !is_off {
                    onclick.call(());
                }
            },
            ChangingWords { words: vec![word.to_string()], working: importing, showing: if working { importing } else { word } }
        }
    }
}

#[cfg(test)]
mod tests;
