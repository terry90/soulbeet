//! The downloads of the Soulbeet server on the Activity page.

use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchCandidate, MatchChoices};
use shared::transfers::{history_items, TransferCard};
use ui::{
    transfer_row, use_i18n, use_player, DiscardAnswer, DiscardRequests, DiscardReview,
    DiscardTarget, IconCheck, ListHandlers, ListRow, MatchesShown, RowOptions, TransferAction,
    TransferList, Translator,
};

use crate::desktop_state::use_desktop_studio;

fn rows(t: Translator, cards: &[TransferCard]) -> Vec<ListRow> {
    let options = RowOptions {
        retry_and_details: false,
    };
    (cards.iter())
        .map(|card| transfer_row(t, card, options))
        .collect()
}

#[component]
pub(super) fn ServerTransfers() -> Element {
    let t = use_i18n();
    let studio = use_desktop_studio();
    let player = use_player();
    let cards = studio.transfers_snapshot.read().cards.clone();
    let mut reviewing = use_signal(|| None::<DiscardTarget>);

    let on_action = use_callback(move |(key, action): (String, TransferAction)| {
        let snapshot = studio.transfers_snapshot.peek();
        let Some(card) = snapshot.cards.iter().find(|card| card.key == key) else {
            return;
        };
        match action {
            TransferAction::RemoveFromList => studio.dismiss_transfers(card.removable()),
            TransferAction::Discard => reviewing.set(card.kept().map(|row| DiscardTarget {
                item: row.item.clone(),
                title: card.title.clone(),
            })),
            _ => {}
        }
    });
    let stop = use_callback(
        move |items: Vec<String>| -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
            Box::pin(studio.cancel_server_transfers(items))
        },
    );
    let load_choices = use_callback(
        move |item: String| -> Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>> {
            Box::pin(studio.fetch_transfer_match_choices(item))
        },
    );
    let import = use_callback(
        move |(item, choice): (String, ImportChoice)| -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
            Box::pin(studio.resolve_transfer_match(item, choice))
        },
    );
    let matches = use_callback(move |shown: MatchesShown| {
        rsx! {
            Matches { choices: shown.choices, busy: shown.busy, on_choose: shown.on_choose }
        }
    });
    let requests = DiscardRequests {
        preview: use_callback(move |item| -> DiscardAnswer {
            Box::pin(studio.preview_discard(item))
        }),
        discard: use_callback(move |(item, scope)| -> DiscardAnswer {
            Box::pin(studio.discard_downloads(item, scope))
        }),
    };

    let nothing = if !studio.has_soulbeet_server() {
        Some(t.settings_desktop_activity_connect_transfers_hint())
    } else if player.offline_only() {
        Some(t.settings_desktop_activity_offline_transfers_hint())
    } else {
        None
    };
    rsx! {
        section { aria_label: t.activity_tab_transfers(),
            if let Some(hint) = nothing {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                    "{hint}"
                }
            } else if cards.is_empty() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center text-[13px] text-beet-text-tertiary",
                    "{t.settings_desktop_activity_no_transfers()}"
                }
            } else {
                TransferList {
                    rows: rows(t, &cards),
                    handlers: ListHandlers {
                        on_action,
                        stop: Some(stop),
                        load_choices,
                        import,
                        matches: Some(matches),
                        sources: None,
                    },
                    on_clear: move |()| {
                        studio.clear_transfer_history(history_items(&studio.transfers_snapshot.peek().cards));
                    },
                }
            }
        }
        // Outside the list, which goes with its last row.
        if let Some(target) = reviewing() {
            DiscardReview { target, requests, on_close: move |_| reviewing.set(None) }
        }
    }
}

fn match_percent(per_mille: u16) -> String {
    format!("{}.{}%", per_mille / 10, per_mille % 10)
}

fn release_line(t: Translator, candidate: &MatchCandidate) -> String {
    let spoken = |text: &Option<String>| text.clone().filter(|text| !text.trim().is_empty());
    let parts = [
        spoken(&candidate.album),
        candidate.year.map(|year| year.to_string()),
        spoken(&candidate.country),
        (candidate.tracks).map(|fit| t.downloads_picker_matched_of(fit.total as u64, fit.matched)),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

/// The releases a kept download can be imported as.
#[component]
fn Matches(choices: MatchChoices, busy: bool, on_choose: Callback<ImportChoice>) -> Element {
    let t = use_i18n();
    let mut link = use_signal(String::new);
    rsx! {
        div { class: "mt-[14px] pt-[14px] border-t border-beet-border-subtle space-y-3",
            div {
                p { class: "text-[13px] font-semibold text-beet-text-primary",
                    "{t.settings_desktop_activity_match_picker_title()}"
                }
                p { class: "text-[11px] text-beet-text-secondary",
                    "{t.settings_desktop_activity_match_picker_desc()}"
                }
            }
            if choices.candidates.is_empty() {
                p { class: "text-[12px] text-beet-text-secondary",
                    "{t.settings_desktop_activity_no_candidates()}"
                }
            }
            div { class: "space-y-2",
                for candidate in choices.candidates.iter().take(6) {
                    div {
                        key: "{candidate.data_source}-{candidate.id}",
                        class: "p-2.5 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle flex items-center justify-between gap-3",
                        div { class: "min-w-0 flex-1 [overflow-wrap:anywhere]",
                            p { class: "text-[13px] font-medium text-beet-text-primary",
                                "{candidate.artist} - {candidate.title}"
                            }
                            p { class: "text-[11px] text-beet-text-secondary", {release_line(t, candidate)} }
                            if !candidate.differs.is_empty() {
                                p { class: "text-[11px] text-beet-text-tertiary",
                                    "{t.downloads_picker_differs(candidate.differs.join(\", \"))}"
                                }
                            }
                        }
                        span { class: "tabular-nums-mono text-[11px] font-semibold text-beet-leaf-text shrink-0",
                            {match_percent(candidate.per_mille)}
                        }
                        button {
                            r#type: "button",
                            disabled: busy,
                            class: "inline-flex items-center gap-1 h-7 px-3 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[11px] font-semibold whitespace-nowrap shrink-0 cursor-pointer disabled:opacity-50 disabled:cursor-wait",
                            onclick: {
                                let choice = ImportChoice::Candidate {
                                    data_source: candidate.data_source.clone(),
                                    id: candidate.id.clone(),
                                };
                                move |_| on_choose.call(choice.clone())
                            },
                            IconCheck { size: 12 }
                            span { "{t.settings_desktop_activity_use_match()}" }
                        }
                    }
                }
            }
            // MusicBrainz direct ID / URL input
            div { class: "flex items-center gap-2 pt-1",
                input {
                    r#type: "text",
                    value: "{link}",
                    placeholder: "{t.settings_desktop_activity_mb_placeholder()}",
                    class: "flex-1 min-w-0 h-8 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[12px] text-beet-text-primary placeholder:text-beet-text-tertiary outline-none focus:border-beet-leaf-solid",
                    oninput: move |evt| link.set(evt.value()),
                }
                button {
                    r#type: "button",
                    disabled: busy || link().trim().is_empty(),
                    class: "h-8 px-3 rounded-[8px] bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text text-[12px] font-semibold whitespace-nowrap shrink-0 cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed",
                    onclick: move |_| on_choose.call(ImportChoice::MusicBrainz(link.peek().trim().to_string())),
                    "{t.settings_desktop_activity_apply_link()}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::transfer_refusal;
    use client_core::error::CoreError;
    use dioxus::core::{ElementId, Mutation, Mutations};
    use dioxus::html::{PlatformEventData, SerializedMouseData};
    use shared::download::{DownloadProgress, DownloadState as State};
    use shared::transfers::{transfer_cards, TransferRefusal};
    use std::any::Any;
    use std::cell::RefCell;
    use std::pin::pin;
    use std::rc::Rc;
    use std::task::{Context, Waker};
    use tokio::sync::oneshot;

    fn song(item: &str, state: State) -> DownloadProgress {
        DownloadProgress::queued(item.into(), "peer".into(), item.into(), 1).with_state(state)
    }

    fn page(rows_of: Vec<DownloadProgress>) -> String {
        let mut dom = VirtualDom::new_with_props(
            |downloads: Vec<DownloadProgress>| {
                let handlers = ListHandlers {
                    on_action: use_callback(|_| {}),
                    stop: None,
                    load_choices: use_callback(|_| {
                        Box::pin(std::future::pending())
                            as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
                    }),
                    import: use_callback(|_| {
                        Box::pin(std::future::pending())
                            as Pin<Box<dyn Future<Output = Result<(), String>>>>
                    }),
                    matches: None,
                    sources: None,
                };
                let cards = transfer_cards(&downloads);
                rsx! { TransferList { rows: rows(use_i18n(), &cards), handlers, on_clear: |_| {} } }
            },
            rows_of,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    thread_local! {
        static DOWNLOADS: RefCell<Option<Signal<Vec<DownloadProgress>>>> =
            const { RefCell::new(None) };
        static ANSWER: RefCell<Option<oneshot::Receiver<()>>> = const { RefCell::new(None) };
    }

    /// Answers as a server does that keeps nothing of the download any more.
    async fn nothing_kept(notices: ui::Notices) -> String {
        let answer = ANSWER.take().unwrap();
        answer.await.unwrap();
        let refusal = CoreError::TransferRefused {
            reason: TransferRefusal::FilesGone,
            gone: true,
        };
        transfer_refusal(Translator(ui::Locale::En), notices, &refusal)
    }

    /// One download that waits for a match, on a server that has lost it.
    fn lost_download() -> VirtualDom {
        VirtualDom::new(|| {
            let notices = ui::use_notices();
            let downloads = use_signal(|| {
                vec![DownloadProgress {
                    retryable: true,
                    ..song("Kept.flac", State::ImportSkipped)
                }]
            });
            use_hook(|| DOWNLOADS.set(Some(downloads)));
            let handlers = ListHandlers {
                on_action: use_callback(|_| {}),
                stop: None,
                load_choices: use_callback(move |_| {
                    Box::pin(async move { Err(nothing_kept(notices).await) })
                        as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
                }),
                import: use_callback(move |_| {
                    Box::pin(async move { Err(nothing_kept(notices).await) })
                        as Pin<Box<dyn Future<Output = Result<(), String>>>>
                }),
                matches: None,
                sources: None,
            };
            let cards = transfer_cards(&*downloads.read());
            rsx! {
                TransferList { rows: rows(use_i18n(), &cards), handlers, on_clear: |_| {} }
                ui::FloatingNotice { notices }
            }
        })
    }

    /// Runs what is pending, and returns what it rendered that can be clicked.
    fn settle(dom: &mut VirtualDom) -> Vec<ElementId> {
        let mut found = Vec::new();
        loop {
            let rendered = dom.render_immediate_to_vec();
            found.extend(clickable(rendered));
            let mut cx = Context::from_waker(Waker::noop());
            if pin!(dom.wait_for_work()).poll(&mut cx).is_pending() {
                return found;
            }
        }
    }

    fn clickable(rendered: Mutations) -> impl Iterator<Item = ElementId> {
        (rendered.edits.into_iter()).filter_map(|edit| match edit {
            Mutation::NewEventListener { name, id } if name == "click" => Some(id),
            _ => None,
        })
    }

    fn click(dom: &mut VirtualDom, target: ElementId) -> Vec<ElementId> {
        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
        let data = PlatformEventData::new(Box::<SerializedMouseData>::default());
        let event = Event::new(Rc::new(data) as Rc<dyn Any>, true);
        dom.runtime().handle_event("click", event, target);
        settle(dom)
    }

    // A notice stays for as long as the timer of a runtime says.
    #[tokio::test]
    async fn why_nothing_is_kept_any_more_is_read_beside_a_card_that_starts_over() {
        let lose = |dom: &mut VirtualDom| {
            let mut downloads = DOWNLOADS.with_borrow(|downloads| downloads.unwrap());
            dom.in_scope(ScopeId::ROOT, || {
                downloads.write()[0] = song("Kept.flac", State::Failed("raw words".into()));
            });
        };
        let mut unread = Vec::new();
        for imports in [false, true] {
            // The server tells of the lost download before it refuses, or the refusal does.
            for told_first in [true, false] {
                let (answer, wait) = oneshot::channel();
                ANSWER.set(Some(wait));
                let mut dom = lost_download();
                let [button, dots, ..] = clickable(dom.rebuild_to_vec()).collect::<Vec<_>>()[..]
                else {
                    panic!("no button and menu")
                };
                if imports {
                    // The current tags, then the discard, end the menu.
                    let menu = click(&mut dom, dots);
                    click(&mut dom, menu[menu.len() - 2]);
                } else {
                    click(&mut dom, button);
                }
                assert!(ANSWER.with_borrow(Option::is_none), "asked nothing");
                lose(&mut dom);
                if told_first {
                    settle(&mut dom);
                }
                let _ = answer.send(());
                settle(&mut dom);
                let html = dioxus_ssr::render(&dom);
                assert!(html.contains("Failed</h3>"), "{html}");
                assert!(!html.contains("Choose match"), "{html}");
                let notice = html.split_once("role=\"status\"").unwrap_or_default().1;
                if !notice.contains("are gone or have changed. Download the music again.") {
                    unread.push((imports, told_first));
                }
            }
        }
        assert_eq!(unread, []);
    }

    #[test]
    fn the_list_has_the_sections_of_the_web_and_one_way_to_clear_them() {
        let track = |item: &str, state| {
            song(item, state).with_batch("b1".into(), "Hollow Pines - Night Garden".into())
        };
        let kept = DownloadProgress {
            retryable: true,
            ..track("02 B.flac", State::ImportSkipped)
        };
        let failed = DownloadProgress {
            retryable: true,
            ..song("Kept.flac", State::Failed("raw words".into()))
        };
        let html = page(vec![
            track("01 A.flac", State::Imported),
            kept,
            failed,
            song("Moving.flac", State::InProgress),
            song("Listed.flac", State::Imported),
        ]);
        let mut at = 0;
        for text in [
            "Needs a match</h3>",
            "Night Garden",
            "Failed</h3>",
            "In progress</h3>",
            "Completed</h3>",
            "Clear history<",
            "Clearing history keeps the music in your library.",
            "Listed",
        ] {
            let found = html[at..].find(text);
            at += found.unwrap_or_else(|| panic!("{text} in {html}"));
        }
        assert_eq!(html.matches("Clear history<").count(), 1, "{html}");
        // A kept import waits for a choice in both sections that need the listener.
        assert_eq!(html.matches("Choose match").count(), 2, "{html}");
        assert!(!html.contains("raw words"), "{html}");
    }
}
