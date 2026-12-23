//! The downloads of the Soulbeet server on the Activity page.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use client_core::TransferSnapshot;
use dioxus::prelude::*;
use shared::download::{ImportChoice, JobDiagnostics, MatchCandidate, MatchChoices};
use shared::freshness::Freshness;
use shared::transfers::TransferCard;
use ui::{
    use_freshness, use_held, use_hosted_list, use_i18n, use_player, AcquireHandlers, DiscardAnswer,
    DiscardRequests, HostedList, HostedTransfers, IconCheck, MatchesShown, NoTransfers,
    PickerNotice, TransferRequests, TransfersDrawer, Translator, HELD_LOOK,
};

use crate::desktop_state::use_desktop_studio;

/// The downloads of the server, or why there are none.
struct DesktopTransfers {
    list: HostedList,
    empty: Element,
}

/// Why there is no list, once none is asked for: the server of the app is missing, its listener
/// wants no server, or the server refused the session.
fn hint_without_list(t: Translator, has_server: bool, offline_only: bool) -> &'static str {
    match (has_server, offline_only) {
        (false, _) => t.settings_desktop_activity_connect_transfers_hint(),
        (true, true) => t.settings_desktop_activity_offline_transfers_hint(),
        (true, false) => t.errors_session_expired(),
    }
}

/// Nothing is asked for any more, so what was listed before is nobody's list.
fn cards_of(freshness: Freshness, list: &TransferSnapshot) -> Vec<TransferCard> {
    match freshness {
        Freshness::Off => vec![],
        _ => list.cards.clone(),
    }
}

fn use_desktop_transfers(is_covered: bool) -> DesktopTransfers {
    let t = use_i18n();
    let studio = use_desktop_studio();
    let player = use_player();
    let cards = use_memo(move || {
        cards_of(
            studio.list_freshness(player),
            &studio.transfers_snapshot.read(),
        )
    });
    let requests = TransferRequests {
        stop: use_callback(
            move |items: Vec<String>| -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
                Box::pin(studio.cancel_server_transfers(items))
            },
        ),
        check: use_callback(
            move |items: Vec<String>| -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
                Box::pin(studio.check_library(items))
            },
        ),
        load_choices: use_callback(
            move |item: String| -> Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>> {
                Box::pin(studio.fetch_transfer_match_choices(item))
            },
        ),
        import: use_callback(
            move |(item, choice): (String, ImportChoice)| -> Pin<Box<dyn Future<Output = Result<(), String>>>> {
                Box::pin(studio.resolve_transfer_match(item, choice))
            },
        ),
        discard: DiscardRequests {
            preview: use_callback(move |item| -> DiscardAnswer {
                Box::pin(studio.preview_discard(item))
            }),
            discard: use_callback(move |(item, scope)| -> DiscardAnswer {
                Box::pin(studio.discard_downloads(item, scope))
            }),
        },
        dismiss: use_callback(move |items| studio.dismiss_transfers(items)),
        clear: use_callback(move |items| studio.clear_transfer_history(items)),
        diagnostics: Some(use_callback(
            move |job_id: String| -> Pin<Box<dyn Future<Output = Result<JobDiagnostics, String>>>> {
                Box::pin(studio.job_diagnostics(job_id))
            },
        )),
        matches: Some(use_callback(move |shown: MatchesShown| {
            rsx! {
                Matches {
                    choices: shown.choices,
                    busy: shown.busy,
                    refusal: shown.refusal,
                    on_choose: shown.on_choose,
                }
            }
        })),
    };
    // They answer what was asked for here, also while there is no list.
    let asked = match studio.has_soulbeet_server() && !player.offline_only() {
        true => studio.acquire_rows(),
        false => vec![],
    };
    let ask_again = use_callback(move |key: String| {
        let mut studio = studio;
        let refused = studio.refused_acquires.peek().get(&key).cloned();
        if let Some(refused) = refused {
            studio.acquire_and_play_remote(player, refused.remote);
        }
    });
    let dismiss = use_callback(move |key: String| {
        let mut studio = studio;
        studio.dismiss_refused_acquire(&key);
    });
    let handlers = AcquireHandlers {
        on_retry: Some(ask_again),
        on_dismiss: Some(dismiss),
        ..AcquireHandlers::default()
    };
    let list = use_hosted_list(cards, asked, handlers, requests);
    let empty = match use_freshness() {
        Freshness::Off => rsx! {
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-[20px] text-[13px] text-beet-text-secondary",
                {hint_without_list(t, studio.has_soulbeet_server(), player.offline_only())}
            }
        },
        _ => rsx! { NoTransfers { hint: t.downloads_empty_inline_hint(), is_covered } },
    };
    DesktopTransfers { list, empty }
}

#[component]
pub(super) fn ServerTransfers(
    shown: bool,
    /// Whether the drawer is open over it.
    is_covered: bool,
) -> Element {
    let t = use_i18n();
    let DesktopTransfers { list, empty } = use_desktop_transfers(is_covered);
    rsx! {
        section { aria_label: t.activity_tab_transfers(), hidden: !shown,
            HostedTransfers { hosted: list, empty, shown }
        }
    }
}

/// The same downloads over the page that is open.
#[component]
pub fn DesktopTransfersDrawer(
    is_open: Signal<bool>,
    return_focus_to: ReadSignal<Option<Rc<MountedData>>>,
    on_open_activity: EventHandler,
) -> Element {
    let DesktopTransfers { list, empty } = use_desktop_transfers(false);
    rsx! {
        TransfersDrawer { is_open, return_focus_to, on_open_activity, hosted: list, empty }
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

const SHOWN_RELEASES: usize = 6;

/// The releases a kept download can be imported as.
#[component]
fn Matches(
    choices: MatchChoices,
    busy: bool,
    /// Why the last choice was refused.
    refusal: Option<String>,
    on_choose: Callback<ImportChoice>,
) -> Element {
    let t = use_i18n();
    let held = use_held();
    let mut link = use_signal(String::new);
    // The release tried last. The reason stands under it, as the list can be longer than the window.
    let mut tried = use_signal(|| None::<String>);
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
                for candidate in choices.candidates.iter().take(SHOWN_RELEASES) {
                    div {
                        key: "{candidate.data_source}-{candidate.id}",
                        class: "p-2.5 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle flex flex-wrap items-center justify-between gap-x-3",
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
                            aria_disabled: held.is_some(),
                            title: held,
                            class: "inline-flex items-center gap-1 h-7 px-3 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[11px] font-semibold whitespace-nowrap shrink-0 cursor-pointer disabled:opacity-50 disabled:cursor-wait",
                            class: if held.is_some() { "{HELD_LOOK}" },
                            onclick: {
                                let choice = ImportChoice::Candidate {
                                    data_source: candidate.data_source.clone(),
                                    id: candidate.id.clone(),
                                };
                                let id = candidate.id.clone();
                                move |_| {
                                    if held.is_some() {
                                        return;
                                    }
                                    tried.set(Some(id.clone()));
                                    on_choose.call(choice.clone());
                                }
                            },
                            IconCheck { size: 12 }
                            span { "{t.settings_desktop_activity_use_match()}" }
                        }
                        if tried.read().as_ref() == Some(&candidate.id) {
                            PickerNotice { text: refusal.clone() }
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
                    aria_disabled: held.is_some(),
                    title: held,
                    class: "h-8 px-3 rounded-[8px] bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text text-[12px] font-semibold whitespace-nowrap shrink-0 cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed",
                    class: if held.is_some() { "{HELD_LOOK}" },
                    onclick: move |_| {
                        if held.is_some() {
                            return;
                        }
                        tried.set(None);
                        on_choose.call(ImportChoice::MusicBrainz(link.peek().trim().to_string()));
                    },
                    "{t.settings_desktop_activity_apply_link()}"
                }
            }
            if tried.read().is_none() {
                PickerNotice { text: refusal }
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
    use shared::download::{DownloadProgress, DownloadState as State, IndexState, MatchKind};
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

    /// Imported, and the library shows it.
    fn listed(row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            index: Some(IndexState::Listed),
            ..row.with_state(State::Imported)
        }
    }

    /// The list of these downloads on a server that answers as `answer` does.
    fn use_list(
        downloads: Signal<Vec<DownloadProgress>>,
        answer: Callback<(), Pin<Box<dyn Future<Output = String>>>>,
    ) -> HostedList {
        let cards = use_memo(move || transfer_cards(&*downloads.read()));
        let requests = TransferRequests {
            stop: use_callback(move |_| {
                let answer = answer.call(());
                Box::pin(async move { Err(answer.await) })
                    as Pin<Box<dyn Future<Output = Result<(), String>>>>
            }),
            check: use_callback(move |_| {
                let answer = answer.call(());
                Box::pin(async move { Err(answer.await) })
                    as Pin<Box<dyn Future<Output = Result<(), String>>>>
            }),
            load_choices: use_callback(move |_| {
                let answer = answer.call(());
                Box::pin(async move { Err(answer.await) })
                    as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
            }),
            import: use_callback(move |_| {
                let answer = answer.call(());
                Box::pin(async move { Err(answer.await) })
                    as Pin<Box<dyn Future<Output = Result<(), String>>>>
            }),
            discard: DiscardRequests {
                preview: use_callback(|_| Box::pin(std::future::pending()) as DiscardAnswer),
                discard: use_callback(|_| Box::pin(std::future::pending()) as DiscardAnswer),
            },
            dismiss: use_callback(|_| {}),
            clear: use_callback(|_| {}),
            diagnostics: Some(use_callback(|job_id: String| {
                Box::pin(async move { Err(format!("asked about {job_id}")) })
                    as Pin<Box<dyn Future<Output = Result<JobDiagnostics, String>>>>
            })),
            matches: None,
        };
        use_hosted_list(cards, vec![], AcquireHandlers::default(), requests)
    }

    fn silent_page(rows: Vec<DownloadProgress>) -> VirtualDom {
        VirtualDom::new_with_props(
            |rows: Vec<DownloadProgress>| {
                let downloads = use_signal(|| rows);
                let answer = use_callback(|()| {
                    Box::pin(std::future::pending()) as Pin<Box<dyn Future<Output = String>>>
                });
                let hosted = use_list(downloads, answer);
                rsx! { HostedTransfers { hosted, empty: rsx! {}, shown: true } }
            },
            rows,
        )
    }

    fn page(rows: Vec<DownloadProgress>) -> String {
        let mut dom = silent_page(rows);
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
            let answer = use_callback(move |()| {
                Box::pin(nothing_kept(notices)) as Pin<Box<dyn Future<Output = String>>>
            });
            let hosted = use_list(downloads, answer);
            rsx! {
                HostedTransfers { hosted, empty: rsx! {}, shown: true }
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
                // The last of a row is built first.
                let [dots, button, ..] = clickable(dom.rebuild_to_vec()).collect::<Vec<_>>()[..]
                else {
                    panic!("no button and menu")
                };
                if imports {
                    // The current tags, the details and the discard end the menu.
                    let menu = click(&mut dom, dots);
                    click(&mut dom, menu[menu.len() - 3]);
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
    fn a_list_that_nobody_asks_for_says_why_and_shows_nothing() {
        for locale in ui::Locale::ALL.iter().copied() {
            let t = Translator(locale);
            let hints = [(false, false), (true, true), (true, false)]
                .map(|(has_server, offline_only)| hint_without_list(t, has_server, offline_only));
            let [no_server, offline, refused] = hints;
            assert_eq!(hint_without_list(t, false, true), no_server);
            let is_offline = t.settings_desktop_activity_offline_transfers_hint();
            assert_eq!(offline, is_offline);
            assert_eq!(refused, t.errors_session_expired());
            assert_ne!(no_server, offline);
        }

        let row = song("Old.flac", State::InProgress);
        let list = TransferSnapshot {
            cards: transfer_cards([&row]),
            ..TransferSnapshot::default()
        };
        for (freshness, listed) in [
            (Freshness::Off, 0),
            (Freshness::Stale, 1),
            (Freshness::Live, 1),
        ] {
            assert_eq!(cards_of(freshness, &list).len(), listed, "{freshness:?}");
        }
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
            listed(track("01 A.flac", State::Queued)),
            kept,
            failed,
            song("Moving.flac", State::InProgress),
            listed(song("Listed.flac", State::Queued)),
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
        // As on the web, a failed import is tried again and an unsure one asks for its match.
        assert_eq!(html.matches("Choose match").count(), 1, "{html}");
        assert_eq!(html.matches("Try again").count(), 1, "{html}");
        assert!(!html.contains("raw words"), "{html}");
    }

    #[tokio::test]
    async fn the_details_of_a_download_come_from_the_server_of_the_app() {
        let mut dom = silent_page(vec![DownloadProgress {
            job_id: Some("job-1".into()),
            local_path: Some("/downloads/Night Garden".into()),
            retryable: true,
            ..song("Kept.flac", State::ImportSkipped)
        }]);
        let clicks: Vec<ElementId> = clickable(dom.rebuild_to_vec()).collect();
        let menu = click(&mut dom, clicks[0]);
        click(&mut dom, menu[menu.len() - 2]);
        let html = dioxus_ssr::render(&dom);
        for told in [
            "Details for Kept",
            "/downloads/Night Garden",
            "asked about job-1",
        ] {
            assert!(html.contains(told), "{told} in {html}");
        }
    }

    #[tokio::test]
    async fn no_release_is_imported_from_an_old_list() {
        thread_local!(static CHOSEN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) });
        fn page(freshness: Freshness) -> Element {
            let freshness = use_signal(|| freshness);
            let attempt = use_callback(|()| Box::pin(async {}) as ui::Attempt);
            ui::use_transfers_link_provider(freshness.into(), attempt);
            let release = MatchCandidate {
                data_source: "MusicBrainz".into(),
                id: "release-1".into(),
                artist: "Hollow Pines".into(),
                title: "Night Garden".into(),
                album: None,
                year: None,
                country: None,
                disambig: None,
                per_mille: 900,
                differs: vec![],
                length_secs: None,
                tracks: None,
            };
            let choices = MatchChoices {
                kind: MatchKind::Album,
                candidates: vec![release],
                missing_tags: false,
            };
            rsx! {
                Matches {
                    choices,
                    busy: false,
                    refusal: None,
                    on_choose: |_| CHOSEN.set(CHOSEN.get() + 1),
                }
            }
        }
        for (freshness, chosen) in [(Freshness::Live, 1), (Freshness::Stale, 0)] {
            CHOSEN.set(0);
            let mut dom = VirtualDom::new_with_props(page, freshness);
            let buttons: Vec<ElementId> = clickable(dom.rebuild_to_vec()).collect();
            click(&mut dom, buttons[0]);
            assert_eq!(CHOSEN.get(), chosen, "{freshness:?}");
            let html = dioxus_ssr::render(&dom);
            assert_eq!(
                html.contains("title=\"Reconnecting…\""),
                chosen == 0,
                "{html}"
            );
        }
    }
}
