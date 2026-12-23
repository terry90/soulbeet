//! Activity in the desktop app: the downloads of the server, the changes that wait for it, and the
//! music that was shared.

mod transfers;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use client_core::models::OutboxRow;
use client_core::{ShareDirection, ShareHistoryEntry};
use dioxus::prelude::*;
use ui::{
    use_i18n, use_player, IconClock, IconDownload, IconRefreshCw, SharedMusicMessage, StripTab,
    TabBadge, TabBadgeTone, TabStrip, Translator,
};

pub use self::transfers::DesktopTransfersDrawer;
use self::transfers::ServerTransfers;
use crate::desktop_state::{use_desktop_studio, SyncUiStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivityTab {
    #[default]
    Transfers,
    Offline,
    History,
}

impl StripTab for ActivityTab {
    fn id(self) -> &'static str {
        match self {
            Self::Transfers => "transfers",
            Self::Offline => "offline",
            Self::History => "history",
        }
    }

    fn label(self, t: Translator) -> &'static str {
        match self {
            Self::Transfers => t.activity_tab_transfers(),
            Self::Offline => t.settings_desktop_activity_tab_offline(),
            Self::History => t.activity_tab_history(),
        }
    }

    fn icon(self) -> Element {
        match self {
            Self::Transfers => rsx! { IconDownload { size: 16 } },
            Self::Offline => rsx! { IconRefreshCw { size: 16 } },
            Self::History => rsx! { IconClock { size: 16 } },
        }
    }
}

/// The tabs, with how much waits behind each.
fn tabs(
    needs_attention: u32,
    active: u32,
    sync: &SyncUiStatus,
) -> Vec<(ActivityTab, Option<TabBadge>)> {
    vec![
        (
            ActivityTab::Transfers,
            TabBadge::first([
                (needs_attention as usize, TabBadgeTone::Attention),
                (active as usize, TabBadgeTone::Active),
            ]),
        ),
        (
            ActivityTab::Offline,
            TabBadge::first([
                (sync.dead_letter_count, TabBadgeTone::Error),
                (sync.pending_outbox_count, TabBadgeTone::Active),
            ]),
        ),
        (ActivityTab::History, None),
    ]
}

pub(crate) fn link_mode_badge(mode: &str, t: ui::Translator) -> (&'static str, String) {
    match mode.trim().to_ascii_lowercase().as_str() {
        "hardlink" => (
            "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
            t.activity_link_linked().to_string(),
        ),
        "reflink" => (
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
            t.activity_link_instant().to_string(),
        ),
        "copy" => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            t.settings_common_copied().to_string(),
        ),
        other if !other.is_empty() => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            other.to_string(),
        ),
        _ => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            t.activity_link_linked().to_string(),
        ),
    }
}

pub(crate) fn format_share_timestamp(raw: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(raw)
        .map(|dt| {
            dt.with_timezone(&chrono::Utc)
                .format("%Y-%m-%d %H:%M UTC")
                .to_string()
        })
        .unwrap_or_else(|_| raw.to_string())
}

pub(crate) fn is_outgoing_share(
    entry: &ShareHistoryEntry,
    filter: ShareDirection,
    current_user_id: Option<&str>,
    current_username: Option<&str>,
) -> bool {
    match filter {
        ShareDirection::Outgoing => true,
        ShareDirection::Incoming => false,
        ShareDirection::All => {
            if let Some(uid) = current_user_id.filter(|s| !s.trim().is_empty()) {
                return entry.sender_user_id == uid;
            }
            current_username
                .filter(|s| !s.trim().is_empty())
                .is_some_and(|u| u.eq_ignore_ascii_case(&entry.sender_username))
        }
    }
}

#[component]
pub fn ActivityView() -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let tab = (studio.activity_tab)();
    let tabs = {
        let transfers = studio.transfers_snapshot.read();
        tabs(
            transfers.needs_attention_count,
            transfers.active_count,
            &studio.sync_status.read(),
        )
    };
    rsx! {
        div { class: "p-[24px] space-y-[32px] max-w-4xl mx-auto",
            header { class: "space-y-[16px]",
                div { class: "space-y-[4px]",
                    h2 { class: "text-[24px] font-bold tracking-[-0.02em] leading-[1.2] text-beet-text-primary",
                        "{t.activity_title()}"
                    }
                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                        "{t.settings_desktop_activity_subtitle()}"
                    }
                }
                TabStrip {
                    page: "activity",
                    aria_label: t.activity_sections_aria(),
                    tabs,
                    current: tab,
                    on_select: move |tab| studio.activity_tab.set(tab),
                }
            }
            div {
                id: "activity-panel-{tab.id()}",
                role: "tabpanel",
                aria_labelledby: "activity-tab-{tab.id()}",
                match tab {
                    ActivityTab::Transfers => rsx! { ServerTransfers {} },
                    ActivityTab::Offline => rsx! { OfflineChanges {} },
                    ActivityTab::History => rsx! { SharedMusic {} },
                }
            }
        }
    }
}

const HEADING: &str =
    "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary";
const SHARED_MUSIC: &str = "shared-music";
const CARD: &str = "rounded-[12px] bg-beet-surface border border-beet-border-subtle";
const HINT: &str = "text-[13px] leading-[1.45] text-beet-text-secondary";
/// The button of a heading, which is no higher than the heading itself.
const HEADING_ACTION: &str = "-my-[7px] inline-flex items-center gap-[8px] h-[36px] px-[16px] shrink-0 rounded-full bg-beet-surface-high border border-beet-border-default text-[13px] font-medium whitespace-nowrap text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";

/// The button at the end of a line, which stays as high as its words.
const LINE_ACTION: &str = "-my-[5px] inline-flex items-center h-[28px] shrink-0 text-[13px] font-medium whitespace-nowrap text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";

/// What was done without the server and is sent to it later.
#[component]
fn OfflineChanges() -> Element {
    let mut studio = use_desktop_studio();
    let offline_only = use_player().offline_only();
    let rows = use_resource(move || {
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        // Reload the list after each drain: a drain changes the count, not the library.
        let _pending = studio.sync_status.read().pending_outbox_count;
        async move {
            match core {
                Some(c) => c.outbox().pending().await.unwrap_or_default(),
                None => Vec::new(),
            }
        }
    });
    rsx! {
        ChangeList {
            rows: rows.read().clone().unwrap_or_default(),
            sync: studio.sync_status.read().clone(),
            can_sync: !offline_only,
            on_sync: move |()| studio.drain_outbox_bg(),
            on_retry: move |()| studio.retry_failed_bg(),
        }
    }
}

#[component]
fn ChangeList(
    rows: Vec<OutboxRow>,
    sync: SyncUiStatus,
    can_sync: bool,
    on_sync: EventHandler,
    on_retry: EventHandler,
) -> Element {
    let t = use_i18n();
    rsx! {
        section { class: "space-y-[12px]",
            div { class: "flex items-center justify-between gap-[12px]",
                h3 { class: HEADING, "{t.settings_desktop_activity_pending_offline_title()}" }
                button {
                    r#type: "button",
                    disabled: !can_sync,
                    class: HEADING_ACTION,
                    onclick: move |_| on_sync.call(()),
                    IconRefreshCw { size: 14 }
                    "{t.settings_desktop_activity_sync_changes()}"
                }
            }
            if sync.dead_letter_count > 0 {
                div { class: "flex items-center justify-between gap-[12px]",
                    p { class: "text-[13px] leading-[1.45] text-beet-crimson-text",
                        "{t.downloads_batch_failed(sync.dead_letter_count)}"
                    }
                    button {
                        r#type: "button",
                        disabled: !can_sync,
                        class: LINE_ACTION,
                        onclick: move |_| on_retry.call(()),
                        "{t.downloads_try_again()}"
                    }
                }
            }
            if let Some(said) = sync.last_error {
                div { role: "alert", class: "space-y-[4px]",
                    p { class: "text-[13px] leading-[1.45] text-beet-crimson-text",
                        "{t.settings_desktop_activity_sync_unfinished()}"
                    }
                    Said { text: said }
                }
            }
            if rows.is_empty() {
                p { class: "{CARD} p-[20px] {HINT}",
                    "{t.settings_desktop_activity_pending_offline_empty()}"
                }
            } else {
                ul { class: "{CARD} divide-y divide-beet-border-subtle",
                    for row in rows {
                        li {
                            key: "{row.seq}",
                            class: "px-[16px] py-[10px] flex items-center justify-between gap-[12px] text-[12px]",
                            div { class: "min-w-0 space-y-[4px]",
                                div { class: "flex flex-wrap items-center gap-[8px]",
                                    span { class: "px-[6px] py-[2px] rounded bg-beet-accent-surface text-beet-accent-text tabular-nums-mono text-[10px] font-semibold uppercase",
                                        "{row.kind}"
                                    }
                                    span { class: "tabular-nums-mono text-beet-text-primary [overflow-wrap:anywhere]", "{row.song_id}" }
                                }
                                if let Some(said) = row.last_error {
                                    Said { text: said }
                                }
                            }
                            span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary whitespace-nowrap shrink-0",
                                "{t.settings_desktop_activity_retries_count(row.attempts.max(0) as u64)}"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The words of a server, which are shown on request only.
#[component]
fn Said(text: String) -> Element {
    let t = use_i18n();
    rsx! {
        details { class: "text-[12px] leading-[1.45] text-beet-text-secondary",
            summary { class: "w-fit cursor-pointer hover:text-beet-text-primary", "{t.downloads_diag_details()}" }
            p { class: "mt-[4px] [overflow-wrap:anywhere]", "{text}" }
        }
    }
}

/// Who shared what with whom.
#[component]
fn SharedMusic() -> Element {
    let t = use_i18n();
    let studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio.has_soulbeet_server();
    let current_user_id = studio.current_user_id();
    let current_username = studio.current_username();
    let mut share_direction = use_signal(|| ShareDirection::All);
    let mut share_loaded_direction = use_signal(|| None::<ShareDirection>);
    let mut share_entries = use_signal(Vec::<ShareHistoryEntry>::new);
    let mut share_loading = use_signal(|| true);
    let mut share_error = use_signal(|| None::<String>);
    let mut share_reload_nonce = use_signal(|| 0u64);
    let share_gen = use_hook(|| Arc::new(AtomicU64::new(0)));

    use_effect(move || {
        let core_opt = studio.core.read().clone();
        let has_srv = studio.has_soulbeet_server();
        let offline = player.offline_only();
        let dir = share_direction();
        let _nonce = share_reload_nonce();

        let gen = share_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let gen_ref = share_gen.clone();

        if !has_srv || core_opt.is_none() {
            share_entries.set(Vec::new());
            share_loaded_direction.set(None);
            share_loading.set(true);
            share_error.set(None);
            return;
        }
        if offline {
            // Back online it is loading from the first moment.
            share_loading.set(true);
            share_error.set(None);
            return;
        }

        if *share_loaded_direction.peek() != Some(dir) {
            share_entries.set(Vec::new());
            share_loaded_direction.set(None);
        }
        share_loading.set(true);
        spawn(async move {
            let res = studio.get_share_history(dir, Some(50), None).await;
            if gen_ref.load(Ordering::SeqCst) != gen {
                return;
            }
            match res {
                Ok(page) => {
                    share_entries.set(page.entries);
                    share_loaded_direction.set(Some(dir));
                    share_error.set(None);
                }
                Err(err) => {
                    share_error.set(Some(err));
                }
            }
            share_loading.set(false);
        });
    });

    rsx! {
        section { class: "space-y-[12px]",
            div { class: "flex flex-wrap items-center justify-between gap-[12px]",
                div { class: "space-y-[7px]",
                    h3 { id: SHARED_MUSIC, tabindex: "-1", class: "{HEADING} outline-none", "{t.share_shared_music()}" }
                    p { class: HINT, "{t.activity_shares_desc()}" }
                }
                div { class: "flex flex-wrap items-center gap-[8px]",
                    div {
                        role: "group",
                        aria_label: t.activity_share_filter_aria(),
                        class: "inline-flex items-center gap-[4px] p-[4px] rounded-[12px] bg-beet-surface-low border border-beet-border-subtle",
                        for (dir, dir_key, label) in [
                            (ShareDirection::All, "all", t.search_filter_all()),
                            (ShareDirection::Incoming, "in", t.activity_share_received()),
                            (ShareDirection::Outgoing, "out", t.activity_share_sent()),
                        ] {
                            button {
                                key: "share-dir-{dir_key}",
                                r#type: "button",
                                aria_pressed: share_direction() == dir,
                                class: "inline-flex items-center justify-center h-[36px] px-[12px] rounded-[8px] border text-[12px] font-medium whitespace-nowrap transition-colors cursor-pointer",
                                class: if share_direction() == dir {
                                    "bg-beet-surface-high border-beet-border-default text-beet-text-primary"
                                } else {
                                    "border-transparent text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface/60"
                                },
                                onclick: move |_| {
                                    if *share_direction.peek() != dir {
                                        share_entries.set(Vec::new());
                                        share_loaded_direction.set(None);
                                        share_error.set(None);
                                        if has_server && !offline_only {
                                            share_loading.set(true);
                                        }
                                        share_direction.set(dir);
                                    }
                                },
                                "{label}"
                            }
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: share_loading(),
                        class: "inline-flex items-center gap-[8px] h-[36px] px-[12px] rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium whitespace-nowrap shrink-0 text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                        // What stands in the place of the list has the button then, if any helps.
                        class: if !has_server || offline_only || share_error.read().is_some() { "invisible" },
                        onclick: move |_| {
                            let next = share_reload_nonce.peek().wrapping_add(1);
                            share_reload_nonce.set(next);
                        },
                        IconRefreshCw { size: 14 }
                        "{t.settings_common_refresh()}"
                    }
                }
            }

    if !has_server || offline_only || share_error.read().is_some() || share_entries.read().is_empty() {
        SharedMusicMessage {
            direction: match share_direction() {
                ShareDirection::All => ui::ShareDirection::All,
                ShareDirection::Incoming => ui::ShareDirection::Incoming,
                ShareDirection::Outgoing => ui::ShareDirection::Outgoing,
            },
            no_server: !has_server,
            offline_only,
            loading: share_loading(),
            failure: share_error(),
            on_retry: move |_| share_reload_nonce += 1,
            on_go_online: move |_| player.set_offline_only(false),
            then_focus: SHARED_MUSIC,
        }
    } else {
        {
            let entries = share_entries.read().clone();
            let active_dir = share_direction();
            rsx! {
                div { class: "space-y-2",
                    for entry in entries.iter() {
                        {
                            let is_migration = entry.origin.eq_ignore_ascii_case("migration");
                            let is_outgoing = is_outgoing_share(
                                entry,
                                active_dir,
                                current_user_id.as_deref(),
                                current_username.as_deref(),
                            );
                            let (direction_label, dir_cls, detail_text) = if is_migration {
                                (
                                    t.activity_migrated().to_string(),
                                    "bg-beet-surface-high border-beet-border-default text-beet-text-primary",
                                    Some(t.activity_migrated_from_legacy()),
                                )
                            } else if is_outgoing {
                                (
                                    t.activity_sent_to(&entry.recipient_username),
                                    "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
                                    None,
                                )
                            } else {
                                (
                                    t.activity_received_from(&entry.sender_username),
                                    "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
                                    None,
                                )
                            };
                            let (mode_cls, mode_label) = link_mode_badge(&entry.link_mode, t);
                            let timestamp = format_share_timestamp(&entry.created_at);
                            let subtitle = match (entry.artist.trim(), entry.album.trim()) {
                                ("", "") => None,
                                (artist, "") => Some(artist.to_string()),
                                ("", album) => Some(album.to_string()),
                                (artist, album) => Some(format!("{artist} · {album}")),
                            };
                            let show_origin = !is_migration
                                && !entry.origin.trim().is_empty()
                                && !entry.origin.eq_ignore_ascii_case("ui");
                            rsx! {
                                div {
                                    key: "share-{entry.id}",
                                    class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-3.5 flex flex-wrap items-center justify-between gap-3",
                                    div { class: "min-w-0 flex-1 space-y-0.5",
                                        p { class: "text-[14px] font-semibold text-beet-text-primary truncate",
                                            "{entry.title}"
                                        }
                                        if let Some(sub) = subtitle {
                                            p { class: "text-[12px] text-beet-text-secondary truncate",
                                                "{sub}"
                                            }
                                        }
                                        if let Some(detail) = detail_text {
                                            p { class: "text-[11px] text-beet-text-secondary",
                                                "{detail}"
                                            }
                                        }
                                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                            "{timestamp}"
                                        }
                                    }
                                    div { class: "flex flex-wrap items-center gap-1.5 shrink-0",
                                        span { class: "px-2.5 py-0.5 rounded-full border text-[11px] font-medium whitespace-nowrap shrink-0 {dir_cls}",
                                            "{direction_label}"
                                        }
                                        span { class: "px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider whitespace-nowrap shrink-0 {mode_cls}",
                                            "{mode_label}"
                                        }
                                        if show_origin {
                                            span { class: "px-2 py-0.5 rounded-full border bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[10px] uppercase whitespace-nowrap shrink-0",
                                                "{entry.origin}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(pending: usize, failed: usize) -> SyncUiStatus {
        SyncUiStatus {
            pending_outbox_count: pending,
            dead_letter_count: failed,
            ..SyncUiStatus::default()
        }
    }

    #[test]
    fn each_tab_has_the_number_of_what_waits_behind_it() {
        use TabBadgeTone::*;
        let badge = |count, tone| Some(TabBadge { count, tone });
        for (attention, active, sync, transfers, offline) in [
            (0, 0, waiting(0, 0), None, None),
            (2, 3, waiting(4, 0), badge(2, Attention), badge(4, Active)),
            (0, 3, waiting(4, 1), badge(3, Active), badge(1, Error)),
        ] {
            assert_eq!(
                tabs(attention, active, &sync),
                [
                    (ActivityTab::Transfers, transfers),
                    (ActivityTab::Offline, offline),
                    (ActivityTab::History, None),
                ]
            );
        }
    }

    #[test]
    fn a_change_that_failed_says_so_and_keeps_the_words_of_the_server_for_the_details() {
        fn page() -> Element {
            let row = OutboxRow {
                seq: 1,
                idempotency_key: "k1".into(),
                kind: "star".into(),
                song_id: "song-1".into(),
                payload_json: "{}".into(),
                created_at: 0,
                attempts: 2,
                last_error: Some("502 Bad Gateway".into()),
                next_retry_at: 0,
                dead_letter: false,
            };
            let sync = SyncUiStatus {
                last_error: Some("connection refused".into()),
                ..waiting(1, 3)
            };
            use_context_provider(|| Signal::new(ui::Locale::De));
            rsx! { ChangeList { rows: vec![row], sync, can_sync: true, on_sync: |()| {}, on_retry: |()| {} } }
        }
        let mut dom = VirtualDom::new(page);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let de = Translator(ui::Locale::De);
        assert!(html.contains(&de.downloads_batch_failed(3)), "{html}");
        assert!(html.contains(de.settings_desktop_activity_sync_unfinished()));
        assert!(html.contains(de.settings_desktop_activity_sync_changes()));
        for said in ["connection refused", "502 Bad Gateway"] {
            let (before, _) = html.split_once(said).expect(said);
            assert!(
                before.rfind("<details") > before.rfind("</details>"),
                "{said}"
            );
        }
    }

    #[test]
    fn try_again_stands_beside_the_failed_changes_and_nowhere_else() {
        use dioxus::core::{ElementId, Mutation, NoOpMutations};
        use dioxus::html::{PlatformEventData, SerializedHtmlEventConverter, SerializedMouseData};
        use std::{any::Any, cell::RefCell, rc::Rc};

        #[component]
        fn Page(failed: usize, pressed: Callback<&'static str>) -> Element {
            use_context_provider(|| Signal::new(ui::Locale::En));
            rsx! {
                ChangeList {
                    rows: Vec::new(),
                    sync: waiting(1, failed),
                    can_sync: true,
                    on_sync: move |()| pressed.call("sync"),
                    on_retry: move |()| pressed.call("retry"),
                }
            }
        }
        fn page((failed, pressed): (usize, Rc<RefCell<Vec<&'static str>>>)) -> Element {
            let pressed = use_callback(move |what| pressed.borrow_mut().push(what));
            rsx! { Page { failed, pressed } }
        }
        dioxus::html::set_event_converter(Box::new(SerializedHtmlEventConverter));
        for (failed, buttons) in [(0, &["sync"][..]), (3, &["sync", "retry"])] {
            let pressed = Rc::new(RefCell::new(Vec::new()));
            let mut dom = VirtualDom::new_with_props(page, (failed, pressed.clone()));
            let targets: Vec<ElementId> = dom
                .rebuild_to_vec()
                .edits
                .into_iter()
                .filter_map(|edit| match edit {
                    Mutation::NewEventListener { name, id } if name == "click" => Some(id),
                    _ => None,
                })
                .collect();
            for target in targets {
                let data = PlatformEventData::new(Box::<SerializedMouseData>::default());
                let event = Event::new(Rc::new(data) as Rc<dyn Any>, true);
                dom.runtime().handle_event("click", event, target);
                dom.render_immediate(&mut NoOpMutations);
            }
            pressed.borrow_mut().sort_by_key(|what| *what != "sync");
            assert_eq!(*pressed.borrow(), buttons, "{failed} failed");
            let html = dioxus_ssr::render(&dom);
            assert_eq!(html.contains(">Try again<"), failed > 0, "{html}");
        }
    }

    fn sample_history_entry(sender_id: &str, sender_name: &str) -> ShareHistoryEntry {
        ShareHistoryEntry {
            id: "sh-1".into(),
            batch_id: "b-1".into(),
            sender_user_id: sender_id.into(),
            sender_username: sender_name.into(),
            recipient_user_id: "u-bob".into(),
            recipient_username: "bob".into(),
            source_song_id: "song-1".into(),
            target_song_id: Some("song-2".into()),
            source_path: "/music/a.flac".into(),
            target_path: "/music/b.flac".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            title: "Title".into(),
            link_mode: "hardlink".into(),
            origin: "ui".into(),
            created_at: "2026-11-28T20:15:00Z".into(),
        }
    }

    #[test]
    fn formats_rfc3339_share_timestamps_and_preserves_invalid_raw() {
        assert_eq!(
            format_share_timestamp("2026-11-28T20:15:30+02:00"),
            "2026-11-28 18:15 UTC"
        );
        assert_eq!(format_share_timestamp("not-a-timestamp"), "not-a-timestamp");
    }

    #[test]
    fn maps_link_mode_badges_cleanly() {
        let en = ui::Translator(ui::Locale::En);
        assert_eq!(link_mode_badge("hardlink", en).1, "Linked");
        assert_eq!(link_mode_badge("REFLINK", en).1, "Instant copy");
        assert_eq!(link_mode_badge("copy", en).1, "Copied");
        assert_eq!(link_mode_badge("", en).1, "Linked");

        let fr = ui::Translator(ui::Locale::Fr);
        assert_eq!(link_mode_badge("hardlink", fr).1, fr.activity_link_linked());
        assert_eq!(link_mode_badge("copy", fr).1, fr.settings_common_copied());
    }

    #[test]
    fn classifies_outgoing_vs_incoming_share_entries() {
        let entry = sample_history_entry("u-alice", "Alice");
        assert!(is_outgoing_share(
            &entry,
            ShareDirection::Outgoing,
            None,
            None
        ));
        assert!(!is_outgoing_share(
            &entry,
            ShareDirection::Incoming,
            Some("u-alice"),
            Some("Alice")
        ));
        assert!(is_outgoing_share(
            &entry,
            ShareDirection::All,
            Some("u-alice"),
            Some("other")
        ));
        assert!(!is_outgoing_share(
            &entry,
            ShareDirection::All,
            Some("u-bob"),
            Some("bob")
        ));
        assert!(is_outgoing_share(
            &entry,
            ShareDirection::All,
            None,
            Some("alice")
        ));
    }
}
