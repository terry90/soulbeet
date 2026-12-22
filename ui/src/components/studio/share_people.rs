//! Who can get the music: what the Share dialog shows below the song.

use std::collections::HashSet;

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    IconAlertTriangle, IconCheck, IconCloudOff, IconShare2, ListHint, ListMessage, ListRoom,
    FOCUS_RING,
};

/// The height below the song from the moment the dialog opens to its result, so that the dialog
/// never grows. Lower on a short screen, but always as high as the longest message: only people and
/// the result scroll inside, for a message the whole dialog does.
const SHARE_AREA: &str = "relative grid grid-cols-1 min-h-[min(85dvh-320px,256px)]";
const SPACE: &str = "px-[8px] pt-[16px]";

const HEADING: &str = "share-people";

#[derive(Debug, Clone, PartialEq)]
pub struct SharePerson {
    pub id: String,
    pub name: String,
    /// They have all of it, so there is nothing to share with them.
    pub has_all: bool,
    /// How many of how many songs they have, when it is a part of them.
    pub partial: Option<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SharePeopleState {
    Loading,
    Failed {
        reason: String,
        trying_again: bool,
    },
    /// It can be shared with nobody.
    Nobody {
        title: String,
        line: String,
    },
    OfflineOnly,
    Known(Vec<SharePerson>),
}

/// What came of sharing, in songs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareOutcome {
    pub shared: u64,
    pub already: u64,
    pub failed: u64,
}

impl ShareOutcome {
    fn sentence(self, t: Translator) -> String {
        let Self {
            shared,
            already,
            failed,
        } = self;
        match (shared, already, failed) {
            (0, 0, 0) => t.share_toast_no_changes().to_string(),
            (0, _, 0) => t.share_toast_already(already),
            (0, _, _) => t.share_toast_failed(failed),
            (_, 0, 0) => t.share_toast_shared(shared),
            (_, _, 0) => t.share_toast_shared_and_already(shared, already),
            _ => t.share_toast_shared_and_failed(shared, failed),
        }
    }
}

/// Everything below the song. Keep it from the moment the dialog opens to its result: nothing moves
/// then, and a screen reader hears the result.
#[component]
pub fn SharePeople(
    people: SharePeopleState,
    is_album: bool,
    chosen: Signal<HashSet<String>>,
    /// The choice is on its way and cannot be changed.
    sharing: bool,
    /// Why sharing failed.
    error: Option<String>,
    /// What will be left out.
    #[props(default)]
    skipped: Option<String>,
    on_retry: EventHandler<()>,
    /// Ends Offline Only.
    #[props(default)]
    on_go_online: Option<EventHandler<()>>,
    /// The longest messages why it can be shared with nobody. There is always room for them.
    #[props(default)]
    room_for_hints: Vec<ListHint>,
    /// What came of it. It takes the place of the people, with `children` for who got what.
    #[props(default)]
    outcome: Option<ShareOutcome>,
    children: Element,
) -> Element {
    let t = use_i18n();
    let failure = t.share_recipients_failed().to_string();
    let mut room_for_hints = room_for_hints;
    if on_go_online.is_some() {
        room_for_hints.push(ListHint {
            title: t.modal_offline_only().to_string(),
            line: t.share_desktop_offline_hint().to_string(),
            has_button: true,
        });
    }
    let content = match (outcome, people) {
        (Some(outcome), _) => rsx! {
            ListRoom { room_for: failure, room_for_hints, space: SPACE }
            div { class: "absolute inset-0 space-y-3 overflow-y-auto studio-scrollbar pr-1",
                Outcome { outcome }
                {children}
            }
        },
        (None, SharePeopleState::Known(people)) => rsx! {
            ListRoom { room_for: failure, room_for_hints, space: SPACE }
            div { class: "absolute inset-0 flex flex-col gap-[8px]",
                if let Some(error) = error {
                    div {
                        role: "alert",
                        class: "max-h-[80px] shrink-0 overflow-y-auto rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-[14px] py-[10px] text-[12px] text-beet-crimson-text break-words",
                        "{error}"
                    }
                }
                People { people, is_album, chosen, sharing, skipped }
            }
        },
        (None, nobody) => {
            let failed = matches!(nobody, SharePeopleState::Failed { .. });
            let offline = nobody == SharePeopleState::OfflineOnly;
            let (title, line, busy) = match nobody {
                SharePeopleState::Failed {
                    reason,
                    trying_again,
                } => (failure.clone(), Some(reason), trying_again),
                SharePeopleState::Nobody { title, line } => (title, Some(line), false),
                SharePeopleState::OfflineOnly => (
                    t.modal_offline_only().to_string(),
                    Some(t.share_desktop_offline_hint().to_string()),
                    false,
                ),
                _ => (t.share_loading_recipients().to_string(), None, true),
            };
            let icon = if failed {
                rsx! { IconAlertTriangle { size: 28 } }
            } else if offline {
                rsx! { IconCloudOff { size: 28 } }
            } else {
                rsx! { IconShare2 { size: 28 } }
            };
            let action = if failed {
                Some(t.modal_retry().to_string())
            } else {
                on_go_online
                    .filter(|_| offline)
                    .map(|_| t.player_go_online().to_string())
            };
            rsx! {
                ListMessage {
                    icon,
                    title,
                    line,
                    action,
                    on_action: move |_| {
                        if failed {
                            on_retry.call(());
                        } else if let Some(on_go_online) = on_go_online {
                            on_go_online.call(());
                        }
                    },
                    busy,
                    failed,
                    room_for: failure,
                    room_for_hints,
                    space: SPACE,
                    then_focus: HEADING,
                }
            }
        }
    };
    rsx! {
        div { class: SHARE_AREA,
            // Empty until there is a result: what comes together with its region is often not read.
            p { class: "sr-only", role: "status", aria_live: "polite",
                if let Some(outcome) = outcome {
                    "{outcome.sentence(t)}"
                }
            }
            {content}
        }
    }
}

#[component]
fn Outcome(outcome: ShareOutcome) -> Element {
    let t = use_i18n();
    let ShareOutcome {
        shared,
        already,
        failed,
    } = outcome;
    rsx! {
        div { class: "flex flex-wrap items-center gap-2",
            if shared > 0 {
                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[11px] font-medium tabular-nums-mono",
                    IconCheck { size: 12 }
                    "{t.share_shared_pill(shared)}"
                }
            }
            if already > 0 {
                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary text-[11px] font-medium tabular-nums-mono",
                    "{t.share_batch_already(already)}"
                }
            }
            if failed > 0 {
                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text text-[11px] font-medium tabular-nums-mono",
                    "{t.share_batch_failed(failed)}"
                }
            }
        }
    }
}

#[component]
fn People(
    people: Vec<SharePerson>,
    is_album: bool,
    chosen: Signal<HashSet<String>>,
    sharing: bool,
    skipped: Option<String>,
) -> Element {
    let t = use_i18n();
    let mut chosen = chosen;
    let open: HashSet<String> = (people.iter().filter(|person| !person.has_all))
        .map(|person| person.id.clone())
        .collect();
    let all_chosen = open.is_subset(&chosen.read());
    let nobody_left = open.is_empty();
    rsx! {
        div { class: "flex h-[36px] shrink-0 items-center justify-between text-[12px]",
            span {
                id: HEADING,
                tabindex: "-1",
                class: "font-medium text-beet-text-secondary outline-none",
                "{t.share_share_with_label()}"
            }
            if open.len() > 1 {
                button {
                    r#type: "button",
                    disabled: sharing,
                    class: "inline-flex items-center h-[36px] px-[10px] rounded-[8px] font-medium text-beet-accent-text hover:bg-beet-accent-surface transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed {FOCUS_RING}",
                    onclick: move |_| {
                        chosen.set(if all_chosen { HashSet::new() } else { open.clone() });
                    },
                    if all_chosen { "{t.modal_clear_all()}" } else { "{t.modal_select_all()}" }
                }
            }
        }
        div { class: "min-h-0 space-y-[6px] overflow-y-auto studio-scrollbar pr-[4px]",
            if let Some(skipped) = skipped {
                div { class: "rounded-[8px] bg-beet-gold-surface border border-beet-gold/40 px-[12px] py-[8px] text-[12px] text-beet-gold leading-relaxed",
                    "{skipped}"
                }
            }
            for person in people {
                Person { key: "{person.id}", person, chosen, sharing }
            }
        }
        if nobody_left {
            p { class: "shrink-0 text-[12px] text-beet-text-tertiary",
                if is_album { "{t.share_everyone_has_album()}" } else { "{t.share_everyone_has_track()}" }
            }
        }
    }
}

const ROW: &str = "flex min-h-[44px] items-center justify-between gap-[12px] px-[12px] py-[6px] rounded-[8px] border";
const PILL: &str = "inline-flex shrink-0 items-center px-[8px] py-[2px] rounded-full border text-[11px] font-medium";

#[component]
fn Person(person: SharePerson, chosen: Signal<HashSet<String>>, sharing: bool) -> Element {
    let t = use_i18n();
    let mut chosen = chosen;
    let SharePerson {
        id,
        name,
        has_all,
        partial,
    } = person;
    if has_all {
        return rsx! {
            div { class: "{ROW} bg-beet-surface/60 border-beet-border-subtle text-beet-text-tertiary opacity-75 cursor-default",
                div { class: "flex min-w-0 items-center gap-[10px]",
                    IconCheck { size: 14, class: "text-beet-leaf-text shrink-0" }
                    span { class: "truncate text-[13px] font-medium", "{name}" }
                }
                span { class: "{PILL} bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
                    "{t.share_already_in_library()}"
                }
            }
        };
    }
    let is_chosen = chosen.read().contains(&id);
    rsx! {
        label {
            class: "{ROW} transition-colors cursor-pointer",
            class: if is_chosen {
                "bg-beet-leaf-surface/50 border-beet-leaf-solid/40 text-beet-text-primary"
            } else {
                "bg-beet-surface hover:bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary"
            },
            div { class: "flex min-w-0 items-center gap-[10px]",
                input {
                    r#type: "checkbox",
                    class: "rounded accent-beet-leaf-solid cursor-pointer shrink-0",
                    checked: is_chosen,
                    disabled: sharing,
                    onchange: move |_| {
                        let mut chosen = chosen.write();
                        if !chosen.remove(&id) {
                            chosen.insert(id.clone());
                        }
                    },
                }
                span { class: "truncate text-[13px] font-medium", "{name}" }
            }
            div { class: "flex shrink-0 items-center gap-[8px]",
                if let Some((owned, total)) = partial {
                    span { class: "{PILL} bg-beet-gold-surface border-beet-gold/30 text-beet-gold tabular-nums-mono",
                        "{t.share_has_of_total(owned, total)}"
                    }
                }
                IconCheck { size: 14, class: if is_chosen { "text-beet-leaf-text" } else { "invisible" } }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{change, click, listeners, opening_tag, seen, settle};
    use std::{cell::RefCell, rc::Rc};

    fn person(number: usize) -> SharePerson {
        SharePerson {
            id: format!("p{number}"),
            name: format!("Listener {number}"),
            has_all: false,
            partial: None,
        }
    }

    fn everybody_has_it() -> SharePeopleState {
        SharePeopleState::Known(vec![SharePerson {
            has_all: true,
            ..person(0)
        }])
    }

    #[derive(Clone)]
    struct Shown {
        people: SharePeopleState,
        error: Option<String>,
        asked: Rc<RefCell<Vec<&'static str>>>,
        chosen: Rc<RefCell<Option<Signal<HashSet<String>>>>>,
        outcome: Rc<RefCell<Option<Signal<Option<ShareOutcome>>>>>,
    }

    fn dialog(people: SharePeopleState, error: Option<&str>) -> (VirtualDom, Shown) {
        let shown = Shown {
            people,
            error: error.map(str::to_string),
            asked: Rc::default(),
            chosen: Rc::default(),
            outcome: Rc::default(),
        };
        let dom = VirtualDom::new_with_props(
            |shown: Shown| {
                let chosen = use_signal(HashSet::new);
                let outcome = use_signal(|| None);
                *shown.chosen.borrow_mut() = Some(chosen);
                *shown.outcome.borrow_mut() = Some(outcome);
                let (again, online) = (shown.asked.clone(), shown.asked);
                rsx! {
                    SharePeople {
                        people: shown.people,
                        is_album: false,
                        chosen,
                        sharing: false,
                        error: shown.error,
                        on_retry: move |_| again.borrow_mut().push("again"),
                        on_go_online: move |_| online.borrow_mut().push("online"),
                        room_for_hints: vec![ListHint {
                            title: "Nobody yet".to_string(),
                            line: "Because".to_string(),
                            has_button: false,
                        }],
                        outcome: outcome(),
                        if outcome().is_some() {
                            p { "Listener 0 got it" }
                        }
                    }
                }
            },
            shown.clone(),
        );
        (dom, shown)
    }

    fn html(people: SharePeopleState, error: Option<&str>) -> String {
        let (mut dom, _) = dialog(people, error);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn failed(trying_again: bool) -> SharePeopleState {
        SharePeopleState::Failed {
            reason: "Timed out".into(),
            trying_again,
        }
    }

    /// The unseen messages that make the place as high as it is.
    fn room(html: &str) -> Vec<&str> {
        html.split("<div class=\"invisible ")
            .skip(1)
            .map(|rest| rest.split("</div>").next().unwrap())
            .collect()
    }

    const SCROLLS: &str = "overflow-y-auto";

    #[test]
    fn the_place_is_as_high_in_every_state() {
        let nobody = SharePeopleState::Nobody {
            title: "Nobody yet".into(),
            line: "Because".into(),
        };
        let loading = html(SharePeopleState::Loading, None);
        let longest = room(&loading);
        assert_eq!(longest.len(), 3, "failure, nobody, offline: {loading}");
        for (words, button) in [
            ("Could not load recipients", true),
            ("Because", false),
            ("Disable Offline Only mode", true),
        ] {
            let hint = longest.iter().find(|hint| hint.contains(words)).unwrap();
            assert_eq!(hint.contains("<span"), button, "{hint}");
        }
        for (people, says) in [
            (SharePeopleState::Loading, "Loading recipients..."),
            (failed(false), "Timed out"),
            (failed(true), "Timed out"),
            (nobody, "Nobody yet"),
            (SharePeopleState::OfflineOnly, "Offline Only"),
            (SharePeopleState::Known(vec![person(0)]), "Listener 0"),
            (
                SharePeopleState::Known((0..12).map(person).collect()),
                "Listener 11",
            ),
            (everybody_has_it(), "Everyone already has this track"),
        ] {
            let html = html(people.clone(), None);
            assert!(seen(&html).contains(says), "{says} in {html}");
            assert!(html.starts_with(&format!("<div class=\"{SHARE_AREA}\"")));
            assert_eq!(room(&html), longest, "{says}");
            // Only people scroll in it, and they do not change its height. A message is whole.
            let list = matches!(people, SharePeopleState::Known(_));
            assert_eq!(html.contains(SCROLLS), list, "{html}");
            assert_eq!(html.contains("class=\"absolute inset-0"), list, "{html}");
        }
        let people = SharePeopleState::Known(vec![person(0)]);
        let html = html(people, Some("Disk full"));
        assert_eq!(room(&html), longest);
        assert!(html.contains("role=\"alert\" class") && html.contains("Disk full"));
    }

    #[test]
    fn the_result_is_read_once_in_the_same_place() {
        let (mut dom, shown) = dialog(SharePeopleState::Known(vec![person(0)]), None);
        dom.rebuild_in_place();
        let before = dioxus_ssr::render(&dom);
        let region = "<p class=\"sr-only\" role=\"status\" aria-live=\"polite\">";
        let said = |html: &str| {
            let rest = html.split_once(region).expect("a region").1;
            seen(rest.split_once("</p>").unwrap().0)
        };
        assert_eq!(said(&before), "");

        let mut outcome = shown.outcome.borrow().unwrap();
        let sent = ShareOutcome {
            shared: 3,
            already: 0,
            failed: 0,
        };
        dom.in_scope(ScopeId::APP, || outcome.set(Some(sent)));
        settle(&mut dom);
        let after = dioxus_ssr::render(&dom);
        assert_eq!(said(&after), "Shared 3 tracks.");
        assert_eq!(seen(&after).matches("Shared 3 tracks.").count(), 1);
        assert_eq!(after.matches("aria-live").count(), 1, "{after}");
        assert_eq!(room(&after), room(&before));
        assert!(after.contains("3 shared") && after.contains("Listener 0 got it"));
        assert!(!after.contains("Share with"), "{after}");
    }

    #[test]
    fn the_sentence_names_what_matters() {
        let t = Translator(soulbeet_i18n::Locale::En);
        for ((shared, already, failed), sentence) in [
            ((3, 0, 0), "Shared 3 tracks."),
            ((1, 2, 0), "Shared 1 track (2 already in library)."),
            ((2, 1, 1), "Shared 2 tracks, 1 failed."),
            ((0, 1, 0), "Track is already in recipient's library."),
            ((0, 1, 2), "Share failed for 2 tracks."),
            ((0, 0, 0), "Share completed with no changes."),
        ] {
            let outcome = ShareOutcome {
                shared,
                already,
                failed,
            };
            assert_eq!(outcome.sentence(t), sentence);
        }
    }

    #[test]
    fn the_button_asks_for_what_helps() {
        for (people, words, answer) in [
            (failed(false), "Retry</button>", vec!["again"]),
            (failed(true), "Retry</button>", vec![]),
            (
                SharePeopleState::OfflineOnly,
                "Go online</button>",
                vec!["online"],
            ),
        ] {
            let (mut dom, shown) = dialog(people, None);
            let button = listeners(&mut dom, "click")[0];
            assert!(dioxus_ssr::render(&dom).contains(words), "{words}");
            click(&mut dom, button);
            assert_eq!(shown.asked.take(), answer);
        }
        assert!(!html(SharePeopleState::Loading, None).contains("<button"));
    }

    #[test]
    fn people_are_chosen_one_by_one_or_all_at_once() {
        let mut people: Vec<_> = (0..3).map(person).collect();
        people[0].has_all = true;
        people[1].partial = Some((2, 9));
        let (mut dom, shown) = dialog(SharePeopleState::Known(people), None);
        let boxes = listeners(&mut dom, "change");
        assert_eq!(boxes.len(), 2, "nobody is offered what they have");
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.contains("Already in library") && html.contains("Select All"),
            "{html}"
        );
        assert!(opening_tag(&html, "id=\"share-people\"").contains("tabindex=\"-1\""));

        let chosen = shown.chosen.borrow().unwrap();
        let now = |dom: &mut VirtualDom| {
            settle(dom);
            let mut ids: Vec<_> =
                dom.in_scope(ScopeId::APP, || chosen.peek().iter().cloned().collect());
            ids.sort();
            ids
        };
        change(&mut dom, boxes[0]);
        assert_eq!(now(&mut dom), ["p1"]);
        change(&mut dom, boxes[0]);
        assert!(now(&mut dom).is_empty());
        let (mut dom, shown) = dialog(SharePeopleState::Known((0..3).map(person).collect()), None);
        let all = listeners(&mut dom, "click")[0];
        click(&mut dom, all);
        let chosen = shown.chosen.borrow().unwrap();
        assert_eq!(dom.in_scope(ScopeId::APP, || chosen.peek().len()), 3);
        assert!(dioxus_ssr::render(&dom).contains("Clear All"));
        click(&mut dom, all);
        assert!(dom.in_scope(ScopeId::APP, || chosen.peek().is_empty()));
    }
}
