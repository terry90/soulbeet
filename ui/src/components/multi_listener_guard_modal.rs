use dioxus::prelude::*;
use shared::client::{AlbumDeleteGuardPreview, DeleteGuardPreview, ListenerProtectionKind};
use soulbeet_i18n::{format as i18n_format, use_i18n, Locale, Translator};

use crate::{IconLoader, IconShieldAlert, IconTrash2, Modal};

/// Explicit modal decision mode derived from [`DeleteGuardPreview`] aligned with
/// `api/src/core/curation.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardModalMode {
    /// Staged discovery track: removes from discovery staging and records rejection.
    PendingDiscovery,
    /// Permanent library track owned solely by caller and deletable from disk.
    PermanentDelete,
    /// Permanent library track protected by another household listener's star/rating/playlist.
    ListenerProtected,
    /// Hard-blocked deletion (e.g. outside library, unresolved path, in use, unreadable listener).
    HardBlocked,
}

/// Classifies a [`DeleteGuardPreview`] into one of the 4 explicit curation guard modes.
pub fn classify_guard_mode(preview: &DeleteGuardPreview) -> GuardModalMode {
    if preview.is_pending_discovery {
        return GuardModalMode::PendingDiscovery;
    }
    if preview.sole_owner && preview.can_delete && preview.other_listeners.is_empty() {
        return GuardModalMode::PermanentDelete;
    }
    let has_listener_protection = preview.other_listeners.iter().any(|p| {
        matches!(
            p.kind,
            ListenerProtectionKind::OtherListenerMark
                | ListenerProtectionKind::OtherListenerPlaylist
        )
    });
    if has_listener_protection {
        return GuardModalMode::ListenerProtected;
    }
    GuardModalMode::HardBlocked
}

/// Human-readable short badge for a [`ListenerProtectionKind`].
pub fn protection_kind_label(kind: ListenerProtectionKind) -> &'static str {
    protection_kind_label_localized(kind, Translator(Locale::En))
}

/// Locale-aware short badge for a [`ListenerProtectionKind`].
pub fn protection_kind_label_localized(
    kind: ListenerProtectionKind,
    t: Translator,
) -> &'static str {
    match kind {
        ListenerProtectionKind::OtherListenerMark => t.guard_kind_favorite(),
        ListenerProtectionKind::OtherListenerPlaylist => t.guard_kind_shared_playlist(),
        ListenerProtectionKind::UnreadableListener => t.guard_kind_protected_account(),
        ListenerProtectionKind::OutsideLibrary => t.guard_kind_outside_library(),
        ListenerProtectionKind::PathUnresolved => t.guard_kind_path_unresolved(),
        ListenerProtectionKind::InUse => t.guard_kind_active_use(),
        ListenerProtectionKind::Other => t.guard_kind_protected(),
    }
}

#[component]
fn RemovalActions(
    label: Option<String>,
    destructive: bool,
    busy: bool,
    on_confirm: EventHandler<()>,
    on_cancel: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let Some(label) = label else {
        return rsx! {
            div { class: "flex justify-end",
                button {
                    r#type: "button",
                    disabled: busy,
                    class: "min-h-11 sm:min-h-9 px-4 rounded-[8px] bg-beet-surface-highest border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-50 disabled:pointer-events-none text-[13px] font-semibold transition-colors cursor-pointer",
                    onclick: move |_| on_cancel.call(()),
                    "{t.modal_close()}"
                }
            }
        };
    };
    let text = match (busy, destructive) {
        (false, _) => label.as_str(),
        (true, true) => t.modal_deleting(),
        (true, false) => t.modal_applying(),
    };
    rsx! {
        div { class: "flex flex-wrap-reverse items-center justify-end gap-2 text-[13px]",
            button {
                r#type: "button",
                disabled: busy,
                class: "grow sm:grow-0 min-h-11 sm:min-h-9 px-4 py-2 rounded-[8px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-50 disabled:pointer-events-none transition-colors cursor-pointer",
                onclick: move |_| on_cancel.call(()),
                "{t.modal_cancel()}"
            }
            button {
                r#type: "button",
                disabled: busy,
                class: "grow sm:grow-0 min-h-11 sm:min-h-9 max-w-full px-4 py-2 rounded-[8px] font-semibold text-beet-text-primary hover:brightness-110 disabled:opacity-50 disabled:pointer-events-none transition-[filter] cursor-pointer",
                class: if destructive { "bg-beet-crimson-solid" } else { "bg-beet-accent-solid" },
                onclick: move |_| on_confirm.call(()),
                "{text}"
            }
        }
    }
}

/// Accessible multi-listener deletion guard dialog powered by [`DeleteGuardPreview`].
///
/// Handles all 4 curation guard states cleanly:
/// 1. `PendingDiscovery`: drops staged track from discovery queue (`Drop Track`).
/// 2. `PermanentDelete`: sole-owner permanent removal from disk (`Delete Permanently`).
/// 3. `ListenerProtected`: lists protecting listeners and preserves disk file while hiding the song from personal mixes.
/// 4. `HardBlocked`: displays blocking reason calmly with a single `Close` button.
#[component]
pub fn MultiListenerGuardModal(
    preview: DeleteGuardPreview,
    track_title: String,
    #[props(default)] track_artist: Option<String>,
    #[props(default)] busy: bool,
    on_confirm: EventHandler<()>,
    on_cancel: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let mode = classify_guard_mode(&preview);

    let track_label = match track_artist.as_deref().filter(|a| !a.trim().is_empty()) {
        Some(artist) => format!("{track_title} · {artist}"),
        None => track_title.clone(),
    };

    let heading = match mode {
        GuardModalMode::PendingDiscovery => t.guard_drop_title(),
        GuardModalMode::PermanentDelete => t.guard_delete_title(),
        GuardModalMode::ListenerProtected => t.guard_protected_title(),
        GuardModalMode::HardBlocked => t.guard_unavailable_title(),
    };

    let is_destructive = matches!(
        mode,
        GuardModalMode::PendingDiscovery | GuardModalMode::PermanentDelete
    );

    let confirm_label = match mode {
        GuardModalMode::PendingDiscovery => Some(t.guard_drop_btn().to_string()),
        GuardModalMode::PermanentDelete => Some(t.guard_delete_btn().to_string()),
        GuardModalMode::ListenerProtected => Some(t.guard_hide_from_mixes().to_string()),
        GuardModalMode::HardBlocked => None,
    };

    rsx! {
        Modal {
            on_close: move |_| {
                if !busy {
                    on_cancel.call(());
                }
            },
            header: rsx! {
                div { class: "flex items-center gap-3",
                    div {
                        class: if is_destructive {
                            "w-9 h-9 rounded-[8px] bg-beet-crimson-surface text-beet-crimson-text flex items-center justify-center shrink-0"
                        } else {
                            "w-9 h-9 rounded-[8px] bg-beet-gold-surface text-beet-gold flex items-center justify-center shrink-0"
                        },
                        if is_destructive {
                            IconTrash2 { size: 18 }
                        } else {
                            IconShieldAlert { size: 18 }
                        }
                    }
                    div { class: "min-w-0",
                        h2 { class: "text-[17px] font-semibold text-beet-text-primary leading-tight",
                            "{heading}"
                        }
                        p { class: "text-[13px] text-beet-text-secondary truncate mt-0.5",
                            "{track_label}"
                        }
                    }
                }
            },
            footer: rsx! {
                RemovalActions {
                    label: confirm_label,
                    destructive: is_destructive,
                    busy,
                    on_confirm,
                    on_cancel,
                }
            },

            // Modal body
            div { class: "space-y-4 text-[14px] leading-[1.5]",
                match mode {
                    GuardModalMode::PendingDiscovery => rsx! {
                        p { class: "text-beet-text-secondary",
                            "{t.guard_drop_body()}"
                        }
                    },
                    GuardModalMode::PermanentDelete => rsx! {
                        p { class: "text-beet-text-secondary",
                            "{t.guard_delete_body()}"
                        }
                        if !preview.own_playlists.is_empty() {
                            div { class: "p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle space-y-1.5",
                                p { class: "text-[11px] tabular-nums-mono font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                    "{t.guard_also_in_playlists()}"
                                }
                                ul { class: "space-y-1 text-[13px] text-beet-text-primary",
                                    for playlist in preview.own_playlists.iter() {
                                        li { key: "{playlist}", "• {playlist}" }
                                    }
                                }
                            }
                        }
                    },
                    GuardModalMode::ListenerProtected => rsx! {
                        p { class: "text-beet-text-secondary",
                            "{t.guard_protected_body()}"
                        }
                        ul {
                            class: "space-y-2",
                            aria_label: t.guard_listeners_aria(),
                            for (idx, item) in preview.other_listeners.iter().enumerate() {
                                li {
                                    key: "{idx}-{item.summary}",
                                    class: "flex items-start justify-between gap-3 p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle",
                                    span { class: "text-[13px] text-beet-text-primary",
                                        "{item.summary}"
                                    }
                                    span { class: "shrink-0 px-2 py-0.5 rounded-full bg-beet-surface-highest text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider",
                                        "{protection_kind_label_localized(item.kind, t)}"
                                    }
                                }
                            }
                        }
                    },
                    GuardModalMode::HardBlocked => rsx! {
                        p { class: "text-beet-text-secondary",
                            "{t.guard_unavailable_body()}"
                        }
                        if let Some(reason) = preview.block_reason.as_deref().filter(|r| !r.trim().is_empty()) {
                            div { class: "p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle text-[13px] text-beet-text-primary",
                                "{reason}"
                            }
                        }
                        if !preview.other_listeners.is_empty() {
                            ul {
                                class: "space-y-2",
                                aria_label: t.guard_reasons_aria(),
                                for (idx, item) in preview.other_listeners.iter().enumerate() {
                                    li {
                                        key: "{idx}-{item.summary}",
                                        class: "flex items-start justify-between gap-3 p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle",
                                        span { class: "text-[13px] text-beet-text-primary",
                                            "{item.summary}"
                                        }
                                        span { class: "shrink-0 px-2 py-0.5 rounded-full bg-beet-surface-highest text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider",
                                            "{protection_kind_label_localized(item.kind, t)}"
                                        }
                                    }
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

/// Explicit modal decision mode derived from [`AlbumDeleteGuardPreview`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlbumGuardModalMode {
    /// Every track in the album can be deleted from disk (or dropped from discovery).
    DeleteAll,
    /// Some tracks will be deleted from disk while others are protected or blocked.
    PartialDelete,
    /// Zero tracks can be deleted from disk, but other-listener tracks can be unstarred & hidden.
    ProtectAll,
    /// No tracks can be deleted or protected (all hard-blocked or empty album).
    HardBlocked,
}

/// Classifies an [`AlbumDeleteGuardPreview`] into one of the 4 explicit album guard modes.
pub fn classify_album_guard_mode(preview: &AlbumDeleteGuardPreview) -> AlbumGuardModalMode {
    let removable = preview.deletable_tracks + preview.pending_discovery_tracks;
    if removable > 0 {
        if preview.protected_tracks == 0 && preview.hard_blocked_tracks == 0 {
            AlbumGuardModalMode::DeleteAll
        } else {
            AlbumGuardModalMode::PartialDelete
        }
    } else if preview.protected_tracks > 0 {
        AlbumGuardModalMode::ProtectAll
    } else {
        AlbumGuardModalMode::HardBlocked
    }
}

/// An album someone asked to delete.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumDeletion {
    pub album_id: String,
    pub album_name: String,
    pub artist: String,
    /// What the check found, `None` while it runs.
    pub preview: Option<AlbumDeleteGuardPreview>,
    pub busy: bool,
}

/// Deletes an album from disk and Beets: the check of who else listens to it, then what it found,
/// in one dialog.
#[component]
pub fn AlbumDeleteGuardModal(
    deletion: AlbumDeletion,
    on_confirm: EventHandler<()>,
    on_cancel: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let AlbumDeletion { album_name, artist, preview, busy, .. } = deletion;
    let mode = preview.as_ref().map(classify_album_guard_mode);

    let album_label = if artist.trim().is_empty() {
        album_name
    } else {
        format!("{album_name} · {artist}")
    };

    let heading = match mode {
        None => t.guard_checking_album(),
        Some(AlbumGuardModalMode::DeleteAll) => t.guard_album_delete_all_title(),
        Some(AlbumGuardModalMode::PartialDelete) => t.guard_album_delete_partial_title(),
        Some(AlbumGuardModalMode::ProtectAll) => t.guard_album_protected_title(),
        Some(AlbumGuardModalMode::HardBlocked) => t.guard_unavailable_title(),
    };

    let is_destructive = matches!(
        mode,
        Some(AlbumGuardModalMode::DeleteAll | AlbumGuardModalMode::PartialDelete)
    );

    let removable = preview
        .as_ref()
        .map_or(0, |found| found.deletable_tracks + found.pending_discovery_tracks);
    let confirm_label = match mode {
        Some(AlbumGuardModalMode::DeleteAll) => Some(t.guard_delete_album_btn().to_string()),
        Some(AlbumGuardModalMode::PartialDelete) => {
            Some(t.guard_delete_n_tracks_btn(removable as u64))
        }
        Some(AlbumGuardModalMode::ProtectAll) => Some(t.guard_hide_from_mixes().to_string()),
        Some(AlbumGuardModalMode::HardBlocked) | None => None,
    };

    rsx! {
        Modal {
            on_close: move |_| {
                if !busy {
                    on_cancel.call(());
                }
            },
            header: rsx! {
                div { class: "flex items-center gap-3",
                    div {
                        class: "w-9 h-9 rounded-[8px] flex items-center justify-center shrink-0",
                        class: if mode.is_none() {
                            "bg-beet-surface-high text-beet-text-secondary"
                        } else if is_destructive {
                            "bg-beet-crimson-surface text-beet-crimson-text"
                        } else {
                            "bg-beet-gold-surface text-beet-gold"
                        },
                        if mode.is_none() {
                            IconLoader { size: 18 }
                        } else if is_destructive {
                            IconTrash2 { size: 18 }
                        } else {
                            IconShieldAlert { size: 18 }
                        }
                    }
                    div { class: "min-w-0",
                        h2 { class: "text-[17px] font-semibold text-beet-text-primary leading-tight",
                            "{heading}"
                        }
                        p { class: "text-[13px] text-beet-text-secondary truncate mt-0.5",
                            "{album_label}"
                        }
                    }
                }
            },
            footer: rsx! {
                if mode.is_none() {
                    div { class: "flex justify-end",
                        button {
                            r#type: "button",
                            class: "grow sm:grow-0 min-h-11 sm:min-h-9 px-4 py-2 rounded-[8px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                            onclick: move |_| on_cancel.call(()),
                            "{t.modal_cancel()}"
                        }
                    }
                } else {
                    RemovalActions {
                        label: confirm_label,
                        destructive: is_destructive,
                        busy,
                        on_confirm,
                        on_cancel,
                    }
                }
            },

            if let Some(preview) = preview {
                AlbumGuardFindings { preview }
            } else {
                // As high as the usual answer, so the buttons stay where they are.
                p {
                    role: "status",
                    class: "min-h-[139px] sm:min-h-[104px] text-[14px] leading-[1.5] text-beet-text-secondary",
                    "{t.guard_checking_album_body()}"
                }
            }
        }
    }
}

#[component]
fn AlbumGuardFindings(preview: AlbumDeleteGuardPreview) -> Element {
    let t = use_i18n();
    let mode = classify_album_guard_mode(&preview);
    let removable = preview.deletable_tracks + preview.pending_discovery_tracks;
    let size_suffix = if preview.deletable_bytes > 0 {
        format!(" ({})", i18n_format::format_bytes(t.0, preview.deletable_bytes))
    } else {
        String::new()
    };

    rsx! {
        div { class: "space-y-4 text-[14px] leading-[1.5]",
            match mode {
                AlbumGuardModalMode::DeleteAll => rsx! {
                    p { class: "text-beet-text-secondary",
                        "{t.guard_album_delete_all_body(preview.total_tracks as u64, removable, &size_suffix)}"
                    }
                },
                AlbumGuardModalMode::PartialDelete => rsx! {
                    p { class: "text-beet-text-secondary",
                        "{t.guard_album_delete_partial_body(preview.total_tracks as u64, removable, &size_suffix)}"
                    }
                },
                AlbumGuardModalMode::ProtectAll => rsx! {
                    p { class: "text-beet-text-secondary",
                        "{t.guard_album_protected_body(preview.total_tracks as u64)}"
                    }
                },
                AlbumGuardModalMode::HardBlocked => rsx! {
                    p { class: "text-beet-text-secondary",
                        "{t.guard_album_unavailable_body()}"
                    }
                },
            }

            // Hiding affects the whole album, including tracks blocked from deletion.
            if mode != AlbumGuardModalMode::ProtectAll {
                div { class: "p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle space-y-1.5 text-[13px]",
                    if preview.deletable_tracks > 0 {
                        div { class: "flex items-center justify-between gap-2 text-beet-crimson-text",
                            span { "{t.guard_album_row_permanent()}" }
                            span { class: "tabular-nums-mono font-semibold",
                                "{preview.deletable_tracks}{size_suffix}"
                            }
                        }
                    }
                    if preview.pending_discovery_tracks > 0 {
                        div { class: "flex items-center justify-between gap-2 text-beet-text-primary",
                            span { "{t.guard_album_row_discovery()}" }
                            span { class: "tabular-nums-mono font-semibold",
                                "{preview.pending_discovery_tracks}"
                            }
                        }
                    }
                    if preview.protected_tracks > 0 {
                        div { class: "flex items-center justify-between gap-2 text-beet-gold",
                            span { "{t.guard_album_row_protected()}" }
                            span { class: "tabular-nums-mono font-semibold",
                                "{preview.protected_tracks}"
                            }
                        }
                    }
                    if preview.hard_blocked_tracks > 0 {
                        div { class: "flex items-center justify-between gap-2 text-beet-text-secondary",
                            span { "{t.guard_album_row_unavailable()}" }
                            span { class: "tabular-nums-mono font-semibold",
                                "{preview.hard_blocked_tracks}"
                            }
                        }
                    }
                }
            }

            if !preview.own_playlists.is_empty() {
                div { class: "p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle space-y-1.5",
                    p { class: "text-[11px] tabular-nums-mono font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "{t.guard_also_in_playlists()}"
                    }
                    ul { class: "space-y-1 text-[13px] text-beet-text-primary",
                        for playlist in preview.own_playlists.iter() {
                            li { key: "{playlist}", "• {playlist}" }
                        }
                    }
                }
            }

            if !preview.other_listeners.is_empty() {
                ul {
                    class: "space-y-2",
                    aria_label: t.guard_album_listeners_aria(),
                    for (idx, item) in preview.other_listeners.iter().enumerate() {
                        li {
                            key: "{idx}-{item.summary}",
                            class: "flex items-start justify-between gap-3 p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle",
                            span { class: "text-[13px] text-beet-text-primary",
                                "{item.summary}"
                            }
                            span { class: "shrink-0 px-2 py-0.5 rounded-full bg-beet-surface-highest text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider",
                                "{protection_kind_label_localized(item.kind, t)}"
                            }
                        }
                    }
                }
            }

            if !preview.block_reasons.is_empty() {
                div { class: "space-y-1.5",
                    for (idx, reason) in preview.block_reasons.iter().enumerate() {
                        div {
                            key: "blk-{idx}",
                            class: "p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle text-[13px] text-beet-text-primary",
                            "{reason}"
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
    use shared::client::ListenerProtection;

    fn render_modal(preview: DeleteGuardPreview) -> String {
        let mut dom = VirtualDom::new_with_props(
            |preview: DeleteGuardPreview| {
                rsx! {
                    MultiListenerGuardModal {
                        preview,
                        track_title: "Midnight City".to_string(),
                        track_artist: Some("M83".to_string()),
                        on_confirm: |_| {},
                        on_cancel: |_| {},
                    }
                }
            },
            preview,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn classifies_all_four_guard_modes_accurately() {
        let discovery = DeleteGuardPreview {
            song_id: "d1".into(),
            is_pending_discovery: true,
            discovery_track_id: Some("dt1".into()),
            can_delete: true,
            sole_owner: true,
            other_listeners: vec![],
            own_playlists: vec![],
            block_reason: None,
        };
        assert_eq!(
            classify_guard_mode(&discovery),
            GuardModalMode::PendingDiscovery
        );

        let sole = DeleteGuardPreview {
            song_id: "s1".into(),
            is_pending_discovery: false,
            discovery_track_id: None,
            can_delete: true,
            sole_owner: true,
            other_listeners: vec![],
            own_playlists: vec!["Late Night".into()],
            block_reason: None,
        };
        assert_eq!(classify_guard_mode(&sole), GuardModalMode::PermanentDelete);

        let listener_protected = DeleteGuardPreview {
            song_id: "s2".into(),
            is_pending_discovery: false,
            discovery_track_id: None,
            can_delete: false,
            sole_owner: false,
            other_listeners: vec![ListenerProtection {
                kind: ListenerProtectionKind::OtherListenerPlaylist,
                summary: "In Marie's Road Trip".into(),
            }],
            own_playlists: vec![],
            block_reason: None,
        };
        assert_eq!(
            classify_guard_mode(&listener_protected),
            GuardModalMode::ListenerProtected
        );

        let hard_blocked = DeleteGuardPreview {
            song_id: "s3".into(),
            is_pending_discovery: false,
            discovery_track_id: None,
            can_delete: false,
            sole_owner: false,
            other_listeners: vec![ListenerProtection {
                kind: ListenerProtectionKind::OutsideLibrary,
                summary: "File sits outside managed library root".into(),
            }],
            own_playlists: vec![],
            block_reason: Some("Outside managed library".into()),
        };
        assert_eq!(
            classify_guard_mode(&hard_blocked),
            GuardModalMode::HardBlocked
        );
    }

    #[test]
    fn renders_all_four_guard_variants_cleanly_in_ssr() {
        // 1. Pending discovery
        let html_disc = render_modal(DeleteGuardPreview {
            song_id: "d1".into(),
            is_pending_discovery: true,
            discovery_track_id: Some("dt1".into()),
            can_delete: true,
            sole_owner: true,
            other_listeners: vec![],
            own_playlists: vec![],
            block_reason: None,
        });
        assert!(html_disc.contains("Drop from discovery?"), "{html_disc}");
        assert!(html_disc.contains("Drop Track"), "{html_disc}");

        // 2. Permanent delete
        let html_perm = render_modal(DeleteGuardPreview {
            song_id: "s1".into(),
            is_pending_discovery: false,
            discovery_track_id: None,
            can_delete: true,
            sole_owner: true,
            other_listeners: vec![],
            own_playlists: vec!["Late Night".into()],
            block_reason: None,
        });
        assert!(html_perm.contains("Delete permanently?"), "{html_perm}");
        assert!(html_perm.contains("Delete Permanently"), "{html_perm}");
        assert!(html_perm.contains("Late Night"), "{html_perm}");

        // 3. Listener protected
        let html_shared = render_modal(DeleteGuardPreview {
            song_id: "s2".into(),
            is_pending_discovery: false,
            discovery_track_id: None,
            can_delete: false,
            sole_owner: false,
            other_listeners: vec![ListenerProtection {
                kind: ListenerProtectionKind::OtherListenerMark,
                summary: "Marie starred and rated 5★".into(),
            }],
            own_playlists: vec![],
            block_reason: None,
        });
        assert!(
            html_shared.contains("Protected by other listeners"),
            "{html_shared}"
        );
        assert!(
            html_shared.contains("Marie starred and rated 5★"),
            "{html_shared}"
        );
        assert!(html_shared.contains(">Hide from my mixes</button>"), "{html_shared}");
        assert!(html_shared.contains("1 star"), "{html_shared}");

        // 4. Hard-blocked (Close only, no confirm action)
        let html_blocked = render_modal(DeleteGuardPreview {
            song_id: "s3".into(),
            is_pending_discovery: false,
            discovery_track_id: None,
            can_delete: false,
            sole_owner: false,
            other_listeners: vec![ListenerProtection {
                kind: ListenerProtectionKind::PathUnresolved,
                summary: "Navidrome path could not be mapped".into(),
            }],
            own_playlists: vec![],
            block_reason: Some("Enable ReportRealPath in Navidrome".into()),
        });
        assert!(
            html_blocked.contains("Deletion unavailable"),
            "{html_blocked}"
        );
        assert!(
            html_blocked.contains("Enable ReportRealPath in Navidrome"),
            "{html_blocked}"
        );
        assert!(html_blocked.contains(">Close</button>"), "{html_blocked}");
        assert!(
            !html_blocked.contains("Delete Permanently"),
            "{html_blocked}"
        );
        assert!(
            !html_blocked.contains("Hide from my mixes"),
            "{html_blocked}"
        );
    }

    fn render_album_modal(preview: AlbumDeleteGuardPreview) -> String {
        let mut dom = VirtualDom::new_with_props(
            |deletion: AlbumDeletion| {
                rsx! {
                    AlbumDeleteGuardModal { deletion, on_confirm: |_| {}, on_cancel: |_| {} }
                }
            },
            AlbumDeletion {
                album_id: preview.album_id.clone(),
                album_name: preview.album_name.clone(),
                artist: preview.artist.clone(),
                preview: Some(preview),
                busy: false,
            },
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn an_album_is_named_while_it_is_checked_and_offers_no_deletion_yet() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                AlbumDeleteGuardModal {
                    deletion: AlbumDeletion {
                        album_id: "al1".into(),
                        album_name: "Night Garden".into(),
                        artist: "Hollow Pines".into(),
                        preview: None,
                        busy: false,
                    },
                    on_confirm: |_| {},
                    on_cancel: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Checking album files"), "{html}");
        assert!(html.contains("Night Garden · Hollow Pines"), "{html}");
        assert!(html.contains(">Cancel</button>"), "{html}");
        assert!(!html.contains("Delete"), "{html}");
    }

    #[test]
    fn album_delete_guard_modal_renders_all_four_modes() {
        let delete_all = render_album_modal(AlbumDeleteGuardPreview {
            album_id: "al1".into(),
            album_name: "Hurry Up, We're Dreaming".into(),
            artist: "M83".into(),
            total_tracks: 10,
            deletable_tracks: 10,
            pending_discovery_tracks: 0,
            protected_tracks: 0,
            hard_blocked_tracks: 0,
            deletable_bytes: 250 * 1024 * 1024,
            other_listeners: vec![],
            own_playlists: vec!["Roadtrip".into()],
            block_reasons: vec![],
            tracks: vec![],
        });
        assert!(delete_all.contains("Delete album permanently?"), "{delete_all}");
        assert!(delete_all.contains("Delete Album"), "{delete_all}");
        assert!(delete_all.contains("250.0 MB"), "{delete_all}");
        assert!(delete_all.contains("Roadtrip"), "{delete_all}");

        let partial = render_album_modal(AlbumDeleteGuardPreview {
            album_id: "al2".into(),
            album_name: "Shared LP".into(),
            artist: "Duo".into(),
            total_tracks: 8,
            deletable_tracks: 5,
            pending_discovery_tracks: 0,
            protected_tracks: 3,
            hard_blocked_tracks: 0,
            deletable_bytes: 50 * 1024 * 1024,
            other_listeners: vec![ListenerProtection {
                kind: ListenerProtectionKind::OtherListenerMark,
                summary: "Bob starred 3 tracks".into(),
            }],
            own_playlists: vec![],
            block_reasons: vec![],
            tracks: vec![],
        });
        assert!(partial.contains("Delete album tracks?"), "{partial}");
        assert!(partial.contains("Delete 5 Tracks"), "{partial}");
        assert!(partial.contains("Bob starred 3 tracks"), "{partial}");

        let protected = AlbumDeleteGuardPreview {
            album_id: "al3".into(),
            album_name: "Household Fav".into(),
            artist: "Band".into(),
            total_tracks: 4,
            deletable_tracks: 0,
            pending_discovery_tracks: 0,
            protected_tracks: 4,
            hard_blocked_tracks: 0,
            deletable_bytes: 0,
            other_listeners: vec![ListenerProtection {
                kind: ListenerProtectionKind::OtherListenerPlaylist,
                summary: "In Bob's playlist".into(),
            }],
            own_playlists: vec![],
            block_reasons: vec![],
            tracks: vec![],
        };
        let protect_all = render_album_modal(protected.clone());
        assert!(
            protect_all.contains("Album protected by other listeners"),
            "{protect_all}"
        );
        assert!(protect_all.contains(">Hide from my mixes</button>"), "{protect_all}");
        assert!(protect_all.contains("1 star"), "{protect_all}");

        let mixed = render_album_modal(AlbumDeleteGuardPreview {
            protected_tracks: 3,
            hard_blocked_tracks: 1,
            ..protected
        });
        assert!(mixed.contains("all 4 songs"), "{mixed}");
        assert!(!mixed.contains("skipped"), "{mixed}");

        let blocked = render_album_modal(AlbumDeleteGuardPreview {
            album_id: "al4".into(),
            album_name: "External".into(),
            artist: "Artist".into(),
            total_tracks: 2,
            deletable_tracks: 0,
            pending_discovery_tracks: 0,
            protected_tracks: 0,
            hard_blocked_tracks: 2,
            deletable_bytes: 0,
            other_listeners: vec![],
            own_playlists: vec![],
            block_reasons: vec!["The file is not inside one of your library folders".into()],
            tracks: vec![],
        });
        assert!(blocked.contains("Deletion unavailable"), "{blocked}");
        assert!(blocked.contains(">Close</button>"), "{blocked}");
        assert!(!blocked.contains("Delete Album"), "{blocked}");
    }
}
