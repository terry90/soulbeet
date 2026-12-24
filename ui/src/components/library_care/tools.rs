//! The lists behind "Other library issues". Each opens in place of the page.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use shared::download::{ArchivalUpgradeOutcome, TriggerArchivalUpgradeRequest};
use shared::library_care::{
    BackfillEntrySummary, BackfillItemStatus, BatchDeleteConfirmation, BatchDeletePreview,
    BatchDeleteResult, DuplicateSelection, DuplicatesReport, LibraryAuditReport, LowBitrateQuery,
    LowBitrateReport, LowBitrateTrackItem, MAX_DUPLICATE_DELETE_BATCH,
};
use soulbeet_i18n::format::format_bytes;
use soulbeet_i18n::{use_i18n, Translator};

use super::loaded::{reason, use_loaded, Loaded};
use super::press_guard::PressGuard;
use super::server::CareApi;
use crate::{
    button_classes, BatchDeleteGuardModal, ButtonShape, ButtonSize, ButtonVariant, ChangingWords,
    Checkbox, IconAlertTriangle, IconArrowRight, IconAudioBars, IconCopy, IconDownload, IconFolder,
    IconMusic, IconPencil, IconTrash2, ListMessage,
};

/// What counts as low quality before the listener picks a filter.
pub(super) const LOW_KBPS: u32 = 256;

fn upgrade_status_label(t: Translator, raw: &str) -> &str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "queued" | "pending" | "scheduled" => t.care_upgrade_queued(),
        "in_progress" | "running" | "searching" | "downloading" | "importing" => {
            t.care_upgrade_upgrading()
        }
        "completed" | "done" | "upgraded" => t.care_upgrade_upgraded(),
        "failed" | "error" => t.care_upgrade_retry_needed(),
        "skipped" | "cancelled" => t.care_status_skipped(),
        "lossless" => t.player_lossless(),
        "needs_match" => t.care_upgrade_needs_match(),
        "discovery" => t.player_discovery_badge(),
        "unavailable" => t.share_unavailable(),
        _ => raw,
    }
}

fn deletion_words(result: &BatchDeleteResult, t: Translator) -> String {
    let removed = result.deleted_count as u64;
    let kept = (result.protected_count + result.blocked_count) as u64;
    match (removed, kept) {
        (_, 0) => t.care_batch_removed_n(removed),
        (0, _) => t.care_batch_kept_n(kept),
        _ => [t.care_batch_removed_n(removed), t.care_batch_kept_n(kept)].join(" "),
    }
}

fn by_and_from(artist: &str, album: &str) -> String {
    match (artist.trim(), album.trim()) {
        (a, "") => a.to_string(),
        ("", b) => b.to_string(),
        (a, b) => format!("{a} · {b}"),
    }
}

/// The buttons in and above the lists: 44 px high with full words on phones.
const SMALL: &str = "max-md:min-h-[44px] max-md:text-[14px] gap-[8px]!";
/// On phones long words take two lines, so that the name of the song has room beside them.
const TWO_LINES: &str = "leading-[18px] max-md:whitespace-normal max-md:px-[10px]";

/// One song or album of a list, with what can be done about it at its end.
#[component]
fn Entry(
    title: String,
    #[props(default)] under: String,
    #[props(default)] children: Element,
) -> Element {
    rsx! {
        li { class: "flex flex-wrap items-center gap-x-[12px] gap-y-[8px] min-h-[56px] py-[5px] border-b border-beet-border-subtle",
            div { class: "flex-1 min-w-[180px]",
                p { class: "truncate text-[15px] leading-[20px] font-medium text-beet-text-primary", "{title}" }
                if !under.is_empty() {
                    p { class: "truncate text-[13px] leading-[18px] text-beet-text-secondary", "{under}" }
                }
            }
            div { class: "flex flex-wrap items-center gap-[8px] max-w-full empty:hidden", {children} }
        }
    }
}

#[component]
fn Label(text: String, #[props(default)] gold: bool) -> Element {
    rsx! {
        span {
            class: "text-[13px] leading-[18px] tabular-nums whitespace-nowrap max-w-full truncate",
            class: if gold { "text-beet-gold" } else { "text-beet-text-secondary" },
            "{text}"
        }
    }
}

/// What a tool says before its list, and the actions beside it.
#[component]
fn Intro(
    text: String,
    /// Why the last action failed, said in the same place.
    #[props(default)]
    failure: Option<String>,
    #[props(default)] children: Element,
) -> Element {
    let failed = failure.is_some();
    rsx! {
        div { class: "flex flex-wrap items-center gap-x-[16px] gap-y-[12px]",
            p {
                class: "flex-1 min-w-[240px] text-[13px] leading-[18px]",
                class: if failed { "text-beet-gold" } else { "text-beet-text-secondary" },
                aria_live: "polite",
                ChangingWords {
                    showing: failure.unwrap_or_else(|| text.clone()),
                    words: vec![text],
                    align: "justify-items-start",
                }
            }
            div { class: "flex flex-wrap items-center gap-[8px] max-w-full max-md:[&:has(>.w-full)]:w-full empty:hidden", {children} }
        }
    }
}

/// Stands where a list would: on its way, failed, or with nothing in it.
#[component]
fn NoList(
    icon: Element,
    waiting: &'static str,
    /// Known, and nothing in it.
    empty: Option<&'static str>,
    failed: Option<String>,
    loading: bool,
    on_retry: EventHandler,
) -> Element {
    let t = use_i18n();
    let broken = failed.is_some();
    let icon = if broken {
        rsx! { IconAlertTriangle { size: 28 } }
    } else {
        icon
    };
    rsx! {
        ListMessage {
            icon,
            title: if broken { t.care_check_failed_title() } else { empty.unwrap_or(waiting) },
            line: failed,
            action: broken.then(|| t.downloads_try_again().to_string()),
            on_action: move |_| on_retry.call(()),
            busy: loading,
            failed: broken,
            room_for: t.care_check_failed_title(),
        }
    }
}

/// Says so where a list is cut.
#[component]
fn Cut(shown: usize, total: usize) -> Element {
    let t = use_i18n();
    rsx! {
        if shown < total {
            p { class: "mt-[12px] text-[13px] leading-[18px] text-beet-text-secondary", "{t.care_first_of(shown, total)}" }
        }
    }
}

/// Opens another page of the app.
#[component]
fn PageLink(label: &'static str, to: &'static str, on_go: EventHandler<String>) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "{button_classes(ButtonVariant::Secondary, ButtonSize::Sm, ButtonShape::Pill)} {SMALL}",
            onclick: move |_| on_go.call(to.to_string()),
            "{label}"
            IconArrowRight { size: 16 }
        }
    }
}

#[component]
fn FixMatch(label: &'static str, song_id: String, on_fix: EventHandler<String>) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: fix_look(),
            onclick: move |_| on_fix.call(song_id.clone()),
            FixWords { label }
        }
    }
}

fn fix_look() -> String {
    let look = button_classes(ButtonVariant::Secondary, ButtonSize::Sm, ButtonShape::Pill);
    format!("{look} {SMALL} {TWO_LINES}")
}

#[component]
fn FixWords(label: &'static str) -> Element {
    rsx! {
        ChangingWords {
            words: Vec::new(),
            showing: label,
            icon: rsx! { IconPencil { size: 16 } },
        }
    }
}

#[component]
pub(super) fn DuplicatesTool(
    server: CareApi,
    report: Loaded<DuplicatesReport>,
    /// The folder the page looks at, or all of them.
    scope: Option<String>,
    guard: PressGuard,
    /// Reads the library again.
    on_rescan: EventHandler,
    on_toast: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    // An automatic choice remembers the copy that stays. A choice by hand has none.
    let mut chosen = use_signal(HashMap::<String, Option<String>>::new);
    let mut review = use_signal(|| None::<BatchDeletePreview>);
    let mut reviewing = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let mut refused = use_signal(|| None::<String>);

    // The choices belong to the list they were made in.
    use_effect(move || {
        if report.loading() {
            chosen.write().clear();
        }
    });

    let asks = server.clone();
    let open_review = move |_| {
        if reviewing() || deleting() || report.loading() {
            return;
        }
        let picked: Vec<_> = (chosen.read().iter())
            .take(MAX_DUPLICATE_DELETE_BATCH)
            .map(|(song_id, keep_song_id)| DuplicateSelection {
                song_id: song_id.clone(),
                keep_song_id: keep_song_id.clone(),
            })
            .collect();
        if picked.is_empty() {
            return;
        }
        let turn = report.turn();
        refused.set(None);
        reviewing.set(true);
        let answer = asks.review_duplicates(picked);
        spawn(async move {
            let answer = answer.await;
            if report.turn() == turn {
                match answer {
                    Ok(found) => review.set(Some(found)),
                    Err(e) => refused.set(Some(reason(&e, t))),
                }
            }
            reviewing.set(false);
        });
    };
    let delete = move |confirmation: BatchDeleteConfirmation| {
        let reviewed = (review.read().as_ref())
            .and_then(|r| r.confirmation.as_ref())
            .is_some_and(|c| *c == confirmation);
        if deleting() || !reviewed {
            return;
        }
        refused.set(None);
        deleting.set(true);
        let answer = server.delete_duplicates(confirmation);
        spawn(async move {
            match answer.await {
                Ok(result) => {
                    review.set(None);
                    chosen.write().clear();
                    on_rescan.call(());
                    if let Some(toast) = on_toast {
                        toast.call(deletion_words(&result, t));
                    }
                }
                Err(e) => refused.set(Some(reason(&e, t))),
            }
            deleting.set(false);
        });
    };

    let busy = report.loading() || reviewing() || deleting();
    let count = chosen.read().len();
    let known = report.known();
    let lower_quality: HashMap<_, _> = (known.iter())
        .flat_map(|report| &report.groups)
        .flat_map(|group| group.lower_quality_copies().map(move |copy| (copy, group)))
        .filter(|(copy, _)| scope.is_none() || copy.folder_id == scope)
        .take(MAX_DUPLICATE_DELETE_BATCH)
        .map(|(copy, group)| (copy.song_id.clone(), group.recommended_keep_song_id.clone()))
        .collect();
    let failed = report.failed();
    let groups = (known.filter(|_| failed.is_none()).map(|r| r.groups)).unwrap_or_default();
    let nothing = report.known().map(|_| t.care_no_duplicates_body());
    let all_lower = !lower_quality.is_empty() && *chosen.read() == lower_quality;
    let some_lower = !lower_quality.is_empty();
    let choose_lower = use_callback(move |on: bool| {
        if !busy && !guard.on() {
            chosen.set(if on {
                lower_quality.clone()
            } else {
                HashMap::new()
            });
        }
    });

    rsx! {
        div { class: "space-y-[16px]",
            Intro {
                text: t.care_duplicates_desc(MAX_DUPLICATE_DELETE_BATCH),
                failure: refused().filter(|_| review.read().is_none()),
                if !groups.is_empty() {
                    if some_lower {
                        button {
                            r#type: "button",
                            class: "{button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill)} max-md:hidden",
                            aria_disabled: busy,
                            onclick: move |_| choose_lower.call(true),
                            "{t.care_select_lower_quality()}"
                        }
                    }
                    button {
                        r#type: "button",
                        class: "{button_classes(ButtonVariant::DangerSolid, ButtonSize::Lg, ButtonShape::Pill)} w-full md:w-auto tabular-nums",
                        class: if count == 0 { "opacity-50 cursor-default" },
                        aria_busy: reviewing(),
                        aria_disabled: count == 0 || busy,
                        onclick: open_review,
                        ChangingWords {
                            words: vec![t.care_review_remove_n(MAX_DUPLICATE_DELETE_BATCH)],
                            working: t.care_checking_protection(),
                            showing: if reviewing() {
                                t.care_checking_protection().to_string()
                            } else {
                                t.care_review_remove_n(count)
                            },
                            icon: rsx! { IconTrash2 { size: 16 } },
                        }
                    }
                }
            }
            if groups.is_empty() {
                NoList {
                    icon: rsx! { IconCopy { size: 28 } },
                    waiting: t.care_scanning_duplicates(),
                    empty: nothing,
                    failed,
                    loading: report.loading(),
                    on_retry: on_rescan,
                }
            } else {
                if some_lower {
                    label { class: "md:hidden relative flex items-center gap-[12px] min-h-[56px] px-[12px] py-[6px] rounded-[10px] bg-beet-surface border border-beet-border-subtle has-[:focus-visible]:shadow-[var(--beet-focus-ring)]",
                        input {
                            r#type: "checkbox",
                            class: "sr-only",
                            checked: all_lower,
                            disabled: busy || guard.on(),
                            onchange: move |_| choose_lower.call(!all_lower),
                        }
                        Checkbox { is_selected: all_lower }
                        span { class: "text-[14px] leading-[20px] font-medium text-beet-text-primary",
                            "{t.care_select_lower_quality()}"
                        }
                    }
                }
                for group in groups.iter() {
                    div {
                        key: "{group.group_key}",
                        class: "rounded-[14px] bg-beet-surface-low border border-beet-border-subtle p-[14px] md:p-[16px] space-y-[12px]",
                        div { class: "flex flex-wrap items-center gap-[8px]",
                            div { class: "flex-1 min-w-[180px]",
                                p { class: "truncate text-[15px] leading-[20px] font-medium text-beet-text-primary", "{group.title}" }
                                p { class: "truncate text-[13px] leading-[18px] text-beet-text-secondary", "{group.artist}" }
                            }
                            if group.same_recording != Some(true) {
                                Label {
                                    gold: true,
                                    text: if group.same_recording == Some(false) {
                                        t.care_different_recordings()
                                    } else {
                                        t.care_check_versions()
                                    },
                                }
                            }
                        }
                        div { class: "grid grid-cols-1 md:grid-cols-2 gap-[8px]",
                            for copy in group.copies.iter() {
                                {
                                    let is_keep = group.same_recording == Some(true)
                                        && copy.is_own_folder
                                        && group.recommended_keep_song_id.as_deref() == Some(copy.song_id.as_str());
                                    let elsewhere = !copy.is_own_folder || (scope.is_some() && copy.folder_id != scope);
                                    let on = chosen.read().contains_key(&copy.song_id);
                                    let held = elsewhere || (!on && count >= MAX_DUPLICATE_DELETE_BATCH);
                                    let id = copy.song_id.clone();
                                    let mut facts = vec![match (copy.format.as_deref(), copy.bitrate_kbps) {
                                        (Some(f), Some(rate)) if rate > 0 => format!("{} {rate} kbps", f.to_ascii_uppercase()),
                                        (Some(f), _) => f.to_ascii_uppercase(),
                                        _ => t.care_audio_fallback().to_string(),
                                    }];
                                    facts.extend(copy.file_size_bytes.map(|size| format_bytes(t.0, size)));
                                    facts.extend(copy.folder_label.clone());
                                    let mut marks = Vec::new();
                                    if copy.starred {
                                        marks.push(t.care_favorited().to_string());
                                    }
                                    if copy.rating > 0 {
                                        marks.push(t.care_n_stars(copy.rating as u64));
                                    }
                                    if copy.play_count > 0 {
                                        marks.push(t.care_n_plays(copy.play_count));
                                    }
                                    let border = if on {
                                        "bg-beet-crimson-surface/50 border-beet-crimson-text/45"
                                    } else if is_keep {
                                        "bg-beet-surface border-beet-leaf-solid/35"
                                    } else {
                                        "bg-beet-surface border-beet-border-subtle"
                                    };
                                    rsx! {
                                        label {
                                            key: "{copy.song_id}",
                                            // As in the replace list: the hidden checkbox stays in its row.
                                            class: "relative flex items-start gap-[12px] min-h-[56px] p-[12px] rounded-[10px] border has-[:focus-visible]:shadow-[var(--beet-focus-ring)] {border}",
                                            class: if !held { "cursor-pointer" },
                                            input {
                                                r#type: "checkbox",
                                                class: "sr-only",
                                                disabled: held || busy || guard.on(),
                                                checked: on,
                                                onchange: move |_| {
                                                    let mut chosen = chosen.write();
                                                    if chosen.remove(&id).is_none() && chosen.len() < MAX_DUPLICATE_DELETE_BATCH {
                                                        // Choosing the copy to keep cancels suggestions that relied on it.
                                                        chosen.retain(|_, keep| keep.as_ref() != Some(&id));
                                                        chosen.insert(id.clone(), None);
                                                    }
                                                },
                                            }
                                            span { class: if held { "opacity-50" }, Checkbox { is_selected: on } }
                                            span { class: "flex-1 min-w-0 text-[13px] leading-[18px]",
                                                span { class: "flex items-baseline gap-[8px]",
                                                    span { class: "flex-1 min-w-0 truncate text-[14px] leading-[20px] font-medium text-beet-text-primary", "{copy.album}" }
                                                    if is_keep {
                                                        span { class: "shrink-0 text-beet-leaf-text", "{t.care_your_best_copy()}" }
                                                    } else if elsewhere {
                                                        span { class: "shrink-0 text-beet-text-tertiary", "{t.care_other_folder()}" }
                                                    }
                                                }
                                                span { class: "block tabular-nums text-beet-text-secondary [overflow-wrap:anywhere]", {facts.join(" · ")} }
                                                if !marks.is_empty() {
                                                    span { class: "block tabular-nums text-beet-gold", {marks.join(" · ")} }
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

            if let Some(preview) = review() {
                BatchDeleteGuardModal {
                    preview,
                    busy: deleting(),
                    error: refused(),
                    on_confirm: delete,
                    on_cancel: move |_| {
                        review.set(None);
                        refused.set(None);
                    },
                }
            }
        }
    }
}

#[component]
pub(super) fn QualityTool(
    server: CareApi,
    scope: Option<String>,
    /// Changes when the library was read again.
    refresh: u64,
    guard: PressGuard,
    on_fix_match: EventHandler<String>,
    on_go: Option<EventHandler<String>>,
    on_toast: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    let songs = use_loaded::<LowBitrateReport>();
    let mut filter = use_signal(|| (Some(LOW_KBPS), None::<&'static str>));
    let mut retry = use_signal(|| 0u32);
    let mut asking = use_signal(HashSet::<String>::new);
    let mut answered = use_signal(HashMap::<String, &'static str>::new);

    let asks = server.clone();
    use_effect(use_reactive((&refresh, &scope), move |(_, scope)| {
        retry();
        let (max_bitrate_kbps, format) = filter();
        songs.load(
            asks.low_quality(LowBitrateQuery {
                folder_id: scope,
                format: format.map(str::to_string),
                max_bitrate_kbps,
                offset: 0,
                limit: Some(50),
            }),
            t,
        );
    }));
    // A new list knows what was asked for in the old one.
    use_effect(move || {
        if songs.known().is_some() {
            answered.write().clear();
        }
    });

    let upgrade = use_callback(move |item: LowBitrateTrackItem| {
        let id = item.song_id.clone();
        if guard.on() || !asking.write().insert(id.clone()) {
            return;
        }
        let answer = server.upgrade(TriggerArchivalUpgradeRequest {
            navidrome_song_id: Some(item.song_id),
            discovery_track_id: None,
            artist: item.artist,
            title: item.title,
            album: Some(item.album),
            recording_mbid: item.recording_mbid,
            folder_id: item.folder_id,
            codec: Some(item.format),
            duration_s: item.duration_secs,
            trigger_reason: "manual".to_string(),
        });
        spawn(async move {
            let said = match answer.await {
                Ok(outcome) => {
                    let (status, said) = match outcome {
                        ArchivalUpgradeOutcome::Enqueued { .. } => {
                            ("queued", t.care_upgrade_toast_queued())
                        }
                        ArchivalUpgradeOutcome::AlreadyScheduled { .. } => {
                            ("queued", t.care_upgrade_toast_already_queued())
                        }
                        ArchivalUpgradeOutcome::AlreadyLossless { .. } => {
                            ("lossless", t.care_upgrade_toast_already_lossless())
                        }
                        ArchivalUpgradeOutcome::SkippedUnmatched => {
                            ("needs_match", t.care_upgrade_toast_needs_match())
                        }
                        ArchivalUpgradeOutcome::SkippedNotKept => {
                            ("discovery", t.care_upgrade_toast_discovery())
                        }
                        ArchivalUpgradeOutcome::Disabled
                        | ArchivalUpgradeOutcome::NotFastAcquired => {
                            ("unavailable", t.care_upgrade_toast_unavailable())
                        }
                    };
                    answered.write().insert(id.clone(), status);
                    said.to_string()
                }
                Err(e) => reason(&e, t),
            };
            if let Some(toast) = on_toast {
                toast.call(said);
            }
            asking.write().remove(&id);
        });
    });

    let listed = (songs.known()).filter(|r| songs.failed().is_none() && !r.items.is_empty());
    rsx! {
        div { class: "space-y-[16px]",
            Intro { text: t.care_low_bitrate_desc(),
                if let Some(on_go) = on_go {
                    PageLink { label: t.care_view_upgrade_queue(), to: "/activity?tab=upgrades", on_go }
                }
            }
            div { class: "flex flex-wrap items-center gap-[8px]",
                for (label, chip) in [
                    (t.care_filter_under_256(), (Some(LOW_KBPS), None)),
                    (t.care_filter_under_192(), (Some(192), None)),
                    (t.care_filter_all_lossy(), (Some(320), None)),
                    ("MP3", (None, Some("mp3"))),
                    ("M4A", (None, Some("m4a"))),
                    ("OGG", (None, Some("ogg"))),
                ] {
                    button {
                        key: "{label}",
                        r#type: "button",
                        class: "min-h-[44px] md:min-h-[36px] px-[12px] rounded-full border text-[13px] cursor-pointer transition-colors",
                        class: if filter() == chip {
                            "bg-beet-leaf-surface border-beet-leaf-solid/40 text-beet-leaf-text font-semibold"
                        } else {
                            "bg-beet-surface border-beet-border-subtle hover:bg-beet-surface-high text-beet-text-secondary font-medium"
                        },
                        aria_pressed: filter() == chip,
                        onclick: move |_| filter.set(chip),
                        "{label}"
                    }
                }
            }
            if let Some(known) = listed {
                Cut { shown: known.items.len(), total: known.total }
                ul { class: if songs.loading() { "opacity-70" },
                    for item in known.items {
                        QualityRow {
                            key: "{item.song_id}",
                            busy: asking.read().contains(&item.song_id),
                            status: (answered.read().get(&item.song_id).map(|s| s.to_string()))
                                .or_else(|| item.active_upgrade_status.clone()),
                            song: item,
                            on_upgrade: upgrade,
                            on_fix_match,
                        }
                    }
                }
            } else {
                NoList {
                    icon: rsx! { IconAudioBars { size: 28 } },
                    waiting: t.care_checking_formats(),
                    empty: songs.known().map(|_| t.care_no_low_bitrate_title()),
                    failed: songs.failed(),
                    loading: songs.loading(),
                    on_retry: move |_| retry += 1,
                }
            }
        }
    }
}

/// A song and the one thing that can be done about it. Quality and action stand in the same places
/// in every row, whatever the action is and once it is done.
#[component]
fn QualityRow(
    song: LowBitrateTrackItem,
    busy: bool,
    status: Option<String>,
    on_upgrade: Callback<LowBitrateTrackItem>,
    on_fix_match: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let quality = format!(
        "{} {} kbps",
        song.format.to_ascii_uppercase(),
        song.bitrate_kbps
    );
    let upgrade_look = format!(
        "{} {SMALL} {TWO_LINES}",
        button_classes(ButtonVariant::Primary, ButtonSize::Sm, ButtonShape::Pill)
    );
    let upgrade_words = |showing: &'static str| {
        rsx! {
            ChangingWords {
                words: vec![t.care_upgrade_to_flac().to_string()],
                working: t.care_queueing(),
                showing,
                icon: rsx! { IconDownload { size: 16 } },
            }
        }
    };
    let can_upgrade = song.archival_eligible;
    let can_fix = !song.has_musicbrainz_match && song.is_own_folder;
    let song_id = song.song_id.clone();
    rsx! {
        li { class: "flex items-center gap-x-[12px] min-h-[56px] py-[5px] border-b border-beet-border-subtle",
            div { class: "flex-1 min-w-0",
                p { class: "truncate text-[15px] leading-[20px] font-medium text-beet-text-primary", "{song.title}" }
                p { class: "truncate text-[13px] leading-[18px] tabular-nums text-beet-text-secondary",
                    span { class: "md:hidden", "{quality} · " }
                    "{by_and_from(&song.artist, &song.album)}"
                }
            }
            span { class: "max-md:hidden shrink-0 text-[13px] leading-[18px] tabular-nums text-beet-text-secondary", "{quality}" }
            div { class: "shrink-0 max-md:max-w-[46%] grid items-center justify-items-end *:col-start-1 *:row-start-1",
                // Unseen, so that the place is as wide as the wider button in every row.
                span { class: "invisible {upgrade_look}", aria_hidden: "true", {upgrade_words("")} }
                span { class: "invisible {fix_look()}", aria_hidden: "true", FixWords { label: t.care_fix_match_first() } }
                if let Some(status) = status {
                    Label { text: upgrade_status_label(t, &status) }
                } else if can_upgrade {
                    button {
                        r#type: "button",
                        aria_busy: busy,
                        aria_disabled: busy,
                        class: "{upgrade_look}",
                        onclick: move |_| on_upgrade.call(song.clone()),
                        {upgrade_words(if busy { t.care_queueing() } else { t.care_upgrade_to_flac() })}
                    }
                } else if can_fix {
                    FixMatch { label: t.care_fix_match_first(), song_id, on_fix: on_fix_match }
                }
            }
        }
    }
}

/// A list of the last scan, or why there is none.
#[component]
fn FromScan(
    icon: Element,
    scan: Loaded<LibraryAuditReport>,
    /// What to say if the scan has nothing for this list.
    #[props(default)]
    empty: Option<&'static str>,
    on_rescan: EventHandler,
    list: Callback<LibraryAuditReport, Element>,
) -> Element {
    let t = use_i18n();
    match scan.known() {
        Some(report) if empty.is_none() => list.call(report),
        known => rsx! {
            NoList {
                icon,
                waiting: t.care_scanning(),
                empty,
                failed: scan.failed().filter(|_| known.is_none()),
                loading: scan.loading(),
                on_retry: on_rescan,
            }
        },
    }
}

/// Below the heading of a part that has nothing.
const NOTHING: &str =
    "flex items-center min-h-[56px] text-[14px] leading-[20px] text-beet-text-secondary";

#[component]
fn Part(title: &'static str, about: &'static str, children: Element) -> Element {
    rsx! {
        section {
            h3 { class: "text-[16px] leading-[22px] font-semibold text-beet-text-primary", "{title}" }
            p { class: "mt-[4px] text-[13px] leading-[18px] text-beet-text-secondary", "{about}" }
            {children}
        }
    }
}

#[component]
pub(super) fn FilesTool(
    scan: Loaded<LibraryAuditReport>,
    on_rescan: EventHandler,
    on_go: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    let list = use_callback(move |report: LibraryAuditReport| {
        let loose = report.untracked_on_disk.is_empty() && report.missing_in_navidrome.is_empty();
        rsx! {
            div { class: "space-y-[24px]",
                Part { title: t.care_split_title(), about: t.care_split_desc(),
                    if report.split_albums.is_empty() {
                        p { class: NOTHING, "{t.care_no_split()}" }
                    }
                    Cut { shown: report.split_albums.len(), total: report.summary.split_albums }
                    ul {
                        for album in report.split_albums {
                            Entry {
                                key: "{album.artist}-{album.album}",
                                title: album.album,
                                under: by_and_from(&album.artist, &album.folder_names.join(", ")),
                                Label { text: t.care_n_songs(album.track_count as u64) }
                            }
                        }
                    }
                }
                Part { title: t.care_unindexed_title(), about: t.care_unindexed_desc(),
                    if loose {
                        p { class: NOTHING, "{t.care_all_indexed()}" }
                    } else if let Some(on_go) = on_go {
                        div { class: "mt-[12px]",
                            PageLink { label: t.care_open_imports(), to: "/activity?tab=imports", on_go }
                        }
                    }
                    Cut {
                        shown: report.untracked_on_disk.len() + report.missing_in_navidrome.len(),
                        total: report.summary.untracked_on_disk + report.summary.missing_in_navidrome,
                    }
                    ul {
                        for file in report.untracked_on_disk {
                            Entry {
                                key: "{file.folder_id}-{file.relative_path}",
                                title: file.filename,
                                under: by_and_from(&file.folder_name, &file.relative_path),
                                Label { gold: true, text: t.care_not_indexed() }
                            }
                        }
                        for song in report.missing_in_navidrome {
                            Entry {
                                key: "missing-{song.song_id}",
                                title: song.title,
                                under: by_and_from(&song.artist, &song.album),
                                Label { gold: true, text: t.care_file_missing() }
                            }
                        }
                    }
                }
            }
        }
    });
    rsx! {
        FromScan { icon: rsx! { IconFolder { size: 28 } }, scan, on_rescan, list }
    }
}

#[component]
pub(super) fn UnmatchedTool(
    scan: Loaded<LibraryAuditReport>,
    on_rescan: EventHandler,
    on_fix_match: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let list = use_callback(move |report: LibraryAuditReport| {
        rsx! {
            Cut { shown: report.missing_mbids.len(), total: report.summary.missing_mbids }
            ul {
                for song in report.missing_mbids {
                    Entry {
                        key: "{song.song_id}",
                        title: song.title,
                        under: by_and_from(&song.artist, &song.album),
                        FixMatch { label: t.care_fix_match(), song_id: song.song_id, on_fix: on_fix_match }
                    }
                }
            }
        }
    });
    let empty = (scan.known())
        .filter(|report| report.missing_mbids.is_empty())
        .map(|_| t.care_all_verified());
    rsx! {
        div { class: "space-y-[16px]",
            Intro { text: t.care_unmatched_desc() }
            FromScan { icon: rsx! { IconMusic { size: 28 } }, scan, empty, on_rescan, list }
        }
    }
}

/// The albums and songs a run found nothing for, and those it could not look up.
#[component]
pub(super) fn MissedTool(missed: Vec<BackfillEntrySummary>) -> Element {
    let t = use_i18n();
    let is = |status: Option<BackfillItemStatus>| status == Some(BackfillItemStatus::NotFound);
    let covers: Vec<_> = missed.iter().filter(|s| is(s.artwork_status)).collect();
    let lyrics: Vec<_> = missed.iter().filter(|s| is(s.lyrics_status)).collect();
    let failed: Vec<_> = (missed.iter())
        .filter(|s| !is(s.artwork_status) && !is(s.lyrics_status))
        .collect();
    let heading = "text-[16px] leading-[22px] font-semibold text-beet-text-primary";
    rsx! {
        div { class: "space-y-[24px]",
            if !covers.is_empty() {
                section {
                    h3 { class: heading, "{t.care_covers()}" }
                    ul {
                        for song in covers {
                            Entry { key: "{song.song_id}", title: song.album.clone(), under: song.artist.clone() }
                        }
                    }
                }
            }
            if !lyrics.is_empty() {
                section {
                    h3 { class: heading, "{t.care_lyrics()}" }
                    ul {
                        for song in lyrics {
                            Entry { key: "{song.song_id}", title: song.title.clone(), under: song.artist.clone() }
                        }
                    }
                }
            }
            if !failed.is_empty() {
                section {
                    h3 { class: heading, "{t.care_not_checked()}" }
                    ul {
                        for song in failed {
                            Entry { key: "{song.song_id}", title: song.title.clone(), under: by_and_from(&song.artist, &song.album) }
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
    use soulbeet_i18n::Locale;

    #[test]
    fn a_deletion_is_told_in_the_language_of_its_listener() {
        let told = |deleted_count, protected_count, blocked_count| {
            let message = "Removed 2 duplicate copies from your library.".into();
            let result = BatchDeleteResult {
                deleted_count,
                protected_count,
                blocked_count,
                message,
                ..BatchDeleteResult::default()
            };
            deletion_words(&result, Translator(Locale::De))
        };
        assert_eq!(told(2, 0, 0), "2 Kopien wurden entfernt.");
        assert_eq!(told(0, 1, 0), "1 Kopie wurde behalten.");
        assert_eq!(
            told(1, 1, 1),
            "1 Kopie wurde entfernt. 2 Kopien wurden behalten."
        );
    }
}
