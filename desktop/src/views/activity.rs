//! Activity in the desktop app: the downloads of the server, the changes that wait for it, and the
//! music that was shared.

mod imports;
mod transfers;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use client_core::models::{DroppedSong, OutboxMutation, OutboxRow};
use client_core::{ShareDirection, ShareHistoryEntry, SoulbeetCore};
use dioxus::prelude::*;
use ui::{
    imports_tab_badge, use_i18n, use_list_title, use_player, use_playlist_imports, IconClock,
    IconDownload, IconLibrary, IconRefreshCw, SharedMusicMessage, StripTab, TabBadge, TabBadgeTone,
    TabStrip, TransfersStatus, Translator,
};

use self::imports::ServerImports;
pub use self::transfers::DesktopTransfersDrawer;
use self::transfers::ServerTransfers;
use crate::desktop_state::{use_desktop_studio, SyncUiStatus};
use crate::library_imports::DesktopImports;
use crate::playlist_imports::use_playlist_requests;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActivityTab {
    #[default]
    Transfers,
    Imports,
    Offline,
    History,
}

impl StripTab for ActivityTab {
    fn id(self) -> &'static str {
        match self {
            Self::Transfers => "transfers",
            Self::Imports => "imports",
            Self::Offline => "offline",
            Self::History => "history",
        }
    }

    fn label(self, t: Translator) -> &'static str {
        match self {
            Self::Transfers => t.activity_tab_transfers(),
            Self::Imports => t.activity_tab_imports(),
            Self::Offline => t.settings_desktop_activity_tab_offline(),
            Self::History => t.activity_tab_history(),
        }
    }

    fn icon(self) -> Element {
        match self {
            Self::Transfers => rsx! { IconDownload { size: 16 } },
            Self::Imports => rsx! { IconLibrary { size: 16 } },
            Self::Offline => rsx! { IconRefreshCw { size: 16 } },
            Self::History => rsx! { IconClock { size: 16 } },
        }
    }
}

impl ActivityTab {
    /// Whether its list comes over the live connection. When that is lost, it stands beside the title.
    fn is_live(self) -> bool {
        matches!(self, Self::Transfers | Self::Imports)
    }
}

/// The tabs, with how much waits behind each.
fn tabs(
    needs_attention: usize,
    active: usize,
    imports: Option<TabBadge>,
    sync: &SyncUiStatus,
) -> Vec<(ActivityTab, Option<TabBadge>)> {
    vec![
        (
            ActivityTab::Transfers,
            TabBadge::first([
                (needs_attention, TabBadgeTone::Attention),
                (active, TabBadgeTone::Active),
            ]),
        ),
        (ActivityTab::Imports, imports),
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
pub fn ActivityView(drawer_is_open: bool) -> Element {
    let t = use_i18n();
    let mut title = use_list_title();
    let mut studio = use_desktop_studio();
    let imports = use_context::<DesktopImports>();
    let server = studio.server.read().clone();
    let is_asked = server.base_url.is_some() && !server.offline_only;
    let playlists = use_playlist_imports(
        is_asked.then_some(server),
        studio.transfers_snapshot.read().lists,
        use_playlist_requests(),
    );
    let tab = (studio.activity_tab)();
    let (tabs, has_rows) = {
        let (active, needs_attention) = studio.transfer_counts();
        let imports = imports_tab_badge(imports.open_songs(), imports.unfinished(), playlists);
        let tabs = tabs(needs_attention, active, imports, &studio.sync_status.read());
        let has_downloads = !studio.transfers_snapshot.read().cards.is_empty();
        (tabs, has_downloads || !studio.acquire_rows().is_empty())
    };
    rsx! {
        div { class: "p-[24px] space-y-[32px] max-w-4xl mx-auto",
            header { class: "space-y-[16px]",
                div { class: "space-y-[4px]",
                    div { class: "flex items-center",
                        h2 {
                            class: "min-w-0 text-[24px] font-bold tracking-[-0.02em] leading-[1.2] text-beet-text-primary outline-none",
                            tabindex: "-1",
                            onmounted: move |e| title.set(Some(e.data())),
                            "{t.activity_title()}"
                        }
                        if tab.is_live() {
                            TransfersStatus {
                                title,
                                has_rows: has_rows && tab == ActivityTab::Transfers,
                                is_covered: drawer_is_open,
                                class: "ml-[12px]",
                            }
                        }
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
                // What is open in it stays open behind the other tabs.
                ServerTransfers { shown: tab == ActivityTab::Transfers, is_covered: drawer_is_open }
                match tab {
                    ActivityTab::Transfers => rsx! {},
                    ActivityTab::Imports => rsx! { ServerImports { playlists } },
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
const HEADING_ACTION: &str = "inline-flex items-center gap-[8px] h-[36px] px-[16px] shrink-0 rounded-full bg-beet-surface-high border border-beet-border-default text-[13px] font-medium whitespace-nowrap text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";

/// A change for the server, with the title and the artist of its song where the library knows it.
#[derive(Debug, Clone, PartialEq)]
struct Change {
    row: OutboxRow,
    song: Option<(String, String)>,
}

/// The changes the server refused for good, then those that wait for it.
async fn offline_changes(core: &SoulbeetCore) -> Vec<Change> {
    let mut rows = core.outbox().dead_lettered().await.unwrap_or_default();
    rows.extend(core.outbox().pending().await.unwrap_or_default());
    let ids: Vec<String> = rows.iter().map(|row| row.song_id.clone()).collect();
    let songs = core.get_tracks_by_ids(&ids).await.unwrap_or_default();
    // The library forgets a dropped song, also for the changes made to it before.
    let dropped: HashMap<String, DroppedSong> = (rows.iter())
        .filter_map(|row| Some((row.song_id.clone(), row.dropped_song()?)))
        .collect();
    (rows.into_iter())
        .map(|row| Change {
            song: (songs.iter())
                .find(|song| song.id == row.song_id)
                .map(|song| (song.title.clone(), song.artist_name.clone()))
                .or_else(|| {
                    let song = dropped.get(&row.song_id)?;
                    Some((song.title.clone(), song.artist.clone()))
                }),
            row,
        })
        .collect()
}

fn change_text(t: Translator, row: &OutboxRow) -> String {
    match serde_json::from_str(&row.payload_json) {
        Ok(OutboxMutation::Scrobble { .. }) => t.settings_desktop_activity_change_play().into(),
        Ok(OutboxMutation::Keep { .. }) => t.settings_desktop_activity_change_keep().into(),
        Ok(OutboxMutation::Drop { .. }) => t.settings_desktop_activity_change_drop().into(),
        Ok(OutboxMutation::Star { starred: true, .. }) => {
            t.settings_desktop_activity_change_favorite().into()
        }
        Ok(OutboxMutation::Star { starred: false, .. }) => {
            t.settings_desktop_activity_change_unfavorite().into()
        }
        Ok(OutboxMutation::Rate { rating: 0, .. }) => {
            t.settings_desktop_activity_change_unrated().into()
        }
        Ok(OutboxMutation::Rate { rating, .. }) => {
            t.settings_desktop_activity_change_rating(rating)
        }
        Err(_) => row.kind.clone(),
    }
}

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
        // Reload the list after each drain: a drain changes the counts, not the library.
        let sync = studio.sync_status.read();
        let _counts = (sync.pending_outbox_count, sync.dead_letter_count);
        async move {
            match core {
                Some(core) => offline_changes(&core).await,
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
    rows: Vec<Change>,
    sync: SyncUiStatus,
    can_sync: bool,
    on_sync: EventHandler,
    on_retry: EventHandler,
) -> Element {
    let t = use_i18n();
    let (failed, rows): (Vec<_>, Vec<_>) =
        rows.into_iter().partition(|change| change.row.dead_letter);
    rsx! {
        section { class: "space-y-[12px]",
            div { class: "flex items-center justify-between gap-[12px]",
                div { class: "space-y-[7px]",
                    h3 { class: HEADING, "{t.settings_desktop_activity_pending_offline_title()}" }
                    p { class: HINT, "{t.settings_desktop_activity_pending_offline_desc()}" }
                }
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
            if !failed.is_empty() {
                Changes { rows: failed }
            }
            if let Some(problem) = sync.problem {
                div { role: "alert", class: "space-y-[4px] text-[13px] leading-[1.45]",
                    p { class: "text-beet-crimson-text",
                        "{t.settings_desktop_activity_sync_unfinished()}"
                    }
                    p { class: "text-beet-text-secondary", {problem.text(t)} }
                }
            }
            if rows.is_empty() {
                if sync.problem.is_none() && sync.dead_letter_count == 0 {
                    p { class: "{CARD} p-[20px] {HINT}",
                        "{t.settings_desktop_activity_pending_offline_empty()}"
                    }
                }
            } else {
                Changes { rows }
            }
        }
    }
}

#[component]
fn Changes(rows: Vec<Change>) -> Element {
    let t = use_i18n();
    rsx! {
        ul { class: "{CARD} divide-y divide-beet-border-subtle",
            for Change { row , song } in rows {
                li {
                    key: "{row.seq}",
                    class: "px-[16px] py-[10px] flex items-center justify-between gap-[12px]",
                    div { class: "min-w-0 space-y-[4px] text-[12px] leading-[1.45] text-beet-text-secondary",
                        p { class: "text-[13px] font-medium text-beet-text-primary [overflow-wrap:anywhere]",
                            if let Some((title, _)) = &song { "{title}" } else { "{row.song_id}" }
                        }
                        p { class: "[overflow-wrap:anywhere]",
                            if let Some((_, artist)) = &song { "{artist} · " }
                            "{change_text(t, &row)}"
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
                        class: "{HEADING_ACTION}",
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
    use crate::desktop_state::SyncProblem;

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
        for (transfers, imports, sync, [first, second, offline]) in [
            ((0, 0), None, waiting(0, 0), [None, None, None]),
            (
                (2, 3),
                badge(1, Active),
                waiting(4, 0),
                [badge(2, Attention), badge(1, Active), badge(4, Active)],
            ),
            (
                (0, 3),
                badge(5, Attention),
                waiting(4, 1),
                [badge(3, Active), badge(5, Attention), badge(1, Error)],
            ),
        ] {
            let (attention, active) = transfers;
            assert_eq!(
                tabs(attention, active, imports, &sync),
                [
                    (ActivityTab::Transfers, first),
                    (ActivityTab::Imports, second),
                    (ActivityTab::Offline, offline),
                    (ActivityTab::History, None),
                ]
            );
        }
    }

    fn change(seq: i64, mutation: OutboxMutation, song: Option<(&str, &str)>) -> Change {
        let row = OutboxRow {
            seq,
            idempotency_key: format!("k{seq}"),
            kind: mutation.kind_name().into(),
            song_id: mutation.song_id().into(),
            payload_json: serde_json::to_string(&mutation).unwrap(),
            created_at: 0,
            attempts: 2,
            last_error: None,
            next_retry_at: 0,
            dead_letter: false,
        };
        let song = song.map(|(title, artist)| (title.into(), artist.into()));
        Change { row, song }
    }

    fn star(song_id: &str, starred: bool) -> OutboxMutation {
        OutboxMutation::Star {
            song_id: song_id.into(),
            starred,
            discovery_track_id: None,
        }
    }

    fn rate(song_id: &str, rating: u8) -> OutboxMutation {
        OutboxMutation::Rate {
            song_id: song_id.into(),
            rating,
            discovery_track_id: None,
        }
    }

    #[tokio::test]
    async fn offline_changes_name_a_song_that_was_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let config = crate::desktop_state::tests::test_client_config(dir.path());
        let core = SoulbeetCore::init(config).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO tracks (id, title, artist_name, album_name, updated_at)
                VALUES ('song-1', 'Amber', 'Cedar Falls', 'Home', 1);
             INSERT INTO discovery_tracks (id, song_id, artist, title, status, updated_at)
                VALUES ('found-2', 'song-2', 'Hollow Pines', 'Birch', 'pending', 1);",
        )
        .execute(core.pool())
        .await
        .unwrap();
        let drop = |song: &str, found: Option<&str>| OutboxMutation::Drop {
            song_id: song.into(),
            discovery_track_id: found.map(String::from),
            confirm_delete: true,
        };
        for mutation in [
            rate("song-1", 2),
            drop("song-1", None),
            drop("song-2", Some("found-2")),
            drop("song-3", None),
        ] {
            core.enqueue_mutation(mutation).await.unwrap();
        }
        assert!(core.get_track("song-1").await.unwrap().is_none());
        // As an earlier version kept it.
        let old = serde_json::to_string(&drop("song-4", None)).unwrap();
        sqlx::query(
            "INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at)
                VALUES ('old', 'drop', 'song-4', ?, 1)",
        )
        .bind(old)
        .execute(core.pool())
        .await
        .unwrap();

        let amber = Some(("Amber".to_string(), "Cedar Falls".to_string()));
        let birch = Some(("Birch".to_string(), "Hollow Pines".to_string()));
        let changes = offline_changes(&core).await;
        let t = Translator(ui::Locale::De);
        let said: Vec<_> = (changes.iter())
            .map(|change| (change_text(t, &change.row), change.song.clone()))
            .collect();
        let dropped = t.settings_desktop_activity_change_drop().to_string();
        assert_eq!(
            said,
            [
                (t.settings_desktop_activity_change_rating(2), amber.clone()),
                (dropped.clone(), amber),
                (dropped.clone(), birch),
                (dropped.clone(), None),
                (dropped, None),
            ]
        );
    }

    #[test]
    fn offline_changes_name_their_song_and_what_was_done_to_it() {
        fn page() -> Element {
            let refused = |mut change: Change| {
                change.row.dead_letter = true;
                change
            };
            let rows = vec![
                refused(change(1, rate("song-1", 4), Some(("Amber", "Cedar Falls")))),
                change(2, star("song-2", false), Some(("Birch", "Cedar Falls"))),
                change(3, star("song-3", true), None),
            ];
            use_context_provider(|| Signal::new(ui::Locale::De));
            rsx! { ChangeList { rows, sync: waiting(2, 1), can_sync: true, on_sync: |()| {}, on_retry: |()| {} } }
        }
        let mut dom = VirtualDom::new(page);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let de = Translator(ui::Locale::De);
        let at = |text: &str| html.find(text).unwrap_or_else(|| panic!("{text}: {html}"));
        // The one the server refused stands under its count, before those that wait.
        assert!(at(&de.downloads_batch_failed(1)) < at("Amber"));
        assert!(at("Amber") < at("Birch"));
        at(&format!(
            "Cedar Falls · {}",
            de.settings_desktop_activity_change_rating(4)
        ));
        at(&format!(
            "Cedar Falls · {}",
            de.settings_desktop_activity_change_unfavorite()
        ));
        // Only a song the library does not know is named by its id.
        at("song-3");
        assert!(!html.contains("song-1") && !html.contains("song-2"));
        assert!(!html.contains(">star<") && !html.contains(">rate<"));
    }

    #[test]
    fn a_change_that_failed_says_so_in_plain_words_only() {
        fn page() -> Element {
            let mut row = change(1, star("song-1", true), None);
            row.row.last_error = Some("502 Bad Gateway".into());
            let sync = SyncUiStatus {
                problem: Some(SyncProblem::Unreachable),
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
        assert!(html.contains(de.errors_server_unreachable()));
        assert!(!html.contains("502 Bad Gateway"), "{html}");
    }

    #[test]
    fn a_lost_connection_stands_beside_the_title_of_downloads_and_of_imports() {
        let live = [ActivityTab::Transfers, ActivityTab::Imports, ActivityTab::Offline, ActivityTab::History]
            .map(ActivityTab::is_live);
        assert_eq!(live, [true, true, false, false]);
    }

    #[test]
    fn all_is_synced_only_when_nothing_failed() {
        fn page(sync: SyncUiStatus) -> Element {
            rsx! { ChangeList { rows: vec![], sync, can_sync: true, on_sync: |()| {}, on_retry: |()| {} } }
        }
        let unfinished = SyncUiStatus {
            problem: Some(SyncProblem::Unknown),
            ..waiting(0, 0)
        };
        let en = Translator(ui::Locale::En);
        let is_synced = en.settings_desktop_activity_pending_offline_empty();
        for (sync, says_so) in [
            (waiting(0, 0), true),
            (waiting(0, 1), false),
            (unfinished, false),
        ] {
            let mut dom = VirtualDom::new_with_props(page, sync);
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            assert_eq!(html.contains(is_synced), says_so, "{html}");
            assert!(html.matches("Try again").count() < 2, "one hint: {html}");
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
