//! The downloads of the Soulbeet server on the Activity page.

use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use client_core::TransferSnapshot;
use dioxus::prelude::*;
use shared::download::{JobDiagnostics, MatchChoices};
use shared::freshness::Freshness;
use shared::metadata::CatalogProvider;
use shared::transfers::TransferCard;
use ui::{
    bare_album, use_album_asks, use_freshness, use_hosted_list, use_i18n, use_player,
    AcquireHandlers, DiscardAnswer, DiscardRequests, HostedList, HostedTransfers, ImportRequest,
    NoTransfers, OfflineMessage, RefusedRequest, TransferRequests, TransfersDrawer, Translator,
    SECTION_TITLE, TRANSFERS_TITLE,
};

use crate::desktop_state::use_desktop_studio;
use crate::source_picks::SourcePicks;

/// The downloads of the server, or why there are none.
struct DesktopTransfers {
    list: HostedList,
    empty: Element,
}

/// Why there is no list, once none is asked for: the server of the app is missing, or it refused
/// the session.
fn hint_without_list(t: Translator, has_server: bool) -> &'static str {
    match has_server {
        false => t.settings_desktop_activity_connect_transfers_hint(),
        true => t.errors_session_expired(),
    }
}

/// Nothing is asked for any more, so what was listed before is nobody's list.
fn cards_of(freshness: Freshness, list: &TransferSnapshot) -> Vec<TransferCard> {
    match freshness {
        Freshness::Off => vec![],
        _ => list.cards.clone(),
    }
}

/// `heading` is the id of the one over the list.
fn use_desktop_transfers(heading: &'static str, is_covered: bool) -> DesktopTransfers {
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
            move |request: ImportRequest| -> Pin<Box<dyn Future<Output = Result<(), RefusedRequest>>>> {
                Box::pin(studio.resolve_transfer_match(request))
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
    };
    // They answer what was asked for here, also while there is no list.
    let is_offline_only = studio.has_soulbeet_server() && player.offline_only();
    let asked = match studio.has_soulbeet_server() && !is_offline_only {
        true => studio.acquire_rows(),
        false => vec![],
    };
    let (albums, picks) = (use_album_asks(), use_context::<SourcePicks>());
    let ask_again = use_callback(move |key: String| {
        let mut studio = studio;
        if studio.ask_again(player, &key) || studio.holds_request(player) {
            return;
        }
        if let Some(album) = studio.wanted_of(&key).and_then(|wanted| wanted.album) {
            let provider = match album.id.starts_with("deezer:") {
                true => CatalogProvider::Deezer,
                false => CatalogProvider::Musicbrainz,
            };
            albums.get(bare_album(album.id, album.title, album.artist, provider));
        }
    });
    let pick_source = use_callback(move |key: String| {
        if let Some(wanted) = studio.wanted_of(&key) {
            picks.pick_source.call(wanted);
        }
    });
    let dismiss = use_callback(move |key: String| {
        let mut studio = studio;
        studio.dismiss_asked(&key);
    });
    let handlers = AcquireHandlers {
        on_pick_source: Some(pick_source),
        on_retry: Some(ask_again),
        on_dismiss: Some(dismiss),
    };
    let list = use_hosted_list(cards, asked, handlers, requests);
    let empty = match use_freshness() {
        _ if is_offline_only => rsx! {
            OfflineMessage {
                line: t.settings_desktop_activity_offline_transfers_hint(),
                on_go_online: move |()| player.set_offline_only(false),
                then_focus: heading,
            }
        },
        Freshness::Off => rsx! {
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-[20px] text-[13px] text-beet-text-secondary",
                {hint_without_list(t, studio.has_soulbeet_server())}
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
    let DesktopTransfers { list, empty } = use_desktop_transfers(SECTION_TITLE, is_covered);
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
    let DesktopTransfers { list, empty } = use_desktop_transfers(TRANSFERS_TITLE, false);
    rsx! {
        TransfersDrawer { is_open, return_focus_to, on_open_activity, hosted: list, empty }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::transfer_refusal;
    use client_core::error::CoreError;
    use dioxus::core::{ElementId, Mutation, Mutations};
    use dioxus::html::{PlatformEventData, SerializedMouseData};
    use shared::download::{DownloadProgress, DownloadState as State, IndexState};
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
                Box::pin(async move { Err(answer.await.into()) })
                    as Pin<Box<dyn Future<Output = Result<(), RefusedRequest>>>>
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
        let account = ui::TransferAccount::now();
        let answer = ANSWER.take().unwrap();
        answer.await.unwrap();
        let refusal = CoreError::TransferRefused {
            reason: TransferRefusal::FilesGone,
            gone: true,
        };
        transfer_refusal(account, ui::Translator(ui::Locale::En), notices, &refusal)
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

    #[tokio::test]
    async fn nobody_hears_why_the_download_of_the_last_account_is_gone() {
        let (answer, wait) = oneshot::channel();
        ANSWER.set(Some(wait));
        let mut dom = lost_download();
        let button = clickable(dom.rebuild_to_vec()).nth(1).unwrap();
        click(&mut dom, button);
        assert!(ANSWER.with_borrow(Option::is_none), "asked nothing");
        dom.in_scope(ScopeId::ROOT, ui::forget_transfers);
        let _ = answer.send(());
        settle(&mut dom);
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("are gone or have changed"), "{html}");
    }

    #[test]
    fn a_list_that_nobody_asks_for_says_why_and_shows_nothing() {
        for locale in ui::Locale::ALL.iter().copied() {
            let t = Translator(locale);
            let no_server = t.settings_desktop_activity_connect_transfers_hint();
            assert_eq!(hint_without_list(t, false), no_server);
            assert_eq!(hint_without_list(t, true), t.errors_session_expired());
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
}
