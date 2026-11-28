//! Desktop Studio Activity (Outbox, Sync Log, Shared Music History) and Settings (libmpv
//! ReplayGain, OLED, Track Sharing, Cache, Server Connection) views.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use client_core::{ShareDirection, ShareHistoryEntry};
use dioxus::prelude::*;
use ui::{
    use_player, IconActivity, IconLoader, IconLogOut, IconPictureInPicture2, IconRefreshCw,
    IconShare2,
};

use crate::audio_mpv::ReplayGainMode;
use crate::desktop_state::use_desktop_studio;

pub(crate) fn link_mode_badge(mode: &str) -> (&'static str, String) {
    match mode.trim().to_ascii_lowercase().as_str() {
        "hardlink" => (
            "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
            "hardlink".to_string(),
        ),
        "reflink" => (
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
            "reflink".to_string(),
        ),
        "copy" => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            "copy".to_string(),
        ),
        other if !other.is_empty() => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            other.to_string(),
        ),
        _ => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            "linked".to_string(),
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
    let current_user_id = studio.current_user_id();
    let current_username = studio.current_username();

    rsx! {
        div { class: "p-6 space-y-6 max-w-4xl mx-auto",
            div { class: "flex items-center justify-between gap-3",
                div {
                    h2 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary",
                        "Activity & Outbox"
                    }
                    p { class: "text-[13px] text-beet-text-secondary mt-0.5",
                        "Offline scrobbles, stars, ratings, keeps, and drops replay in strict chronological order."
                    }
                }
                button {
                    r#type: "button",
                    disabled: offline_only,
                    class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-surface border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none text-[12px] font-medium cursor-pointer",
                    onclick: move |_| studio.drain_outbox_bg(),
                    IconRefreshCw { size: 14 }
                    span { "Flush Outbox" }
                }
            }

            // Status Summary Cards
            div { class: "grid grid-cols-1 sm:grid-cols-3 gap-3",
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4",
                    p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary", "Pending Outbox" }
                    p { class: "text-[24px] font-bold text-beet-text-primary mt-1 tabular-nums-mono", "{sync_st.pending_outbox_count}" }
                }
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4",
                    p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary", "Dead-Lettered" }
                    p { class: "text-[24px] font-bold text-beet-text-primary mt-1 tabular-nums-mono", "{sync_st.dead_letter_count}" }
                }
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4",
                    p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary", "Connect Hub" }
                    p {
                        class: if sync_st.connect_online {
                            "text-[18px] font-bold text-beet-leaf-text mt-1.5"
                        } else {
                            "text-[18px] font-bold text-beet-text-tertiary mt-1.5"
                        },
                        if sync_st.connect_online { "Connected" } else { "Offline / Local" }
                    }
                }
            }

            if let Some(ref err) = sync_st.last_error {
                div { class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[13px] text-beet-crimson-text",
                    "{err}"
                }
            }

            // Pending Outbox Queue List
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle overflow-hidden",
                div { class: "px-4 py-3 border-b border-beet-border-subtle flex items-center gap-2",
                    IconActivity { size: 15, class: "text-beet-leaf-text".to_string() }
                    span { class: "text-[13px] font-semibold text-beet-text-primary", "Queued Offline Mutations" }
                }
                if rows.is_empty() {
                    div { class: "p-6 text-center text-[13px] text-beet-text-tertiary",
                        "Outbox is clean. All scrobbles and curation edits are synced."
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
                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                    "attempts: {row.attempts}"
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
                            "Shared Music"
                        }
                        if has_server && !offline_only && !share_entries.read().is_empty() {
                            span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                "{share_entries.read().len()}"
                            }
                        }
                    }
                    div { class: "flex flex-wrap items-center gap-2",
                        div { class: "inline-flex items-center gap-1 p-0.5 rounded-full bg-beet-surface-low border border-beet-border-subtle",
                            for (dir, label) in [
                                (ShareDirection::All, "All"),
                                (ShareDirection::Incoming, "Received"),
                                (ShareDirection::Outgoing, "Sent"),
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
                                            key: "share-dir-{label}",
                                            r#type: "button",
                                            class: "h-7 px-3 rounded-full border text-[12px] font-medium transition-colors cursor-pointer {cls}",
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
                            class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] text-beet-text-secondary hover:text-beet-text-primary cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                            onclick: move |_| {
                                let next = share_reload_nonce.peek().wrapping_add(1);
                                share_reload_nonce.set(next);
                            },
                            IconRefreshCw { size: 13 }
                            span { "Refresh" }
                        }
                    }
                }

                if !has_server {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                        "Connect a Soulbeet server in Settings to view shared music history."
                    }
                } else if offline_only {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                        "Offline Only mode is active. Disable it to load shared music history from your server."
                    }
                } else if let Some(err) = share_error() {
                    div { class: "rounded-[12px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-4 text-[13px] text-beet-crimson-text",
                        "Could not load shared music history: {err}"
                    }
                } else if share_loading() && share_entries.read().is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                        IconLoader { size: 14 }
                        span { "Loading share history..." }
                    }
                } else if share_entries.read().is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-5 text-[13px] text-beet-text-secondary",
                        match share_direction() {
                            ShareDirection::All => "No shared tracks yet. Click the Share button on any library track or album to hardlink it into another household user's library.",
                            ShareDirection::Incoming => "No tracks have been shared with you yet.",
                            ShareDirection::Outgoing => "You have not shared any tracks yet.",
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
                                                "Migrated".to_string(),
                                                "bg-beet-surface-high border-beet-border-default text-beet-text-primary",
                                                Some("Migrated from legacy folder"),
                                            )
                                        } else if is_outgoing {
                                            (
                                                format!("Sent to {}", entry.recipient_username),
                                                "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
                                                None,
                                            )
                                        } else {
                                            (
                                                format!("Received from {}", entry.sender_username),
                                                "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
                                                None,
                                            )
                                        };
                                        let (mode_cls, mode_label) = link_mode_badge(&entry.link_mode);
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
                                                    span { class: "px-2.5 py-0.5 rounded-full border text-[11px] font-medium {dir_cls}",
                                                        "{direction_label}"
                                                    }
                                                    span { class: "px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider {mode_cls}",
                                                        "{mode_label}"
                                                    }
                                                    if show_origin {
                                                        span { class: "px-2 py-0.5 rounded-full border bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[10px] uppercase",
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

#[component]
pub fn SettingsView() -> Element {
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

    rsx! {
        div { class: "p-6 space-y-6 max-w-4xl mx-auto",
            h2 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary",
                "Desktop Studio Settings"
            }

            // Native libmpv Audio Engine Card
            section { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-4",
                div { class: "flex items-center justify-between gap-3",
                    div {
                        h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                            "Native Audio Engine (libmpv)"
                        }
                        p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                            "Gapless playlist prefetching, direct lossless decoding, and hardware ReplayGain."
                        }
                    }
                    div { class: "flex items-center gap-2",
                        span { class: "px-2.5 py-1 rounded-full bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary tabular-nums-mono text-[10px] font-semibold",
                            if mpris_active { "OS MEDIA KEYS ON" } else { "OS MEDIA KEYS OFF" }
                        }
                        span {
                            class: if mpv_err.is_some() {
                                "px-2.5 py-1 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text tabular-nums-mono text-[11px] font-semibold"
                            } else {
                                "px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text tabular-nums-mono text-[11px] font-semibold"
                            },
                            if mpv_err.is_some() { "ERROR" } else { "GAPLESS READY" }
                        }
                    }
                }

                if let Some(ref err) = mpv_err {
                    p { class: "text-[12px] text-beet-crimson-text", "{err}" }
                }

                if let Some(ref t) = telemetry {
                    div { class: "p-3 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle tabular-nums-mono text-[12px] text-beet-text-secondary",
                        "Signal Chain: {t.format_signal_chain()}"
                    }
                }

                // ReplayGain Segmented Control
                div { class: "flex flex-wrap items-center justify-between gap-3 pt-1",
                    div {
                        p { class: "text-[14px] font-medium text-beet-text-primary", "ReplayGain Normalization" }
                        p { class: "text-[12px] text-beet-text-tertiary", "Applies embedded ReplayGain tags cleanly inside libmpv." }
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
                                        "{mode.label()}"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Appearance & Mini-Player Card
            section { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-4",
                h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                    "Appearance & Windows"
                }

                div { class: "flex items-center justify-between gap-3",
                    div {
                        p { class: "text-[14px] font-medium text-beet-text-primary", "True-Black OLED Mode" }
                        p { class: "text-[12px] text-beet-text-tertiary", "Switches the deep midnight-violet canvas to #000000." }
                    }
                    button {
                        r#type: "button",
                        aria_pressed: if cfg.oled_mode { "true" } else { "false" },
                        class: if cfg.oled_mode {
                            "h-8 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold cursor-pointer"
                        } else {
                            "h-8 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary text-[12px] font-medium cursor-pointer"
                        },
                        onclick: move |_| studio.set_oled_mode(!cfg.oled_mode, player),
                        if cfg.oled_mode { "OLED On" } else { "Midnight Default" }
                    }
                }

                div { class: "flex items-center justify-between gap-3 pt-2 border-t border-beet-border-subtle",
                    div {
                        p { class: "text-[14px] font-medium text-beet-text-primary", "Floating Always-On-Top Mini-Player" }
                        p { class: "text-[12px] text-beet-text-tertiary", "Compact 360×110px frameless player with 1-click Discovery Keep / Drop." }
                    }
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 text-[12px] font-medium cursor-pointer",
                        onclick: move |_| studio.toggle_mini_player(player),
                        IconPictureInPicture2 { size: 14 }
                        span {
                            if (studio.mini_player_open)() {
                                "Close Mini-Player"
                            } else {
                                "Launch Mini-Player"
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
                        "Track Sharing"
                    }
                }

                div { class: "flex items-center justify-between gap-4",
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "Accept incoming track shares"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary mt-0.5 leading-relaxed",
                            "Allow other household members to share tracks and albums directly into your personal library via zero-copy hardlinks."
                        }
                    }
                    button {
                        r#type: "button",
                        role: "switch",
                        aria_checked: if accept_on { "true" } else { "false" },
                        aria_label: "Accept incoming track shares",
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
                                            "Incoming track shares enabled."
                                        } else {
                                            "Incoming track shares disabled."
                                        });
                                    }
                                    Err(err) => {
                                        accept_shares.set(Some(prev));
                                        accept_error.set(Some(err.clone()));
                                        studio.show_notice(format!(
                                            "Could not update sharing setting: {err}"
                                        ));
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
                        "Connect a Soulbeet server to manage Track Sharing preferences."
                    }
                } else if offline_only {
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "Disable Offline Only mode to update Track Sharing preferences."
                    }
                } else if accept_loading() && accept_shares().is_none() {
                    div { class: "flex items-center gap-2 text-[12px] text-beet-text-tertiary",
                        IconLoader { size: 13 }
                        span { "Loading sharing preference..." }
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
                                "Retry"
                            }
                        }
                    }
                }
            }

            // Storage & Server Card
            section { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-5 space-y-3",
                h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                    "Local Storage & Connection"
                }
                dl { class: "space-y-1.5 text-[12px]",
                    div { class: "flex items-center justify-between gap-3",
                        dt { class: "text-beet-text-tertiary", "Soulbeet Server" }
                        dd { class: "tabular-nums-mono text-beet-text-primary truncate",
                            {cfg.soulbeet_base_url.as_deref().unwrap_or("Not set (Direct Navidrome)")}
                        }
                    }
                    div { class: "flex items-center justify-between gap-3",
                        dt { class: "text-beet-text-tertiary", "SQLite Mirror" }
                        dd { class: "tabular-nums-mono text-beet-text-secondary truncate max-w-md",
                            "{db_path.display()}"
                        }
                    }
                    div { class: "flex items-center justify-between gap-3",
                        dt { class: "text-beet-text-tertiary", "Audio Cache Dir" }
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
                        span { "Disconnect & Reconfigure" }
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
        assert_eq!(link_mode_badge("hardlink").1, "hardlink");
        assert_eq!(link_mode_badge("REFLINK").1, "reflink");
        assert_eq!(link_mode_badge("copy").1, "copy");
        assert_eq!(link_mode_badge("").1, "linked");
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
