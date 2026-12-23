use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dioxus::prelude::*;
use shared::inbox::{InboxList, InboxRow};
use soulbeet_i18n::use_i18n;

use super::status::InboxStatus;
use super::words::{say, share_age};
use super::{ShareInbox, SharedSongsRequest};
use crate::{
    focus, use_press_place, ArtFallbackKind, CoverArtMode, CoverImage, IconAlertTriangle, IconBell,
    IconCloudOff, IconX, ListMessage, OfflineShown, PressPlace, StudioMenuButton, StudioMenuItem,
};

const PANEL_ID: &str = "share-inbox";
const LIST_ID: &str = "share-inbox-list";
pub(super) const CLOSE_ID: &str = "share-inbox-close";

/// The messages over the page, from the right.
#[component]
pub fn NotificationsDrawer(
    inbox: ShareInbox,
    #[props(default)] covers: CoverArtMode,
    #[props(default)] offline: OfflineShown,
    #[props(default)] on_go_online: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let mut close_button = use_signal(|| None::<Rc<MountedData>>);
    let mut was_open = use_hook(|| CopyValue::new(false));
    use_effect(move || {
        let open = (inbox.is_open)();
        if was_open.replace(open) == open {
            return;
        }
        if open {
            document::eval(&format!(
                "const id = \"{PANEL_ID}\";\n{}",
                include_str!("drawer.js")
            ));
            focus(close_button.peek().clone());
        } else {
            focus(inbox.bell.peek().clone());
        }
    });

    let open = (inbox.is_open)();
    // Closed, it is inert right away and hidden once it has faded, as the Transfers list is.
    let (fade, slide) = if open {
        ("opacity-100 visible transition-opacity", "translate-x-0")
    } else {
        (
            "opacity-0 invisible transition-[opacity,visibility]",
            "translate-x-full",
        )
    };

    rsx! {
        div {
            class: "fixed top-[var(--beet-window-top,0px)] right-[var(--beet-window-edge,0px)] bottom-[var(--beet-window-edge,0px)] left-[var(--beet-window-edge,0px)] z-50 flex justify-end overflow-hidden duration-200 ease-out {fade}",
            "inert": (!open).then_some(true),
            onkeydown: move |evt: KeyboardEvent| {
                if open && evt.key() == Key::Escape {
                    evt.prevent_default();
                    evt.stop_propagation();
                    inbox.close();
                }
            },
            div {
                class: "absolute inset-0 bg-beet-sunken/75 backdrop-blur-xs cursor-pointer",
                onclick: move |_| inbox.close(),
            }
            div {
                id: PANEL_ID,
                "data-testid": "notifications-drawer-panel",
                role: open.then_some("dialog"),
                aria_modal: open.then_some("true"),
                aria_label: "{t.notifications_title()}",
                class: "relative w-full md:max-w-[448px] h-full bg-beet-surface-low md:border-l border-beet-border-subtle flex flex-col transform transition-transform duration-200 ease-out {slide} safe-top safe-bottom safe-right",
                div { class: "shrink-0 h-[68px] pl-[16px] flex items-center border-b border-beet-border-subtle",
                    h2 { class: "shrink-0 mr-[12px] text-[17px] leading-[22px] font-semibold tracking-tight text-beet-text-primary",
                        "{t.notifications_title()}"
                    }
                    InboxStatus { inbox, then_focus: close_button, offline, on_go_online }
                    button {
                        id: CLOSE_ID,
                        r#type: "button",
                        aria_label: "{t.notifications_close_aria()}",
                        class: "group/close shrink-0 size-[44px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                        onmounted: move |evt| close_button.set(Some(evt.data())),
                        onclick: move |_| inbox.close(),
                        // The cross, not its target, ends where the dots of the rows do.
                        span { class: "size-[32px] rounded-full inline-flex items-center justify-center group-hover/close:bg-beet-surface-high transition-colors",
                            IconX { size: 18 }
                        }
                    }
                }
                Messages { inbox, covers, offline, on_go_online, when_empty: close_button }
            }
        }
    }
}

#[component]
fn Messages(
    inbox: ShareInbox,
    covers: CoverArtMode,
    offline: OfflineShown,
    on_go_online: Option<EventHandler<()>>,
    /// Takes the focus when no other message is left.
    when_empty: ReadSignal<Option<Rc<MountedData>>>,
) -> Element {
    let t = use_i18n();
    // What was there when the listener scrolled away from the top. Newer messages wait above it, so
    // that the list keeps its place.
    let mut held = use_signal(|| None::<HashSet<String>>);
    let place = use_press_place();
    let mut openers = use_hook(|| CopyValue::new(HashMap::<String, Rc<MountedData>>::new()));

    use_effect(move || {
        if !(inbox.is_open)() {
            held.set(None);
        }
    });

    let state = inbox.inbox.read();
    let list = state.list();
    let rows: Vec<InboxRow> = state
        .rows()
        .skip_while(|row| {
            (held.read().as_ref()).is_some_and(|known| !known.contains(&row.message.id))
        })
        .cloned()
        .collect();
    drop(state);
    let order: Vec<String> = rows.iter().map(|row| row.message.id.clone()).collect();
    let dismiss = use_callback(move |id: String| {
        // The next row takes its place, or the one before the last.
        let ids: Vec<String> = (inbox.inbox.peek().rows())
            .map(|row| row.message.id.clone())
            .collect();
        let at = ids.iter().position(|other| *other == id);
        let next = at.and_then(|at| ids.get(at + 1).or_else(|| ids.get(at.checked_sub(1)?)));
        let next = next.and_then(|id| openers.peek().get(id).cloned());
        focus(next.or_else(|| when_empty.peek().clone()));
        inbox.dismiss(&id);
    });

    // The way back to the server is there in place of a Retry that cannot work.
    let away = offline != OfflineShown::Online && !matches!(list, InboxList::Rows | InboxList::Empty);
    let (icon, title, line) = match list {
        _ if away => (
            rsx! { IconCloudOff { size: 28 } },
            t.modal_offline_only(),
            Some(t.android_share_connect_to_view()),
        ),
        InboxList::Failed => (
            rsx! { IconAlertTriangle { size: 28 } },
            t.notifications_load_failed(),
            Some(t.notifications_load_failed_hint()),
        ),
        InboxList::Loading => (
            rsx! { IconBell { size: 28 } },
            t.notifications_loading(),
            None,
        ),
        InboxList::Empty | InboxList::Rows => (
            rsx! { IconBell { size: 28 } },
            t.notifications_empty_title(),
            Some(t.notifications_empty_subtitle()),
        ),
    };

    rsx! {
        div {
            id: LIST_ID,
            tabindex: "-1",
            class: "flex-1 min-h-0 overflow-y-auto studio-scrollbar outline-none",
            onscroll: move |evt| {
                let away = evt.data().scroll_top() > 1.0;
                if away != held.peek().is_some() {
                    held.set(away.then(|| order.iter().cloned().collect()));
                }
            },
            if list == InboxList::Rows {
                ul {
                    for (index, row) in rows.iter().enumerate() {
                        Message {
                            key: "{row.message.id}",
                            row: row.clone(),
                            is_last: index + 1 == rows.len(),
                            covers,
                            is_offline: offline != OfflineShown::Online,
                            place,
                            on_mounted: {
                                let id = row.message.id.clone();
                                move |opener| {
                                    openers.write().insert(id.clone(), opener);
                                }
                            },
                            on_open: move |request| inbox.open_songs(request),
                            on_dismiss: dismiss,
                        }
                    }
                }
            } else {
                ListMessage {
                    icon,
                    title,
                    line: line.map(str::to_string),
                    action: if away {
                        Some(t.player_go_online().to_string())
                    } else {
                        (list == InboxList::Failed).then(|| t.modal_retry().to_string())
                    },
                    on_action: move |_| match on_go_online {
                        Some(go_online) if away => go_online.call(()),
                        _ => inbox.reload(),
                    },
                    busy: if away { offline == OfflineShown::GoingOnline } else { list == InboxList::Loading },
                    failed: !away && list == InboxList::Failed,
                    space: "px-[16px] py-[48px]",
                    then_focus: LIST_ID,
                }
            }
        }
    }
}

#[component]
fn Message(
    row: InboxRow,
    is_last: bool,
    covers: CoverArtMode,
    is_offline: bool,
    /// A row moves up when the one above it goes, right under a second tap.
    place: PressPlace,
    on_mounted: EventHandler<Rc<MountedData>>,
    on_open: EventHandler<SharedSongsRequest>,
    on_dismiss: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let mut place = place;
    let InboxRow {
        message, unread, ..
    } = row;
    let said = say(&message, t);
    let share = message.share_payload();
    let cover =
        (share.as_ref()).and_then(|share| covers.url_for(share.cover_art_id.as_deref(), 128));
    let opened = share.as_ref().map(|share| SharedSongsRequest {
        batch_id: share.batch_id.clone(),
        notification_id: Some(message.id.clone()),
        recipient_user_id: None,
    });
    let kind = match share.is_some_and(|share| share.is_album) {
        true => ArtFallbackKind::Album,
        false => ArtFallbackKind::Track,
    };
    let (id, title, sentence) = (message.id, said.title.clone(), said.sentence());
    let below = [&said.artist, &share_age(&message.created_at, t.locale())]
        .into_iter()
        .filter(|part| !part.is_empty())
        .cloned()
        .collect::<Vec<_>>();

    rsx! {
        li { class: "relative flex items-center hover:bg-beet-surface transition-colors",
            if unread {
                span { class: "absolute left-[4px] top-1/2 -translate-y-1/2 size-[8px] rounded-full bg-beet-accent-text pointer-events-none", "data-testid": "unread-dot" }
            }
            button {
                r#type: "button",
                class: "min-w-0 flex-1 min-h-[87px] py-[13px] pl-[16px] flex items-center gap-[12px] text-left focus-visible:ring-inset",
                class: if opened.is_some() { "cursor-pointer" } else { "cursor-default" },
                aria_disabled: opened.is_none(),
                onmounted: move |evt| on_mounted.call(evt.data()),
                onclick: move |_| {
                    if let (true, Some(opened)) = (place.press(), opened.clone()) {
                        on_open.call(opened);
                    }
                },
                span { class: "shrink-0 size-[44px] rounded-[8px] overflow-hidden",
                    CoverImage { src: cover, alt: "", kind, icon_size: 18 }
                }
                span { class: "min-w-0 flex-1 block text-[13px] leading-[19.5px] text-beet-text-secondary",
                    if unread {
                        span { class: "sr-only", "{t.notifications_unread_dot_aria()}. " }
                    }
                    span { class: "block truncate",
                        "{said.before}"
                        span { class: "font-semibold text-beet-text-primary", "{said.sender}" }
                        "{said.after}"
                    }
                    if !said.title.is_empty() {
                        span { class: "block [overflow-wrap:anywhere] text-[15px] leading-[20.25px] font-semibold text-beet-text-primary", "{said.title}" }
                    }
                    Below { parts: below }
                }
            }
            StudioMenuButton {
                label: t.track_row_more_actions_for(&title),
                class: "relative size-[44px] text-beet-text-secondary hover:text-beet-text-primary aria-expanded:text-beet-text-primary before:absolute before:inset-[6px] before:rounded-full aria-expanded:before:bg-beet-surface-highest [&>svg]:relative",
                title,
                subtitle: sentence,
                StudioMenuItem {
                    icon: rsx! { IconX { size: 16 } },
                    label: t.notifications_dismiss(),
                    hint: is_offline.then(|| t.discover_offline_only_active().to_string()),
                    disabled: is_offline,
                    on_pick: move |()| {
                        place.press();
                        on_dismiss.call(id.clone());
                    },
                }
            }
            if !is_last {
                span { class: "absolute bottom-0 inset-x-[16px] h-px bg-beet-border-subtle pointer-events-none" }
            }
        }
    }
}

/// The artist and the age. A long artist is cut, never the age.
#[component]
fn Below(parts: Vec<String>) -> Element {
    let (last, first) = match parts.as_slice() {
        [only] => (only, None),
        [first, last, ..] => (last, Some(first)),
        [] => return rsx! {},
    };
    rsx! {
        span { class: "flex min-w-0",
            if let Some(first) = first {
                span { class: "min-w-0 truncate", "{first}" }
                span { class: "shrink-0 whitespace-pre", " · " }
            }
            span { class: "shrink-0", "{last}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{message, page, share, Shown};
    use super::super::InboxFailure::{Refused, Unclear};
    use super::*;
    use crate::{click, opening_tag, resize, settle};
    use std::time::Duration;

    const FAILED: &str = "Couldn’t mark all as read.";

    /// The words of the status that are read out.
    fn spoken(shown: &Shown) -> String {
        let html = shown.html();
        let at = html.find("role=\"status\" aria-live=\"polite\"").unwrap();
        let from = at + html[at..].find('>').unwrap() + 1;
        html[from..from + html[from..].find("</span>").unwrap()].replace("<!--placeholder-->", "")
    }

    #[tokio::test]
    async fn a_refused_press_keeps_dots_and_count_until_the_retry_is_confirmed() {
        let mut shown = Shown::with(&["Night Garden", "Paper Lanterns"]);
        assert_eq!((shown.dots(), shown.inbox.inbox.peek().unread()), (2, 2));
        click(&mut shown.dom, shown.status);
        assert!(
            shown.has(">Marking…<") && shown.has("aria-busy=true"),
            "{}",
            shown.html()
        );
        tokio::time::sleep(Duration::from_millis(510)).await;
        click(&mut shown.dom, shown.status);
        assert_eq!(
            (shown.waiting(), shown.dots()),
            ((0, 1), 2),
            "one press, one write"
        );

        let first = shown.write(Err(Refused));
        assert_eq!((shown.dots(), shown.inbox.inbox.peek().unread()), (2, 2));
        assert_eq!(spoken(&shown), FAILED);

        // Closed and opened again it still says so.
        shown.act(ShareInbox::toggle);
        shown.act(ShareInbox::toggle);
        shown.list(Ok(page(&["Night Garden", "Paper Lanterns"])));
        assert_eq!((spoken(&shown).as_str(), shown.dots()), (FAILED, 2));

        tokio::time::sleep(Duration::from_millis(510)).await;
        click(&mut shown.dom, shown.status);
        assert_eq!(shown.waiting(), (0, 1));
        assert_eq!(
            shown.write(Ok(0)),
            first,
            "the same shares as at the first press"
        );
        assert_eq!((shown.dots(), shown.inbox.inbox.peek().unread()), (0, 0));
        assert_eq!(spoken(&shown), "All notifications marked as read.");
        assert!(shown.has("Night Garden") && shown.has("Paper Lanterns"));
        assert_eq!(shown.waiting(), (0, 0));
    }

    #[tokio::test]
    async fn a_double_press_does_not_reach_the_retry_that_takes_its_place() {
        let mut shown = Shown::with(&["Night Garden"]);
        click(&mut shown.dom, shown.status);
        shown.write(Err(Refused));
        click(&mut shown.dom, shown.status);
        assert_eq!(shown.waiting(), (0, 0));
        assert_eq!(spoken(&shown), FAILED);
    }

    #[tokio::test(start_paused = true)]
    async fn without_an_answer_the_list_is_read_before_anything_is_sent_again() {
        let mut shown = Shown::with(&["Night Garden"]);
        shown.act(ShareInbox::mark_all_read);
        tokio::time::advance(Duration::from_secs(16)).await;
        settle(&mut shown.dom);
        assert_eq!(shown.waiting(), (1, 1), "it looks");
        assert!(shown.has(">Marking…<"), "neither done nor failed");
        shown.list(Err(Refused));
        assert_eq!(spoken(&shown), FAILED);

        // It had been done all along.
        shown.act(ShareInbox::retry);
        let mut done = page(&["Night Garden"]);
        done.unread_count = 0;
        done.items[0].read_at = Some(done.items[0].created_at.clone());
        shown.list(Ok(done));
        assert_eq!(
            (shown.dots(), shown.waiting()),
            (0, (0, 1)),
            "nothing sent twice"
        );
        assert_eq!(spoken(&shown), "All notifications marked as read.");
    }

    #[tokio::test]
    async fn a_lost_answer_is_a_failure_once_the_list_says_so() {
        let mut shown = Shown::with(&["Night Garden"]);
        shown.act(ShareInbox::mark_all_read);
        shown.write(Err(Unclear));
        shown.list(Ok(page(&["Night Garden"])));
        assert_eq!((spoken(&shown).as_str(), shown.dots()), (FAILED, 1));
    }

    #[tokio::test]
    async fn retry_sends_nothing_while_nobody_knows_what_the_server_has() {
        const FAILED: &str = "Couldn’t dismiss it.";
        let mut shown = Shown::with(&["Night Garden", "Paper Lanterns"]);
        shown.act(|inbox| inbox.dismiss("Paper Lanterns"));
        shown.write(Err(Unclear));
        shown.list(Err(Refused));
        assert_eq!(spoken(&shown), FAILED);
        assert!(shown.has("Paper Lanterns"));

        shown.act(ShareInbox::retry);
        shown.list(Err(Refused));
        assert_eq!((shown.waiting(), spoken(&shown).as_str()), ((0, 0), FAILED));

        // It had been done all along.
        shown.act(ShareInbox::retry);
        shown.list(Ok(page(&["Night Garden"])));
        assert_eq!((shown.waiting(), spoken(&shown).as_str()), ((0, 0), ""));
        assert!(!shown.has("Paper Lanterns"));
    }

    #[tokio::test]
    async fn loading_failed_and_empty_say_different_things() {
        let mut shown = Shown::loading();
        assert!(shown.has("Loading notifications…") && !shown.has("All caught up"));
        let retry = shown.list(Err(Refused));
        assert!(shown.has("Couldn’t load your notifications") && !shown.has("All caught up"));
        click(&mut shown.dom, retry[0]);
        assert!(shown.has("Loading notifications…"));
        shown.list(Ok(Default::default()));
        assert!(shown.has("All caught up"), "{}", shown.html());
        assert_eq!(shown.waiting(), (0, 0));
    }

    /// The names of the buttons that can be pressed.
    fn buttons(shown: &Shown) -> String {
        let html = shown.html();
        let tags = html.split("<button").skip(1);
        let shown = tags.filter(|tag| !tag.split('>').next().unwrap().contains("invisible"));
        shown.collect::<Vec<_>>().join("\n")
    }

    #[tokio::test]
    async fn offline_only_has_the_way_back_in_the_header_and_offers_nothing_that_cannot_work() {
        let mut shown = Shown::with(&["Night Garden", "Paper Lanterns"]);
        let row = |shown: &Shown| opening_tag(&shown.html(), "min-h-[87px]").to_string();
        let before = row(&shown);
        // Opening the list asks for it, which fails without the server.
        shown.act(ShareInbox::reload);
        shown.list(Err(Refused));
        assert!(buttons(&shown).contains("Retry"), "{}", shown.html());

        let pressed = shown.offline(OfflineShown::On);
        assert!(shown.has(">Offline only</p>"), "{}", shown.html());
        let offered = buttons(&shown);
        assert!(!offered.contains("Retry") && !offered.contains("Mark all read"));
        assert_eq!((shown.dots(), shown.inbox.unread()), (2, 2));
        assert_eq!(row(&shown), before);
        // Whoever presses twice asks once.
        click(&mut shown.dom, pressed[0]);
        click(&mut shown.dom, pressed[0]);
        assert_eq!((Shown::went_online(), shown.waiting()), (1, (0, 0)));

        shown.offline(OfflineShown::GoingOnline);
        assert!(shown.has(">Connecting...</p>"));
        shown.offline(OfflineShown::Online);
        shown.act(ShareInbox::reload);
        shown.list(Ok(page(&["Night Garden", "Paper Lanterns"])));
        assert!(buttons(&shown).contains("Mark all read") && !shown.has("Offline only"));
    }

    #[tokio::test]
    async fn offline_only_holds_dismiss_back_and_says_why() {
        let mut shown = Shown::loading();
        let row = shown.list(Ok(page(&["Night Garden"])));
        shown.offline(OfflineShown::On);
        click(&mut shown.dom, *row.last().unwrap());
        assert!(shown.has("Offline only is on."), "{}", shown.html());
        assert!(opening_tag(&shown.html(), "role=\"menuitem\"").contains("disabled"));
    }

    #[tokio::test]
    async fn a_list_that_never_came_offers_to_go_online_and_no_retry() {
        let mut shown = Shown::loading();
        let button = *shown.list(Err(Refused)).last().unwrap();
        shown.offline(OfflineShown::On);
        assert!(shown.has("Offline only") && shown.has("Connect to your server to view shared music."));
        assert!(!buttons(&shown).contains("Retry"), "{}", shown.html());
        assert_eq!(shown.html().matches("Go online").count(), 1, "one button is enough");
        click(&mut shown.dom, button);
        assert_eq!((Shown::went_online(), shown.waiting()), (1, (0, 0)));

        // A list that is known to be empty stays so.
        shown.offline(OfflineShown::Online);
        shown.act(ShareInbox::reload);
        shown.list(Ok(Default::default()));
        shown.offline(OfflineShown::On);
        assert!(shown.has("All caught up") && shown.has(">Offline only</p>"));
    }

    #[tokio::test]
    async fn a_dismissed_row_is_back_when_the_server_refuses() {
        let mut shown = Shown::with(&["Night Garden", "Paper Lanterns", "Fen Lights"]);
        shown.act(|inbox| inbox.dismiss("Paper Lanterns"));
        assert!(!shown.has("Paper Lanterns"));
        shown.write(Err(Refused));
        let html = shown.html();
        let at = |title: &str| html.find(title).unwrap();
        assert!(
            at("Night Garden") < at("Paper Lanterns") && at("Paper Lanterns") < at("Fen Lights")
        );
        assert_eq!(spoken(&shown), "Couldn’t dismiss it.");
        shown.act(ShareInbox::retry);
        shown.write(Ok(2));
        assert!(!shown.has("Paper Lanterns"));
        assert_eq!(shown.inbox.inbox.peek().unread(), 2);
    }

    #[tokio::test]
    async fn a_row_says_who_shared_what_and_only_its_dot_goes_when_it_is_read() {
        let mut shown = Shown::with(&["Night Garden"]);
        let row = |shown: &Shown| {
            let html = shown.html();
            let from = html.find("<li").unwrap();
            html[from..from + html[from..].find("</li>").unwrap()].to_string()
        };
        let unread = row(&shown);
        for part in [
            "Unread. ",
            ">Mina<",
            " shared an album",
            ">Night Garden<",
            ">Hollow Pines<",
            ">13 min ago<",
        ] {
            assert!(unread.contains(part), "{part} in {unread}");
        }
        assert!(unread.contains("More actions for Night Garden"), "{unread}");
        shown.act(ShareInbox::mark_all_read);
        shown.write(Ok(0));
        let read = row(&shown);
        assert!(!read.contains("unread-dot") && !read.contains("Unread"));
        assert_eq!(
            opening_tag(&read, "min-h-[87px]"),
            opening_tag(&unread, "min-h-[87px]")
        );
        let title = |html: &str| opening_tag(html, "text-[15px]").to_string();
        assert_eq!(title(&read), title(&unread));
    }

    #[tokio::test]
    async fn a_second_tap_on_dismiss_does_not_open_the_row_that_moved_up() {
        let mut shown = Shown::loading();
        let pressed = shown.list(Ok(page(&["Night Garden", "Paper Lanterns"])));
        let [_, dots, second, _] = pressed[..] else {
            panic!("a row and its dots, twice")
        };
        let menu = crate::click_and_find(&mut shown.dom, dots, "click");
        click(&mut shown.dom, *menu.last().unwrap());
        assert_eq!(shown.waiting(), (0, 1), "{}", shown.html());
        click(&mut shown.dom, second);
        assert_eq!(*shown.inbox.songs.peek(), None);
        tokio::time::sleep(Duration::from_millis(510)).await;
        click(&mut shown.dom, second);
        let songs = shown.inbox.songs.peek().clone().unwrap();
        assert_eq!(songs.batch_id, "batch of Paper Lanterns");
        assert!(!*shown.inbox.is_open.peek());
    }

    #[tokio::test]
    async fn a_failure_gives_up_its_words_only_where_they_have_no_room() {
        let mut shown = Shown::with(&["Night Garden"]);
        // In a test everything has 100 px of height, which is more than one line.
        let no_room =
            |shown: &mut Shown, way: usize| resize(&mut shown.dom, shown.sizes[way], 100.0);
        assert!(!shown.has("title=\"Mark all read\""));
        no_room(&mut shown, 12);
        assert!(
            shown.has("title=\"Mark all read\""),
            "the check alone has a name"
        );

        shown.act(ShareInbox::mark_all_read);
        shown.write(Err(Refused));
        // Words, and Retry as a word. Eight more of those are only measured.
        let seen = |shown: &Shown| {
            let html = shown.html();
            (
                html.contains("text-balance"),
                html.matches(">Retry<").count() > 8,
            )
        };
        assert_eq!(seen(&shown), (true, true));
        assert!(!shown.has("role=\"img\""));
        for (way, expected) in [(0, (true, true)), (1, (true, false)), (2, (false, false))] {
            no_room(&mut shown, way);
            assert_eq!(seen(&shown), expected, "{way}: {}", shown.html());
        }
        assert!(opening_tag(&shown.html(), "role=\"img\"").contains(FAILED));
        assert!(shown.has("title=\"Retry\""));
        assert_eq!(spoken(&shown), FAILED);
    }

    #[tokio::test]
    async fn an_older_page_and_a_new_share_do_not_undo_each_other() {
        let mut shown = Shown::with(&["Night Garden"]);
        shown.act(ShareInbox::reload);
        shown
            .act(|inbox| inbox.arrived(message("new", &share("Sam", "Salt Radio", "Tin Weather"))));
        shown.list(Ok(page(&["Night Garden"])));
        assert_eq!(
            (shown.dots(), shown.waiting()),
            (2, (1, 0)),
            "asks once more"
        );
        shown.act(ShareInbox::reset);
        assert_eq!(shown.dots(), 0);
        shown.list(Ok(page(&["Night Garden"])));
        assert_eq!(shown.dots(), 0, "an answer for the account that left");
    }
}
