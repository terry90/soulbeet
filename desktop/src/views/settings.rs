//! Desktop Studio Activity (Server Transfers, Match Picker, Offline Sync Queue, Shared Music)
//! and personal settings.

mod discovery;

use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use client_core::{
    EndlessSettings, EndlessSync, ShareDirection, ShareHistoryEntry, TransferGroup,
    TransferSnapshot, TransferState,
};
use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchCandidate, MatchChoices};
use shared::endless::EndlessFeel;
use ui::{
    use_player, DiscardAnswer, DiscardRequests, DiscardReview, DiscardTarget, IconActivity,
    IconCheck, IconChevronDown, IconChevronUp, IconDownload, IconLoader, IconLogOut,
    IconMoreHorizontal, IconPictureInPicture2, IconRefreshCw, IconShare2, IconShieldAlert,
    IconTrash2, IconX, MenuTriggerRef, StudioMenu,
};

use crate::audio_mpv::ReplayGainMode;
use crate::desktop_state::{use_desktop_studio, StorageSave};

pub(crate) fn transfer_state_pill(state: TransferState) -> &'static str {
    match state {
        TransferState::InLibrary => {
            "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text"
        }
        TransferState::NeedsMatch => "bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
        TransferState::Failed => {
            "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text"
        }
        TransferState::Downloading | TransferState::Organizing => {
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text"
        }
        TransferState::Queued | TransferState::Cancelled => {
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary"
        }
    }
}

pub(crate) fn transfer_state_label(state: TransferState, t: ui::Translator) -> &'static str {
    match state {
        TransferState::Queued => t.downloads_state_queued(),
        TransferState::Downloading => t.downloads_state_downloading(),
        TransferState::Organizing => t.downloads_state_organizing(),
        TransferState::InLibrary => t.downloads_state_in_library(),
        TransferState::NeedsMatch => t.downloads_state_needs_match(),
        TransferState::Failed => t.downloads_state_failed(),
        TransferState::Cancelled => t.downloads_state_cancelled(),
    }
}

pub(crate) fn transfer_group_status_label(
    group: &TransferGroup,
    t: ui::Translator,
) -> &'static str {
    if group.needs_attention_count > 0 {
        t.downloads_state_needs_match()
    } else if group.active_count > 0 {
        t.downloads_state_in_progress()
    } else if group.completed_count == group.total_count && group.total_count > 0 {
        t.downloads_state_in_library()
    } else if group.items.iter().any(|i| i.state == TransferState::Failed) {
        t.downloads_state_failed()
    } else if !group.items.is_empty()
        && group
            .items
            .iter()
            .all(|i| i.state == TransferState::Cancelled)
    {
        t.downloads_state_cancelled()
    } else {
        t.downloads_state_queued()
    }
}

/// Heads the transfers that are over. Clearing them is about the list only.
#[component]
fn CompletedHeading(history: Vec<String>, on_clear: EventHandler<Vec<String>>) -> Element {
    let t = ui::use_i18n();
    let count = history.len();
    rsx! {
        div { class: "pt-3 space-y-1",
            div { class: "flex flex-wrap items-center justify-between gap-x-3 gap-y-2",
                h4 { class: "text-[15px] font-semibold text-beet-text-primary",
                    "{t.downloads_state_completed()}"
                }
                if count > 0 {
                    button {
                        r#type: "button",
                        class: "inline-flex items-center justify-center min-h-11 px-4 rounded-full border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                        onclick: move |_| on_clear.call(history.clone()),
                        "{t.downloads_clear_history_n(count)}"
                    }
                }
            }
            if count > 0 {
                p { class: "text-[13px] text-beet-text-secondary", "{t.downloads_clear_history_hint()}" }
            }
        }
    }
}

#[component]
fn KeptDownloadMenu(title: String, on_discard: EventHandler) -> Element {
    let t = ui::use_i18n();
    let mut open = use_signal(|| false);
    let mut trigger = use_signal(|| None::<MenuTriggerRef>);
    rsx! {
        div { class: "relative shrink-0",
            button {
                r#type: "button",
                aria_haspopup: "menu",
                aria_expanded: if open() { "true" } else { "false" },
                aria_label: t.track_row_actions_for(&title),
                title: t.track_row_actions_for(&title),
                class: "size-11 rounded-full inline-flex items-center justify-center bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer",
                onmounted: move |e| trigger.set(Some(MenuTriggerRef(e.data()))),
                onclick: move |_| open.toggle(),
                IconMoreHorizontal { size: 16 }
            }
            if open() {
                StudioMenu {
                    aria_label: t.track_row_actions_for(&title),
                    trigger_el: trigger(),
                    on_close: move |_| open.set(false),
                    button {
                        r#type: "button",
                        role: "menuitem",
                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] min-h-11 text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors",
                        onclick: move |_| {
                            open.set(false);
                            spawn(async move {
                                // The review gives focus back to where it was.
                                if let Some(MenuTriggerRef(trigger)) = trigger() {
                                    let _ = trigger.set_focus(true).await;
                                }
                                on_discard.call(());
                            });
                        },
                        IconTrash2 { size: 14 }
                        span { "{t.downloads_discard_files()}" }
                    }
                }
            }
        }
    }
}

pub(crate) fn format_transfer_speed(bps: f64, locale: soulbeet_i18n::Locale) -> Option<String> {
    if bps <= 0.0 {
        return None;
    }
    let formatted = soulbeet_i18n::format::format_bytes(locale, bps.round().max(1.0) as u64);
    let per_sec = match locale {
        soulbeet_i18n::Locale::Ru => "с",
        _ => "s",
    };
    Some(format!("{formatted}/{per_sec}"))
}

fn format_match_percent(per_mille: u16) -> String {
    format!("{}.{}%", per_mille / 10, per_mille % 10)
}

fn candidate_summary_line(c: &MatchCandidate, t: ui::Translator) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(ref album) = c.album {
        if !album.trim().is_empty() {
            parts.push(album.clone());
        }
    }
    if let Some(year) = c.year {
        parts.push(year.to_string());
    }
    if let Some(ref country) = c.country {
        if !country.trim().is_empty() {
            parts.push(country.clone());
        }
    }
    if let Some(fit) = c.tracks {
        parts.push(t.downloads_picker_matched_of(fit.total as u64, fit.matched));
    }
    parts.join(" · ")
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
    let t = ui::use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let has_server = studio.has_soulbeet_server();
    let sync_st = studio.sync_status.read().clone();

    let pending_rows = use_resource(move || {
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

    // Shared Music History state
    let mut share_direction = use_signal(|| ShareDirection::All);
    let mut share_loaded_direction = use_signal(|| None::<ShareDirection>);
    let mut share_entries = use_signal(Vec::<ShareHistoryEntry>::new);
    let mut share_loading = use_signal(|| false);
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
            share_loading.set(false);
            share_error.set(None);
            return;
        }
        if offline {
            share_loading.set(false);
            share_error.set(None);
            return;
        }

        if *share_loaded_direction.peek() != Some(dir) {
            share_entries.set(Vec::new());
            share_loaded_direction.set(None);
        }
        share_loading.set(true);
        share_error.set(None);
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

    let rows = pending_rows.read().clone().unwrap_or_default();
    let transfers_snap: TransferSnapshot = studio.transfers_snapshot.read().clone();
    let current_user_id = studio.current_user_id();
    let current_username = studio.current_username();

    // Collapsible album transfer cards & inline Match Picker state
    let mut expanded_groups = use_signal(HashSet::<String>::new);
    let mut picker_group_id = use_signal(|| None::<String>);
    let mut picker_item_key = use_signal(|| None::<String>);
    let mut picker_loading = use_signal(|| false);
    let mut picker_error = use_signal(|| None::<String>);
    let mut picker_choices = use_signal(|| None::<MatchChoices>);
    let mut picker_mb_input = use_signal(String::new);

    // The groups that are over come last, under the way to clear their songs.
    let first_over = (transfers_snap.groups.iter())
        .position(|group| group.needs_attention_count == 0 && group.active_count == 0)
        .unwrap_or(transfers_snap.groups.len());
    let history: Vec<String> = (transfers_snap.items.iter())
        .filter(|item| item.can_clear)
        .map(|item| item.item.clone())
        .collect();
    let mut transfer_list = use_signal(|| None::<Rc<MountedData>>);
    // The buttons that take rows off the list go with them.
    let focus_list = move || {
        ui::restore_focus_to_trigger(transfer_list.peek().clone().map(MenuTriggerRef));
    };
    let clear_history = use_callback(move |items: Vec<String>| {
        studio.clear_transfer_history(items);
        focus_list();
    });
    let mut reviewing = use_signal(|| None::<DiscardTarget>);
    let discard_requests = DiscardRequests {
        preview: use_callback(move |item| -> DiscardAnswer {
            Box::pin(studio.preview_discard(item))
        }),
        discard: use_callback(move |(item, scope)| -> DiscardAnswer {
            Box::pin(studio.discard_downloads(item, scope))
        }),
    };

    rsx! {
        if let Some(target) = reviewing() {
            DiscardReview {
                target,
                requests: discard_requests,
                on_close: move |_| reviewing.set(None),
            }
        }
        div { class: "p-6 space-y-6 max-w-4xl mx-auto",
            div { class: "flex flex-wrap items-center justify-between gap-3",
                div { class: "min-w-0 flex-1",
                    h2 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary",
                        "{t.settings_desktop_activity_title()}"
                    }
                    p { class: "text-[13px] text-beet-text-secondary mt-0.5",
                        "{t.settings_desktop_activity_subtitle()}"
                    }
                }
                button {
                    r#type: "button",
                    disabled: offline_only,
                    class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-surface border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none text-[12px] font-medium whitespace-nowrap shrink-0 cursor-pointer",
                    onclick: move |_| studio.drain_outbox_bg(),
                    IconRefreshCw { size: 14 }
                    span { "{t.settings_desktop_activity_sync_changes()}" }
                }
            }

            // Status Summary Cards
            div { class: "grid grid-cols-2 sm:grid-cols-4 gap-3",
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4",
                    p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary", "{t.downloads_active_transfers()}" }
                    p { class: "text-[24px] font-bold text-beet-text-primary mt-1 tabular-nums-mono", "{transfers_snap.active_count}" }
                }
                div {
                    class: if transfers_snap.needs_attention_count > 0 {
                        "rounded-[12px] bg-beet-gold-surface border border-beet-gold/35 p-4"
                    } else {
                        "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4"
                    },
                    p {
                        class: if transfers_snap.needs_attention_count > 0 {
                            "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-gold"
                        } else {
                            "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary"
                        },
                        "{t.activity_badge_attention()}"
                    }
                    p {
                        class: if transfers_snap.needs_attention_count > 0 {
                            "text-[24px] font-bold text-beet-gold mt-1 tabular-nums-mono"
                        } else {
                            "text-[24px] font-bold text-beet-text-primary mt-1 tabular-nums-mono"
                        },
                        "{transfers_snap.needs_attention_count}"
                    }
                }
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4",
                    p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary", "{t.settings_desktop_activity_pending_sync()}" }
                    p { class: "text-[24px] font-bold text-beet-text-primary mt-1 tabular-nums-mono", "{sync_st.pending_outbox_count}" }
                    if sync_st.dead_letter_count > 0 {
                        p { class: "text-[11px] text-beet-crimson-text mt-0.5 tabular-nums-mono",
                            "{t.downloads_batch_failed(sync_st.dead_letter_count)}"
                        }
                    }
                }
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4",
                    p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary", "{t.settings_desktop_activity_server_connection()}" }
                    p {
                        class: if sync_st.connect_online || transfers_snap.connected {
                            "text-[18px] font-bold text-beet-leaf-text mt-1.5"
                        } else {
                            "text-[18px] font-bold text-beet-text-tertiary mt-1.5"
                        },
                        if sync_st.connect_online || transfers_snap.connected { "{t.settings_status_connected()}" } else { "{t.settings_desktop_activity_offline_local()}" }
                    }
                }
            }

            if let Some(ref err) = sync_st.last_error {
                div { class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[13px] text-beet-crimson-text",
                    "{err}"
                }
            }

            // Server Transfers Section (Live `/api/downloads/updates` + Match Picker)
            section { class: "space-y-3",
                div { class: "flex flex-wrap items-center justify-between gap-2",
                    div { class: "flex flex-wrap items-center gap-2",
                        IconDownload { size: 16, class: "text-beet-leaf-text".to_string() }
                        h3 { class: "text-[18px] font-semibold text-beet-text-primary",
                            "{t.settings_desktop_activity_server_transfers()}"
                        }
                        if transfers_snap.connected {
                            span { class: "px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text tabular-nums-mono text-[10px] font-semibold uppercase whitespace-nowrap shrink-0",
                                "{t.settings_desktop_activity_live_badge()}"
                            }
                        }
                        if transfers_snap.needs_attention_count > 0 {
                            span { class: "inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/35 text-beet-gold tabular-nums-mono text-[10px] font-semibold uppercase whitespace-nowrap shrink-0",
                                IconShieldAlert { size: 12 }
                                span { "{t.downloads_needs_attention_n(transfers_snap.needs_attention_count)}" }
                            }
                        }
                    }
                }

                if !has_server {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                        "{t.settings_desktop_activity_connect_transfers_hint()}"
                    }
                } else if offline_only {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                        "{t.settings_desktop_activity_offline_transfers_hint()}"
                    }
                } else if transfers_snap.groups.is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center text-[13px] text-beet-text-tertiary",
                        "{t.settings_desktop_activity_no_transfers()}"
                    }
                } else {
                    div {
                        class: "space-y-3 outline-none",
                        tabindex: "-1",
                        "data-focus-list": "",
                        onmounted: move |e| transfer_list.set(Some(e.data())),
                        for (nth, group) in transfers_snap.groups.iter().enumerate() {
                            {
                                let group: &TransferGroup = group;
                                let gid = group.group_id.clone();
                                let gid_toggle = gid.clone();
                                let is_expanded = expanded_groups.read().contains(&gid)
                                    || group.items.len() <= 2
                                    || group.needs_attention_count > 0;
                                let is_picker_open = picker_group_id().as_deref() == Some(gid.as_str());
                                let pct_int = group.progress.round().clamp(0.0, 100.0) as u32;
                                let pill_cls = if group.needs_attention_count > 0 {
                                    "bg-beet-gold-surface border-beet-gold/35 text-beet-gold"
                                } else if group.active_count > 0 {
                                    "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text"
                                } else if group.completed_count == group.total_count && group.total_count > 0 {
                                    "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text"
                                } else {
                                    "bg-beet-surface-high border-beet-border-default text-beet-text-secondary"
                                };
                                let group_status_label = transfer_group_status_label(group, t);
                                let match_item_for_btn = group.match_item_key.clone();
                                let gid_for_picker = gid.clone();
                                let discard_target = group.discard_item_key.clone().map(|item| DiscardTarget {
                                    item,
                                    title: group.title.clone(),
                                });
                                let dismissable: Vec<String> = group
                                    .items
                                    .iter()
                                    .filter(|i| group.can_dismiss && i.can_dismiss)
                                    .map(|i| i.item.clone())
                                    .collect();
                                rsx! {
                                    Fragment { key: "tr-grp-{gid}",
                                    if nth == first_over {
                                        CompletedHeading { history: history.clone(), on_clear: clear_history }
                                    }
                                    div {
                                        class: if group.needs_attention_count > 0 {
                                            "rounded-[12px] bg-beet-surface border border-beet-gold/35"
                                        } else {
                                            "rounded-[12px] bg-beet-surface border border-beet-border-subtle"
                                        },
                                        // Group Card Header
                                        div { class: "p-4 space-y-2.5",
                                            div { class: "flex flex-wrap items-start justify-between gap-3",
                                                div { class: "min-w-0 flex-1 space-y-1",
                                                    div { class: "flex flex-wrap items-center gap-2",
                                                        p { class: "text-[14px] font-semibold text-beet-text-primary truncate",
                                                            "{group.label}"
                                                        }
                                                        span { class: "px-2.5 py-0.5 rounded-full border text-[11px] font-medium whitespace-nowrap shrink-0 {pill_cls}",
                                                            "{group_status_label}"
                                                        }
                                                    }
                                                    p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                        "{t.settings_desktop_activity_group_progress(group.total_count as u64, group.completed_count, pct_int)}"
                                                    }
                                                }
                                                div { class: "flex flex-wrap items-center gap-1.5 shrink-0",
                                                    if let Some(match_key) = match_item_for_btn {
                                                        button {
                                                            r#type: "button",
                                                            class: "inline-flex items-center gap-1 h-8 px-3 rounded-full bg-beet-gold-surface border border-beet-gold/35 text-beet-gold hover:bg-beet-gold/15 text-[12px] font-semibold whitespace-nowrap shrink-0 cursor-pointer",
                                                            onclick: move |_| {
                                                                if picker_group_id.peek().as_deref() == Some(gid_for_picker.as_str()) {
                                                                    picker_group_id.set(None);
                                                                    picker_item_key.set(None);
                                                                    picker_choices.set(None);
                                                                    picker_error.set(None);
                                                                    picker_loading.set(false);
                                                                    return;
                                                                }
                                                                let key = match_key.clone();
                                                                let expected_key = key.clone();
                                                                picker_group_id.set(Some(gid_for_picker.clone()));
                                                                picker_item_key.set(Some(key.clone()));
                                                                picker_choices.set(None);
                                                                picker_error.set(None);
                                                                picker_mb_input.set(String::new());
                                                                picker_loading.set(true);
                                                                spawn(async move {
                                                                    let result = studio.fetch_transfer_match_choices(key).await;
                                                                    if picker_item_key.peek().as_deref()
                                                                        != Some(expected_key.as_str())
                                                                    {
                                                                        return;
                                                                    }
                                                                    match result {
                                                                        Ok(choices) => {
                                                                            picker_choices.set(Some(choices));
                                                                            picker_error.set(None);
                                                                        }
                                                                        Err(err) => {
                                                                            picker_error.set(Some(err));
                                                                        }
                                                                    }
                                                                    picker_loading.set(false);
                                                                });
                                                            },
                                                            IconShieldAlert { size: 13 }
                                                            span {
                                                                if is_picker_open { "{t.settings_desktop_activity_hide_match_picker()}" } else { "{t.settings_desktop_activity_choose_match()}" }
                                                            }
                                                        }
                                                    }
                                                    if let Some(target) = discard_target {
                                                        KeptDownloadMenu {
                                                            title: target.title.clone(),
                                                            on_discard: move |_| reviewing.set(Some(target.clone())),
                                                        }
                                                    }
                                                    if !dismissable.is_empty() {
                                                        button {
                                                            r#type: "button",
                                                            class: "inline-flex items-center h-11 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium whitespace-nowrap shrink-0 cursor-pointer",
                                                            onclick: move |_| {
                                                                studio.dismiss_transfers(dismissable.clone());
                                                                focus_list();
                                                            },
                                                            "{t.downloads_dismiss()}"
                                                        }
                                                    }
                                                    if group.items.len() > 2 && group.needs_attention_count == 0 {
                                                        button {
                                                            r#type: "button",
                                                            class: "w-8 h-8 rounded-full inline-flex items-center justify-center bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer",
                                                            onclick: move |_| {
                                                                let mut set = expanded_groups.write();
                                                                if !set.remove(&gid_toggle) {
                                                                    set.insert(gid_toggle.clone());
                                                                }
                                                            },
                                                            if is_expanded {
                                                                IconChevronUp { size: 14 }
                                                            } else {
                                                                IconChevronDown { size: 14 }
                                                            }
                                                        }
                                                    }
                                                }
                                            }

                                            // Progress bar
                                            div { class: "h-1.5 rounded-full bg-beet-surface-high overflow-hidden",
                                                div {
                                                    class: if group.needs_attention_count > 0 {
                                                        "h-full bg-beet-gold transition-all"
                                                    } else if group.completed_count == group.total_count && group.total_count > 0 {
                                                        "h-full bg-beet-leaf-solid transition-all"
                                                    } else {
                                                        "h-full bg-beet-accent transition-all"
                                                    },
                                                    style: "width: {pct_int}%",
                                                }
                                            }
                                        }

                                        // Inline Match Picker Panel
                                        if is_picker_open {
                                            if let Some(active_item) = picker_item_key() {
                                                {
                                                    let item_for_asis = active_item.clone();
                                                    let item_for_mb = active_item.clone();
                                                    rsx! {
                                                        div { class: "px-4 py-3.5 bg-beet-surface-low border-t border-beet-gold/30 space-y-3",
                                                            div { class: "flex flex-wrap items-center justify-between gap-2",
                                                                div { class: "min-w-0 flex-1",
                                                                    p { class: "text-[13px] font-semibold text-beet-text-primary",
                                                                        "{t.settings_desktop_activity_match_picker_title()}"
                                                                    }
                                                                    p { class: "text-[11px] text-beet-text-secondary",
                                                                        "{t.settings_desktop_activity_match_picker_desc()}"
                                                                    }
                                                                }
                                                                button {
                                                                    r#type: "button",
                                                                    class: "h-7 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 text-[11px] font-medium whitespace-nowrap shrink-0 cursor-pointer",
                                                                    onclick: move |_| {
                                                                        studio.resolve_transfer_match(item_for_asis.clone(), ImportChoice::AsIs);
                                                                        picker_group_id.set(None);
                                                                        picker_item_key.set(None);
                                                                    },
                                                                    "{t.downloads_import_as_is()}"
                                                                }
                                                            }

                                                            if picker_loading() {
                                                                div { class: "flex items-center gap-2 text-[12px] text-beet-text-tertiary py-2",
                                                                    IconLoader { size: 14 }
                                                                    span { "{t.settings_desktop_activity_loading_matches()}" }
                                                                }
                                                            } else if let Some(ref err) = picker_error() {
                                                                p { class: "text-[12px] text-beet-crimson-text",
                                                                    "{t.settings_desktop_activity_load_matches_error(err)}"
                                                                }
                                                            } else if let Some(ref choices) = picker_choices() {
                                                                if choices.candidates.is_empty() {
                                                                    p { class: "text-[12px] text-beet-text-secondary",
                                                                        "{t.settings_desktop_activity_no_candidates()}"
                                                                    }
                                                                } else {
                                                                    div { class: "space-y-2",
                                                                        for cand in choices.candidates.iter().take(6) {
                                                                            {
                                                                                let ds = cand.data_source.clone();
                                                                                let cid = cand.id.clone();
                                                                                let item_for_cand = active_item.clone();
                                                                                let summary = candidate_summary_line(cand, t);
                                                                                let pct = format_match_percent(cand.per_mille);
                                                                                rsx! {
                                                                                    div {
                                                                                        key: "cand-{ds}-{cid}",
                                                                                        class: "p-2.5 rounded-[10px] bg-beet-surface border border-beet-border-subtle flex items-center justify-between gap-3",
                                                                                        div { class: "min-w-0 flex-1",
                                                                                            p { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                                                                "{cand.artist} - {cand.title}"
                                                                                            }
                                                                                            if !summary.is_empty() {
                                                                                                p { class: "text-[11px] text-beet-text-secondary truncate",
                                                                                                    "{summary}"
                                                                                                }
                                                                                            }
                                                                                            if !cand.differs.is_empty() {
                                                                                                p { class: "text-[11px] text-beet-text-tertiary truncate",
                                                                                                    "{t.downloads_picker_differs(cand.differs.join(\", \"))}"
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                        div { class: "flex items-center gap-2 shrink-0",
                                                                                            span { class: "tabular-nums-mono text-[11px] font-semibold text-beet-leaf-text",
                                                                                                "{pct}"
                                                                                            }
                                                                                            button {
                                                                                                r#type: "button",
                                                                                                class: "inline-flex items-center gap-1 h-7 px-3 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[11px] font-semibold whitespace-nowrap shrink-0 cursor-pointer",
                                                                                                onclick: move |_| {
                                                                                                    studio.resolve_transfer_match(
                                                                                                        item_for_cand.clone(),
                                                                                                        ImportChoice::Candidate {
                                                                                                            data_source: ds.clone(),
                                                                                                            id: cid.clone(),
                                                                                                        },
                                                                                                    );
                                                                                                    picker_group_id.set(None);
                                                                                                    picker_item_key.set(None);
                                                                                                },
                                                                                                IconCheck { size: 12 }
                                                                                                span { "{t.settings_desktop_activity_use_match()}" }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                            }

                                                            // MusicBrainz direct ID / URL input
                                                            div { class: "flex items-center gap-2 pt-1",
                                                                input {
                                                                    r#type: "text",
                                                                    value: "{picker_mb_input}",
                                                                    placeholder: "{t.settings_desktop_activity_mb_placeholder()}",
                                                                    class: "flex-1 h-8 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] text-beet-text-primary placeholder:text-beet-text-tertiary outline-none focus:border-beet-leaf-solid",
                                                                    oninput: move |evt| picker_mb_input.set(evt.value()),
                                                                }
                                                                button {
                                                                    r#type: "button",
                                                                    disabled: picker_mb_input().trim().is_empty(),
                                                                    class: "h-8 px-3 rounded-[8px] bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text text-[12px] font-semibold whitespace-nowrap shrink-0 cursor-pointer disabled:opacity-40 disabled:cursor-not-allowed",
                                                                    onclick: move |_| {
                                                                        let query = picker_mb_input.peek().trim().to_string();
                                                                        if !query.is_empty() {
                                                                            studio.resolve_transfer_match(
                                                                                item_for_mb.clone(),
                                                                                ImportChoice::MusicBrainz(query),
                                                                            );
                                                                            picker_mb_input.set(String::new());
                                                                            picker_group_id.set(None);
                                                                            picker_item_key.set(None);
                                                                        }
                                                                    },
                                                                    "{t.settings_desktop_activity_apply_link()}"
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }

                                        // Track rows inside group
                                        if is_expanded {
                                            div { class: "divide-y divide-beet-border-subtle border-t border-beet-border-subtle",
                                                for item in group.items.iter() {
                                                    {
                                                        let item_pill = transfer_state_pill(item.state);
                                                        let item_status_label = transfer_state_label(item.state, t);
                                                        let item_id = item.id.clone();
                                                        let item_src = item.source.clone();
                                                        let item_backend = item.backend.clone();
                                                        let speed_str = format_transfer_speed(item.speed_bps, t.locale());
                                                        let pct_item = item.progress.round().clamp(0.0, 100.0) as u32;
                                                        rsx! {
                                                            div {
                                                                key: "tr-item-{item.item}",
                                                                class: "px-4 py-2.5 flex items-center justify-between gap-3 text-[12px]",
                                                                div { class: "min-w-0 flex-1",
                                                                    p { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                                        "{item.title}"
                                                                    }
                                                                    div { class: "flex flex-wrap items-center gap-2 text-[11px] text-beet-text-tertiary mt-0.5",
                                                                        if !item.artist.is_empty() {
                                                                            span { "{item.artist}" }
                                                                        }
                                                                        if item.is_active {
                                                                            span { class: "tabular-nums-mono", "{pct_item}%" }
                                                                        }
                                                                        if let Some(spd) = speed_str {
                                                                            span { class: "tabular-nums-mono", "{spd}" }
                                                                        }
                                                                    }
                                                                    if let Some(ref err) = item.error {
                                                                        p { class: "text-[11px] text-beet-crimson-text mt-0.5",
                                                                            "{err}"
                                                                        }
                                                                    }
                                                                }
                                                                div { class: "flex items-center gap-2 shrink-0",
                                                                    span { class: "px-2 py-0.5 rounded-full border text-[10px] font-semibold whitespace-nowrap shrink-0 {item_pill}",
                                                                        "{item_status_label}"
                                                                    }
                                                                    if item.can_cancel {
                                                                        button {
                                                                            r#type: "button",
                                                                            title: "{t.settings_desktop_activity_cancel_transfer()}",
                                                                            class: "inline-flex items-center gap-1 h-7 px-2.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-crimson-text text-[11px] whitespace-nowrap shrink-0 cursor-pointer",
                                                                            onclick: move |_| studio.cancel_server_transfer(item_id.clone(), item_src.clone(), item_backend.clone()),
                                                                            IconX { size: 12 }
                                                                            span { "{t.settings_cancel()}" }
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
                        if first_over == transfers_snap.groups.len() && !history.is_empty() {
                            CompletedHeading { history: history.clone(), on_clear: clear_history }
                        }
                    }
                }
            }

            // Pending Offline Sync Queue List
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle overflow-hidden",
                div { class: "px-4 py-3 border-b border-beet-border-subtle flex items-center gap-2",
                    IconActivity { size: 15, class: "text-beet-leaf-text".to_string() }
                    span { class: "text-[13px] font-semibold text-beet-text-primary", "{t.settings_desktop_activity_pending_offline_title()}" }
                }
                if rows.is_empty() {
                    div { class: "p-6 text-center text-[13px] text-beet-text-tertiary",
                        "{t.settings_desktop_activity_pending_offline_empty()}"
                    }
                } else {
                    div { class: "divide-y divide-beet-border-subtle",
                        for row in rows.iter() {
                            div {
                                key: "ob-{row.seq}",
                                class: "px-4 py-2.5 flex items-center justify-between gap-3 text-[12px]",
                                div { class: "min-w-0",
                                    span { class: "px-1.5 py-0.5 rounded bg-beet-accent-surface text-beet-accent-text tabular-nums-mono text-[10px] font-semibold uppercase mr-2",
                                        "{row.kind}"
                                    }
                                    span { class: "tabular-nums-mono text-beet-text-primary", "{row.song_id}" }
                                    if let Some(ref err) = row.last_error {
                                        p { class: "text-[11px] text-beet-crimson-text truncate mt-0.5", "{err}" }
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

            // Shared Music History
            section { class: "space-y-3",
                div { class: "flex flex-wrap items-center justify-between gap-2",
                    div { class: "flex items-center gap-2",
                        IconShare2 { size: 16, class: "text-beet-leaf-text".to_string() }
                        h2 { class: "text-[18px] font-semibold text-beet-text-primary",
                            "{t.share_shared_music()}"
                        }
                        if has_server && !offline_only && !share_entries.read().is_empty() {
                            span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                "{share_entries.read().len()}"
                            }
                        }
                    }
                    div { class: "flex flex-wrap items-center gap-2",
                        div { class: "inline-flex items-center gap-1 p-0.5 rounded-full bg-beet-surface-low border border-beet-border-subtle",
                            for (dir, dir_key, label) in [
                                (ShareDirection::All, "all", t.search_filter_all()),
                                (ShareDirection::Incoming, "in", t.activity_share_received()),
                                (ShareDirection::Outgoing, "out", t.activity_share_sent()),
                            ] {
                                {
                                    let active = share_direction() == dir;
                                    let cls = if active {
                                        "bg-beet-accent-surface border-beet-accent/40 text-beet-accent-text"
                                    } else {
                                        "border-transparent text-beet-text-secondary hover:text-beet-text-primary"
                                    };
                                    rsx! {
                                        button {
                                            key: "share-dir-{dir_key}",
                                            r#type: "button",
                                            class: "h-7 px-3 rounded-full border text-[12px] font-medium whitespace-nowrap transition-colors cursor-pointer {cls}",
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
                            }
                        }
                        button {
                            r#type: "button",
                            disabled: share_loading() || offline_only || !has_server,
                            class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary hover:text-beet-text-primary whitespace-nowrap shrink-0 cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                            onclick: move |_| {
                                let next = share_reload_nonce.peek().wrapping_add(1);
                                share_reload_nonce.set(next);
                            },
                            IconRefreshCw { size: 13 }
                            span { "{t.settings_common_refresh()}" }
                        }
                    }
                }

                if !has_server {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                        "{t.settings_desktop_activity_connect_shares_hint()}"
                    }
                } else if offline_only {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                        "{t.settings_desktop_activity_offline_shares_hint()}"
                    }
                } else if let Some(err) = share_error() {
                    div { class: "rounded-[12px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-4 text-[13px] text-beet-crimson-text",
                        "{t.activity_err_load_shares(&err)}"
                    }
                } else if share_loading() && share_entries.read().is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                        IconLoader { size: 14 }
                        span { "{t.activity_loading_shares()}" }
                    }
                } else if share_entries.read().is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                        match share_direction() {
                            ShareDirection::All => t.activity_no_shares_all(),
                            ShareDirection::Incoming => t.activity_no_shares_received(),
                            ShareDirection::Outgoing => t.activity_no_shares_sent(),
                        }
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
}

fn desktop_replaygain_label(mode: ReplayGainMode, t: ui::Translator) -> &'static str {
    match mode {
        ReplayGainMode::Track => t.settings_audio_rg_track(),
        ReplayGainMode::Album => t.settings_audio_rg_album(),
        ReplayGainMode::Off => t.settings_audio_rg_off(),
    }
}

fn desktop_endless_feel_label(feel: EndlessFeel, t: ui::Translator) -> &'static str {
    match feel {
        EndlessFeel::Tight => t.player_endless_feel_tight(),
        EndlessFeel::Balanced => t.player_endless_feel_balanced(),
        EndlessFeel::Adventurous => t.player_endless_feel_adventurous(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsTarget {
    General,
    Library,
    Discovery,
    Account,
    Advanced,
    History,
    Volume,
    Queue,
    Device,
}

impl SettingsTarget {
    const PAGES: [Self; 5] = [
        Self::General,
        Self::Library,
        Self::Discovery,
        Self::Account,
        Self::Advanced,
    ];
    const GROUPS: [Self; 4] = [Self::History, Self::Volume, Self::Queue, Self::Device];

    fn pages(server: bool) -> impl Iterator<Item = Self> {
        Self::PAGES
            .into_iter()
            .filter(move |page| server || *page != Self::Discovery)
    }

    fn key(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Library => "library",
            Self::Discovery => "discovery",
            Self::Account => "account",
            Self::Advanced => "advanced",
            Self::History => "history",
            Self::Volume => "volume",
            Self::Queue => "queue",
            Self::Device => "device",
        }
    }

    pub fn command(id: &str) -> Option<Self> {
        let key = id.strip_prefix("settings.")?;
        Self::PAGES
            .into_iter()
            .chain(Self::GROUPS)
            .find(|v| v.key() == key)
    }

    fn page(self) -> Self {
        if Self::GROUPS.contains(&self) {
            Self::Advanced
        } else {
            self
        }
    }

    fn label(self, t: ui::Translator) -> &'static str {
        match self {
            Self::General => t.settings_tab_general(),
            Self::Library => t.settings_tab_library(),
            Self::Discovery => t.settings_tab_discovery(),
            Self::Account => t.settings_tab_account(),
            Self::Advanced => t.settings_tab_advanced(),
            Self::History => t.settings_history_title(),
            Self::Volume => t.settings_advanced_volume(),
            Self::Queue => t.settings_advanced_queue(),
            Self::Device => t.settings_desktop_device(),
        }
    }
}

pub(crate) fn settings_commands(
    t: ui::Translator,
    server: bool,
    history: bool,
) -> Vec<ui::PaletteCommand> {
    use ui::PaletteCommand;
    let mut commands = PaletteCommand::advanced_settings(t, server && history);
    for page in SettingsTarget::pages(server) {
        let mut keywords = match page {
            SettingsTarget::General => vec![
                t.settings_language_label(),
                t.settings_appearance_theme(),
                t.settings_desktop_mini_player_label(),
                t.settings_endless_continuation_label(),
                t.settings_endless_feel_label(),
                t.settings_volume_consistent(),
            ],
            SettingsTarget::Library => vec![
                t.nav_downloads(),
                t.settings_desktop_storage_limit(),
                t.nav_activity(),
            ],
            SettingsTarget::Discovery => vec![
                t.settings_advanced_mixes(),
                t.settings_advanced_mix_details(),
            ],
            SettingsTarget::Account => vec![
                t.settings_desktop_device_name_label(),
                t.settings_desktop_disconnect_reconfigure(),
            ],
            _ => Vec::new(),
        };
        if server && page == SettingsTarget::Library {
            keywords.push(t.settings_desktop_accept_shares_label());
        }
        if server && page == SettingsTarget::Account {
            keywords.push(t.settings_desktop_password_title());
        }
        commands.push(PaletteCommand::setting(
            &format!("settings.{}", page.key()),
            page.label(t),
            Some(t.settings_title()),
            &keywords,
        ));
    }
    commands.push(PaletteCommand::setting(
        "settings.device",
        t.settings_desktop_device(),
        Some(t.settings_tab_advanced()),
        &[
            t.settings_desktop_files(),
            t.settings_desktop_media_keys_on(),
            t.settings_desktop_engine_title(),
        ],
    ));
    commands
}

const CARD: &str =
    "rounded-xl border border-beet-border-subtle bg-beet-surface-low p-4 @3xl:p-5 space-y-3";
const ROW: &str =
    "flex flex-wrap gap-x-4 gap-y-2 items-center justify-between min-h-16 px-4 @3xl:px-5 py-3";
const LABEL: &str = "text-[14px] font-medium leading-snug text-beet-text-primary";
const DETAIL: &str = "text-[13px] leading-normal text-beet-text-secondary";
const ACTION: &str = "inline-flex items-center justify-center gap-2 min-h-11 rounded-lg px-3 text-[13px] font-medium text-beet-leaf-text hover:bg-beet-leaf-surface transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";
const ALERT: &str = "text-[13px] text-beet-crimson-text [overflow-wrap:anywhere]";
const INPUT: &str = "w-full min-w-0 min-h-11 px-3 rounded-lg bg-beet-sunken border border-beet-border-default text-sm text-beet-text-primary placeholder:text-beet-text-tertiary focus:border-beet-leaf-solid transition-colors";
const SECONDARY: &str = "inline-flex items-center justify-center min-h-11 px-3.5 py-2 gap-2 rounded-lg text-[13px] font-medium text-beet-text-primary border border-beet-border-default bg-beet-surface hover:bg-beet-surface-high transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";
const DISCLOSURE: &str = "flex w-full min-h-12 @3xl:min-h-16 items-center gap-3 text-left px-4 @3xl:px-5 py-2 @3xl:py-3 transition-colors hover:bg-beet-surface-high aria-expanded:bg-beet-surface focus-visible:outline-offset-[-3px] cursor-pointer";

#[component]
fn DisclosureCaret(expanded: bool) -> Element {
    rsx! {
        if expanded { IconChevronUp { size: 16, class: "text-beet-text-secondary".to_string() } }
        else { IconChevronDown { size: 16, class: "text-beet-text-secondary".to_string() } }
    }
}

fn focus_setting(id: &str) {
    // WebKit can paint a frame before Dioxus reveals the narrow navigation pane.
    document::eval(&format!(
        r#"
        const focusWhenVisible = (tries) => {{
            const target = document.getElementById('{id}');
            if (!target?.getClientRects().length) {{
                if (tries > 0) requestAnimationFrame(() => focusWhenVisible(tries - 1));
                return;
            }}
            target.focus({{preventScroll:true}});
            const panel = target.getAttribute("aria-expanded") === "true"
                ? target.closest("section") : null;
            const view = panel || target;
            const tall = view.offsetHeight > target.closest("main")?.clientHeight;
            view.scrollIntoView({{block: tall ? "start" : "nearest"}});
        }};
        requestAnimationFrame(() => focusWhenVisible(6));
    "#
    ));
}

#[component]
fn QueueStatus() -> Element {
    let t = ui::use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let state = (studio.endless_sync)();
    let message = match state {
        EndlessSync::Current => return rsx! {},
        EndlessSync::Offline => t.settings_endless_offline(),
        EndlessSync::Failed => t.settings_endless_failed(),
        EndlessSync::Conflict => t.settings_endless_conflict(),
        EndlessSync::Unavailable => t.settings_endless_unavailable(),
        EndlessSync::Loading => t.settings_loading(),
    };
    rsx! {
        div { role: "status", class: ROW,
            p { class: DETAIL, "{message}" }
            if matches!(state, EndlessSync::Failed | EndlessSync::Unavailable) {
                button { class: ACTION, onclick: move |_| studio.retry_endless_settings(player), "{t.errors_retry()}" }
            } else if state == EndlessSync::Conflict {
                button { class: ACTION, onclick: move |_| studio.resolve_endless_settings(player, true), "{t.settings_endless_keep_local()}" }
                button { class: ACTION, onclick: move |_| studio.resolve_endless_settings(player, false), "{t.settings_endless_use_server()}" }
            }
        }
    }
}

fn queue_known(status: EndlessSync) -> bool {
    !matches!(status, EndlessSync::Loading | EndlessSync::Unavailable)
}

#[component]
fn GeneralSettings(open: EventHandler<SettingsTarget>) -> Element {
    let t = ui::use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let cfg = studio.config.read();
    let mode = cfg.replaygain;
    let oled = cfg.oled_mode;
    let queue = cfg.endless_settings();
    drop(cfg);
    let status = (studio.endless_sync)();
    let choice = match queue.feel {
        EndlessFeel::Tight => t.settings_endless_feel_desc_tight(),
        EndlessFeel::Balanced => t.settings_endless_feel_desc_balanced(),
        EndlessFeel::Adventurous => t.settings_endless_feel_desc_adventurous(),
    };
    rsx! {
        ui::SettingList {
            allow_popover: true,
            div { class: "px-4 @3xl:px-5 py-3",
                ui::LanguageSelector {
                    id: "desktop-settings-language",
                    on_select: move |choice: Option<ui::Locale>| studio.set_locale_preference(choice, player),
                }
            }
            div { class: ROW,
                p { class: LABEL, "{t.settings_appearance_theme()}" }
                ui::SegmentedControl {
                    aria_label: t.settings_appearance_theme(),
                    value: if oled { "black".to_string() } else { "midnight".to_string() },
                    options: vec![
                        ui::SegmentOption::new("midnight", t.settings_appearance_midnight_default()),
                        ui::SegmentOption::new("black", t.settings_appearance_oled_on()),
                    ],
                    on_change: move |choice: String| studio.set_oled_mode(choice == "black", player),
                }
            }
            div { class: ROW,
                div { class: "min-w-0 flex-1 basis-44",
                    p { class: LABEL, "{t.settings_desktop_mini_player_label()}" }
                    p { class: DETAIL, "{t.settings_desktop_mini_player_desc()}" }
                }
                button {
                    class: SECONDARY,
                    aria_label: if (studio.mini_player_open)() { t.player_close_mini_player() } else { t.settings_desktop_launch_mini_player() },
                    onclick: move |_| studio.toggle_mini_player(player),
                    IconPictureInPicture2 { size: 16 }
                    if (studio.mini_player_open)() { "{t.modal_close()}" }
                    else { "{t.settings_desktop_open()}" }
                }
            }
        }
        ui::SettingsSection { title: t.palette_cat_playback().to_string(),
            if let Some(error) = studio.mpv_error.read().as_ref() {
                p { role: "alert", class: ALERT, "{error}" }
            }
            ui::SettingList {
                div { class: ROW,
                    p { class: "min-w-0 flex-1 {LABEL}", "{t.settings_volume_consistent()}" }
                    button {
                        id: "settings-link-volume",
                        class: "inline-flex gap-1.5 items-center min-h-11 px-2 rounded-lg text-[13px] text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary cursor-pointer",
                        aria_label: "{t.settings_advanced_volume()} · {desktop_replaygain_label(mode, t)}",
                        onclick: move |_| open.call(SettingsTarget::Volume),
                        "{desktop_replaygain_label(mode, t)}" ui::IconChevronRight { size: 16 }
                    }
                    ui::Toggle {
                        aria_label: t.settings_volume_consistent(),
                        on: mode != ReplayGainMode::Off,
                        on_class: "bg-beet-leaf-solid",
                        onclick: move |_| {
                            let next = if mode == ReplayGainMode::Off {
                                studio.config.peek().enabled_replaygain()
                            } else { ReplayGainMode::Off };
                            studio.set_replaygain(next);
                        },
                    }
                }
                div { class: ROW,
                    div { class: "min-w-0 flex-1 basis-44",
                        p { class: LABEL, "{t.settings_endless_continuation_label()}" }
                        p { class: DETAIL, "{t.settings_endless_continuation_description()}" }
                    }
                    if queue_known(status) {
                        ui::Toggle {
                            aria_label: t.settings_endless_continuation_label(),
                            on: queue.enabled,
                            on_class: "bg-beet-leaf-solid",
                            disabled: status == EndlessSync::Conflict,
                            onclick: move |_| {
                                let mut next = studio.config.peek().endless_settings();
                                next.enabled = !next.enabled;
                                studio.update_endless_settings(player, next);
                            },
                        }
                    }
                }
                QueueStatus {}
                if queue_known(status) && queue.enabled {
                    div { class: ROW,
                        div { class: "min-w-0 flex-1 basis-44",
                            p { class: LABEL, "{t.settings_endless_feel_label()}" }
                            p { class: DETAIL, "{choice}" }
                        }
                        ui::SegmentedControl {
                            aria_label: t.settings_endless_feel_label(),
                            value: queue.feel.as_str().to_string(),
                            options: EndlessFeel::ALL.into_iter().map(|feel| ui::SegmentOption::new(feel.as_str(), desktop_endless_feel_label(feel, t))).collect(),
                            disabled: status == EndlessSync::Conflict,
                            on_change: move |choice: String| {
                                let mut next = studio.config.peek().endless_settings();
                                next.feel = EndlessFeel::from_str_lossy(&choice);
                                studio.update_endless_settings(player, next);
                            },
                        }
                    }
                }
                button {
                    id: "settings-link-queue",
                    class: DISCLOSURE,
                    onclick: move |_| open.call(SettingsTarget::Queue),
                    span { class: "min-w-0 flex-1 flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1",
                        span { class: LABEL, "{t.settings_advanced_queue()}" }
                        if queue_known(status) {
                            span { class: "min-w-0 @3xl:ml-auto @3xl:text-right {DETAIL}", "{queue_summary(t, &queue)}" }
                        }
                    }
                    ui::IconChevronRight { size: 16, class: "text-beet-text-secondary".to_string() }
                }
            }
        }
    }
}

#[component]
fn ListeningHistory() -> Element {
    let t = ui::use_i18n();
    let studio = use_desktop_studio();
    let offline = use_player().offline_only();
    let enabled = studio.discovery_history.read().as_ref().map(|p| p.enabled);
    let failed = (studio.history_fetch_failed)();
    rsx! {
        div { class: ROW,
            div { class: "flex-1 basis-52 min-w-0",
                p { class: LABEL, "{t.settings_history_previews()}" }
                p { id: "history-sharing", class: DETAIL,
                    "{t.settings_history_detail()} {t.settings_desktop_history_share()}"
                    if enabled == Some(true) { " {t.settings_history_stop()}" }
                }
            }
            if let Some(on) = enabled {
                ui::Toggle {
                    aria_label: t.settings_history_previews(),
                    aria_describedby: "history-sharing",
                    on,
                    disabled: offline || (studio.history_saving)() || failed,
                    on_class: "bg-beet-leaf-solid",
                    onclick: move |_| studio.set_discovery_history(!on),
                }
            }
        }
        if offline {
            p { class: "px-4 pb-4 {DETAIL}", "{t.settings_desktop_offline()}" }
        } else if failed {
            div { role: "alert", class: ROW,
                p { class: ALERT, "{t.settings_load_failed()}" }
                button { class: ACTION, onclick: move |_| studio.refresh_discovery_history(), "{t.errors_retry()}" }
            }
        } else if enabled.is_none() {
            p { class: "px-4 pb-4 {DETAIL}",
                if (studio.history_loaded)() { "{t.settings_history_unsupported()}" } else { "{t.settings_loading()}" }
            }
        }
    }
}

#[component]
fn VolumeMethod() -> Element {
    let t = ui::use_i18n();
    let mut studio = use_desktop_studio();
    let mode = studio.config.read().replaygain;
    let description = match mode {
        ReplayGainMode::Track => t.settings_audio_rg_desc_track(),
        ReplayGainMode::Album => t.settings_audio_rg_desc_album(),
        ReplayGainMode::Off => t.settings_audio_rg_desc_off(),
    };
    rsx! {
        div { class: ROW,
            div { class: "min-w-0 flex-1 basis-44",
                p { class: LABEL, "{t.settings_audio_replaygain_label()}" }
                p { class: DETAIL, "{description}" }
            }
            ui::SegmentedControl {
                aria_label: t.settings_audio_replaygain_aria(),
                value: mode.label().to_string(),
                options: [ReplayGainMode::Track, ReplayGainMode::Album, ReplayGainMode::Off].into_iter()
                    .map(|v| ui::SegmentOption::new(v.label(), desktop_replaygain_label(v, t))).collect(),
                on_change: move |choice: String| {
                    let Some(next) = [ReplayGainMode::Track, ReplayGainMode::Album, ReplayGainMode::Off]
                        .into_iter().find(|mode| mode.label() == choice) else { return };
                    studio.set_replaygain(next);
                },
            }
        }
        if let Some(error) = studio.mpv_error.read().as_ref() {
            p { role: "alert", class: "px-4 pb-4 {ALERT}", "{error}" }
        }
        if mode != ReplayGainMode::Track {
            ResetSettings {
                key: "{mode.label()}",
                detail: format!("{} {} · {} → {}", t.settings_advanced_reset_device(), t.settings_advanced_volume(), desktop_replaygain_label(mode, t), t.settings_audio_rg_track()),
                apply: move |_| {
                    let current = studio.config.peek().replaygain;
                    if current == mode {
                        studio.set_replaygain(ReplayGainMode::Track);
                    }
                },
            }
        }
    }
}

#[component]
fn ResetSettings(detail: String, apply: EventHandler<()>) -> Element {
    let t = ui::use_i18n();
    let mut reviewed = use_signal(|| None::<String>);
    let confirming = reviewed.read().as_deref() == Some(detail.as_str());
    rsx! {
        div { class: "flex flex-wrap items-center justify-end gap-x-2 px-2 py-1",
            if confirming {
                p { class: "px-2 pt-2 w-full {DETAIL}", "{detail}" }
                button { class: SECONDARY, onclick: move |_| reviewed.set(None), "{t.settings_cancel()}" }
            }
            button { class: ACTION,
                onclick: move |_| {
                    if confirming {
                        apply.call(());
                        reviewed.set(None);
                    } else {
                        reviewed.set(Some(detail.clone()));
                    }
                },
                "{t.settings_advanced_reset()}"
            }
        }
    }
}

fn default_queue_timing(mut current: EndlessSettings) -> EndlessSettings {
    let defaults = EndlessSettings::default();
    current.batch_size = defaults.batch_size;
    current.trigger_remaining = defaults.trigger_remaining;
    current
}

fn queue_summary(t: ui::Translator, queue: &EndlessSettings) -> String {
    t.settings_queue_summary(queue.batch_size, queue.trigger_remaining)
}

#[component]
fn QueueDetails() -> Element {
    let t = ui::use_i18n();
    let player = use_player();
    let mut studio = use_desktop_studio();
    let status = (studio.endless_sync)();
    let queue = studio.config.read().endless_settings();
    let connected = studio.has_soulbeet_server();
    let question = if connected {
        t.settings_advanced_reset_account()
    } else {
        t.settings_advanced_reset_device()
    };
    let defaults = default_queue_timing(queue.clone());
    let timing = (queue.batch_size, queue.trigger_remaining);
    rsx! {
        QueueStatus {}
        if queue_known(status) && status != EndlessSync::Conflict {
            for (batch, label, value, max) in [
                (true, t.settings_endless_batch_size(), queue.batch_size, 20),
                (false, t.settings_endless_refill_trigger(), queue.trigger_remaining, 10),
            ] {
                div { key: "{batch}", class: ROW,
                    div { class: "min-w-0 flex-1 basis-44",
                        p { class: LABEL, "{label}" }
                        if !batch {
                            p { class: DETAIL, "{t.settings_endless_refill_trigger_hint()}" }
                        }
                    }
                    ui::NumberStepper {
                        aria_label: label,
                        min: 1,
                        max,
                        value: i64::from(value),
                        on_change: move |v: i64| {
                            let mut next = studio.config.peek().endless_settings();
                            if batch { next.batch_size = v as u32; }
                            else { next.trigger_remaining = v as u32; }
                            studio.update_endless_settings(player, next);
                        }
                    }
                }
            }
            if connected {
                div { class: ROW,
                    div { class: "min-w-0 flex-1 basis-44",
                        p { class: LABEL, "{t.settings_endless_include_discovery_label()}" }
                        p { class: DETAIL, "{t.settings_endless_include_discovery_description()}" }
                    }
                    ui::Toggle {
                        aria_label: t.settings_endless_include_discovery_label(),
                        on: queue.include_discovery, on_class: "bg-beet-leaf-solid",
                        onclick: move |_| {
                            let mut next = studio.config.peek().endless_settings();
                            next.include_discovery = !next.include_discovery;
                            studio.update_endless_settings(player, next);
                        },
                    }
                }
            }
            if queue != defaults {
                ResetSettings {
                    key: "{queue.batch_size}-{queue.trigger_remaining}",
                    detail: format!("{question} {} · {} → {} · {} · {} → {}",
                        t.settings_endless_batch_size(), queue.batch_size, defaults.batch_size,
                        t.settings_endless_refill_trigger(), queue.trigger_remaining, defaults.trigger_remaining),
                    apply: move |_| {
                        let current = studio.config.peek().endless_settings();
                        if (current.batch_size, current.trigger_remaining) == timing {
                            studio.update_endless_settings(player, default_queue_timing(current));
                        }
                    },
                }
            }
        }
    }
}

#[component]
fn DeviceDetails() -> Element {
    let t = ui::use_i18n();
    let studio = use_desktop_studio();
    let (db, audio, _) = studio.config.read().resolved_paths();
    let media_keys = studio
        .media_controls
        .read()
        .lock()
        .is_ok_and(|m| m.is_active());
    rsx! {
        div { class: ROW,
            div { class: "flex-1 basis-52 min-w-0 space-y-1",
                p { class: LABEL, "{t.settings_desktop_engine_builtin()}" }
                p { class: DETAIL, "{t.settings_desktop_engine_description()}" }
                if let Some(error) = studio.mpv_error.read().as_ref() {
                    p { role: "alert", class: ALERT, "{error}" }
                }
                if let Some(telemetry) = studio.telemetry.read().as_ref() {
                    p { class: DETAIL, "{t.settings_desktop_signal_chain(telemetry.format_signal_chain())}" }
                }
            }
            p { class: DETAIL,
                if media_keys { "{t.settings_desktop_media_keys_on()}" }
                else { "{t.settings_desktop_media_keys_off()}" }
            }
        }
        dl { class: "space-y-3 px-4 @3xl:px-5 py-4",
            for (name, path) in [(t.settings_desktop_local_db_label(), db), (t.settings_desktop_offline_cache_label(), audio)] {
                div { key: "{name}", class: "flex flex-wrap gap-y-1 gap-x-4 items-baseline justify-between",
                    dt { class: LABEL, "{name}" }
                    dd { class: "text-[13px] text-beet-text-secondary font-mono min-w-0 [overflow-wrap:anywhere]", "{path.display()}" }
                }
            }
        }
    }
}

#[component]
fn ChangedFilter(on: bool, toggle: EventHandler<MouseEvent>) -> Element {
    let t = ui::use_i18n();
    rsx! {
        label {
            id: "settings-filter",
            class: "inline-flex items-center gap-3 min-h-11 cursor-pointer ml-auto {DETAIL}",
            "{t.settings_advanced_changed()}"
            ui::Toggle {
                aria_label: t.settings_advanced_changed(),
                on_class: "bg-beet-leaf-solid",
                on,
                onclick: move |event| toggle.call(event),
            }
        }
    }
}

#[component]
fn AdvancedHeader(
    group: SettingsTarget,
    detail: String,
    expanded: bool,
    on_toggle: EventHandler<()>,
) -> Element {
    let t = ui::use_i18n();
    rsx! {
        button {
            id: "settings-{group.key()}",
            class: DISCLOSURE,
            aria_expanded: expanded,
            onclick: move |_| on_toggle.call(()),
            span { class: "text-beet-text-secondary shrink-0",
                match group {
                    SettingsTarget::History => rsx! { ui::IconClock { size: 18 } },
                    SettingsTarget::Volume => rsx! { ui::IconVolume2 { size: 18 } },
                    SettingsTarget::Queue => rsx! { ui::IconRadio { size: 18 } },
                    _ => rsx! { ui::IconLaptop { size: 18 } },
                }
            }
            span { class: "min-w-0 flex-1 flex flex-wrap items-baseline justify-between gap-x-4 gap-y-1",
                span { class: "text-[15px] font-semibold text-beet-text-primary", "{group.label(t)}" }
                if !expanded {
                    span { class: "min-w-0 @3xl:ml-auto @3xl:text-right {DETAIL}", "{detail}" }
                }
            }
            DisclosureCaret { expanded }
        }
    }
}

#[component]
fn AdvancedSettings(mut target: Signal<Option<SettingsTarget>>, changed_only: bool) -> Element {
    let t = ui::use_i18n();
    let studio = use_desktop_studio();
    let current = target().unwrap_or(SettingsTarget::Advanced);
    let server = studio.has_soulbeet_server();
    let mode = studio.config.read().replaygain;
    let queue = studio.config.read().endless_settings();
    let status = (studio.endless_sync)();
    let policy = studio.discovery_history.read().as_ref().map(|p| p.enabled);
    let defaults = EndlessSettings::default();
    let summary = match policy {
        Some(true) => t.settings_endless_toggle_on(),
        Some(false) => t.settings_endless_toggle_off(),
        None if (studio.history_fetch_failed)() => t.settings_load_failed(),
        None if (studio.history_loaded)() => t.settings_history_unsupported(),
        None => t.settings_loading(),
    };
    let groups = SettingsTarget::GROUPS
        .into_iter()
        .filter(|&group| {
            if group == SettingsTarget::History
                && (!server
                    || (group != current
                        && policy.is_none()
                        && (studio.history_loaded)()
                        && !(studio.history_fetch_failed)()))
            {
                return false;
            }
            if !changed_only || group == current {
                return true;
            }
            match group {
                SettingsTarget::History => policy == Some(true),
                SettingsTarget::Volume => mode != ReplayGainMode::Track,
                SettingsTarget::Queue => {
                    queue_known(status)
                        && (queue.batch_size != defaults.batch_size
                            || queue.trigger_remaining != defaults.trigger_remaining
                            || (server && queue.include_discovery))
                }
                _ => false,
            }
        })
        .collect::<Vec<_>>();
    rsx! {
        if groups.is_empty() {
            p { class: DETAIL, "{t.settings_advanced_empty()}" }
        } else {
            ui::SettingList {
                for group in groups {
                    {
                        let expanded = current == group;
                        let detail = match group {
                            SettingsTarget::History => format!("{} · {}", t.settings_history_summary(), summary),
                            SettingsTarget::Volume => desktop_replaygain_label(mode, t).to_string(),
                            SettingsTarget::Queue if queue_known(status) => queue_summary(t, &queue),
                            SettingsTarget::Queue if status == EndlessSync::Unavailable => t.settings_endless_unavailable().to_string(),
                            SettingsTarget::Queue => t.settings_loading().to_string(),
                            _ => format!("{} · {}", t.settings_desktop_engine_title(), t.settings_desktop_files()),
                        };
                        rsx! {
                            section { key: "{group.key()}",
                                AdvancedHeader {
                                    group,
                                    expanded,
                                    detail,
                                    on_toggle: move |_| {
                                        target.set(Some(if expanded { SettingsTarget::Advanced } else { group }));
                                    },
                                }
                                if expanded {
                                    div { class: "border-t border-beet-border-subtle divide-y divide-beet-border-subtle",
                                        match group {
                                            SettingsTarget::History => rsx! { ListeningHistory {} },
                                            SettingsTarget::Volume => rsx! { VolumeMethod {} },
                                            SettingsTarget::Queue => rsx! { QueueDetails {} },
                                            _ => rsx! { DeviceDetails {} },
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

#[component]
pub fn SettingsView(mut target: Signal<Option<SettingsTarget>>) -> Element {
    let t = ui::use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let cfg = studio.config.read().clone();
    let offline_only = player.offline_only();
    let has_server = studio.has_soulbeet_server();
    // Sharing and preview history load together once per server or reconnect.
    let mut accept_shares = use_signal(|| None::<bool>);
    let mut accept_loading = use_signal(|| false);
    let mut accept_saving = use_signal(|| false);
    let mut accept_error = use_signal(|| None::<String>);
    let mut accept_reload_nonce = use_signal(|| 0u64);
    let accept_gen = use_hook(|| Arc::new(AtomicU64::new(0)));
    let accept_gen_effect = accept_gen.clone();

    use_effect(move || {
        let core_opt = studio.core.read().clone();
        let has_srv = studio.has_soulbeet_server();
        let offline = player.offline_only();
        let _nonce = accept_reload_nonce();

        let gen = accept_gen_effect.fetch_add(1, Ordering::SeqCst) + 1;
        let gen_ref = accept_gen_effect.clone();

        if !has_srv || core_opt.is_none() {
            accept_shares.set(None);
            accept_saving.set(false);
            accept_loading.set(false);
            accept_error.set(None);
            return;
        }
        if offline {
            accept_saving.set(false);
            accept_loading.set(false);
            accept_error.set(None);
            return;
        }

        accept_saving.set(false);
        accept_loading.set(true);
        accept_error.set(None);
        spawn(async move {
            let res = studio.refresh_listener_settings().await;
            if gen_ref.load(Ordering::SeqCst) != gen {
                return;
            }
            match res {
                Ok(val) => {
                    accept_shares.set(Some(val));
                    accept_error.set(None);
                }
                Err(_) => {
                    accept_error.set(Some(t.settings_load_failed().into()));
                }
            }
            accept_loading.set(false);
        });
    });

    let accept_gen_toggle = accept_gen.clone();
    let toggle_disabled = !has_server
        || offline_only
        || accept_loading()
        || accept_saving()
        || accept_shares().is_none();

    // Connect device display name form state
    let mut device_name_draft = use_signal(|| cfg.device_name.clone());
    let mut last_synced_device_name = use_signal(|| cfg.device_name.clone());
    if *last_synced_device_name.peek() != cfg.device_name {
        last_synced_device_name.set(cfg.device_name.clone());
        device_name_draft.set(cfg.device_name.clone());
    }

    // Account password change form state
    let mut password_open = use_signal(|| false);
    let mut pw_current = use_signal(String::new);
    let mut pw_next = use_signal(String::new);
    let mut pw_confirm = use_signal(String::new);
    let mut pw_saving = use_signal(|| false);
    let mut pw_error = use_signal(|| None::<String>);

    let mut storage_draft = use_signal(|| None::<u64>);
    let saved_limit = cfg.cache_max_gb.clamp(1, 512);
    let storage_limit = storage_draft().unwrap_or(saved_limit);
    let storage_unit = match t.locale() {
        ui::Locale::Fr => " Go",
        ui::Locale::Ru => " ГБ",
        _ => " GB",
    };
    let storage_save = (studio.storage_save)();
    let saving_storage = storage_save == StorageSave::Saving;
    let mut changed_only = use_signal(|| false);
    let mut shortcut = use_signal(|| None::<SettingsTarget>);
    let mut back_to = use_signal(|| None::<SettingsTarget>);
    let selection = target();
    let page = selection.unwrap_or(SettingsTarget::General).page();
    let show_back = shortcut().is_some() && page == SettingsTarget::Advanced;
    let sync = studio.sync_status.read().clone();
    let server = cfg
        .soulbeet_base_url
        .as_deref()
        .or_else(|| cfg.navidrome.as_ref().map(|n| n.base_url.as_str()));
    let server = server.and_then(|s| url::Url::parse(s).ok()).map(|mut u| {
        let _ = u.set_username("");
        let _ = u.set_password(None);
        u.set_query(None);
        u.set_fragment(None);
        u.to_string()
    });

    use_effect(move || {
        if let Some(selected) = target() {
            if selected.page() != selected {
                focus_setting(&format!("settings-{}", selected.key()));
            } else if selected != SettingsTarget::Advanced {
                let from = shortcut.peek().as_ref().copied();
                shortcut.set(None);
                if let Some(from) = from.filter(|_| selected == SettingsTarget::General) {
                    focus_setting(&format!("settings-link-{}", from.key()));
                } else {
                    focus_setting("settings-heading");
                }
            }
        } else {
            let from = back_to.write().take();
            if let Some(from) = from {
                focus_setting(&format!("settings-nav-{}", from.key()));
            }
        }
    });

    rsx! {
        div { class: "@container mx-auto max-w-5xl px-4 py-3 lg:py-5 [overflow-wrap:anywhere]",
            div { class: "flex items-start gap-6",
                nav {
                    aria_label: t.settings_sections_aria(),
                    class: if selection.is_none() {
                        "w-full @3xl:w-48 shrink-0 space-y-1 @3xl:sticky @3xl:top-4"
                    } else {
                        "hidden @3xl:block w-48 shrink-0 space-y-1 @3xl:sticky @3xl:top-4"
                    },
                    h2 { class: "sr-only", "{t.settings_title()}" }
                    for destination in SettingsTarget::pages(has_server) {
                        button {
                            key: "{destination.key()}",
                            id: "settings-nav-{destination.key()}",
                            r#type: "button",
                            aria_current: if destination == page { "page" } else { "false" },
                            class: if page == destination {
                                "flex items-center gap-3 min-h-11 w-full rounded-lg px-3 py-2 text-left text-sm font-semibold cursor-pointer hover:bg-beet-surface-high @3xl:bg-beet-leaf-surface @3xl:text-beet-leaf-text"
                            } else {
                                "flex items-center gap-3 min-h-11 w-full rounded-lg px-3 py-2 text-left text-sm font-medium cursor-pointer hover:bg-beet-surface-high @3xl:text-beet-text-secondary"
                            },
                            onclick: move |_| {
                                shortcut.set(None);
                                changed_only.set(false);
                                target.set(Some(destination));
                                if destination == SettingsTarget::Advanced {
                                    focus_setting("settings-heading");
                                }
                            },
                            match destination {
                                SettingsTarget::General => rsx! { ui::IconSettings { size: 18 } },
                                SettingsTarget::Library => rsx! { ui::IconLibrary { size: 18 } },
                                SettingsTarget::Discovery => rsx! { ui::IconDiscover { size: 18 } },
                                SettingsTarget::Account => rsx! { ui::IconUser { size: 18 } },
                                _ => rsx! { ui::IconSlidersHorizontal { size: 18 } },
                            }
                            span { class: "min-w-0 flex-1", "{destination.label(t)}" }
                            ui::IconChevronRight { size: 14, class: "@3xl:hidden".to_string() }
                        }
                    }
                }
                div {
                    class: if selection.is_none() {
                        "hidden @3xl:block flex-1 min-w-0 space-y-4"
                    } else {
                        "flex-1 min-w-0 space-y-4"
                    },
                    div { class: "flex min-h-11 items-center flex-wrap gap-x-3 gap-y-1",
                        button {
                            aria_label: t.modal_back(),
                            title: t.modal_back(),
                            class: if show_back {
                                "inline-flex min-w-11 min-h-11 items-center justify-center rounded-lg text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary cursor-pointer"
                            } else {
                                "inline-flex @3xl:hidden min-w-11 min-h-11 items-center justify-center rounded-lg text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary cursor-pointer"
                            },
                            onclick: move |_| {
                                if show_back {
                                    target.set(Some(SettingsTarget::General));
                                } else {
                                    back_to.set(Some(page));
                                    target.set(None);
                                    shortcut.set(None);
                                }
                            },
                            ui::IconChevronLeft { size: 20 }
                        }
                        h2 { id: "settings-heading", tabindex: "-1", class: "flex-1 min-w-fit text-xl @3xl:text-[22px] font-bold tracking-tight outline-none", "{page.label(t)}" }
                        if page == SettingsTarget::Advanced {
                            ChangedFilter {
                                on: changed_only(),
                                toggle: move |_| {
                                    changed_only.toggle();
                                    target.set(Some(SettingsTarget::Advanced));
                                }
                            }
                        }
                    }
                    if has_server {
                        discovery::DiscoverySettings { active: page == SettingsTarget::Discovery }
                    }
                    if page == SettingsTarget::General {
                        GeneralSettings {
                            open: move |group| {
                                shortcut.set(Some(group));
                                target.set(Some(group));
                            }
                        }
                    } else if page == SettingsTarget::Library {
                        if has_server {
                            section { class: CARD,
                                div { class: "flex gap-4 items-center",
                                    div { class: "min-w-0 flex-1",
                                        p { class: LABEL, "{t.settings_desktop_accept_shares_label()}" }
                                        p { class: DETAIL, "{t.settings_desktop_accept_shares_desc()}" }
                                    }
                                    if let Some(on) = accept_shares() {
                                        ui::Toggle {
                                            on,
                                            on_class: "bg-beet-leaf-solid",
                                            aria_label: t.settings_desktop_accept_shares_label(),
                                            disabled: toggle_disabled,
                                            onclick: move |_| {
                                                if *accept_saving.peek() || !has_server || offline_only {
                                                    return;
                                                }
                                                let my_gen = accept_gen_toggle.fetch_add(1, Ordering::SeqCst) + 1;
                                                let gen_ref = accept_gen_toggle.clone();
                                                accept_saving.set(true);
                                                accept_error.set(None);
                                                spawn(async move {
                                                    let result = studio.set_accept_shares(!on).await;
                                                    if gen_ref.load(Ordering::SeqCst) != my_gen { return; }
                                                    match result {
                                                        Ok(persisted) => {
                                                            accept_shares.set(Some(persisted));
                                                            studio.show_notice(if persisted {
                                                                t.settings_desktop_shares_enabled_notice()
                                                            } else {
                                                                t.settings_desktop_shares_disabled_notice()
                                                            });
                                                        }
                                                        Err(_) => accept_error.set(Some(t.settings_history_save_failed().into())),
                                                    }
                                                    accept_saving.set(false);
                                                });
                                            },
                                        }
                                    }
                                }
                                if offline_only {
                                    p { class: DETAIL, "{t.settings_desktop_shares_offline_hint()}" }
                                } else if accept_loading() || accept_saving() {
                                    p { role: "status", class: DETAIL,
                                        if accept_saving() { "{t.settings_endless_saving()}" }
                                        else { "{t.settings_desktop_shares_loading()}" }
                                    }
                                } else if let Some(err) = accept_error() {
                                    div { role: "alert", class: "flex flex-wrap items-center justify-between gap-2",
                                        p { class: ALERT, "{err}" }
                                        button { class: ACTION, onclick: move |_| accept_reload_nonce += 1, "{t.errors_retry()}" }
                                    }
                                }
                            }
                        }
                        ui::SettingList {
                            div { class: "space-y-3 px-4 @3xl:px-5 py-4",
                                if let Some(stats) = studio.cache_stats.read().as_ref() {
                                    {
                                        let used = soulbeet_i18n::format::format_bytes(t.0, stats.total_audio_bytes);
                                        let available = soulbeet_i18n::format::format_bytes(t.0, stats.max_audio_bytes);
                                        let fraction = (stats.total_audio_bytes as f64 / stats.max_audio_bytes.max(1) as f64).min(1.0);
                                        rsx! {
                                            div { class: "flex items-baseline flex-wrap justify-between gap-2",
                                                h3 { class: LABEL, "{t.nav_downloads()}" }
                                                span { class: "tabular-nums {DETAIL}", "{used} / {available}" }
                                            }
                                            div { class: "h-1.5 rounded-full bg-beet-surface-highest overflow-hidden", aria_hidden: "true",
                                                div {
                                                    class: "h-full rounded-full bg-beet-leaf-solid transition-all",
                                                    width: format!("{:.1}%", fraction * 100.0),
                                                }
                                            }
                                        }
                                    }
                                    if stats.pinned_audio_bytes >= stats.max_audio_bytes {
                                        p { role: "status", class: ALERT, "{t.settings_desktop_storage_full()}" }
                                    }
                                } else {
                                    h3 { class: LABEL, "{t.nav_downloads()}" }
                                }
                            }
                            div { class: ROW,
                                p { class: LABEL, "{t.settings_desktop_storage_limit()}" }
                                ui::NumberStepper {
                                    min: 1, max: 512, value: storage_limit as i64,
                                    unit: storage_unit, disabled: saving_storage,
                                    aria_label: t.settings_desktop_storage_limit(),
                                    on_change: move |n: i64| {
                                        storage_draft.set(Some(n as u64));
                                        studio.storage_save.set(StorageSave::Idle);
                                    },
                                }
                                if storage_limit != saved_limit {
                                    div { class: "w-full space-y-3",
                                        if storage_save == StorageSave::TooLow {
                                            p { role: "alert", class: ALERT, "{t.settings_desktop_limit_too_low()}" }
                                        } else if storage_save == StorageSave::Failed {
                                            p { role: "alert", class: ALERT, "{t.settings_desktop_save_failed()}" }
                                        } else if storage_limit < saved_limit {
                                            p { role: "status", class: DETAIL, "{t.settings_desktop_storage_info()}" }
                                        }
                                        div { class: "flex flex-wrap justify-end gap-2",
                                            button {
                                                class: SECONDARY, disabled: saving_storage,
                                                onclick: move |_| storage_draft.set(None),
                                                "{t.settings_cancel()}"
                                            }
                                            button {
                                                class: ACTION,
                                                disabled: saving_storage || studio.core.read().is_none(),
                                                onclick: move |_| studio.set_storage_limit(storage_limit),
                                                "{t.settings_save()}"
                                            }
                                        }
                                    }
                                }
                            }
                            button {
                                class: DISCLOSURE,
                                onclick: move |_| studio.active_section.set(ui::StudioNavSection::Activity),
                                IconActivity { size: 18, class: "text-beet-text-secondary".to_string() }
                                span { class: "min-w-0 flex-1 space-y-1",
                                    span { class: "block {LABEL}", "{t.settings_desktop_activity_title()}" }
                                    if sync.pending_outbox_count > 0 {
                                        span { class: "block {DETAIL}", "{t.settings_desktop_activity_pending_offline_title()} · {sync.pending_outbox_count}" }
                                    }
                                    if sync.last_error.is_some() || sync.dead_letter_count > 0 {
                                        span { role: "alert", class: "block {ALERT}", "{t.settings_desktop_sync_failed()}" }
                                    }
                                }
                                ui::IconChevronRight { size: 16, class: "text-beet-text-secondary".to_string() }
                            }
                        }
                    } else if page == SettingsTarget::Advanced {
                        AdvancedSettings { target, changed_only: changed_only() }
                    } else if page == SettingsTarget::Account {
                        ui::SettingList {
                            div { class: "flex items-center gap-3 px-4 @3xl:px-5 py-4",
                                span { class: "flex items-center justify-center w-11 h-11 shrink-0 rounded-full bg-beet-surface-high text-beet-text-secondary",
                                    ui::IconUser { size: 21 }
                                }
                                div { class: "min-w-0 space-y-0.5",
                                    if let Some(name) = studio.current_username() {
                                        h3 { class: "text-base font-semibold", "{name}" }
                                    }
                                    if let Some(addr) = server {
                                        p { class: DETAIL, "{addr}" }
                                    }
                                }
                            }
                            div { class: ROW,
                                label { class: LABEL, r#for: "settings-device-name", "{t.settings_desktop_device_name_label()}" }
                                div { class: "flex flex-wrap gap-2 items-center justify-end w-full @3xl:w-auto",
                                    input {
                                        id: "settings-device-name",
                                        r#type: "text", value: "{device_name_draft}",
                                        class: "{INPUT} @3xl:w-64",
                                        oninput: move |evt| device_name_draft.set(evt.value()),
                                    }
                                    if device_name_draft.read().trim() != cfg.device_name.trim() {
                                        button {
                                            class: ACTION,
                                            disabled: device_name_draft.read().trim().is_empty(),
                                            onclick: move |_| studio.rename_connect_device(device_name_draft()),
                                            "{t.settings_desktop_save_name()}"
                                        }
                                    }
                                }
                            }
                            if has_server {
                                section {
                                    button {
                                        id: "settings-password",
                                        class: DISCLOSURE,
                                        aria_expanded: password_open(),
                                        onclick: move |_| password_open.toggle(),
                                        span { class: "min-w-0 flex-1 {LABEL}", "{t.settings_desktop_password_title()}" }
                                        DisclosureCaret { expanded: password_open() }
                                    }
                                    if password_open() {
                                        div { class: "space-y-3 px-4 @3xl:px-5 py-4 border-t border-beet-border-subtle",
                                            p { class: DETAIL,
                                                if offline_only { "{t.settings_desktop_offline()}" }
                                                else { "{t.settings_desktop_password_desc()}" }
                                            }
                                            div { class: "grid grid-cols-1 @3xl:grid-cols-2 gap-3",
                                                for (field, id, label, purpose) in [
                                                    (pw_current, "current", t.settings_password_current_label(), "current-password"),
                                                    (pw_next, "new", t.settings_password_new_label(), "new-password"),
                                                    (pw_confirm, "repeat", t.settings_password_confirm_label(), "new-password"),
                                                ] {
                                                    div {
                                                        key: "{id}",
                                                        class: "min-w-0 space-y-1.5 @3xl:first:col-span-2",
                                                        label { class: "block {LABEL}", r#for: "password-{id}", "{label}" }
                                                        ui::SecretInput {
                                                            id: format!("password-{id}"),
                                                            value: field(),
                                                            aria_label: label,
                                                            autocomplete: purpose,
                                                            disabled: offline_only || pw_saving(),
                                                            oninput: move |value| {
                                                                let mut input = field;
                                                                input.set(value);
                                                                pw_error.set(None);
                                                            },
                                                        }
                                                    }
                                                }
                                            }
                                            if let Some(err) = pw_error() {
                                                p { role: "alert", class: ALERT, "{err}" }
                                            }
                                            div { class: "flex flex-wrap gap-2 justify-end",
                                                button { class: SECONDARY, disabled: pw_saving(),
                                                    onclick: move |_| {
                                                        pw_current.set(String::new());
                                                        pw_next.set(String::new());
                                                        pw_confirm.set(String::new());
                                                        pw_error.set(None);
                                                        password_open.set(false);
                                                        focus_setting("settings-password");
                                                    },
                                                    "{t.settings_cancel()}"
                                                }
                                                button {
                                                    id: "settings-update-password",
                                                    class: ACTION,
                                                    disabled: offline_only || pw_saving(),
                                                    onclick: move |_| {
                                                        let cur = pw_current.peek().clone();
                                                        let nxt = pw_next.peek().clone();
                                                        let conf = pw_confirm.peek().clone();
                                                        if cur.is_empty() {
                                                            pw_error.set(Some(t.settings_desktop_password_enter_current().into()));
                                                            return;
                                                        }
                                                        if nxt.is_empty() {
                                                            pw_error.set(Some(t.settings_desktop_password_enter_new().into()));
                                                            return;
                                                        }
                                                        if nxt != conf {
                                                            pw_error.set(Some(t.settings_desktop_password_mismatch().into()));
                                                            return;
                                                        }
                                                        pw_saving.set(true);
                                                        pw_error.set(None);
                                                        spawn(async move {
                                                            match studio.change_account_password(cur, nxt).await {
                                                                Ok(session_saved) => {
                                                                    pw_current.set(String::new());
                                                                    pw_next.set(String::new());
                                                                    pw_confirm.set(String::new());
                                                                    if session_saved {
                                                                        password_open.set(false);
                                                                        focus_setting("settings-password");
                                                                        studio.show_notice(t.settings_desktop_password_updated());
                                                                    } else {
                                                                        pw_error.set(Some(format!("{} {}", t.settings_desktop_password_updated(), t.settings_desktop_save_failed())));
                                                                    }
                                                                }
                                                                Err(err) => {
                                                                    pw_error.set(Some(err));
                                                                }
                                                            }
                                                            pw_saving.set(false);
                                                        });
                                                    },
                                                    if pw_saving() { "{t.settings_desktop_password_updating()}" } else { "{t.settings_account_save_password()}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        section { class: "flex items-center justify-between flex-wrap gap-4 py-1",
                            p { class: "min-w-0 flex-1 basis-52 {DETAIL}", "{t.settings_desktop_disconnect_detail()}" }
                            button {
                                class: "inline-flex items-center gap-2 min-h-11 px-4 rounded-lg border border-beet-border-default text-beet-crimson-text hover:bg-beet-crimson-surface text-[13px] font-medium cursor-pointer",
                                onclick: move |_| studio.disconnect_server(player),
                                IconLogOut { size: 14 } "{t.settings_desktop_disconnect_reconfigure()}"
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

    #[test]
    fn linked_settings_offer_discovery_between_library_and_account() {
        let pages = |linked| {
            SettingsTarget::pages(linked)
                .map(SettingsTarget::key)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            pages(true),
            ["general", "library", "discovery", "account", "advanced"]
        );
        assert_eq!(pages(false), ["general", "library", "account", "advanced"]);
        assert_eq!(
            SettingsTarget::command("settings.discovery"),
            Some(SettingsTarget::Discovery)
        );
    }

    #[test]
    fn advanced_rows_show_the_current_choice_once_and_hide_it_when_editing() {
        let render = |expanded| {
            let mut dom = VirtualDom::new_with_props(
                |expanded: bool| {
                    rsx! {
                        ChangedFilter { on: true, toggle: |_| {} }
                        AdvancedHeader {
                            group: SettingsTarget::Volume,
                            detail: "By album".to_string(),
                            expanded,
                            on_toggle: |_| {},
                        }
                    }
                },
                expanded,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let collapsed = render(false);
        assert!(collapsed.contains("role=\"switch\""));
        assert!(!collapsed.contains("checkbox"));
        assert!(collapsed.contains("settings-volume"));
        assert_eq!(collapsed.matches("By album").count(), 1);
        assert!(!collapsed.contains("This device") && !collapsed.contains("Your account"));
        assert!(!render(true).contains("By album"));
    }

    #[test]
    fn settings_search_only_exposes_supported_navigation_targets() {
        let t = ui::Translator(ui::Locale::En);
        for (server, supported) in [(false, false), (true, false), (true, true)] {
            let commands = settings_commands(t, server, supported);
            assert!(commands
                .iter()
                .all(|c| SettingsTarget::command(&c.id).is_some()));
            assert_eq!(
                commands.iter().any(|c| c.id == "settings.history"),
                supported
            );
            assert_eq!(
                commands.iter().any(|c| c
                    .keywords
                    .iter()
                    .any(|k| k == t.settings_desktop_password_title())),
                server
            );
            assert_eq!(
                commands.iter().any(|c| c.id == "settings.discovery"),
                server
            );
            assert!(!commands.iter().any(|c| c.id == "play.replaygain"));
        }
        assert_eq!(SettingsTarget::Volume.page(), SettingsTarget::Advanced);
        assert!(SettingsTarget::command("settings.unknown").is_none());
    }

    #[test]
    fn restoring_queue_timing_keeps_playback_variety_and_preview_preferences() {
        let current = EndlessSettings {
            enabled: false,
            feel: EndlessFeel::Adventurous,
            include_discovery: true,
            batch_size: 12,
            trigger_remaining: 7,
        };
        let reset = default_queue_timing(current);
        assert!(!reset.enabled);
        assert_eq!(reset.feel, EndlessFeel::Adventurous);
        assert!(reset.include_discovery);
        assert_eq!((reset.batch_size, reset.trigger_remaining), (5, 2));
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
