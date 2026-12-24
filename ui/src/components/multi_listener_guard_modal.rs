use std::collections::HashSet;

use dioxus::prelude::*;
use shared::client::{AlbumDeleteGuardPreview, DeleteGuardPreview, ListenerProtectionKind};
use soulbeet_i18n::{format as i18n_format, use_i18n, Locale, Translator};

use crate::{
    ChangingWords, IconLoader, IconShieldAlert, IconTrash2, Modal, OneStarDeletion, PlayerTrack,
};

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

/// What the check would find for a seasonal song, which needs none: it has never been in the
/// library. If it was added meanwhile, the server does not drop it.
pub fn known_guard_preview(track: &PlayerTrack) -> Option<DeleteGuardPreview> {
    let discovery_track_id = track.discovery_track_id.clone().filter(|_| track.leaves_with_season())?;
    Some(DeleteGuardPreview {
        song_id: track.id.clone(),
        is_pending_discovery: true,
        discovery_track_id: Some(discovery_track_id),
        can_delete: true,
        sole_owner: true,
        other_listeners: Vec::new(),
        own_playlists: Vec::new(),
        block_reason: None,
    })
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

/// What speaks against a deletion. It comes first where the window is too low for the whole room.
const DECIDES: &str = "low-window:order-first max-sm:[@media(max-height:800px)]:order-first max-[390px]:[@media(max-height:990px)]:order-first";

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
    /// The height the findings get, as classes: what the longest ones need in every language.
    room: &'static str,
    on_confirm: EventHandler<()>,
    on_cancel: EventHandler<()>,
    children: Element,
) -> Element {
    let t = use_i18n();
    let words = || {
        let working = [t.modal_deleting(), t.modal_applying()];
        offers.iter().cloned().chain(working.map(String::from)).collect::<Vec<_>>()
    };
    // A deletion that runs is not called off by leaving.
    let closes = busy || (confirm.is_none() && !checking);
    let leaves = if closes { t.modal_close() } else { t.modal_cancel() };
    // The size the window gives every title, so that the room for the others is the same.
    const TITLE: &str = "text-[18px] font-semibold leading-[24px]";
    const BUTTON: &str = "grow sm:grow-0 max-w-full min-h-[44px] sm:min-h-[36px] px-4 py-2 rounded-[8px]";

    rsx! {
        Modal {
            on_close: move |_| on_cancel.call(()),
            // A low window has room beside it: a line less in the title is a line more to read.
            max_width_class: "max-w-lg low-window:max-w-[640px]",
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
                    div { class: "min-w-0",
                        // A shorter title stands right above the subject, which never moves.
                        div { class: "grid items-end",
                            h2 { class: "col-start-1 row-start-1 min-w-0 {TITLE} text-beet-text-primary", "{title}" }
                            for (index, other) in titles.into_iter().enumerate() {
                                p {
                                    key: "{index}",
                                    class: "invisible col-start-1 row-start-1 min-w-0 {TITLE}",
                                    aria_hidden: "true",
                                    "{other}"
                                }
                            }
                        }
                        p { class: "mt-[2px] text-[13px] leading-[20px] text-beet-text-secondary truncate",
                            "{subject}"
                        }
                    }
                }
            },
            footer: rsx! {
                div { class: "flex flex-wrap-reverse items-center justify-end gap-2 text-[13px]",
                    button {
                        r#type: "button",
                        class: "{BUTTON} font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                        onclick: move |_| on_cancel.call(()),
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
                div { class: "pb-[16px] md:pb-[20px] flex flex-col gap-4 text-[14px] leading-[1.5]", {children} }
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
/// 1. `PendingDiscovery`: drops staged track from discovery queue (`Drop Track`), or a `seasonal`
///    song from its mix (`Remove from mix`).
/// 2. `PermanentDelete`: sole-owner permanent removal from disk (`Delete Permanently`).
/// 3. `ListenerProtected`: lists protecting listeners and preserves disk file while hiding the song from personal mixes.
/// 4. `HardBlocked`: displays blocking reason calmly with a single `Close` button.
#[component]
pub fn MultiListenerGuardModal(
    preview: Option<DeleteGuardPreview>,
    one_star: OneStarDeletion,
    /// See [`PlayerTrack::leaves_with_season`].
    seasonal: bool,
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

    let (drop_title, drop_btn) = if seasonal {
        (t.player_remove_from_mix_title(), t.player_remove_from_mix())
    } else {
        (t.guard_drop_title(), t.guard_drop_btn())
    };
    // Its answer is known from the start, so nothing keeps room for the others.
    let (titles, offers, room) = if seasonal {
        (vec![], vec![drop_btn], "")
    } else {
        (
            vec![
                t.guard_checking_file(),
                drop_title,
                t.guard_delete_title(),
                t.guard_protected_title(),
                t.guard_unavailable_title(),
            ],
            vec![drop_btn, t.guard_delete_btn(), t.guard_hide_from_mixes()],
            "h-[412px] min-[390px]:h-[294px] sm:h-[204px]",
        )
    };
    let (heading, confirm_label) = match mode {
        None => (t.guard_checking_file(), None),
        Some(GuardModalMode::PendingDiscovery) => (drop_title, Some(drop_btn)),
        Some(GuardModalMode::PermanentDelete) => (t.guard_delete_title(), Some(t.guard_delete_btn())),
        Some(GuardModalMode::ListenerProtected) => {
            (t.guard_protected_title(), Some(t.guard_hide_from_mixes()))
        }
        Some(GuardModalMode::HardBlocked) => (t.guard_unavailable_title(), None),
    };

    rsx! {
        GuardDialog {
            title: heading,
            titles,
            subject: track_label,
            checking: mode.is_none(),
            destructive: matches!(
                mode,
                Some(GuardModalMode::PendingDiscovery | GuardModalMode::PermanentDelete)
            ),
            confirm: confirm_label.map(String::from),
            offers: offers.into_iter().map(String::from).collect::<Vec<_>>(),
            busy,
            room,
            on_confirm,
            on_cancel,

            if let Some(preview) = preview {
                SongGuardFindings { preview, one_star, seasonal }
            } else {
                p { class: "text-beet-text-secondary", "{t.guard_checking_file_body()}" }
            }
        }
    }
}

#[component]
fn SongGuardFindings(
    preview: DeleteGuardPreview,
    one_star: OneStarDeletion,
    #[props(default)] seasonal: bool,
) -> Element {
    let t = use_i18n();
    rsx! {
        match classify_guard_mode(&preview) {
            GuardModalMode::PendingDiscovery => rsx! {
                p { class: "text-beet-text-secondary",
                    if seasonal {
                        "{t.player_remove_from_mix_body()}"
                    } else {
                        "{t.guard_drop_body()}"
                    }
                }
            },
            GuardModalMode::PermanentDelete => rsx! {
                p { class: "text-beet-text-secondary",
                    "{t.guard_delete_body()}"
                }
                if !preview.own_playlists.is_empty() {
                    div { class: "{DECIDES} p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle space-y-1.5",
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
                    class: "{DECIDES} space-y-2",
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
                    div { class: "{DECIDES} p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle text-[13px] text-beet-text-primary",
                        "{reason}"
                    }
                }
                if !preview.other_listeners.is_empty() {
                    ul {
                        class: "{DECIDES} space-y-2",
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
    /// Zero tracks can be deleted from disk, but other-listener tracks can leave the favorites and be hidden.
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

/// How far the deletion of an album is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DeletionStep {
    /// The listener has not confirmed it.
    #[default]
    Asked,
    Deleting,
    /// The server gave no clear answer, and the app looks whether the album is gone.
    Looking,
}

/// An album someone asked to delete.
#[derive(Debug, Clone, PartialEq)]
pub struct AlbumDeletion {
    pub album_id: String,
    pub album_name: String,
    pub artist: String,
    /// What the check found, `None` while it runs.
    pub preview: Option<AlbumDeleteGuardPreview>,
    pub step: DeletionStep,
}

impl AlbumDeletion {
    pub fn asked(album_id: String, album_name: String, artist: String) -> Self {
        Self { album_id, album_name, artist, preview: None, step: DeletionStep::Asked }
    }

    fn runs(&self) -> bool {
        self.step != DeletionStep::Asked
    }
}

/// The album whose dialog is open, and every deletion that runs. Leaving a dialog calls off no
/// deletion, and asking about its album again opens it again.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlbumDeletions {
    open: Option<String>,
    albums: Vec<AlbumDeletion>,
}

impl AlbumDeletions {
    pub fn open(&self) -> Option<&AlbumDeletion> {
        self.albums.iter().find(|album| self.open.as_ref() == Some(&album.album_id))
    }

    fn album(&mut self, album_id: &str) -> Option<&mut AlbumDeletion> {
        self.albums.iter_mut().find(|album| album.album_id == album_id)
    }

    /// Opens the dialog. Tells whether the album has to be checked first.
    pub fn ask(&mut self, album: AlbumDeletion) -> bool {
        self.leave();
        self.open = Some(album.album_id.clone());
        let known = self.album(&album.album_id).is_some();
        if !known {
            self.albums.push(album);
        }
        !known
    }

    /// What the check found. Closes the dialog without `found`. Tells whether anyone still waited.
    pub fn checked(&mut self, album_id: &str, found: Option<AlbumDeleteGuardPreview>) -> bool {
        let waits = self.album(album_id).is_some_and(|album| album.preview.is_none());
        if waits {
            self.answer(album_id, found);
        }
        waits
    }

    pub fn leave(&mut self) {
        self.open = None;
        self.albums.retain(AlbumDeletion::runs);
    }

    /// The listener confirmed the open dialog. `None` when there is nothing to do.
    pub fn start(&mut self) -> Option<(AlbumDeletion, AlbumDeleteGuardPreview)> {
        let album = self.open().filter(|album| !album.runs())?.clone();
        let preview = album.preview.clone()?;
        if classify_album_guard_mode(&preview) == AlbumGuardModalMode::HardBlocked {
            self.leave();
            return None;
        }
        self.step(&album.album_id, DeletionStep::Deleting);
        Some((album, preview))
    }

    pub fn look(&mut self, album_id: &str) {
        self.step(album_id, DeletionStep::Looking);
    }

    fn step(&mut self, album_id: &str, step: DeletionStep) {
        if let Some(album) = self.album(album_id) {
            album.step = step;
        }
    }

    /// The deletion is over. Offers it again with what was `found`, unless its dialog was left.
    pub fn answer(&mut self, album_id: &str, found: Option<AlbumDeleteGuardPreview>) {
        let open = self.open.as_deref() == Some(album_id);
        match found.filter(|_| open) {
            None => self.albums.retain(|album| album.album_id != album_id),
            Some(found) => {
                if let Some(album) = self.album(album_id) {
                    album.preview = Some(found);
                    album.step = DeletionStep::Asked;
                }
            }
        }
        if self.open().is_none() {
            self.open = None;
        }
    }
}

/// The pauses before each look at an album whose deletion got no clear answer, in milliseconds.
/// A server whose proxy gave up can still be deleting.
pub fn deletion_looks(server_is_away: bool) -> &'static [u32] {
    const LOOKS: [u32; 6] = [0, 2_000, 5_000, 10_000, 20_000, 30_000];
    if server_is_away {
        &LOOKS
    } else {
        &LOOKS[..1]
    }
}

/// The songs that went since the check `before`, and whether the deletion is over. `now` is a later
/// check, `None` once the album is gone.
pub fn deletion_progress(
    before: &AlbumDeleteGuardPreview,
    now: Option<&AlbumDeleteGuardPreview>,
) -> (Vec<String>, bool) {
    let left: HashSet<&str> =
        now.iter().flat_map(|now| &now.tracks).map(|song| song.song_id.as_str()).collect();
    let songs = before.tracks.iter().map(|song| song.song_id.clone());
    let gone: Vec<String> = songs.filter(|id| !left.contains(id.as_str())).collect();
    // Navidrome still lists the songs until its next scan.
    let over = now.is_none_or(|now| {
        !gone.is_empty() && now.deletable_tracks + now.pending_discovery_tracks == 0
    });
    (gone, over)
}

/// What a deletion did to an album. `total` counts its songs before.
pub fn album_deletion_words(t: Translator, name: &str, deleted: usize, total: usize) -> String {
    match deleted {
        0 if total > 0 => t.library_kept_hidden_toast(name),
        _ if deleted < total => {
            t.library_partly_deleted_toast(deleted, total, name)
        }
        _ => t.library_album_deleted_toast(name),
    }
}

/// Why an album is not gone. `still_there` when the app looked after the deletion and found it: then
/// the server can be reached, whatever `reason` says.
pub fn deletion_failure_words(t: Translator, name: &str, reason: &str, still_there: bool) -> String {
    if still_there {
        t.library_album_still_there_toast(name)
    } else {
        format!("{reason} ({name})")
    }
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
    let busy = deletion.runs();
    let AlbumDeletion { album_name, artist, preview, step, .. } = deletion;
    let mode = preview.as_ref().map(classify_album_guard_mode);
    // Hiding deletes nothing, so nobody has to know that the app still looks.
    let looking = step == DeletionStep::Looking && mode != Some(AlbumGuardModalMode::ProtectAll);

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
    let heading = if looking { t.guard_checking_album() } else { heading };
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
            checking: mode.is_none() || looking,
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
            room: "h-[588px] min-[390px]:h-[466px] sm:h-[384px]",
            on_confirm,
            on_cancel,

            if looking {
                p { class: "text-beet-text-secondary", "{t.guard_album_still_checking()}" }
            } else if let Some(preview) = preview {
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
        let size = i18n_format::format_bytes(t.0, preview.deletable_bytes);
        format!(" ({})", size.replace(' ', "\u{a0}"))
    } else {
        String::new()
    };

    rsx! {
        div { class: "flex flex-col gap-4",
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
                        div { class: "flex items-center justify-between gap-[8px] text-beet-crimson-text",
                            span { "{t.guard_album_row_permanent()}" }
                            span { class: "shrink-0 whitespace-nowrap tabular-nums-mono font-semibold",
                                "{preview.deletable_tracks}{size_suffix}"
                            }
                        }
                    }
                    if preview.pending_discovery_tracks > 0 {
                        div { class: "flex items-center justify-between gap-[8px] text-beet-text-primary",
                            span { "{t.guard_album_row_discovery()}" }
                            span { class: "shrink-0 whitespace-nowrap tabular-nums-mono font-semibold",
                                "{preview.pending_discovery_tracks}"
                            }
                        }
                    }
                    if preview.protected_tracks > 0 {
                        div { class: "flex items-center justify-between gap-[8px] text-beet-gold",
                            span { "{t.guard_album_row_protected()}" }
                            span { class: "shrink-0 whitespace-nowrap tabular-nums-mono font-semibold",
                                "{preview.protected_tracks}"
                            }
                        }
                    }
                    if preview.hard_blocked_tracks > 0 {
                        div { class: "flex items-center justify-between gap-[8px] text-beet-text-secondary",
                            span { "{t.guard_album_row_unavailable()}" }
                            span { class: "shrink-0 whitespace-nowrap tabular-nums-mono font-semibold",
                                "{preview.hard_blocked_tracks}"
                            }
                        }
                    }
                }
            }

            if !preview.own_playlists.is_empty() {
                div { class: "{DECIDES} p-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle space-y-1.5",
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
                    class: "{DECIDES} space-y-2",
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
                div { class: "{DECIDES} space-y-1.5",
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
    use serde_json::json;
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
        render_modal_in(Locale::En, preview, false)
    }

    fn render_modal_in(locale: Locale, preview: Option<DeleteGuardPreview>, seasonal: bool) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(locale, preview, seasonal): (Locale, Option<DeleteGuardPreview>, bool)| {
                use_context_provider(|| Signal::new(locale));
                rsx! {
                    MultiListenerGuardModal {
                        preview,
                        one_star: OneStarDeletion::Off,
                        seasonal,
                        track_title: "Midnight City".to_string(),
                        track_artist: Some("M83".to_string()),
                        on_confirm: |_| {},
                        on_cancel: |_| {},
                    }
                }
            },
            (locale, preview, seasonal),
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
    fn a_seasonal_song_is_asked_about_without_a_check_and_in_its_own_words() {
        let carol = PlayerTrack {
            id: "carol".into(),
            discovery_track_id: Some("pick".into()),
            is_discovery: true,
            is_seasonal: true,
            ..Default::default()
        };
        let known = known_guard_preview(&carol).unwrap();
        assert_eq!(known.discovery_track_id.as_deref(), Some("pick"));
        assert_eq!(classify_guard_mode(&known), GuardModalMode::PendingDiscovery);
        // Any other song is checked first.
        assert_eq!(known_guard_preview(&PlayerTrack { is_seasonal: false, ..carol.clone() }), None);
        assert_eq!(known_guard_preview(&PlayerTrack { is_discovery: false, ..carol }), None);

        let html = render_modal_in(Locale::En, Some(known.clone()), true);
        let shown = seen(&html);
        assert!(shown.contains("Remove from this mix?"), "{shown}");
        assert!(
            shown.contains("Soulbeet looks for another song to take its place. Your library does not change."),
            "{shown}"
        );
        assert_eq!(buttons(&shown), ["Cancel", "Remove from mix"]);
        assert!(!html.to_lowercase().contains("discovery"), "{html}");
        assert!(!html.contains("h-[412px]") && !html.contains("Delete"), "room for nothing: {html}");
        for locale in [Locale::De, Locale::Es, Locale::Fr, Locale::Ru] {
            let t = Translator(locale);
            let shown = seen(&render_modal_in(locale, Some(known.clone()), true));
            for text in [t.player_remove_from_mix_title(), t.player_remove_from_mix_body()] {
                assert!(shown.contains(text), "{text} in {shown}");
            }
            assert_eq!(buttons(&shown)[1], t.player_remove_from_mix());
        }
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
                summary: "Marie rated it 5★".into(),
            }],
            own_playlists: vec![],
            block_reason: None,
        });
        assert!(
            html_shared.contains("Protected by other listeners"),
            "{html_shared}"
        );
        assert!(
            html_shared.contains("Marie rated it 5★"),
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

    fn render_deletion(preview: Option<AlbumDeleteGuardPreview>, step: DeletionStep) -> String {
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
                step,
            },
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn render_album_modal(preview: AlbumDeleteGuardPreview) -> String {
        seen(&render_deletion(Some(preview), DeletionStep::Asked))
    }

    #[test]
    fn an_album_is_named_while_it_is_checked_and_offers_no_deletion_yet() {
        let html = seen(&render_deletion(None, DeletionStep::Asked));
        assert!(html.contains("Checking album files"), "{html}");
        assert!(html.contains("Night Garden · Hollow Pines"), "{html}");
        assert_eq!(buttons(&html), ["Cancel"]);
        assert!(!html.contains("Delete"), "{html}");
    }

    #[test]
    fn a_deletion_that_runs_can_be_left_and_answers_only_its_own_dialog() {
        let preview = AlbumDeleteGuardPreview {
            album_id: "al1".into(),
            album_name: "Night Garden".into(),
            artist: "Hollow Pines".into(),
            total_tracks: 2,
            deletable_tracks: 2,
            pending_discovery_tracks: 0,
            protected_tracks: 0,
            hard_blocked_tracks: 0,
            deletable_bytes: 0,
            other_listeners: vec![],
            own_playlists: vec![],
            block_reasons: vec![],
            tracks: vec![],
        };
        let html = seen(&render_deletion(Some(preview.clone()), DeletionStep::Deleting));
        assert_eq!(buttons(&html), ["Close", "Deleting..."]);
        let (leave, act) = footer(&html).split_once("</button>").unwrap();
        assert!(!leave.contains("aria-disabled"), "{leave}");
        assert!(act.contains("aria-disabled=true"), "{act}");

        let looking = seen(&render_deletion(Some(preview.clone()), DeletionStep::Looking));
        assert_eq!(buttons(&looking), ["Close", "Deleting..."]);
        assert!(looking.contains("Soulbeet keeps checking"), "{looking}");

        let album = |id: &str| AlbumDeletion::asked(id.into(), "Night Garden".into(), "Hollow Pines".into());
        let mut albums = AlbumDeletions::default();
        assert!(albums.ask(album("al1")));
        assert_eq!(albums.start(), None, "nothing is known about its songs yet");
        assert!(albums.checked("al1", Some(preview.clone())));
        assert!(albums.start().is_some());
        assert_eq!(albums.start(), None, "one request");

        albums.leave();
        assert_eq!(albums.open(), None);
        assert!(!albums.ask(album("al1")), "a deletion that runs needs no second check");
        assert_eq!(albums.open().map(|album| album.step), Some(DeletionStep::Deleting));
        assert_eq!(albums.start(), None);
        albums.look("al1");
        assert_eq!(albums.open().map(|album| album.step), Some(DeletionStep::Looking));

        assert!(albums.ask(album("al2")));
        albums.answer("al1", Some(preview.clone()));
        assert_eq!(albums.open(), Some(&album("al2")));
        assert!(albums.ask(album("al1")), "a deletion that is over is asked about again");

        assert!(albums.checked("al1", Some(preview.clone())));
        assert!(!albums.checked("al1", None), "the second answer to one question");
        albums.start().unwrap();
        albums.answer("al1", Some(preview.clone()));
        assert_eq!(albums.open().map(|album| album.step), Some(DeletionStep::Asked));
        albums.start().unwrap();
        albums.answer("al1", None);
        assert_eq!(albums, AlbumDeletions::default());
    }

    #[test]
    fn an_album_that_is_only_hidden_is_never_called_deleted() {
        let shared = AlbumDeleteGuardPreview {
            album_id: "al1".into(),
            album_name: "Night Garden".into(),
            artist: "Hollow Pines".into(),
            total_tracks: 24,
            deletable_tracks: 0,
            pending_discovery_tracks: 0,
            protected_tracks: 24,
            hard_blocked_tracks: 0,
            deletable_bytes: 0,
            other_listeners: vec![],
            own_playlists: vec![],
            block_reasons: vec![],
            tracks: vec![],
        };
        // Every dialog has a number of its own.
        let render = |step| {
            let html = render_deletion(Some(shared.clone()), step);
            let parts = html.split("modal-").map(|part| part.trim_start_matches(|c: char| c.is_ascii_digit()));
            parts.collect::<String>()
        };
        let sent = render(DeletionStep::Deleting);
        assert!(sent.contains("Applying..."), "{sent}");
        assert_eq!(render(DeletionStep::Looking), sent);
    }

    #[test]
    fn a_deletion_says_what_became_of_the_album() {
        let t = Translator(Locale::En);
        assert_eq!(album_deletion_words(t, "Night Garden", 12, 12), "Deleted: Night Garden");
        let partly = album_deletion_words(t, "Night Garden", 9, 12);
        assert_eq!(partly, "9 of 12 songs deleted: Night Garden");
        let hidden = album_deletion_words(t, "Night Garden", 0, 12);
        assert_eq!(hidden, "Stays in the library, hidden from your mixes: Night Garden");
        let failed = |still_there| deletion_failure_words(t, "Night Garden", "The server is away.", still_there);
        assert_eq!(failed(false), "The server is away. (Night Garden)");
        assert_eq!(failed(true), "Still in the library. You can try again: Night Garden");
    }

    #[test]
    fn a_deletion_is_over_when_no_song_is_left_that_it_can_take() {
        let check = |ids: &[&str], deletable: u32| -> AlbumDeleteGuardPreview {
            let song = |id: &&str| {
                json!({
                    "song_id": id,
                    "title": id,
                    "can_delete": true,
                    "is_pending_discovery": false,
                    "protected_by_other_listener": false,
                })
            };
            serde_json::from_value(json!({
                "album_id": "al1",
                "album_name": "Night Garden",
                "artist": "Hollow Pines",
                "total_tracks": ids.len(),
                "deletable_tracks": deletable,
                "pending_discovery_tracks": 0,
                "protected_tracks": ids.len() as u32 - deletable,
                "hard_blocked_tracks": 0,
                "tracks": ids.iter().map(song).collect::<Vec<_>>(),
            }))
            .unwrap()
        };
        let before = check(&["a", "b", "c"], 2);
        let gone = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        assert_eq!(deletion_progress(&before, None), (gone(&["a", "b", "c"]), true));
        assert_eq!(deletion_progress(&before, Some(&check(&["b", "c"], 1))), (gone(&["a"]), false));
        assert_eq!(deletion_progress(&before, Some(&check(&["c"], 0))), (gone(&["a", "b"]), true));
        let unscanned = check(&["a", "b", "c"], 0);
        assert_eq!(deletion_progress(&before, Some(&unscanned)), (vec![], false));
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
        let checking = render_deletion(None, DeletionStep::Asked);
        let answers = [found(24, 0, 0), found(12, 9, 3), found(0, 24, 0), found(0, 0, 24)];
        let steps = [DeletionStep::Asked, DeletionStep::Deleting, DeletionStep::Looking];
        for (answer, step) in answers.iter().flat_map(|answer| steps.map(|step| (answer, step))) {
            let html = render_deletion(Some(answer.clone()), step);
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
        assert!(delete_all.contains("250.0\u{a0}MB"), "{delete_all}");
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
                summary: "Bob rated 3 tracks".into(),
            }],
            own_playlists: vec![],
            block_reasons: vec![],
            tracks: vec![],
        });
        assert!(partial.contains("Delete album tracks?"), "{partial}");
        assert_eq!(buttons(&partial), ["Cancel", "Delete 5 Tracks"]);
        assert!(partial.contains("Bob rated 3 tracks"), "{partial}");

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
