//! Track Metadata Fix / Retag & Rematch modal shared between Library Care Studio and Track Inspector.

use dioxus::prelude::*;
use shared::library_care::{
    DirectTagEdits, RetagCandidateChoice, TrackInspectView, TrackRetagMode, TrackRetagRequest,
    TrackRetagResponse,
};

use crate::{
    friendly_error, use_auth, IconCheck, IconLoader, IconPencil, IconRefreshCw, IconShieldAlert,
    IconSparkles, Modal,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RetagTab {
    EditDetails,
    FindBetterMatch,
}

fn retag_status_badge(status: &str) -> (&'static str, &'static str) {
    match status {
        "would_retag" => (
            "bg-beet-accent-surface border-beet-accent/30 text-beet-accent-text",
            "Ready to update",
        ),
        "retagged" => (
            "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text",
            "Saved",
        ),
        "retagged_relocated" => (
            "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text",
            "Saved & organized",
        ),
        "retagged_pending_scan" => (
            "bg-beet-gold-surface border-beet-gold/30 text-beet-gold",
            "Saved (refreshing)",
        ),
        "error" => (
            "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text",
            "Could not update",
        ),
        _ => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            "Updated",
        ),
    }
}

fn join_non_empty(parts: &[&str]) -> String {
    parts
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// Interactive modal for safely editing tags or matching a track/album against MusicBrainz.
/// Always supports dry-run preview before writing, respects CoW shared-file safety, and gates
/// file relocation cleanly on `can_relocate`.
#[component]
pub fn TrackRetagModal(
    song_id: String,
    on_close: EventHandler<()>,
    #[props(default)] on_saved: Option<EventHandler<TrackRetagResponse>>,
) -> Element {
    let auth = use_auth();
    let song_id_for_load = song_id.clone();

    let mut active_tab = use_signal(|| RetagTab::EditDetails);
    let mut inspect = use_signal(|| None::<TrackInspectView>);
    let mut load_error = use_signal(|| None::<String>);
    let mut loading = use_signal(|| true);

    // Direct edit fields
    let mut title = use_signal(String::new);
    let mut artist = use_signal(String::new);
    let mut album = use_signal(String::new);
    let mut album_artist = use_signal(String::new);
    let mut year = use_signal(String::new);
    let mut genre = use_signal(String::new);
    let mut track_number = use_signal(String::new);
    let mut disc_number = use_signal(String::new);

    // Shared options & rematch state
    let mut relocate = use_signal(|| false);
    let mut album_mode = use_signal(|| false);
    let mut selected_candidate = use_signal(|| None::<RetagCandidateChoice>);
    let mut preview_response = use_signal(|| None::<TrackRetagResponse>);
    let mut submitting = use_signal(|| false);
    let mut action_error = use_signal(|| None::<String>);
    let mut success_notice = use_signal(|| None::<String>);

    use_effect(use_reactive(&song_id_for_load, move |sid| {
        loading.set(true);
        load_error.set(None);
        preview_response.set(None);
        selected_candidate.set(None);
        action_error.set(None);
        success_notice.set(None);
        spawn(async move {
            match auth.call(api::library_care_inspect_track(sid)).await {
                Ok(view) => {
                    title.set(view.title.clone());
                    artist.set(view.artist.clone());
                    album.set(view.album.clone());
                    album_artist.set(view.album_artist.clone().unwrap_or_default());
                    year.set(view.year.map(|y| y.to_string()).unwrap_or_default());
                    genre.set(view.genre.clone().unwrap_or_default());
                    track_number.set(view.track_number.map(|n| n.to_string()).unwrap_or_default());
                    disc_number.set(view.disc_number.map(|n| n.to_string()).unwrap_or_default());
                    if !view.has_musicbrainz_match {
                        active_tab.set(RetagTab::FindBetterMatch);
                    }
                    inspect.set(Some(view));
                }
                Err(e) => {
                    load_error.set(Some(friendly_error(&e)));
                }
            }
            loading.set(false);
        });
    }));

    let build_direct_edits = move |view: &TrackInspectView| -> Result<DirectTagEdits, String> {
        let mut edits = DirectTagEdits::default();
        let next_title = title().trim().to_string();
        if !next_title.is_empty() && next_title != view.title {
            edits.title = Some(next_title);
        }
        let next_artist = artist().trim().to_string();
        if !next_artist.is_empty() && next_artist != view.artist {
            edits.artist = Some(next_artist);
        }
        let next_album = album().trim().to_string();
        if !next_album.is_empty() && next_album != view.album {
            edits.album = Some(next_album);
        }
        let next_aa = album_artist().trim().to_string();
        let cur_aa = view.album_artist.as_deref().unwrap_or("");
        if !next_aa.is_empty() && next_aa != cur_aa {
            edits.album_artist = Some(next_aa);
        }
        let next_genre = genre().trim().to_string();
        let cur_genre = view.genre.as_deref().unwrap_or("");
        if !next_genre.is_empty() && next_genre != cur_genre {
            edits.genre = Some(next_genre);
        }
        let yr_raw = year().trim().to_string();
        if !yr_raw.is_empty() {
            let parsed = yr_raw
                .parse::<u32>()
                .map_err(|_| "Year must be a valid number (for example 1997).".to_string())?;
            if Some(parsed) != view.year {
                edits.year = Some(parsed);
            }
        }
        let trk_raw = track_number().trim().to_string();
        if !trk_raw.is_empty() {
            let parsed = trk_raw
                .parse::<u32>()
                .map_err(|_| "Track number must be a whole number.".to_string())?;
            if Some(parsed) != view.track_number {
                edits.track_number = Some(parsed);
            }
        }
        let disc_raw = disc_number().trim().to_string();
        if !disc_raw.is_empty() {
            let parsed = disc_raw
                .parse::<u32>()
                .map_err(|_| "Disc number must be a whole number.".to_string())?;
            if Some(parsed) != view.disc_number {
                edits.disc_number = Some(parsed);
            }
        }
        Ok(edits)
    };

    let mut run_retag = move |dry_run: bool| {
        let Some(view) = inspect.read().clone() else {
            return;
        };
        if !view.is_own_folder || view.is_pending_discovery {
            return;
        }
        action_error.set(None);
        success_notice.set(None);

        let mode = match active_tab() {
            RetagTab::EditDetails => match build_direct_edits(&view) {
                Ok(edits) if edits.is_empty() => {
                    action_error.set(Some("Change at least one field before saving.".into()));
                    return;
                }
                Ok(edits) => TrackRetagMode::Direct(edits),
                Err(msg) => {
                    action_error.set(Some(msg));
                    return;
                }
            },
            RetagTab::FindBetterMatch => TrackRetagMode::Rematch {
                album_mode: album_mode(),
                candidate: selected_candidate(),
            },
        };

        let is_album_rematch = active_tab() == RetagTab::FindBetterMatch && album_mode();
        let req = TrackRetagRequest {
            song_id: view.song_id.clone(),
            album_id: if is_album_rematch {
                view.album_id.clone()
            } else {
                None
            },
            mode,
            dry_run,
            relocate: view.can_relocate && relocate(),
        };

        submitting.set(true);
        spawn(async move {
            match auth.call(api::library_care_retag(req)).await {
                Ok(resp) => {
                    if dry_run {
                        preview_response.set(Some(resp));
                    } else {
                        let any_succeeded = resp
                            .entries
                            .iter()
                            .any(|e| e.error.is_none() && e.status != "error");
                        preview_response.set(Some(resp.clone()));
                        if any_succeeded {
                            success_notice
                                .set(Some("Track details updated and saved cleanly.".into()));
                            if let Some(cb) = on_saved {
                                cb.call(resp);
                            }
                        } else {
                            let first_err = resp
                                .entries
                                .iter()
                                .find_map(|e| e.error.clone())
                                .unwrap_or_else(|| {
                                    "Could not update tags for this track right now.".to_string()
                                });
                            action_error.set(Some(first_err));
                        }
                    }
                }
                Err(e) => {
                    action_error.set(Some(friendly_error(&e)));
                }
            }
            submitting.set(false);
        });
    };

    let current_inspect = inspect();
    let editable = current_inspect
        .as_ref()
        .is_some_and(|v| v.is_own_folder && !v.is_pending_discovery);
    let can_relocate = current_inspect.as_ref().is_some_and(|v| v.can_relocate);
    let subtitle = current_inspect
        .as_ref()
        .map(|v| format!("{} · {}", v.title, v.artist))
        .unwrap_or_else(|| "Inspecting track details...".to_string());

    rsx! {
        Modal {
            on_close: move |_| {
                if !submitting() {
                    on_close.call(());
                }
            },
            max_width_class: Some("max-w-2xl".to_string()),
            header: rsx! {
                div { class: "flex items-center gap-3",
                    div { class: "w-9 h-9 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-leaf-text flex items-center justify-center shrink-0",
                        IconPencil { size: 17 }
                    }
                    div { class: "min-w-0",
                        h2 { class: "text-[17px] font-semibold text-beet-text-primary leading-tight",
                            "Fix Metadata & Match"
                        }
                        p { class: "text-[12px] text-beet-text-secondary truncate mt-0.5",
                            "{subtitle}"
                        }
                    }
                }
            },
            footer: rsx! {
                div { class: "flex flex-wrap items-center justify-between gap-2 w-full",
                    button {
                        r#type: "button",
                        disabled: submitting(),
                        class: "min-h-[44px] sm:min-h-0 sm:h-9 px-3.5 rounded-[8px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-50 cursor-pointer transition-colors",
                        onclick: move |_| on_close.call(()),
                        "Close"
                    }
                    if editable {
                        div { class: "flex flex-wrap items-center gap-2 ml-auto",
                            button {
                                r#type: "button",
                                disabled: submitting(),
                                class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-9 px-3.5 rounded-[8px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[13px] font-medium text-beet-text-primary disabled:opacity-50 cursor-pointer transition-colors",
                                onclick: move |_| run_retag(true),
                                if submitting() {
                                    IconLoader { size: 13 }
                                } else {
                                    IconRefreshCw { size: 13 }
                                }
                                span {
                                    if active_tab() == RetagTab::FindBetterMatch {
                                        "Find Matches"
                                    } else {
                                        "Preview Changes"
                                    }
                                }
                            }
                            button {
                                r#type: "button",
                                disabled: submitting(),
                                class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-9 px-4 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 text-[13px] font-semibold disabled:opacity-50 cursor-pointer transition-[filter]",
                                onclick: move |_| run_retag(false),
                                if submitting() {
                                    IconLoader { size: 13 }
                                    span { "Saving..." }
                                } else {
                                    IconCheck { size: 14 }
                                    span { "Apply Changes" }
                                }
                            }
                        }
                    }
                }
            },

            if loading() {
                div { class: "py-10 flex items-center justify-center gap-2 text-[13px] text-beet-text-secondary",
                    IconLoader { size: 16 }
                    span { "Loading track details..." }
                }
            } else if let Some(err) = load_error() {
                div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-4 text-[13px] text-beet-crimson-text",
                    "{err}"
                }
            } else if let Some(view) = current_inspect {
                div { class: "space-y-4",
                    // Read-only or household notice
                    if !view.is_own_folder {
                        div { class: "rounded-[10px] bg-beet-gold-surface border border-beet-gold/30 p-3 flex items-start gap-2.5 text-[12px] text-beet-gold",
                            IconShieldAlert { size: 15, class: "shrink-0 mt-0.5".to_string() }
                            p { "This track lives in another library folder you do not own, so its tags are read-only here." }
                        }
                    } else if view.is_pending_discovery {
                        div { class: "rounded-[10px] bg-beet-gold-surface border border-beet-gold/30 p-3 flex items-start gap-2.5 text-[12px] text-beet-gold",
                            IconShieldAlert { size: 15, class: "shrink-0 mt-0.5".to_string() }
                            p { "Keep this discovery pick in your permanent library before editing its tags." }
                        }
                    } else if view.visible_to_other_users {
                        div { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-3 text-[12px] text-beet-text-secondary leading-relaxed",
                            "Shared with other household listeners. Soulbeet automatically makes a separate copy of your file before updating tags so nobody else's copy is affected."
                        }
                    }

                    // Mode tabs
                    div { class: "inline-flex p-1 rounded-[10px] bg-beet-surface border border-beet-border-subtle gap-1",
                        button {
                            r#type: "button",
                            class: if active_tab() == RetagTab::EditDetails {
                                "min-h-[40px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-surface-highest text-beet-text-primary text-[12px] font-semibold cursor-pointer"
                            } else {
                                "min-h-[40px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer"
                            },
                            onclick: move |_| {
                                active_tab.set(RetagTab::EditDetails);
                                preview_response.set(None);
                                action_error.set(None);
                            },
                            "Edit Details"
                        }
                        button {
                            r#type: "button",
                            class: if active_tab() == RetagTab::FindBetterMatch {
                                "inline-flex items-center gap-1.5 min-h-[40px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-surface-highest text-beet-text-primary text-[12px] font-semibold cursor-pointer"
                            } else {
                                "inline-flex items-center gap-1.5 min-h-[40px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer"
                            },
                            onclick: move |_| {
                                active_tab.set(RetagTab::FindBetterMatch);
                                preview_response.set(None);
                                action_error.set(None);
                            },
                            IconSparkles { size: 12 }
                            "Find Better Match"
                        }
                    }

                    // Current status pills
                    div { class: "flex flex-wrap items-center gap-2 text-[11px] tabular-nums-mono",
                        if let Some(fmt) = view.format.as_deref() {
                            {
                                let fmt_upper = fmt.to_ascii_uppercase();
                                let codec_text = match view.bitrate_kbps.filter(|b| *b > 0) {
                                    Some(br) => format!("{fmt_upper} · {br} kbps"),
                                    None => fmt_upper,
                                };
                                rsx! {
                                    span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary whitespace-nowrap",
                                        "{codec_text}"
                                    }
                                }
                            }
                        }
                        span {
                            class: if view.has_musicbrainz_match {
                                "px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text"
                            } else {
                                "px-2 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/30 text-beet-gold"
                            },
                            if view.has_musicbrainz_match {
                                "Verified catalog match"
                            } else {
                                "Unmatched metadata"
                            }
                        }
                        if view.has_cover_art {
                            span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary",
                                "Has cover art"
                            }
                        }
                        if view.has_synced_lyrics {
                            span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary",
                                "Has lyrics"
                            }
                        }
                    }

                    if active_tab() == RetagTab::EditDetails {
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3",
                            label { class: "space-y-1",
                                span { class: "block text-[11px] font-medium text-beet-text-tertiary", "Title" }
                                input {
                                    r#type: "text",
                                    disabled: !editable || submitting(),
                                    value: "{title}",
                                    oninput: move |e| title.set(e.value()),
                                    class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary focus:outline-none focus:border-beet-leaf-solid",
                                }
                            }
                            label { class: "space-y-1",
                                span { class: "block text-[11px] font-medium text-beet-text-tertiary", "Artist" }
                                input {
                                    r#type: "text",
                                    disabled: !editable || submitting(),
                                    value: "{artist}",
                                    oninput: move |e| artist.set(e.value()),
                                    class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary focus:outline-none focus:border-beet-leaf-solid",
                                }
                            }
                            label { class: "space-y-1",
                                span { class: "block text-[11px] font-medium text-beet-text-tertiary", "Album" }
                                input {
                                    r#type: "text",
                                    disabled: !editable || submitting(),
                                    value: "{album}",
                                    oninput: move |e| album.set(e.value()),
                                    class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary focus:outline-none focus:border-beet-leaf-solid",
                                }
                            }
                            label { class: "space-y-1",
                                span { class: "block text-[11px] font-medium text-beet-text-tertiary", "Album Artist" }
                                input {
                                    r#type: "text",
                                    disabled: !editable || submitting(),
                                    value: "{album_artist}",
                                    oninput: move |e| album_artist.set(e.value()),
                                    class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary focus:outline-none focus:border-beet-leaf-solid",
                                }
                            }
                            label { class: "space-y-1",
                                span { class: "block text-[11px] font-medium text-beet-text-tertiary", "Genre" }
                                input {
                                    r#type: "text",
                                    disabled: !editable || submitting(),
                                    value: "{genre}",
                                    oninput: move |e| genre.set(e.value()),
                                    class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[13px] text-beet-text-primary focus:outline-none focus:border-beet-leaf-solid",
                                }
                            }
                            div { class: "grid grid-cols-3 gap-2",
                                label { class: "space-y-1",
                                    span { class: "block text-[11px] font-medium text-beet-text-tertiary", "Year" }
                                    input {
                                        r#type: "text",
                                        disabled: !editable || submitting(),
                                        value: "{year}",
                                        oninput: move |e| year.set(e.value()),
                                        class: "w-full h-9 px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[13px] text-beet-text-primary focus:outline-none focus:border-beet-leaf-solid",
                                    }
                                }
                                label { class: "space-y-1",
                                    span { class: "block text-[11px] font-medium text-beet-text-tertiary", "Track #" }
                                    input {
                                        r#type: "text",
                                        disabled: !editable || submitting(),
                                        value: "{track_number}",
                                        oninput: move |e| track_number.set(e.value()),
                                        class: "w-full h-9 px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[13px] text-beet-text-primary focus:outline-none focus:border-beet-leaf-solid",
                                    }
                                }
                                label { class: "space-y-1",
                                    span { class: "block text-[11px] font-medium text-beet-text-tertiary", "Disc #" }
                                    input {
                                        r#type: "text",
                                        disabled: !editable || submitting(),
                                        value: "{disc_number}",
                                        oninput: move |e| disc_number.set(e.value()),
                                        class: "w-full h-9 px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[13px] text-beet-text-primary focus:outline-none focus:border-beet-leaf-solid",
                                    }
                                }
                            }
                        }
                    } else {
                        div { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-3.5 space-y-3",
                            p { class: "text-[13px] text-beet-text-secondary leading-relaxed",
                                "Look up the best matching release on MusicBrainz to fill in accurate titles, years, and catalog details. Verified matches also unlock automatic lossless upgrades."
                            }
                            if view.album_id.is_some() {
                                label { class: "inline-flex items-center gap-2 text-[13px] text-beet-text-primary cursor-pointer",
                                    input {
                                        r#type: "checkbox",
                                        checked: album_mode(),
                                        disabled: !editable || submitting(),
                                        onchange: move |e| {
                                            album_mode.set(e.checked());
                                            selected_candidate.set(None);
                                            preview_response.set(None);
                                        },
                                    }
                                    span { "Match the whole album together" }
                                }
                            }
                        }
                    }

                    // Relocate toggle (safely gated on can_relocate)
                    if editable {
                        div { class: "rounded-[10px] bg-beet-surface-low border border-beet-border-subtle p-3 space-y-1",
                            label {
                                class: if can_relocate {
                                    "inline-flex items-center gap-2 text-[13px] text-beet-text-primary cursor-pointer"
                                } else {
                                    "inline-flex items-center gap-2 text-[13px] text-beet-text-tertiary cursor-not-allowed opacity-70"
                                },
                                input {
                                    r#type: "checkbox",
                                    checked: can_relocate && relocate(),
                                    disabled: !can_relocate || submitting(),
                                    onchange: move |e| relocate.set(e.checked()),
                                }
                                span { "Keep folders and filenames organized to match updated tags" }
                            }
                            if !can_relocate {
                                p { class: "text-[11px] text-beet-text-tertiary pl-6",
                                    "File moves are turned off until Automatic Library Refresh is set up in Settings > System & Health."
                                }
                            }
                        }
                    }

                    if let Some(err) = action_error() {
                        div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[12px] text-beet-crimson-text",
                            "{err}"
                        }
                    }

                    if let Some(ok_msg) = success_notice() {
                        div { class: "rounded-[10px] bg-beet-leaf-surface border border-beet-leaf-solid/30 p-3 text-[12px] text-beet-leaf-text flex items-center gap-2",
                            IconCheck { size: 14 }
                            span { "{ok_msg}" }
                        }
                    }

                    // Preview / Rematch Candidates
                    if let Some(resp) = preview_response() {
                        div { class: "space-y-2.5",
                            p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                if resp.dry_run {
                                    "Preview Results"
                                } else {
                                    "Saved Updates"
                                }
                            }
                            for entry in resp.entries.iter() {
                                {
                                    let (pill_cls, pill_label) = retag_status_badge(&entry.status);
                                    let display_title = if entry.title.trim().is_empty() {
                                        view.title.as_str()
                                    } else {
                                        entry.title.as_str()
                                    };
                                    let display_artist = if entry.artist.trim().is_empty() && entry.title.trim().is_empty() {
                                        view.artist.as_str()
                                    } else {
                                        entry.artist.as_str()
                                    };
                                    let display_album = if entry.album.trim().is_empty() && entry.title.trim().is_empty() {
                                        view.album.as_str()
                                    } else {
                                        entry.album.as_str()
                                    };
                                    let meta_line = join_non_empty(&[display_artist, display_album]);
                                    rsx! {
                                        div {
                                            key: "{entry.song_id}",
                                            class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-3 space-y-2",
                                            div { class: "flex flex-wrap items-center justify-between gap-2 min-w-0",
                                                div { class: "min-w-[160px] flex-1",
                                                    p { class: "text-[13px] font-semibold text-beet-text-primary truncate",
                                                        "{display_title}"
                                                    }
                                                    if !meta_line.is_empty() {
                                                        p { class: "text-[12px] text-beet-text-secondary truncate",
                                                            "{meta_line}"
                                                        }
                                                    }
                                                }
                                                span { class: "px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold whitespace-nowrap shrink-0 {pill_cls}",
                                                    "{pill_label}"
                                                }
                                            }
                                            if let Some(err) = entry.error.as_deref() {
                                                p { class: "text-[12px] text-beet-crimson-text", "{err}" }
                                            }
                                            for warning in entry.warnings.iter() {
                                                p { class: "text-[12px] text-beet-gold", "{warning}" }
                                            }
                                            if let Some(choices) = entry.candidates.as_ref() {
                                                if !choices.candidates.is_empty() {
                                                    div { class: "space-y-1.5 pt-1",
                                                        p { class: "text-[11px] font-medium text-beet-text-tertiary",
                                                            "Select a release match to apply:"
                                                        }
                                                        for cand in choices.candidates.iter().take(6) {
                                                            {
                                                                let choice = RetagCandidateChoice {
                                                                    data_source: cand.data_source.clone(),
                                                                    id: cand.id.clone(),
                                                                };
                                                                let is_selected = selected_candidate().as_ref() == Some(&choice);
                                                                let btn_cls = if is_selected {
                                                                    "w-full text-left p-2.5 rounded-[8px] bg-beet-leaf-surface border border-beet-leaf-solid/45 transition-colors cursor-pointer"
                                                                } else {
                                                                    "w-full text-left p-2.5 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle hover:bg-beet-surface-high transition-colors cursor-pointer"
                                                                };
                                                                let meta_bits = [
                                                                    cand.album.clone(),
                                                                    cand.year.map(|y| y.to_string()),
                                                                    cand.country.clone(),
                                                                    cand.tracks.map(|t| format!("{}/{} tracks", t.matched, t.total)),
                                                                ]
                                                                .into_iter()
                                                                .flatten()
                                                                .collect::<Vec<_>>()
                                                                .join(" · ");
                                                                let quality_tag = if cand.per_mille >= 960 {
                                                                    Some("Exact match")
                                                                } else if cand.per_mille >= 850 {
                                                                    Some("Close match")
                                                                } else {
                                                                    None
                                                                };
                                                                rsx! {
                                                                    button {
                                                                        key: "{cand.data_source}-{cand.id}",
                                                                        r#type: "button",
                                                                        class: "{btn_cls}",
                                                                        onclick: move |_| selected_candidate.set(Some(choice.clone())),
                                                                        div { class: "flex items-center justify-between gap-2 min-w-0",
                                                                            span { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                                                "{cand.title} · {cand.artist}"
                                                                            }
                                                                            if let Some(tag) = quality_tag {
                                                                                span { class: "px-2 py-0.5 rounded-full bg-beet-leaf-surface text-beet-leaf-text tabular-nums-mono text-[10px] font-semibold shrink-0",
                                                                                    "{tag}"
                                                                                }
                                                                            }
                                                                        }
                                                                        if !meta_bits.is_empty() {
                                                                            p { class: "text-[11px] text-beet-text-secondary truncate mt-0.5",
                                                                                "{meta_bits}"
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
            }
        }
    }
}
