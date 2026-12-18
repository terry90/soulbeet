//! Desktop Studio Activity (Server Transfers, Match Picker, Offline Sync Queue, Shared Music)
//! and Settings (Audio Engine, OLED, Track Sharing, Password, Cache, Server Connection) views.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use client_core::{
    ShareDirection, ShareHistoryEntry, TransferGroup, TransferSnapshot, TransferState,
};
use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchCandidate, MatchChoices};
use shared::endless::EndlessFeel;
use ui::{
    use_player, IconActivity, IconCheck, IconChevronDown, IconChevronUp, IconDownload, IconLoader,
    IconLogOut, IconPictureInPicture2, IconRefreshCw, IconShare2, IconShieldAlert, IconSparkles,
    IconTrash2, IconX,
};

use crate::audio_mpv::ReplayGainMode;
use crate::desktop_state::use_desktop_studio;

pub(crate) fn transfer_state_pill(state: TransferState) -> &'static str {
    match state {
        TransferState::InLibrary => {
            "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text"
        }
        TransferState::NeedsMatch => {
            "bg-beet-gold-surface border-beet-gold/35 text-beet-gold"
        }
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

pub(crate) fn transfer_group_status_label(group: &TransferGroup, t: ui::Translator) -> &'static str {
    if group.needs_attention_count > 0 {
        t.downloads_state_needs_match()
    } else if group.active_count > 0 {
        t.downloads_state_in_progress()
    } else if group.completed_count == group.total_count && group.total_count > 0 {
        t.downloads_state_in_library()
    } else if group.items.iter().any(|i| i.state == TransferState::Failed) {
        t.downloads_state_failed()
    } else if !group.items.is_empty()
        && group.items.iter().all(|i| i.state == TransferState::Cancelled)
    {
        t.downloads_state_cancelled()
    } else {
        t.downloads_state_queued()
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
    // The player state changes on every playback tick; a memo wakes the effect below only
    // when offline-only mode itself changes, not on each tick.
    let share_offline_only = use_memo(move || player.offline_only());

    use_effect(move || {
        let core_opt = studio.core.read().clone();
        let has_srv = studio.has_soulbeet_server();
        let offline = share_offline_only();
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

    rsx! {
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
                    if !transfers_snap.items.is_empty() {
                        {
                            let finished_items: Vec<String> = transfers_snap
                                .items
                                .iter()
                                .filter(|i| i.can_discard)
                                .map(|i| i.item.clone())
                                .collect();
                            if !finished_items.is_empty() {
                                rsx! {
                                    button {
                                        r#type: "button",
                                        disabled: offline_only,
                                        class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary hover:text-beet-text-primary whitespace-nowrap shrink-0 cursor-pointer disabled:opacity-45",
                                        onclick: move |_| studio.discard_server_transfers(finished_items.clone()),
                                        IconTrash2 { size: 13 }
                                        span { "{t.activity_clear_finished()}" }
                                    }
                                }
                            } else {
                                rsx! {}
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
                    div { class: "space-y-3",
                        for group in transfers_snap.groups.iter() {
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
                                let group_discard_items: Vec<String> = group
                                    .items
                                    .iter()
                                    .filter(|i| i.can_discard)
                                    .map(|i| i.item.clone())
                                    .collect();
                                rsx! {
                                    div {
                                        key: "tr-grp-{gid}",
                                        class: if group.needs_attention_count > 0 {
                                            "rounded-[12px] bg-beet-surface border border-beet-gold/35 overflow-hidden"
                                        } else {
                                            "rounded-[12px] bg-beet-surface border border-beet-border-subtle overflow-hidden"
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
                                                    if !group_discard_items.is_empty() && group.active_count == 0 {
                                                        button {
                                                            r#type: "button",
                                                            class: "inline-flex items-center gap-1 h-8 px-2.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[11px] font-medium whitespace-nowrap shrink-0 cursor-pointer",
                                                            onclick: move |_| studio.discard_server_transfers(group_discard_items.clone()),
                                                            IconTrash2 { size: 12 }
                                                            span { "{t.downloads_discard()}" }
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
                                                        let item_key_discard = item.item.clone();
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
                                                                    } else if item.can_discard && group.items.len() == 1 {
                                                                        button {
                                                                            r#type: "button",
                                                                            title: "{t.settings_desktop_activity_discard_transfer()}",
                                                                            aria_label: "{t.settings_desktop_activity_discard_transfer()}",
                                                                            class: "w-7 h-7 rounded-full inline-flex items-center justify-center bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer",
                                                                            onclick: move |_| studio.discard_server_transfers(vec![item_key_discard.clone()]),
                                                                            IconTrash2 { size: 12 }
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

#[component]
pub fn SettingsView() -> Element {
    let t = ui::use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let cfg = studio.config.read().clone();
    let offline_only = player.offline_only();
    let has_server = studio.has_soulbeet_server();
    let telemetry = studio.telemetry.read().clone();
    let mpv_err = studio.mpv_error.read().clone();
    let mpris_active = studio
        .media_controls
        .read()
        .lock()
        .map(|m| m.is_active())
        .unwrap_or(false);
    let (db_path, cache_dir, _) = cfg.resolved_paths();

    // Track Sharing preference (`accept_shares`)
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
            let res = studio.get_accept_shares().await;
            if gen_ref.load(Ordering::SeqCst) != gen {
                return;
            }
            match res {
                Ok(val) => {
                    accept_shares.set(Some(val));
                    accept_error.set(None);
                }
                Err(err) => {
                    accept_error.set(Some(err));
                }
            }
            accept_loading.set(false);
        });
    });

    let accept_gen_toggle = accept_gen.clone();
    let toggle_disabled =
        !has_server || offline_only || accept_loading() || accept_saving() || accept_shares().is_none();
    let accept_on = accept_shares().unwrap_or(false);

    // Connect device display name form state
    let mut device_name_draft = use_signal(|| cfg.device_name.clone());
    let mut last_synced_device_name = use_signal(|| cfg.device_name.clone());
    if *last_synced_device_name.peek() != cfg.device_name {
        last_synced_device_name.set(cfg.device_name.clone());
        device_name_draft.set(cfg.device_name.clone());
    }

    // Account password change form state
    let mut pw_current = use_signal(String::new);
    let mut pw_next = use_signal(String::new);
    let mut pw_confirm = use_signal(String::new);
    let mut pw_saving = use_signal(|| false);
    let mut pw_error = use_signal(|| None::<String>);

    let endless_cfg = cfg.endless_settings();
    let endless_feel_desc = match endless_cfg.feel {
        EndlessFeel::Tight => t.settings_endless_feel_desc_tight(),
        EndlessFeel::Balanced => t.settings_endless_feel_desc_balanced(),
        EndlessFeel::Adventurous => t.settings_endless_feel_desc_adventurous(),
    };

    rsx! {
        div { class: "p-6 space-y-6 max-w-4xl mx-auto",
            h2 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary",
                "{t.settings_desktop_title()}"
            }

            // Audio Playback Engine Card
            section { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-4",
                div { class: "flex flex-wrap items-center justify-between gap-3",
                    div { class: "min-w-0 flex-1",
                        h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                            "{t.settings_desktop_engine_title()}"
                        }
                        p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                            "{t.settings_desktop_engine_description()}"
                        }
                        p { class: "tabular-nums-mono text-[10px] text-beet-text-tertiary mt-1",
                            "{t.settings_desktop_engine_builtin()}"
                        }
                    }
                    div { class: "flex flex-wrap items-center gap-2 shrink-0",
                        span { class: "px-2.5 py-1 rounded-full bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary tabular-nums-mono text-[10px] font-semibold whitespace-nowrap shrink-0",
                            if mpris_active { "{t.settings_desktop_media_keys_on()}" } else { "{t.settings_desktop_media_keys_off()}" }
                        }
                        span {
                            class: if mpv_err.is_some() {
                                "px-2.5 py-1 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text tabular-nums-mono text-[11px] font-semibold whitespace-nowrap shrink-0"
                            } else {
                                "px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text tabular-nums-mono text-[11px] font-semibold whitespace-nowrap shrink-0"
                            },
                            if mpv_err.is_some() { "{t.settings_desktop_status_error()}" } else { "{t.settings_desktop_status_gapless_ready()}" }
                        }
                    }
                }

                if let Some(ref err) = mpv_err {
                    p { class: "text-[12px] text-beet-crimson-text", "{err}" }
                }

                if let Some(ref tel) = telemetry {
                    div { class: "p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle tabular-nums-mono text-[12px] text-beet-text-secondary",
                        "{t.settings_desktop_signal_chain(tel.format_signal_chain())}"
                    }
                }

                // ReplayGain Segmented Control
                div { class: "flex flex-wrap items-center justify-between gap-3 pt-1",
                    div {
                        p { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_desktop_volume_leveling_label()}" }
                        p { class: "text-[12px] text-beet-text-tertiary", "{t.settings_desktop_volume_leveling_desc()}" }
                    }
                    div { class: "inline-flex items-center gap-1 p-1 rounded-full bg-beet-sunken border border-beet-border-subtle",
                        for mode in [ReplayGainMode::Track, ReplayGainMode::Album, ReplayGainMode::Off] {
                            {
                                let active = cfg.replaygain == mode;
                                rsx! {
                                    button {
                                        key: "{mode.label()}",
                                        r#type: "button",
                                        class: if active {
                                            "h-8 px-3.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text text-[12px] font-semibold cursor-pointer"
                                        } else {
                                            "h-8 px-3.5 rounded-full border border-transparent text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer"
                                        },
                                        onclick: move |_| studio.set_replaygain(mode),
                                        "{desktop_replaygain_label(mode, t)}"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Endless Playback Card
            section {
                aria_label: "{t.settings_endless_section()}",
                class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-4",
                div { class: "flex items-center gap-2",
                    IconSparkles { size: 16, class: "text-beet-leaf-text".to_string() }
                    div {
                        h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                            "{t.settings_endless_section()}"
                        }
                        p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                            "{t.settings_endless_desktop_description()}"
                        }
                    }
                }

                // Master toggle
                div { class: "flex flex-wrap items-center justify-between gap-3 pt-1",
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "{t.settings_endless_desktop_continuation_label()}"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary",
                            "{t.settings_endless_desktop_continuation_desc()}"
                        }
                    }
                    button {
                        r#type: "button",
                        role: "switch",
                        aria_checked: if endless_cfg.enabled { "true" } else { "false" },
                        aria_label: "{t.settings_endless_section()}",
                        class: if endless_cfg.enabled {
                            "h-8 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold cursor-pointer transition-colors"
                        } else {
                            "h-8 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer transition-colors"
                        },
                        onclick: move |_| {
                            let mut next = studio.config.peek().endless_settings();
                            next.enabled = !next.enabled;
                            studio.update_endless_settings(player, next);
                        },
                        if endless_cfg.enabled { "{t.settings_endless_toggle_on()}" } else { "{t.settings_endless_toggle_off()}" }
                    }
                }

                // Default Feel segmented control
                div {
                    class: if endless_cfg.enabled {
                        "flex flex-wrap items-start justify-between gap-3 pt-3 border-t border-beet-border-subtle"
                    } else {
                        "flex flex-wrap items-start justify-between gap-3 pt-3 border-t border-beet-border-subtle opacity-55"
                    },
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "{t.settings_endless_default_feel_label()}"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                            "{endless_feel_desc}"
                        }
                    }
                    div {
                        role: "radiogroup",
                        aria_label: "{t.player_endless_feel_aria()}",
                        class: "inline-flex items-center gap-1 p-1 rounded-full bg-beet-sunken border border-beet-border-subtle",
                        for feel in EndlessFeel::ALL {
                            {
                                let selected = endless_cfg.feel == feel;
                                rsx! {
                                    button {
                                        key: "endless-feel-{feel.as_str()}",
                                        r#type: "button",
                                        role: "radio",
                                        aria_checked: if selected { "true" } else { "false" },
                                        class: if selected {
                                            "h-8 px-3.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text text-[12px] font-semibold cursor-pointer"
                                        } else {
                                            "h-8 px-3.5 rounded-full border border-transparent text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer"
                                        },
                                        onclick: move |_| {
                                            let mut next = studio.config.peek().endless_settings();
                                            if next.feel != feel {
                                                next.feel = feel;
                                                studio.update_endless_settings(player, next);
                                            }
                                        },
                                        "{desktop_endless_feel_label(feel, t)}"
                                    }
                                }
                            }
                        }
                    }
                }

                // Batch size & refill trigger
                div {
                    class: if endless_cfg.enabled {
                        "pt-3 border-t border-beet-border-subtle grid grid-cols-1 sm:grid-cols-2 gap-4"
                    } else {
                        "pt-3 border-t border-beet-border-subtle grid grid-cols-1 sm:grid-cols-2 gap-4 opacity-55"
                    },
                    div { class: "flex items-center justify-between gap-3 p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle",
                        div { class: "min-w-0",
                            p { class: "text-[13px] font-medium text-beet-text-primary",
                                "{t.settings_endless_batch_size()}"
                            }
                            p { class: "text-[11px] text-beet-text-tertiary",
                                "{t.settings_endless_batch_size_desktop_hint()}"
                            }
                        }
                        div { class: "inline-flex items-center gap-1.5 shrink-0",
                            button {
                                r#type: "button",
                                aria_label: "{t.settings_endless_batch_size_dec()}",
                                disabled: endless_cfg.batch_size <= 1,
                                class: "w-8 h-8 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 cursor-pointer disabled:cursor-not-allowed text-[14px] font-semibold",
                                onclick: move |_| {
                                    let mut next = studio.config.peek().endless_settings();
                                    next.batch_size = next.batch_size.saturating_sub(1).clamp(1, 20);
                                    studio.update_endless_settings(player, next);
                                },
                                "-"
                            }
                            span { class: "w-7 text-center tabular-nums-mono text-[13px] font-semibold text-beet-text-primary",
                                "{endless_cfg.batch_size}"
                            }
                            button {
                                r#type: "button",
                                aria_label: "{t.settings_endless_batch_size_inc()}",
                                disabled: endless_cfg.batch_size >= 20,
                                class: "w-8 h-8 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 cursor-pointer disabled:cursor-not-allowed text-[14px] font-semibold",
                                onclick: move |_| {
                                    let mut next = studio.config.peek().endless_settings();
                                    next.batch_size = (next.batch_size + 1).clamp(1, 20);
                                    studio.update_endless_settings(player, next);
                                },
                                "+"
                            }
                        }
                    }

                    div { class: "flex items-center justify-between gap-3 p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle",
                        div { class: "min-w-0",
                            p { class: "text-[13px] font-medium text-beet-text-primary",
                                "{t.settings_endless_refill_trigger()}"
                            }
                            p { class: "text-[11px] text-beet-text-tertiary",
                                "{t.settings_endless_refill_trigger_desktop_hint()}"
                            }
                        }
                        div { class: "inline-flex items-center gap-1.5 shrink-0",
                            button {
                                r#type: "button",
                                aria_label: "{t.settings_endless_refill_trigger_dec()}",
                                disabled: endless_cfg.trigger_remaining <= 1,
                                class: "w-8 h-8 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 cursor-pointer disabled:cursor-not-allowed text-[14px] font-semibold",
                                onclick: move |_| {
                                    let mut next = studio.config.peek().endless_settings();
                                    next.trigger_remaining =
                                        next.trigger_remaining.saturating_sub(1).clamp(1, 10);
                                    studio.update_endless_settings(player, next);
                                },
                                "-"
                            }
                            span { class: "w-7 text-center tabular-nums-mono text-[13px] font-semibold text-beet-text-primary",
                                "{endless_cfg.trigger_remaining}"
                            }
                            button {
                                r#type: "button",
                                aria_label: "{t.settings_endless_refill_trigger_inc()}",
                                disabled: endless_cfg.trigger_remaining >= 10,
                                class: "w-8 h-8 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-40 cursor-pointer disabled:cursor-not-allowed text-[14px] font-semibold",
                                onclick: move |_| {
                                    let mut next = studio.config.peek().endless_settings();
                                    next.trigger_remaining =
                                        (next.trigger_remaining + 1).clamp(1, 10);
                                    studio.update_endless_settings(player, next);
                                },
                                "+"
                            }
                        }
                    }
                }

                // Include staged Discovery tracks
                div {
                    class: if endless_cfg.enabled {
                        "flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-beet-border-subtle"
                    } else {
                        "flex flex-wrap items-center justify-between gap-3 pt-3 border-t border-beet-border-subtle opacity-55"
                    },
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "{t.settings_endless_desktop_staged_label()}"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary",
                            "{t.settings_endless_desktop_staged_desc()}"
                        }
                    }
                    button {
                        r#type: "button",
                        role: "switch",
                        aria_checked: if endless_cfg.include_discovery { "true" } else { "false" },
                        aria_label: "{t.settings_endless_desktop_staged_aria()}",
                        class: if endless_cfg.include_discovery {
                            "h-8 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold cursor-pointer transition-colors"
                        } else {
                            "h-8 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer transition-colors"
                        },
                        onclick: move |_| {
                            let mut next = studio.config.peek().endless_settings();
                            next.include_discovery = !next.include_discovery;
                            studio.update_endless_settings(player, next);
                        },
                        if endless_cfg.include_discovery { "{t.settings_endless_included()}" } else { "{t.settings_endless_library_only()}" }
                    }
                }
            }

            // Language Card
            section {
                aria_label: "{t.settings_language_section()}",
                class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-4",
                h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                    "{t.settings_language_section()}"
                }
                ui::LanguageSelector {
                    id: "desktop-settings-language",
                    on_select: move |choice: Option<ui::Locale>| {
                        studio.set_locale_preference(choice, player);
                    },
                }
            }

            // Appearance & Mini-Player Card
            section { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-4",
                h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                    "{t.settings_desktop_appearance_windows()}"
                }

                div { class: "flex flex-wrap items-center justify-between gap-3",
                    div { class: "min-w-0 flex-1",
                        p { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_appearance_oled_label()}" }
                        p { class: "text-[12px] text-beet-text-tertiary", "{t.settings_appearance_oled_desktop_description()}" }
                    }
                    button {
                        r#type: "button",
                        aria_pressed: if cfg.oled_mode { "true" } else { "false" },
                        class: if cfg.oled_mode {
                            "h-8 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold whitespace-nowrap shrink-0 cursor-pointer"
                        } else {
                            "h-8 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary text-[12px] font-medium whitespace-nowrap shrink-0 cursor-pointer"
                        },
                        onclick: move |_| studio.set_oled_mode(!cfg.oled_mode, player),
                        if cfg.oled_mode { "{t.settings_appearance_oled_on()}" } else { "{t.settings_appearance_midnight_default()}" }
                    }
                }

                div { class: "flex flex-wrap items-center justify-between gap-3 pt-2 border-t border-beet-border-subtle",
                    div { class: "min-w-0 flex-1",
                        p { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_desktop_mini_player_label()}" }
                        p { class: "text-[12px] text-beet-text-tertiary", "{t.settings_desktop_mini_player_desc()}" }
                    }
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 text-[12px] font-medium whitespace-nowrap shrink-0 cursor-pointer",
                        onclick: move |_| studio.toggle_mini_player(player),
                        IconPictureInPicture2 { size: 14 }
                        span {
                            if (studio.mini_player_open)() {
                                "{t.player_close_mini_player()}"
                            } else {
                                "{t.settings_desktop_launch_mini_player()}"
                            }
                        }
                    }
                }
            }

            // Track Sharing Card
            section { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-3",
                div { class: "flex items-center gap-2",
                    IconShare2 { size: 16, class: "text-beet-leaf-text".to_string() }
                    h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                        "{t.settings_desktop_track_sharing_title()}"
                    }
                }

                div { class: "flex items-center justify-between gap-4",
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "{t.settings_desktop_accept_shares_label()}"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary mt-0.5 leading-relaxed",
                            "{t.settings_desktop_accept_shares_desc()}"
                        }
                    }
                    button {
                        r#type: "button",
                        role: "switch",
                        aria_checked: if accept_on { "true" } else { "false" },
                        aria_label: "{t.settings_desktop_accept_shares_label()}",
                        disabled: toggle_disabled,
                        class: format!(
                            "relative w-11 h-6 rounded-full cursor-pointer transition-colors shrink-0 disabled:opacity-45 disabled:cursor-not-allowed {}",
                            if accept_on {
                                "bg-beet-leaf-solid"
                            } else {
                                "bg-beet-surface-highest border border-beet-border-default"
                            }
                        ),
                        onclick: move |_| {
                            if *accept_saving.peek() || !has_server || offline_only {
                                return;
                            }
                            let Some(prev) = *accept_shares.peek() else {
                                return;
                            };
                            let my_gen = accept_gen_toggle.fetch_add(1, Ordering::SeqCst) + 1;
                            let gen_ref = accept_gen_toggle.clone();
                            let next = !prev;
                            accept_shares.set(Some(next));
                            accept_saving.set(true);
                            accept_error.set(None);
                            spawn(async move {
                                let res = studio.set_accept_shares(next).await;
                                if gen_ref.load(Ordering::SeqCst) != my_gen {
                                    return;
                                }
                                match res {
                                    Ok(persisted) => {
                                        accept_shares.set(Some(persisted));
                                        accept_error.set(None);
                                        studio.show_notice(if persisted {
                                            t.settings_desktop_shares_enabled_notice()
                                        } else {
                                            t.settings_desktop_shares_disabled_notice()
                                        });
                                    }
                                    Err(err) => {
                                        accept_shares.set(Some(prev));
                                        accept_error.set(Some(err.clone()));
                                        studio.show_notice(t.settings_desktop_shares_update_error(&err));
                                    }
                                }
                                accept_saving.set(false);
                            });
                        },
                        span {
                            class: format!(
                                "absolute top-0.5 left-0.5 w-5 h-5 bg-beet-text-primary rounded-full transition-transform {}",
                                if accept_on { "translate-x-5" } else { "" }
                            ),
                        }
                    }
                }

                if !has_server {
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "{t.settings_desktop_shares_connect_hint()}"
                    }
                } else if offline_only {
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "{t.settings_desktop_shares_offline_hint()}"
                    }
                } else if accept_loading() && accept_shares().is_none() {
                    div { class: "flex items-center gap-2 text-[12px] text-beet-text-tertiary",
                        IconLoader { size: 13 }
                        span { "{t.settings_desktop_shares_loading()}" }
                    }
                } else if let Some(err) = accept_error() {
                    div { class: "flex flex-wrap items-center justify-between gap-2 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text",
                        span { "{err}" }
                        if accept_shares().is_none() {
                            button {
                                r#type: "button",
                                class: "h-7 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-beet-text-primary text-[11px] cursor-pointer",
                                onclick: move |_| {
                                    let next = accept_reload_nonce.peek().wrapping_add(1);
                                    accept_reload_nonce.set(next);
                                },
                                "{t.errors_retry()}"
                            }
                        }
                    }
                }
            }

            // Account Security Card (Change Password)
            if has_server {
                section { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-3",
                    div {
                        h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                            "{t.settings_desktop_password_title()}"
                        }
                        p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                            "{t.settings_desktop_password_desc()}"
                        }
                    }
                    div { class: "grid grid-cols-1 sm:grid-cols-3 gap-2.5",
                        input {
                            r#type: "password",
                            autocapitalize: "none",
                            "autocorrect": "off",
                            spellcheck: "false",
                            value: "{pw_current}",
                            disabled: offline_only || pw_saving(),
                            placeholder: "{t.settings_desktop_password_current_placeholder()}",
                            class: "h-9 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary outline-none focus:border-beet-leaf-solid",
                            oninput: move |evt| {
                                pw_current.set(evt.value());
                                pw_error.set(None);
                            },
                        }
                        input {
                            r#type: "password",
                            autocapitalize: "none",
                            "autocorrect": "off",
                            spellcheck: "false",
                            value: "{pw_next}",
                            disabled: offline_only || pw_saving(),
                            placeholder: "{t.settings_desktop_password_new_placeholder()}",
                            class: "h-9 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary outline-none focus:border-beet-leaf-solid",
                            oninput: move |evt| {
                                pw_next.set(evt.value());
                                pw_error.set(None);
                            },
                        }
                        input {
                            r#type: "password",
                            autocapitalize: "none",
                            "autocorrect": "off",
                            spellcheck: "false",
                            value: "{pw_confirm}",
                            disabled: offline_only || pw_saving(),
                            placeholder: "{t.settings_desktop_password_confirm_placeholder()}",
                            class: "h-9 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary outline-none focus:border-beet-leaf-solid",
                            oninput: move |evt| {
                                pw_confirm.set(evt.value());
                                pw_error.set(None);
                            },
                        }
                    }
                    if let Some(ref err) = pw_error() {
                        p { class: "text-[12px] text-beet-crimson-text", "{err}" }
                    }
                    div { class: "flex items-center justify-end",
                        button {
                            r#type: "button",
                            disabled: offline_only || pw_saving(),
                            class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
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
                                        Ok(()) => {
                                            pw_current.set(String::new());
                                            pw_next.set(String::new());
                                            pw_confirm.set(String::new());
                                            studio.show_notice(t.settings_desktop_password_updated());
                                        }
                                        Err(err) => {
                                            pw_error.set(Some(err));
                                        }
                                    }
                                    pw_saving.set(false);
                                });
                            },
                            if pw_saving() { "{t.settings_desktop_password_updating()}" } else { "{t.settings_desktop_password_update_btn()}" }
                        }
                    }
                }
            }

            // Storage & Server Card
            section { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-3",
                h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                    "{t.settings_desktop_storage_connection_title()}"
                }
                div { class: "flex flex-wrap items-center gap-2 pb-2 border-b border-beet-border-subtle",
                    div { class: "flex-1 min-w-[200px]",
                        p { class: "text-[12px] font-medium text-beet-text-secondary mb-1",
                            "{t.settings_desktop_device_name_label()}"
                        }
                        input {
                            r#type: "text",
                            value: "{device_name_draft}",
                            placeholder: "Soulbeet Desktop",
                            class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary outline-none focus:border-beet-leaf-solid",
                            oninput: move |evt| device_name_draft.set(evt.value()),
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: device_name_draft.read().trim().is_empty()
                            || device_name_draft.read().trim() == cfg.device_name.trim(),
                        class: "self-end inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                        onclick: move |_| {
                            let next = device_name_draft.peek().clone();
                            studio.rename_connect_device(next);
                        },
                        "{t.settings_desktop_save_name()}"
                    }
                }
                dl { class: "space-y-1.5 text-[12px]",
                    div { class: "flex items-center justify-between gap-3",
                        dt { class: "text-beet-text-tertiary", "{t.settings_desktop_soulbeet_server_label()}" }
                        dd { class: "tabular-nums-mono text-beet-text-primary truncate",
                            {cfg.soulbeet_base_url.as_deref().unwrap_or_else(|| t.settings_desktop_not_set_direct_navidrome())}
                        }
                    }
                    div { class: "flex items-center justify-between gap-3",
                        dt { class: "text-beet-text-tertiary", "{t.settings_desktop_local_db_label()}" }
                        dd { class: "tabular-nums-mono text-beet-text-secondary truncate max-w-md",
                            "{db_path.display()}"
                        }
                    }
                    div { class: "flex items-center justify-between gap-3",
                        dt { class: "text-beet-text-tertiary", "{t.settings_desktop_offline_cache_label()}" }
                        dd { class: "tabular-nums-mono text-beet-text-secondary truncate max-w-md",
                            "{cache_dir.display()}"
                        }
                    }
                }
                div { class: "pt-3 flex items-center justify-end",
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text hover:bg-beet-crimson-solid hover:text-white text-[12px] font-semibold cursor-pointer transition-colors",
                        onclick: move |_| studio.disconnect_server(player),
                        IconLogOut { size: 14 }
                        span { "{t.settings_desktop_disconnect_reconfigure()}" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
