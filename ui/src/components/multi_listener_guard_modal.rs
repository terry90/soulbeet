use dioxus::prelude::*;
use shared::client::{AlbumDeleteGuardPreview, DeleteGuardPreview, ListenerProtectionKind};
use soulbeet_i18n::{format as i18n_format, use_i18n, Locale, Translator};

use crate::{ChangingWords, IconLoader, IconShieldAlert, IconTrash2, Modal, OneStarDeletion};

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

/// The frame of both dialogs, from the check to its answer. Title, findings and buttons have the
/// room of every answer from the start: Cancel never moves, and nothing else comes to its place.
#[component]
fn GuardDialog(
    title: String,
    /// Everything the title can say.
    titles: Vec<&'static str>,
    /// What is to be deleted, below the title.
    subject: String,
    #[props(default)] checking: bool,
    destructive: bool,
    /// The word of the button that acts. Its room stays empty without one.
    confirm: Option<String>,
    /// Everything that button can offer.
    offers: Vec<String>,
    busy: bool,
    /// The height the findings get, as classes. Longer ones scroll.
    room: &'static str,
    on_confirm: EventHandler<()>,
    on_cancel: EventHandler<()>,
    children: Element,
) -> Element {
    let t = use_i18n();
    let cancel = move || {
        if !busy {
            on_cancel.call(());
        }
    };
    let words = || {
        let working = [t.modal_deleting(), t.modal_applying()];
        offers.iter().cloned().chain(working.map(String::from)).collect::<Vec<_>>()
    };
    let leaves = if confirm.is_none() && !checking { t.modal_close() } else { t.modal_cancel() };
    // The size the window gives every title, so that the room for the others is the same.
    const TITLE: &str = "text-[18px] font-semibold leading-[24px]";
    const BUTTON: &str = "grow sm:grow-0 max-w-full min-h-[44px] sm:min-h-[36px] px-4 py-2 rounded-[8px]";

    rsx! {
        Modal {
            on_close: move |_| cancel(),
            header: rsx! {
                div { class: "flex items-center gap-3",
                    div {
                        class: "w-9 h-9 rounded-[8px] flex items-center justify-center shrink-0",
                        class: if checking {
                            "bg-beet-surface-high text-beet-text-secondary"
                        } else if destructive {
                            "bg-beet-crimson-surface text-beet-crimson-text"
                        } else {
                            "bg-beet-gold-surface text-beet-gold"
                        },
                        if checking {
                            IconLoader { size: 18 }
                        } else if destructive {
                            IconTrash2 { size: 18 }
                        } else {
                            IconShieldAlert { size: 18 }
                        }
                    }
                    div { class: "grid min-w-0 items-center",
                        div { class: "col-start-1 row-start-1 min-w-0",
                            h2 { class: "{TITLE} text-beet-text-primary", "{title}" }
                            p { class: "mt-[2px] text-[13px] leading-[20px] text-beet-text-secondary truncate",
                                "{subject}"
                            }
                        }
                        for (index, other) in titles.into_iter().enumerate() {
                            p {
                                key: "{index}",
                                class: "invisible col-start-1 row-start-1 min-w-0 pb-[22px] {TITLE}",
                                aria_hidden: "true",
                                "{other}"
                            }
                        }
                    }
                }
            },
            footer: rsx! {
                div { class: "flex flex-wrap-reverse items-center justify-end gap-2 text-[13px]",
                    button {
                        r#type: "button",
                        aria_disabled: busy,
                        class: "{BUTTON} font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high aria-disabled:opacity-50 aria-disabled:pointer-events-none transition-colors cursor-pointer",
                        onclick: move |_| cancel(),
                        ChangingWords {
                            words: vec![t.modal_cancel().to_string(), t.modal_close().to_string()],
                            showing: leaves,
                        }
                    }
                    if let Some(label) = confirm {
                        button {
                            r#type: "button",
                            aria_busy: busy,
                            aria_disabled: busy,
                            class: "{BUTTON} font-semibold text-beet-text-primary hover:brightness-110 aria-disabled:opacity-50 aria-disabled:pointer-events-none transition-[filter] cursor-pointer",
                            class: if destructive { "bg-beet-crimson-solid" } else { "bg-beet-accent-solid" },
                            onclick: move |_| {
                                if !busy {
                                    on_confirm.call(());
                                }
                            },
                            ChangingWords {
                                words: words(),
                                showing: match (busy, destructive) {
                                    (false, _) => label,
                                    (true, true) => t.modal_deleting().to_string(),
                                    (true, false) => t.modal_applying().to_string(),
                                },
                            }
                        }
                    } else {
                        div { class: "{BUTTON} font-semibold", aria_hidden: "true",
                            ChangingWords { words: words(), showing: "" }
                        }
                    }
                }
            },

            // Stays while its words change, so that the answer is read out as well.
            div { role: "status", class: "{room}",
                // Longer findings reach over the end of the room and need the space below them again.
                div { class: "pb-10 space-y-4 text-[14px] leading-[1.5]", {children} }
            }
        }
    }
}

/// Follows what hiding does: the one star it gives can delete the song later on.
#[component]
fn OneStarMayDelete(one_star: OneStarDeletion) -> Element {
    let t = use_i18n();
    rsx! {
        if one_star.may_delete() {
            " "
            span { class: "text-beet-text-primary", "{t.guard_one_star_may_delete()}" }
        }
    }
}

/// Accessible multi-listener deletion guard dialog powered by [`DeleteGuardPreview`].
///
/// While the song is checked (`preview: None`) it offers nothing but `Cancel`, then one of the 4
/// curation guard states:
/// 1. `PendingDiscovery`: drops staged track from discovery queue (`Drop Track`).
/// 2. `PermanentDelete`: sole-owner permanent removal from disk (`Delete Permanently`).
/// 3. `ListenerProtected`: lists protecting listeners and preserves disk file while hiding the song from personal mixes.
/// 4. `HardBlocked`: displays blocking reason calmly with a single `Close` button.
#[component]
pub fn MultiListenerGuardModal(
    preview: Option<DeleteGuardPreview>,
    one_star: OneStarDeletion,
    track_title: String,
    #[props(default)] track_artist: Option<String>,
    #[props(default)] busy: bool,
    on_confirm: EventHandler<()>,
    on_cancel: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let mode = preview.as_ref().map(classify_guard_mode);

    let track_label = match track_artist.as_deref().filter(|a| !a.trim().is_empty()) {
        Some(artist) => format!("{track_title} · {artist}"),
        None => track_title.clone(),
    };

    let (heading, confirm_label) = match mode {
        None => (t.guard_checking_file(), None),
        Some(GuardModalMode::PendingDiscovery) => (t.guard_drop_title(), Some(t.guard_drop_btn())),
        Some(GuardModalMode::PermanentDelete) => (t.guard_delete_title(), Some(t.guard_delete_btn())),
        Some(GuardModalMode::ListenerProtected) => {
            (t.guard_protected_title(), Some(t.guard_hide_from_mixes()))
        }
        Some(GuardModalMode::HardBlocked) => (t.guard_unavailable_title(), None),
    };

    rsx! {
        GuardDialog {
            title: heading,
            titles: vec![
                t.guard_checking_file(),
                t.guard_drop_title(),
                t.guard_delete_title(),
                t.guard_protected_title(),
                t.guard_unavailable_title(),
            ],
            subject: track_label,
            checking: mode.is_none(),
            destructive: matches!(
                mode,
                Some(GuardModalMode::PendingDiscovery | GuardModalMode::PermanentDelete)
            ),
            confirm: confirm_label.map(String::from),
            offers: [t.guard_drop_btn(), t.guard_delete_btn(), t.guard_hide_from_mixes()]
                .map(String::from)
                .to_vec(),
            busy,
            room: "h-[126px] sm:h-[104px]",
            on_confirm,
            on_cancel,

            if let Some(preview) = preview {
                SongGuardFindings { preview, one_star }
            } else {
                p { class: "text-beet-text-secondary", "{t.guard_checking_file_body()}" }
            }
        }
    }
}

#[component]
fn SongGuardFindings(preview: DeleteGuardPreview, one_star: OneStarDeletion) -> Element {
    let t = use_i18n();
    rsx! {
        match classify_guard_mode(&preview) {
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
                    OneStarMayDelete { one_star }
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
    one_star: OneStarDeletion,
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

    let removable = preview
        .as_ref()
        .map_or(0, |found| found.deletable_tracks + found.pending_discovery_tracks);
    let (heading, confirm_label) = match mode {
        None => (t.guard_checking_album(), None),
        Some(AlbumGuardModalMode::DeleteAll) => {
            (t.guard_album_delete_all_title(), Some(t.guard_delete_album_btn().to_string()))
        }
        Some(AlbumGuardModalMode::PartialDelete) => (
            t.guard_album_delete_partial_title(),
            Some(t.guard_delete_n_tracks_btn(removable as u64)),
        ),
        Some(AlbumGuardModalMode::ProtectAll) => {
            (t.guard_album_protected_title(), Some(t.guard_hide_from_mixes().to_string()))
        }
        Some(AlbumGuardModalMode::HardBlocked) => (t.guard_unavailable_title(), None),
    };
    // Up to three digits, which differ in width.
    let counts = (1..=9).map(|digit| t.guard_delete_n_tracks_btn(digit * 111));

    rsx! {
        GuardDialog {
            title: heading,
            titles: vec![
                t.guard_checking_album(),
                t.guard_album_delete_all_title(),
                t.guard_album_delete_partial_title(),
                t.guard_album_protected_title(),
                t.guard_unavailable_title(),
            ],
            subject: album_label,
            checking: mode.is_none(),
            destructive: matches!(
                mode,
                Some(AlbumGuardModalMode::DeleteAll | AlbumGuardModalMode::PartialDelete)
            ),
            confirm: confirm_label,
            offers: [t.guard_delete_album_btn(), t.guard_hide_from_mixes()]
                .map(String::from)
                .into_iter()
                .chain(counts)
                .collect::<Vec<_>>(),
            busy,
            room: "h-[190px] sm:h-[150px]",
            on_confirm,
            on_cancel,

            if let Some(preview) = preview {
                AlbumGuardFindings { preview, one_star }
            } else {
                p { class: "text-beet-text-secondary", "{t.guard_checking_album_body()}" }
            }
        }
    }
}

#[component]
fn AlbumGuardFindings(preview: AlbumDeleteGuardPreview, one_star: OneStarDeletion) -> Element {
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
                        if preview.protected_tracks > 0 {
                            OneStarMayDelete { one_star }
                        }
                    }
                },
                AlbumGuardModalMode::ProtectAll => rsx! {
                    p { class: "text-beet-text-secondary",
                        "{t.guard_album_protected_body(preview.total_tracks as u64)}"
                        OneStarMayDelete { one_star }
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

    /// The page without the words that only keep room for others.
    fn seen(html: &str) -> String {
        let shown = html.split('<').map(|part| match part.split_once('>') {
            Some((tag, _)) if tag.contains("aria-hidden=\"true\"") => format!("<{tag}>"),
            _ => format!("<{part}"),
        });
        shown.collect()
    }

    /// The words of the buttons at the end.
    fn buttons(html: &str) -> Vec<String> {
        let all = html.split("<button").skip(1).filter_map(|rest| rest.split("</button>").next());
        let words = all.map(|button| {
            button.split('>').skip(1).filter_map(|part| part.split('<').next()).collect::<String>()
        });
        words.filter(|words| !words.is_empty()).collect()
    }

    /// The buttons as they are built: what decides about their size.
    fn footer(html: &str) -> &str {
        &html[html.find("flex-wrap-reverse").expect("a row of buttons")..]
    }

    fn render_modal(preview: Option<DeleteGuardPreview>) -> String {
        let mut dom = VirtualDom::new_with_props(
            |preview: Option<DeleteGuardPreview>| {
                rsx! {
                    MultiListenerGuardModal {
                        preview,
                        one_star: OneStarDeletion::Off,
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

    fn render_song(preview: DeleteGuardPreview) -> String {
        seen(&render_modal(Some(preview)))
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
        let html_disc = render_song(DeleteGuardPreview {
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
        assert_eq!(buttons(&html_disc), ["Cancel", "Drop Track"]);

        // 2. Permanent delete
        let html_perm = render_song(DeleteGuardPreview {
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
        assert_eq!(buttons(&html_perm), ["Cancel", "Delete Permanently"]);
        assert!(html_perm.contains("Late Night"), "{html_perm}");

        // 3. Listener protected
        let html_shared = render_song(DeleteGuardPreview {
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
        assert_eq!(buttons(&html_shared), ["Cancel", "Hide from my mixes"]);
        assert!(html_shared.contains("1 star"), "{html_shared}");

        // 4. Hard-blocked (Close only, no confirm action)
        let html_blocked = render_song(DeleteGuardPreview {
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
        assert_eq!(buttons(&html_blocked), ["Close"]);

        // 5. Nothing is offered while the song is checked
        let html_checking = seen(&render_modal(None));
        assert!(html_checking.contains("Checking library file"), "{html_checking}");
        assert!(html_checking.contains("Midnight City · M83"), "{html_checking}");
        assert_eq!(buttons(&html_checking), ["Cancel"]);
    }

    #[test]
    fn what_hides_songs_says_that_one_star_can_delete_them_unless_that_is_known_to_be_off() {
        const SAID: &str = "While one-star deletion is on, songs with 1 star can be deleted";
        let album = |deletable_tracks, protected_tracks| AlbumDeleteGuardPreview {
            album_id: "al1".into(),
            album_name: "Night Garden".into(),
            artist: "Hollow Pines".into(),
            total_tracks: 12,
            deletable_tracks,
            pending_discovery_tracks: 0,
            protected_tracks,
            hard_blocked_tracks: 0,
            deletable_bytes: 0,
            other_listeners: vec![],
            own_playlists: vec![],
            block_reasons: vec![],
            tracks: vec![],
        };
        let song = DeleteGuardPreview {
            song_id: "s1".into(),
            is_pending_discovery: false,
            discovery_track_id: None,
            can_delete: false,
            sole_owner: false,
            other_listeners: vec![ListenerProtection {
                kind: ListenerProtectionKind::OtherListenerMark,
                summary: "Listener 2".into(),
            }],
            own_playlists: vec![],
            block_reason: None,
        };
        let says = |found: Element| dioxus_ssr::render_element(found).contains(SAID);
        for one_star in [
            OneStarDeletion::On,
            OneStarDeletion::Unknown,
            OneStarDeletion::Checking,
            OneStarDeletion::Off,
        ] {
            let may = one_star != OneStarDeletion::Off;
            let preview = song.clone();
            assert_eq!(says(rsx! { SongGuardFindings { preview, one_star } }), may, "{one_star:?}");
            for (deletable, protected) in [(0, 12), (9, 3)] {
                let preview = album(deletable, protected);
                assert_eq!(says(rsx! { AlbumGuardFindings { preview, one_star } }), may, "{one_star:?}");
            }
            let preview = album(12, 0);
            assert!(!says(rsx! { AlbumGuardFindings { preview, one_star } }), "nothing is hidden");
        }
    }

    fn render_deletion(preview: Option<AlbumDeleteGuardPreview>, busy: bool) -> String {
        let mut dom = VirtualDom::new_with_props(
            |deletion: AlbumDeletion| {
                rsx! {
                    AlbumDeleteGuardModal {
                        deletion,
                        one_star: OneStarDeletion::Off,
                        on_confirm: |_| {},
                        on_cancel: |_| {},
                    }
                }
            },
            AlbumDeletion {
                album_id: "al1".into(),
                album_name: "Night Garden".into(),
                artist: "Hollow Pines".into(),
                preview,
                busy,
            },
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn render_album_modal(preview: AlbumDeleteGuardPreview) -> String {
        seen(&render_deletion(Some(preview), false))
    }

    #[test]
    fn an_album_is_named_while_it_is_checked_and_offers_no_deletion_yet() {
        let html = seen(&render_deletion(None, false));
        assert!(html.contains("Checking album files"), "{html}");
        assert!(html.contains("Night Garden · Hollow Pines"), "{html}");
        assert_eq!(buttons(&html), ["Cancel"]);
        assert!(!html.contains("Delete"), "{html}");
    }

    #[test]
    fn cancel_is_the_same_and_the_room_beside_it_as_wide_whatever_the_check_finds() {
        let found = |deletable_tracks, protected_tracks, hard_blocked_tracks| AlbumDeleteGuardPreview {
            album_id: "al1".into(),
            album_name: "Night Garden".into(),
            artist: "Hollow Pines".into(),
            total_tracks: 24,
            deletable_tracks,
            pending_discovery_tracks: 0,
            protected_tracks,
            hard_blocked_tracks,
            deletable_bytes: 0,
            other_listeners: vec![],
            own_playlists: vec![],
            block_reasons: vec![],
            tracks: vec![],
        };
        let words = |html: &str| {
            let mut words: Vec<_> = footer(html)
                .split('<')
                .filter_map(|part| Some(part.split_once('>')?.1.to_string()))
                .filter(|word| !word.is_empty())
                .collect();
            words.sort();
            words.dedup();
            words
        };
        let checking = render_deletion(None, false);
        let answers = [found(24, 0, 0), found(12, 9, 3), found(0, 24, 0), found(0, 0, 24)];
        for (answer, busy) in answers.into_iter().flat_map(|answer| [(answer.clone(), false), (answer, true)]) {
            let html = render_deletion(Some(answer.clone()), busy);
            let new = words(&html).into_iter().filter(|word| !words(&checking).contains(word));
            let count = format!("Delete {} Tracks", answer.deletable_tracks);
            assert!(new.clone().all(|word| word == count), "{:?}", new.collect::<Vec<_>>());
            assert!(words(&checking).iter().all(|word| words(&html).contains(word)), "{html}");
        }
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
        assert_eq!(buttons(&delete_all), ["Cancel", "Delete Album"]);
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
        assert_eq!(buttons(&partial), ["Cancel", "Delete 5 Tracks"]);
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
        assert_eq!(buttons(&protect_all), ["Cancel", "Hide from my mixes"]);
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
        assert_eq!(buttons(&blocked), ["Close"]);
    }
}
