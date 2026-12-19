use std::collections::HashSet;

use api::models::folder::Folder;
use dioxus::prelude::*;
use shared::failure::UserActionCode;
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportResponse, CommitPlaylistImportTrack,
    ImportMatchStatus, ImportPreviewTrack, PlaylistImportPreview, PlaylistImportTarget,
};
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    friendly_error, use_auth, use_system_health, IconActivity, IconCheck, IconChevronRight,
    IconInfo, IconListPlus, IconLoader, Modal, TextInput,
};

#[derive(Debug, Clone, PartialEq)]
enum ImportStep {
    UrlInput,
    Preview(PlaylistImportPreview),
    Done(CommitPlaylistImportResponse),
}

#[derive(Default)]
struct PreviewRequest {
    generation: u64,
    pending: bool,
}

impl PreviewRequest {
    fn begin(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.pending = true;
        self.generation
    }

    fn cancel(&mut self) {
        self.pending = false;
    }

    fn finish(&mut self, generation: u64) -> bool {
        if !self.pending || self.generation != generation {
            return false;
        }
        self.pending = false;
        true
    }
}

fn connection_notice(
    t: Translator,
    action: Option<UserActionCode>,
    is_admin: bool,
) -> &'static str {
    match action {
        Some(UserActionCode::ConfigureNavidrome) if is_admin => {
            t.home_onboarding_playlist_admin_notice()
        }
        Some(UserActionCode::ConfigureNavidrome) => {
            t.home_onboarding_playlist_unconfigured_notice()
        }
        Some(UserActionCode::RelinkNavidrome) => t.home_onboarding_playlist_navidrome_notice(),
        _ => t.home_onboarding_playlist_unavailable_notice(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PreviewSummaryCounts {
    in_library: usize,
    to_download: usize,
    fuzzy_included: usize,
}

fn compute_preview_counts(
    tracks: &[ImportPreviewTrack],
    selected: &HashSet<usize>,
) -> PreviewSummaryCounts {
    let mut in_library = 0;
    let mut to_download = 0;
    let mut fuzzy_included = 0;
    for track in tracks {
        if !selected.contains(&track.index) {
            continue;
        }
        match track.match_status {
            ImportMatchStatus::InLibrary => in_library += 1,
            ImportMatchStatus::Fuzzy => {
                to_download += 1;
                fuzzy_included += 1;
            }
            ImportMatchStatus::Missing => to_download += 1,
        }
    }
    PreviewSummaryCounts {
        in_library,
        to_download,
        fuzzy_included,
    }
}

fn can_commit_preview(
    library_checked: bool,
    selected_count: usize,
    playlist_name: &str,
    has_folder: bool,
    previewing: bool,
    committing: bool,
) -> bool {
    library_checked
        && selected_count > 0
        && !playlist_name.trim().is_empty()
        && has_folder
        && !previewing
        && !committing
}

fn normalize_initial_url(initial_url: Option<&str>) -> String {
    initial_url.map(str::trim).unwrap_or("").to_string()
}

fn should_auto_preview(did_auto_preview: bool, initial_url: Option<&str>) -> bool {
    !did_auto_preview && !normalize_initial_url(initial_url).is_empty()
}

fn format_duration(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

#[derive(Props, Clone, PartialEq)]
pub struct PlaylistImportModalProps {
    pub on_close: EventHandler,
    #[props(default)]
    pub on_imported: EventHandler<CommitPlaylistImportResponse>,
    #[props(default)]
    pub on_view_activity: Option<EventHandler>,
    #[props(default)]
    pub initial_url: Option<String>,
}

/// Two-step modal for importing a public playlist URL from Spotify, YouTube Music, Deezer, or
/// ListenBrainz into Navidrome and queuing missing tracks for download.
#[component]
pub fn PlaylistImportModal(props: PlaylistImportModalProps) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let health = use_system_health();
    let unchecked_notice = move || {
        let action = health
            .get()
            .navidrome_failure
            .and_then(|failure| failure.user_action)
            .map(|action| action.code);
        connection_notice(t, action, auth.is_admin())
    };

    let mut step = use_signal(|| ImportStep::UrlInput);
    let mut url_input = use_signal(|| normalize_initial_url(props.initial_url.as_deref()));
    let mut did_auto_preview = use_signal(|| false);
    let mut preview_request = use_signal(PreviewRequest::default);
    let mut committing = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);

    // Step 2 state
    let mut playlist_name = use_signal(String::new);
    let mut selected_indices = use_signal(HashSet::<usize>::new);
    let mut user_folder = use_signal(|| None::<Folder>);
    let mut folder_loading = use_signal(|| true);
    let mut folder_error = use_signal(|| None::<String>);

    use_future(move || async move {
        match auth.call(api::get_user_folder()).await {
            Ok(folder) => {
                user_folder.set(folder);
                folder_error.set(None);
            }
            Err(e) => {
                folder_error.set(Some(friendly_error(&e)));
            }
        }
        folder_loading.set(false);
    });

    let on_close = props.on_close;
    let mut close_modal = move || {
        if !*committing.peek() {
            preview_request.write().cancel();
            on_close.call(());
        }
    };

    let run_preview = use_callback(move |()| {
        let raw = url_input.peek().trim().to_string();
        if raw.is_empty() || preview_request.peek().pending || *committing.peek() {
            return;
        }
        let req_id = preview_request.write().begin();
        error.set(None);
        spawn(async move {
            let res = auth.call(api::preview_playlist_import(raw)).await;
            if !preview_request.write().finish(req_id) {
                return;
            }
            match res {
                Ok(preview) => {
                    playlist_name.set(preview.title.clone());
                    let all: HashSet<usize> = preview.tracks.iter().map(|t| t.index).collect();
                    selected_indices.set(all);
                    step.set(ImportStep::Preview(preview));
                }
                Err(e) => {
                    error.set(Some(friendly_error(&e)));
                }
            }
        });
    });

    // Trigger initial preview once on mount when opened with a pre-filled URL; Back keeps did_auto_preview true.
    let initial_url_for_effect = props.initial_url.clone();
    use_effect(move || {
        if should_auto_preview(*did_auto_preview.peek(), initial_url_for_effect.as_deref()) {
            did_auto_preview.set(true);
            run_preview.call(());
        }
    });

    let on_imported = props.on_imported;
    let run_commit = use_callback(move |()| {
        if *committing.peek() || preview_request.peek().pending {
            return;
        }
        let ImportStep::Preview(preview) = step.peek().clone() else {
            return;
        };
        if !preview.library_checked {
            error.set(Some(unchecked_notice().to_string()));
            return;
        }
        let name = playlist_name.peek().trim().to_string();
        if name.is_empty() {
            error.set(Some(t.playlists_enter_name().to_string()));
            return;
        }
        if user_folder.peek().is_none() {
            let msg = match folder_error.peek().clone() {
                Some(err) => t.playlists_folder_load_err(&err),
                None => t.playlists_folder_missing_import().to_string(),
            };
            error.set(Some(msg));
            return;
        }
        let chosen_set = selected_indices.peek().clone();
        let tracks: Vec<CommitPlaylistImportTrack> = preview
            .tracks
            .iter()
            .filter(|t| chosen_set.contains(&t.index))
            .map(|t| CommitPlaylistImportTrack {
                artist: t.artist.clone(),
                title: t.title.clone(),
                album: t.album.clone(),
                duration_s: t.duration_s,
                recording_mbid: t.recording_mbid.clone(),
            })
            .collect();
        if tracks.is_empty() {
            error.set(Some(t.playlists_select_one_track().to_string()));
            return;
        }

        let comment = Some(format!(
            "Imported from {} ({})",
            preview.platform.display_name(),
            preview.source_url
        ));

        let req = CommitPlaylistImportRequest {
            target: PlaylistImportTarget::Create {
                name,
                comment,
                allow_duplicate_name: false,
            },
            tracks,
        };

        committing.set(true);
        error.set(None);
        spawn(async move {
            match auth.call(api::commit_playlist_import(req)).await {
                Ok(resp) => {
                    on_imported.call(resp.clone());
                    step.set(ImportStep::Done(resp));
                }
                Err(e) => {
                    error.set(Some(friendly_error(&e)));
                }
            }
            committing.set(false);
        });
    });

    let current = step.read().clone();
    let previewing = preview_request.read().pending;
    let header_subtitle = match &current {
        ImportStep::UrlInput => t.playlists_import_subtitle_url().to_string(),
        ImportStep::Preview(p) => {
            t.playlists_import_subtitle_preview(p.tracks.len() as u64, p.platform.display_name())
        }
        ImportStep::Done(_) => t.playlists_import_started().to_string(),
    };

    let primary_btn_cls = "inline-flex items-center justify-center gap-2 h-10 px-4 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 transition-[filter] cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed";
    let secondary_btn_cls = "inline-flex items-center justify-center gap-2 h-10 px-4 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-semibold text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed";

    let footer = match &current {
        ImportStep::UrlInput => {
            let can_preview = !url_input.read().trim().is_empty() && !previewing && !committing();
            rsx! {
                div { class: "flex items-center justify-end gap-2",
                    button {
                        r#type: "button",
                        disabled: committing(),
                        class: "{secondary_btn_cls}",
                        onclick: move |_| close_modal(),
                        "{t.modal_cancel()}"
                    }
                    button {
                        r#type: "button",
                        disabled: !can_preview,
                        class: "{primary_btn_cls}",
                        onclick: move |_| run_preview.call(()),
                        if previewing {
                            IconLoader { size: 14 }
                            span { "{t.playlists_checking_library()}" }
                        } else {
                            span { "{t.playlists_preview_btn()}" }
                        }
                    }
                }
            }
        }
        ImportStep::Preview(preview) => {
            let selected_count = selected_indices.read().len();
            let can_import = can_commit_preview(
                preview.library_checked,
                selected_count,
                &playlist_name.read(),
                user_folder.read().is_some(),
                previewing,
                committing(),
            );
            rsx! {
                div { class: "flex items-center justify-between gap-2",
                    button {
                        r#type: "button",
                        disabled: committing(),
                        class: "{secondary_btn_cls}",
                        onclick: move |_| {
                            if !*committing.peek() {
                                error.set(None);
                                step.set(ImportStep::UrlInput);
                            }
                        },
                        "{t.modal_back()}"
                    }
                    button {
                        r#type: "button",
                        disabled: !can_import,
                        class: "{primary_btn_cls}",
                        onclick: move |_| run_commit.call(()),
                        if committing() {
                            IconLoader { size: 14 }
                            span { "{t.playlists_importing()}" }
                        } else {
                            IconListPlus { size: 15 }
                            span { "{t.playlists_import_n_btn(selected_count)}" }
                        }
                    }
                }
            }
        }
        ImportStep::Done(_) => {
            let on_view = props.on_view_activity;
            let done_cls = if on_view.is_some() {
                secondary_btn_cls
            } else {
                primary_btn_cls
            };
            rsx! {
                div { class: "flex items-center justify-end gap-2",
                    button {
                        r#type: "button",
                        class: "{done_cls}",
                        onclick: move |_| close_modal(),
                        "{t.modal_done()}"
                    }
                    if let Some(on_view) = on_view {
                        button {
                            r#type: "button",
                            class: "{primary_btn_cls}",
                            onclick: move |_| on_view.call(()),
                            IconActivity { size: 14 }
                            span { "{t.playlists_view_activity()}" }
                        }
                    }
                }
            }
        }
    };

    rsx! {
        Modal {
            on_close: move |_| close_modal(),
            header: rsx! {
                div { class: "space-y-1",
                    h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary",
                        "{t.playlists_import_title()}"
                    }
                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary", "{header_subtitle}" }
                }
            },
            footer: Some(footer),

            div { class: "space-y-4",
                if matches!(current, ImportStep::UrlInput | ImportStep::Preview(_)) {
                    {
                        let on_review = matches!(current, ImportStep::Preview(_));
                        let step1_cls = if on_review {
                            "inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-beet-leaf-surface/60 border border-beet-leaf-solid/30 text-beet-leaf-text text-[11px] font-medium"
                        } else {
                            "inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text text-[11px] font-semibold"
                        };
                        let step2_cls = if on_review {
                            "inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text text-[11px] font-semibold"
                        } else {
                            "inline-flex items-center gap-1.5 px-2.5 py-1 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary text-[11px] font-medium"
                        };
                        rsx! {
                            nav {
                                aria_label: "{t.playlists_steps_aria()}",
                                class: "flex flex-wrap items-center gap-1.5",
                                span {
                                    aria_current: if !on_review { Some("step") } else { None },
                                    class: "{step1_cls}",
                                    if on_review {
                                        IconCheck { size: 12 }
                                    }
                                    "{t.playlists_step_1()}"
                                }
                                IconChevronRight { size: 13, class: "text-beet-text-disabled".to_string() }
                                span {
                                    aria_current: if on_review { Some("step") } else { None },
                                    class: "{step2_cls}",
                                    "{t.playlists_step_2()}"
                                }
                            }
                        }
                    }
                }

                if let Some(err) = error() {
                    div {
                        role: "alert",
                        class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text break-words",
                        "{err}"
                    }
                }

                match current {
                    ImportStep::UrlInput => rsx! {
                        div { class: "space-y-3",
                            label {
                                r#for: "playlist-import-url",
                                class: "block text-[12px] font-medium text-beet-text-secondary",
                                "{t.playlists_url_label()}"
                            }
                            TextInput {
                                id: "playlist-import-url",
                                class: "text-[13px] rounded-[8px] text-beet-text-primary placeholder:text-beet-text-tertiary",
                                placeholder: t.playlists_url_placeholder(),
                                no_autocorrect: true,
                                value: url_input(),
                                oninput: move |val: String| {
                                    if preview_request.peek().pending {
                                        preview_request.write().cancel();
                                    }
                                    url_input.set(val);
                                    if error.peek().is_some() {
                                        error.set(None);
                                    }
                                },
                                on_enter: move |_| run_preview.call(()),
                            }
                            div { class: "flex flex-wrap items-center gap-1.5 pt-1",
                                for badge in ["Spotify", "YouTube Music", "Deezer", "ListenBrainz"] {
                                    span {
                                        key: "{badge}",
                                        class: "px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-[11px] text-beet-text-tertiary",
                                        "{badge}"
                                    }
                                }
                            }
                            p { class: "text-[12px] text-beet-text-tertiary leading-relaxed",
                                "{t.playlists_public_only_hint()}"
                            }
                        }
                    },
                    ImportStep::Preview(preview) => {
                        let chosen = selected_indices.read();
                        let counts = compute_preview_counts(&preview.tracks, &chosen);
                        let total_tracks = preview.tracks.len();
                        let all_selected = chosen.len() == total_tracks && total_tracks > 0;
                        let all_indices: Vec<usize> = preview.tracks.iter().map(|t| t.index).collect();
                        let configured_folder = user_folder.read().clone();

                        rsx! {
                            div { class: "space-y-4",
                                // Playlist name
                                div { class: "space-y-1.5",
                                    label {
                                        r#for: "playlist-import-name",
                                        class: "block text-[12px] font-medium text-beet-text-secondary",
                                        "{t.playlists_name_label()}"
                                    }
                                    TextInput {
                                        id: "playlist-import-name",
                                        class: "text-[13px] rounded-[8px] text-beet-text-primary",
                                        placeholder: t.playlists_name_placeholder(),
                                        value: playlist_name(),
                                        oninput: move |v: String| playlist_name.set(v),
                                    }
                                }
                                if let Some(err) = folder_error() {
                                    div {
                                        role: "alert",
                                        class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3 py-2 text-[12px] text-beet-crimson-text break-words",
                                        "{t.playlists_folder_load_err(&err)}"
                                    }
                                } else if !folder_loading() && configured_folder.is_none() {
                                    div {
                                        role: "alert",
                                        class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3 py-2 text-[12px] text-beet-crimson-text",
                                        "{t.playlists_folder_missing_banner()}"
                                    }
                                }
                                if !preview.library_checked {
                                    div {
                                        role: "alert",
                                        class: "flex items-start gap-2 rounded-[8px] bg-beet-gold-surface border border-beet-gold/30 px-3 py-2 text-[12px] text-beet-gold",
                                        IconInfo { size: 15, class: "shrink-0 mt-0.5".to_string() }
                                        span { "{unchecked_notice()}" }
                                    }
                                }

                                // Non-overlapping summary strip
                                div { class: "space-y-2",
                                    div { class: "flex flex-wrap items-center gap-2",
                                        span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[11px] font-medium tabular-nums-mono",
                                            "{t.playlists_already_in_lib_count(counts.in_library)}"
                                        }
                                        span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text text-[11px] font-medium tabular-nums-mono",
                                            "{t.playlists_to_download_count(counts.to_download)}"
                                        }
                                    }
                                    if counts.fuzzy_included > 0 {
                                        {
                                            let fuzzy_note = t.playlists_fuzzy_included(counts.fuzzy_included as u64);
                                            rsx! {
                                                p { class: "text-[11px] text-beet-gold flex items-center gap-1.5",
                                                    IconInfo { size: 13, class: "shrink-0".to_string() }
                                                    span { "{fuzzy_note}" }
                                                }
                                            }
                                        }
                                    }
                                }

                                // Optional truncation info banner
                                if let Some(note) = preview.truncated_note.as_deref() {
                                    div { class: "flex items-start gap-2 rounded-[8px] bg-beet-surface border border-beet-border-subtle px-3 py-2 text-[12px] text-beet-text-secondary",
                                        IconInfo { size: 15, class: "text-beet-accent-text shrink-0 mt-0.5".to_string() }
                                        span { "{note}" }
                                    }
                                }

                                // Selection controls
                                div { class: "flex items-center justify-between gap-2 text-[12px] text-beet-text-tertiary border-b border-beet-border-subtle pb-2",
                                    span { class: "tabular-nums-mono",
                                        "{t.playlists_selected_of_total(chosen.len(), total_tracks)}"
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: committing() || total_tracks == 0,
                                        class: "inline-flex items-center justify-center min-h-[36px] h-9 px-3 rounded-[8px] border border-beet-border-default bg-beet-surface-high/60 hover:bg-beet-surface-high text-[12px] font-medium text-beet-text-primary transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                                        onclick: move |_| {
                                            if all_selected {
                                                selected_indices.write().clear();
                                            } else {
                                                selected_indices.set(all_indices.iter().copied().collect());
                                            }
                                        },
                                        if all_selected { "{t.modal_deselect_all()}" } else { "{t.modal_select_all()}" }
                                    }
                                }

                                // Scrollable track checklist
                                div { class: "max-h-[340px] overflow-y-auto studio-scrollbar space-y-1.5 pr-1",
                                    for track in preview.tracks.iter() {
                                        {
                                            let idx = track.index;
                                            let checked = chosen.contains(&idx);
                                            let (pill_cls, pill_text) = match track.match_status {
                                                ImportMatchStatus::InLibrary => (
                                                    "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text",
                                                    t.playlists_badge_in_library(),
                                                ),
                                                ImportMatchStatus::Fuzzy => (
                                                    "bg-beet-gold-surface border-beet-gold/30 text-beet-gold",
                                                    t.playlists_badge_fuzzy(),
                                                ),
                                                ImportMatchStatus::Missing => (
                                                    "bg-beet-accent-surface border-beet-accent/30 text-beet-accent-text",
                                                    t.playlists_badge_download(),
                                                ),
                                            };
                                            rsx! {
                                                label {
                                                    key: "imp-track-{idx}",
                                                    class: "flex items-center gap-2.5 p-2.5 rounded-[8px] bg-beet-surface/70 hover:bg-beet-surface border border-beet-border-subtle/70 transition-colors cursor-pointer focus-within:ring-2 focus-within:ring-beet-leaf-solid",
                                                    input {
                                                        r#type: "checkbox",
                                                        disabled: committing(),
                                                        class: "w-4 h-4 rounded accent-beet-leaf-solid shrink-0 cursor-pointer disabled:cursor-not-allowed",
                                                        checked,
                                                        onchange: move |_| {
                                                            let mut set = selected_indices.write();
                                                            if set.contains(&idx) {
                                                                set.remove(&idx);
                                                            } else {
                                                                set.insert(idx);
                                                            }
                                                        },
                                                    }
                                                    div { class: "min-w-0 flex-1",
                                                        p { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                            "{track.title}"
                                                        }
                                                        p { class: "text-[11px] text-beet-text-secondary truncate",
                                                            "{track.artist}"
                                                            if let Some(secs) = track.duration_s {
                                                                span { class: "tabular-nums-mono text-beet-text-tertiary",
                                                                    " · {format_duration(secs)}"
                                                                }
                                                            }
                                                        }
                                                        if track.match_status == ImportMatchStatus::Fuzzy {
                                                            if let Some(label) = track.matched_label.as_deref() {
                                                                p { class: "text-[10px] text-beet-gold truncate",
                                                                    "{t.playlists_closest_in_lib(label)}"
                                                                }
                                                            }
                                                        }
                                                    }
                                                    span { class: "px-2 py-0.5 rounded-full border text-[10px] font-semibold shrink-0 {pill_cls}",
                                                        "{pill_text}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ImportStep::Done(resp) => rsx! {
                        div { class: "space-y-3 py-2",
                            div { class: "flex items-center gap-2.5",
                                div { class: "w-9 h-9 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text flex items-center justify-center shrink-0",
                                    IconCheck { size: 17 }
                                }
                                div { class: "min-w-0",
                                    p { class: "text-[14px] font-semibold text-beet-text-primary truncate",
                                        "{resp.playlist_name}"
                                    }
                                    p { class: "text-[12px] text-beet-text-secondary",
                                        "{t.playlists_created_syncing()}"
                                    }
                                }
                            }
                            div { class: "flex flex-wrap items-center gap-2",
                                span { class: "px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[11px] font-medium tabular-nums-mono",
                                    "{t.playlists_added_from_lib(resp.already_in_library)}"
                                }
                                if resp.queued_for_download > 0 {
                                    span { class: "px-2.5 py-1 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text text-[11px] font-medium tabular-nums-mono",
                                        "{t.playlists_queued_download(resp.queued_for_download)}"
                                    }
                                }
                                if resp.already_running > 0 {
                                    span { class: "px-2.5 py-1 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-secondary text-[11px] font-medium tabular-nums-mono",
                                        "{t.playlists_already_downloading(resp.already_running)}"
                                    }
                                }
                                if resp.refused > 0 {
                                    span { class: "px-2.5 py-1 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text text-[11px] font-medium tabular-nums-mono",
                                        "{t.playlists_could_not_queue(resp.refused)}"
                                    }
                                }
                            }
                            if resp.refused > 0 {
                                p {
                                    role: "alert",
                                    class: "text-[12px] text-beet-crimson-text leading-relaxed",
                                    "{t.playlists_refused_hint()}"
                                }
                            }
                            if resp.queued_for_download > 0 || resp.already_running > 0 {
                                p { class: "text-[12px] text-beet-text-tertiary leading-relaxed",
                                    "{t.playlists_follow_activity_hint()}"
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_track(index: usize, match_status: ImportMatchStatus) -> ImportPreviewTrack {
        ImportPreviewTrack {
            index,
            artist: format!("Artist {index}"),
            title: format!("Track {index}"),
            album: None,
            duration_s: Some(210),
            recording_mbid: None,
            match_status,
            matched_song_id: None,
            matched_label: None,
        }
    }

    #[test]
    fn preview_summary_counts_are_non_overlapping_with_separate_fuzzy_subset() {
        let tracks = vec![
            sample_track(0, ImportMatchStatus::InLibrary),
            sample_track(1, ImportMatchStatus::InLibrary),
            sample_track(2, ImportMatchStatus::Fuzzy),
            sample_track(3, ImportMatchStatus::Fuzzy),
            sample_track(4, ImportMatchStatus::Missing),
            sample_track(5, ImportMatchStatus::Missing),
        ];

        // Select a mix: 2 in library, 1 fuzzy, 2 missing (5 selected total).
        let selected: HashSet<usize> = [0, 1, 2, 4, 5].into_iter().collect();
        let counts = compute_preview_counts(&tracks, &selected);

        assert_eq!(counts.in_library, 2);
        assert_eq!(counts.to_download, 3);
        assert_eq!(counts.fuzzy_included, 1);
        assert_eq!(counts.in_library + counts.to_download, selected.len());
        assert!(counts.fuzzy_included <= counts.to_download);

        // Deselecting all tracks zeroes every bucket.
        let empty = HashSet::new();
        assert_eq!(
            compute_preview_counts(&tracks, &empty),
            PreviewSummaryCounts {
                in_library: 0,
                to_download: 0,
                fuzzy_included: 0,
            }
        );
    }

    #[test]
    fn editing_the_url_invalidates_the_pending_preview_even_before_resubmission() {
        let mut request = PreviewRequest::default();
        let old = request.begin();
        request.cancel();
        assert!(!request.pending);
        assert!(!request.finish(old));
    }

    #[test]
    fn an_older_response_does_not_finish_the_replacement_preview() {
        let mut request = PreviewRequest::default();
        let old = request.begin();
        request.cancel();
        let current = request.begin();
        assert!(!request.finish(old));
        assert!(request.pending);
        assert!(request.finish(current));
        assert!(!request.pending);
        assert!(!request.finish(old));
    }

    #[test]
    fn unchecked_previews_distinguish_server_setup_from_account_linking() {
        let t = Translator(crate::Locale::En);
        let setup = Some(UserActionCode::ConfigureNavidrome);
        assert_eq!(
            connection_notice(t, setup, true),
            t.home_onboarding_playlist_admin_notice()
        );
        assert_eq!(
            connection_notice(t, setup, false),
            t.home_onboarding_playlist_unconfigured_notice()
        );
        assert_eq!(
            connection_notice(t, Some(UserActionCode::RelinkNavidrome), false),
            t.home_onboarding_playlist_navidrome_notice()
        );
        assert_eq!(
            connection_notice(t, None, false),
            t.home_onboarding_playlist_unavailable_notice()
        );
    }

    #[test]
    fn commit_requires_navidrome_library_check() {
        assert!(can_commit_preview(true, 3, "Mix", true, false, false));
        assert!(!can_commit_preview(false, 3, "Mix", true, false, false));
        assert!(!can_commit_preview(true, 0, "Mix", true, false, false));
        assert!(!can_commit_preview(true, 3, "   ", true, false, false));
        assert!(!can_commit_preview(true, 3, "Mix", false, false, false));
        assert!(!can_commit_preview(true, 3, "Mix", true, true, false));
        assert!(!can_commit_preview(true, 3, "Mix", true, false, true));
    }

    #[test]
    fn initial_url_normalization_trims_and_defaults_empty() {
        assert_eq!(normalize_initial_url(None), "");
        assert_eq!(normalize_initial_url(Some("   ")), "");
        assert_eq!(
            normalize_initial_url(Some("  https://open.spotify.com/playlist/abc  ")),
            "https://open.spotify.com/playlist/abc"
        );
    }

    #[test]
    fn auto_preview_gates_on_non_empty_url_and_runs_at_most_once() {
        assert!(!should_auto_preview(false, None));
        assert!(!should_auto_preview(false, Some("")));
        assert!(!should_auto_preview(false, Some("   ")));
        assert!(should_auto_preview(
            false,
            Some("  https://open.spotify.com/playlist/abc  ")
        ));
        // Once auto-preview has fired (e.g. after pressing Back), never re-trigger.
        assert!(!should_auto_preview(
            true,
            Some("https://open.spotify.com/playlist/abc")
        ));
    }
}
