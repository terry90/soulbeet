//! Modal for scanning and importing an existing music library.

use dioxus::prelude::*;
use shared::library_import::{LibraryImportBatch, LibraryImportMode, LibraryScanPreview};
use soulbeet_i18n::Translator;

use crate::{
    friendly_error, use_auth, use_i18n, IconCheck, IconChevronDown, IconChevronUp, IconDisc3,
    IconInfo, IconLibrary, IconLoader, IconMusic, IconRefreshCw, Modal, TextInput,
};

fn folder_display_name(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string())
}

fn preview_summary_text(preview: &LibraryScanPreview, t: Translator) -> String {
    let albums = t.settings_import_unindexed_albums(preview.album_units);
    let tracks = t.settings_import_loose_tracks(preview.singleton_units);
    let files = t.settings_import_files(preview.total_files);
    t.settings_import_preview_summary(albums, tracks, files, preview.already_indexed_files)
}

fn enrich_preview_summary_text(preview: &LibraryScanPreview, t: Translator) -> String {
    let albums = t.settings_import_albums(preview.enrich_album_units);
    let tracks = t.settings_import_loose_tracks(preview.enrich_singleton_units);
    let files = t.settings_import_files(preview.enrich_total_files);
    if preview.already_indexed_files > 0 {
        t.settings_import_enrich_summary_indexed(
            albums,
            tracks,
            files,
            preview.already_indexed_files,
        )
    } else {
        t.settings_import_enrich_summary(albums, tracks, files)
    }
}

fn effective_unit_count(preview: &LibraryScanPreview, mode: LibraryImportMode) -> u64 {
    if mode == LibraryImportMode::EnrichInPlace {
        preview.enrich_total_units
    } else {
        preview.total_units
    }
}

fn is_source_mismatch(
    use_custom_source: bool,
    custom_source_path: &str,
    scanned_source: Option<&str>,
) -> bool {
    if use_custom_source {
        let trimmed = custom_source_path.trim();
        trimmed.is_empty() || scanned_source != Some(trimmed)
    } else {
        scanned_source.is_some()
    }
}

fn is_mode_disabled_for_external(in_place: Option<bool>, mode: LibraryImportMode) -> bool {
    matches!(in_place, Some(false)) && mode != LibraryImportMode::TagAndOrganize
}

fn normalize_initial_source_path(path: Option<&str>) -> Option<String> {
    path.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn default_personal_mode(
    initial_mode: Option<LibraryImportMode>,
    prefer_organize_default: bool,
) -> LibraryImportMode {
    initial_mode.unwrap_or(if prefer_organize_default {
        LibraryImportMode::TagAndOrganize
    } else {
        LibraryImportMode::TagInPlace
    })
}

fn is_mode_recommended(
    in_place: Option<bool>,
    mode: LibraryImportMode,
    total_units: u64,
    enrich_total_units: u64,
    prefer_organize_default: bool,
) -> bool {
    match in_place {
        Some(true) if total_units == 0 && enrich_total_units > 0 => {
            mode == LibraryImportMode::EnrichInPlace
        }
        Some(true) if prefer_organize_default => mode == LibraryImportMode::TagAndOrganize,
        Some(true) => mode == LibraryImportMode::TagInPlace,
        Some(false) => mode == LibraryImportMode::TagAndOrganize,
        None => false,
    }
}

fn ordered_import_modes(
    in_place: Option<bool>,
    total_units: u64,
    enrich_total_units: u64,
    prefer_organize_default: bool,
) -> [LibraryImportMode; 4] {
    let is_enrich_only = total_units == 0 && enrich_total_units > 0;
    if prefer_organize_default && in_place == Some(true) && !is_enrich_only {
        [
            LibraryImportMode::TagAndOrganize,
            LibraryImportMode::TagInPlace,
            LibraryImportMode::EnrichInPlace,
            LibraryImportMode::RegisterAsIs,
        ]
    } else {
        [
            LibraryImportMode::TagInPlace,
            LibraryImportMode::EnrichInPlace,
            LibraryImportMode::TagAndOrganize,
            LibraryImportMode::RegisterAsIs,
        ]
    }
}

fn should_show_organize_warning(
    mode: LibraryImportMode,
    is_selected: bool,
    in_place: Option<bool>,
    prefer_organize_default: bool,
    preview: Option<&LibraryScanPreview>,
) -> bool {
    mode == LibraryImportMode::TagAndOrganize
        && is_selected
        && in_place == Some(true)
        && (!prefer_organize_default || preview.is_none_or(|p| p.already_indexed_files > 0))
}

/// Modal dialog for scanning unimported files in the user's library (or an external
/// approved music folder) and starting a persistent background library import or enrichment batch.
#[component]
pub fn LibraryImportModal(
    mut open: Signal<bool>,
    #[props(default)] initial_mode: Option<LibraryImportMode>,
    #[props(default)] initial_source_path: Option<String>,
    #[props(default)] prefer_organize_default: bool,
    #[props(default)] on_started: Option<EventHandler<LibraryImportBatch>>,
) -> Element {
    let auth = use_auth();
    let t = use_i18n();

    let mut prev_open = use_signal(|| false);
    let mut scan_req_id = use_signal(|| 0u64);
    let mut scanning = use_signal(|| false);
    let mut starting = use_signal(|| false);
    let mut preview = use_signal(|| None::<LibraryScanPreview>);
    let mut error = use_signal(|| None::<String>);
    let mut started_batch = use_signal(|| None::<LibraryImportBatch>);

    let initial_trimmed_source = normalize_initial_source_path(initial_source_path.as_deref());
    let mut use_custom_source = use_signal(|| initial_trimmed_source.is_some());
    let mut custom_source_path =
        use_signal(|| initial_trimmed_source.clone().unwrap_or_default());
    let mut scanned_source = use_signal(|| None::<String>);
    let mut latest_initial_mode = use_signal(|| initial_mode);
    let mut latest_prefer_organize = use_signal(|| prefer_organize_default);
    let mut user_picked_mode = use_signal(|| false);
    let mut selected_mode = use_signal(|| {
        if initial_trimmed_source.is_some() {
            LibraryImportMode::TagAndOrganize
        } else {
            default_personal_mode(initial_mode, prefer_organize_default)
        }
    });
    let mut show_sample = use_signal(|| false);

    let run_scan = use_callback(move |source_path: Option<String>| {
        let req_id = scan_req_id.peek().wrapping_add(1);
        scan_req_id.set(req_id);
        scanning.set(true);
        error.set(None);
        spawn(async move {
            let res = auth
                .call(api::scan_unimported_files(source_path.clone()))
                .await;
            if *scan_req_id.peek() != req_id {
                return;
            }
            match res {
                Ok(scan_preview) => {
                    if !scan_preview.in_place {
                        selected_mode.set(LibraryImportMode::TagAndOrganize);
                    } else if !*user_picked_mode.peek()
                        && scan_preview.total_units == 0
                        && scan_preview.enrich_total_units > 0
                    {
                        selected_mode.set(LibraryImportMode::EnrichInPlace);
                    }
                    scanned_source.set(source_path);
                    preview.set(Some(scan_preview));
                }
                Err(e) => {
                    scanned_source.set(None);
                    preview.set(None);
                    error.set(Some(friendly_error(&e)));
                }
            }
            scanning.set(false);
        });
    });

    use_effect(use_reactive(
        &(initial_mode, initial_source_path, prefer_organize_default),
        move |(init_mode, init_source_path, prefer_organize)| {
            latest_initial_mode.set(init_mode);
            latest_prefer_organize.set(prefer_organize);
            let is_open = open();
            let was_open = *prev_open.peek();
            if is_open == was_open {
                return;
            }
            prev_open.set(is_open);

            if is_open {
                let trimmed_source = normalize_initial_source_path(init_source_path.as_deref());
                scanned_source.set(None);
                user_picked_mode.set(false);
                show_sample.set(false);
                error.set(None);
                started_batch.set(None);
                starting.set(false);
                preview.set(None);
                if let Some(path) = trimmed_source {
                    use_custom_source.set(true);
                    custom_source_path.set(path.clone());
                    selected_mode.set(LibraryImportMode::TagAndOrganize);
                    run_scan.call(Some(path));
                } else {
                    use_custom_source.set(false);
                    custom_source_path.set(String::new());
                    selected_mode.set(default_personal_mode(init_mode, prefer_organize));
                    run_scan.call(None);
                }
            } else {
                let next_id = scan_req_id.peek().wrapping_add(1);
                scan_req_id.set(next_id);
                scanning.set(false);
                preview.set(None);
                scanned_source.set(None);
                started_batch.set(None);
                error.set(None);
                show_sample.set(false);
                use_custom_source.set(false);
                custom_source_path.set(String::new());
            }
        },
    ));

    if !open() {
        return rsx! {};
    }

    let mut close_modal = move || {
        if !*starting.peek() {
            open.set(false);
        }
    };

    let current_preview = preview.read().clone();
    let in_place = current_preview.as_ref().map(|p| p.in_place);
    let current_mode = selected_mode();
    let total_units = current_preview.as_ref().map(|p| p.total_units).unwrap_or(0);
    let enrich_total_units = current_preview
        .as_ref()
        .map(|p| p.enrich_total_units)
        .unwrap_or(0);
    let effective_units = current_preview
        .as_ref()
        .map(|p| effective_unit_count(p, current_mode))
        .unwrap_or(0);
    let custom_mode = use_custom_source();
    let custom_path_val = custom_source_path();
    let custom_path_empty = custom_path_val.trim().is_empty();
    let source_mismatch = is_source_mismatch(
        custom_mode,
        &custom_path_val,
        scanned_source.read().as_deref(),
    );
    let can_start = !scanning()
        && !starting()
        && !source_mismatch
        && current_preview.is_some()
        && !is_mode_disabled_for_external(in_place, current_mode)
        && effective_units > 0
        && started_batch.read().is_none();

    let trigger_rescan = move || {
        if *scanning.peek() || *starting.peek() {
            return;
        }
        let source = if *use_custom_source.peek() {
            let trimmed = custom_source_path.peek().trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            Some(trimmed)
        } else {
            None
        };
        run_scan.call(source);
    };

    let handle_start = move |_| {
        if *scanning.peek() || *starting.peek() {
            return;
        }
        if preview.peek().is_none() {
            return;
        }
        let mismatched = is_source_mismatch(
            *use_custom_source.peek(),
            &custom_source_path.peek(),
            scanned_source.peek().as_deref(),
        );
        if mismatched {
            return;
        }
        let source = scanned_source.peek().clone();
        let mode = if preview.peek().as_ref().is_some_and(|p| !p.in_place) {
            LibraryImportMode::TagAndOrganize
        } else {
            *selected_mode.peek()
        };
        starting.set(true);
        error.set(None);
        spawn(async move {
            match auth.call(api::start_library_import(source, mode)).await {
                Ok(batch) => {
                    starting.set(false);
                    if let Some(handler) = on_started {
                        open.set(false);
                        handler.call(batch);
                    } else {
                        started_batch.set(Some(batch));
                    }
                }
                Err(e) => {
                    starting.set(false);
                    error.set(Some(friendly_error(&e)));
                }
            }
        });
    };

    let footer = if started_batch.read().is_some() {
        rsx! {
            div { class: "flex items-center justify-end gap-2",
                button {
                    r#type: "button",
                    class: "h-10 px-4 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold cursor-pointer hover:brightness-105 transition-[filter]",
                    onclick: move |_| close_modal(),
                    "{t.settings_common_done()}"
                }
            }
        }
    } else {
        rsx! {
            div { class: "flex items-center justify-end gap-2",
                button {
                    r#type: "button",
                    disabled: starting(),
                    class: "h-10 px-4 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-semibold text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                    onclick: move |_| close_modal(),
                    "{t.settings_cancel()}"
                }
                button {
                    r#type: "button",
                    disabled: !can_start,
                    class: "inline-flex items-center justify-center gap-2 h-10 px-4 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 transition-[filter] cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                    onclick: handle_start,
                    if starting() {
                        IconLoader { size: 14 }
                        span { "{t.settings_import_starting()}" }
                    } else if current_mode == LibraryImportMode::EnrichInPlace {
                        IconLibrary { size: 14 }
                        span { "{t.settings_import_start_enrich()}" }
                    } else {
                        IconLibrary { size: 14 }
                        span { "{t.settings_import_start_import()}" }
                    }
                }
            }
        }
    };

    let mode_options: [(LibraryImportMode, &str, &str); 4] = ordered_import_modes(
        in_place,
        total_units,
        enrich_total_units,
        prefer_organize_default,
    )
    .map(|mode| match mode {
        LibraryImportMode::TagInPlace => (
            mode,
            t.settings_import_mode_tag_in_place_title(),
            t.settings_import_mode_tag_in_place_desc(),
        ),
        LibraryImportMode::EnrichInPlace => (
            mode,
            t.settings_import_mode_enrich_title(),
            t.settings_import_mode_enrich_desc(),
        ),
        LibraryImportMode::TagAndOrganize => (
            mode,
            t.settings_import_mode_organize_title(),
            t.settings_import_mode_organize_desc(),
        ),
        LibraryImportMode::RegisterAsIs => (
            mode,
            t.settings_import_mode_register_title(),
            t.settings_import_mode_register_desc(),
        ),
    });

    rsx! {
        Modal {
            on_close: move |_| close_modal(),
            header: rsx! {
                div { class: "space-y-1",
                    h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary",
                        "{t.settings_import_title()}"
                    }
                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                        "{t.settings_import_subtitle()}"
                    }
                }
            },
            footer: Some(footer),

            div { class: "space-y-4",
                if let Some(err) = error() {
                    div {
                        role: "alert",
                        class: "rounded-[12px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[13px] text-beet-crimson-text space-y-2",
                        p { class: "break-words leading-[1.4]", "{err}" }
                        if current_preview.is_none() && !scanning() {
                            button {
                                r#type: "button",
                                disabled: starting() || (custom_mode && custom_path_empty),
                                class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                                onclick: move |_| trigger_rescan(),
                                IconRefreshCw { size: 14 }
                                span { "{t.settings_import_retry_scan()}" }
                            }
                        }
                    }
                }

                if let Some(batch) = started_batch.read().clone() {
                    div { class: "rounded-[12px] bg-beet-leaf-surface/60 border border-beet-leaf-solid/35 p-4 space-y-2",
                        div { class: "flex items-center gap-2 text-beet-leaf-text font-semibold text-[15px]",
                            IconCheck { size: 16 }
                            span { "{t.settings_import_started_heading()}" }
                        }
                        p { class: "text-[13px] text-beet-text-secondary leading-[1.4]",
                            "{t.settings_import_started_body(t.settings_import_items(batch.total_units), t.settings_import_files(batch.total_files))}"
                        }
                    }
                } else {
                    // 1. Scan Preview Summary (single clean surface, zero box-in-box)
                    if scanning() {
                        div {
                            role: "status",
                            aria_live: "polite",
                            class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 flex items-center justify-center gap-2 text-[13px] text-beet-text-secondary",
                            IconLoader { size: 15, class: "text-beet-accent-text".to_string() }
                            span { "{t.settings_import_scanning()}" }
                        }
                    } else if let Some(ref scan) = current_preview {
                        div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 space-y-3",
                            div { class: "space-y-1",
                                div { class: "flex items-center justify-between gap-2",
                                    span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-[0.05em] text-beet-text-tertiary",
                                        "{t.settings_import_target_library()}"
                                    }
                                    if !scan.in_place {
                                        span { class: "px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold",
                                            "{t.settings_import_badge_external()}"
                                        }
                                    }
                                }
                                p { class: "text-[15px] font-medium leading-[1.45] text-beet-text-primary truncate",
                                    "{folder_display_name(&scan.target_path)}"
                                }
                                p {
                                    class: "tabular-nums-mono text-[12px] text-beet-text-tertiary truncate",
                                    title: "{scan.target_path}",
                                    "{scan.target_path}"
                                }
                                if !scan.in_place {
                                    p {
                                        class: "tabular-nums-mono text-[12px] text-beet-text-tertiary truncate",
                                        title: "{scan.source_path}",
                                        "{t.settings_import_source_path(&scan.source_path)}"
                                    }
                                }
                            }

                            div { class: "pt-3 border-t border-beet-border-subtle",
                                if current_mode == LibraryImportMode::EnrichInPlace && scan.in_place {
                                    if scan.enrich_total_units == 0 {
                                        div { class: "flex items-start gap-2 text-[13px] text-beet-text-secondary",
                                            IconInfo { size: 15, class: "mt-0.5 shrink-0 text-beet-text-tertiary".to_string() }
                                            div { class: "space-y-1",
                                                p { class: "font-medium text-beet-text-primary", "{t.settings_import_no_files_title()}" }
                                                p { class: "text-[13px] text-beet-text-tertiary",
                                                    "{t.settings_import_no_files_desc()}"
                                                }
                                            }
                                        }
                                    } else {
                                        div { class: "space-y-1",
                                            p { class: "text-[13px] text-beet-text-primary leading-[1.4]",
                                                "{enrich_preview_summary_text(scan, t)}"
                                            }
                                            p { class: "text-[12px] text-beet-text-secondary leading-[1.4]",
                                                "{t.settings_import_enrich_paths_note()}"
                                            }
                                        }
                                    }
                                } else if scan.total_units == 0 {
                                    if scan.already_indexed_files > 0 {
                                        div { class: "flex items-start gap-2 text-[13px] text-beet-leaf-text",
                                            IconCheck { size: 15, class: "mt-0.5 shrink-0".to_string() }
                                            div { class: "space-y-1",
                                                p { class: "font-medium", "{t.settings_import_already_indexed_title()}" }
                                                p { class: "text-[13px] text-beet-text-secondary",
                                                    if scan.in_place && scan.enrich_total_units > 0 {
                                                        "{t.settings_import_already_indexed_enrich_hint(t.settings_import_files(scan.already_indexed_files))}"
                                                    } else {
                                                        "{t.settings_import_already_indexed_plain(t.settings_import_files(scan.already_indexed_files))}"
                                                    }
                                                }
                                            }
                                        }
                                    } else {
                                        div { class: "flex items-start gap-2 text-[13px] text-beet-text-secondary",
                                            IconInfo { size: 15, class: "mt-0.5 shrink-0 text-beet-text-tertiary".to_string() }
                                            div { class: "space-y-1",
                                                p { class: "font-medium text-beet-text-primary", "{t.settings_import_no_files_title()}" }
                                                p { class: "text-[13px] text-beet-text-tertiary",
                                                    "{t.settings_import_no_files_desc()}"
                                                }
                                            }
                                        }
                                    }
                                } else {
                                    div { class: "space-y-2",
                                        p { class: "text-[13px] text-beet-text-primary leading-[1.4]",
                                            "{preview_summary_text(scan, t)}"
                                        }

                                        if !scan.sample_units.is_empty() {
                                            div {
                                                button {
                                                    r#type: "button",
                                                    aria_expanded: show_sample(),
                                                    class: "inline-flex items-center gap-2 h-8 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                                                    onclick: move |_| {
                                                        let next = !*show_sample.peek();
                                                        show_sample.set(next);
                                                    },
                                                    if show_sample() {
                                                        IconChevronUp { size: 14 }
                                                        span { "{t.settings_import_hide_sample(scan.sample_units.len())}" }
                                                    } else {
                                                        IconChevronDown { size: 14 }
                                                        span { "{t.settings_import_show_sample(scan.sample_units.len())}" }
                                                    }
                                                }

                                                if show_sample() {
                                                    div { class: "mt-2 rounded-[8px] bg-beet-surface border border-beet-border-subtle divide-y divide-beet-border-subtle max-h-48 overflow-y-auto studio-scrollbar",
                                                        for unit in scan.sample_units.iter() {
                                                            div {
                                                                key: "scan-unit-{unit.source_path}",
                                                                class: "flex items-center justify-between gap-2 px-3 py-2",
                                                                div { class: "flex items-center gap-2 min-w-0",
                                                                    if unit.is_album_dir {
                                                                        span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold shrink-0",
                                                                            IconDisc3 { size: 11 }
                                                                            "{t.settings_import_unit_album()}"
                                                                        }
                                                                    } else {
                                                                        span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text tabular-nums-mono text-[11px] font-semibold shrink-0",
                                                                            IconMusic { size: 11 }
                                                                            "{t.settings_import_unit_track()}"
                                                                        }
                                                                    }
                                                                    span {
                                                                        class: "text-[13px] text-beet-text-primary truncate",
                                                                        title: "{unit.source_path}",
                                                                        "{unit.display_name}"
                                                                    }
                                                                }
                                                                span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary shrink-0",
                                                                    "{t.settings_import_files(unit.file_count)}"
                                                                }
                                                            }
                                                        }
                                                    }
                                                    if scan.total_units as usize > scan.sample_units.len() {
                                                        p { class: "text-[12px] text-beet-text-tertiary mt-2",
                                                            "{t.settings_import_sample_truncated(scan.sample_units.len(), scan.total_units)}"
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

                    // 2. Optional external source folder disclosure
                    div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle",
                        button {
                            r#type: "button",
                            disabled: starting(),
                            aria_expanded: custom_mode,
                            class: if custom_mode {
                                "w-full min-h-[44px] px-4 py-3 rounded-t-[11px] flex items-center justify-between gap-2 text-left text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface/60 transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed"
                            } else {
                                "w-full min-h-[44px] px-4 py-3 rounded-[11px] flex items-center justify-between gap-2 text-left text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface/60 transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed"
                            },
                            onclick: move |_| {
                                if *starting.peek() {
                                    return;
                                }
                                let next = !*use_custom_source.peek();
                                use_custom_source.set(next);
                                if !next {
                                    custom_source_path.set(String::new());
                                    user_picked_mode.set(false);
                                    selected_mode.set(default_personal_mode(
                                        *latest_initial_mode.peek(),
                                        *latest_prefer_organize.peek(),
                                    ));
                                    run_scan.call(None);
                                }
                            },
                            span {
                                if custom_mode {
                                    "{t.settings_import_use_personal_folder()}"
                                } else {
                                    "{t.settings_import_import_another_folder()}"
                                }
                            }
                            if custom_mode {
                                IconChevronUp { size: 15, class: "text-beet-text-tertiary".to_string() }
                            } else {
                                IconChevronDown { size: 15, class: "text-beet-text-tertiary".to_string() }
                            }
                        }

                        if custom_mode {
                            div { class: "space-y-2 p-4 pt-3 border-t border-beet-border-subtle",
                                label {
                                    r#for: "library-import-source-path",
                                    class: "block tabular-nums-mono text-[11px] font-semibold uppercase tracking-[0.05em] text-beet-text-tertiary",
                                    "{t.settings_import_source_folder_label()}"
                                }
                                div { class: "flex flex-col sm:flex-row gap-2",
                                    div { class: "flex-1 min-w-0",
                                        TextInput {
                                            id: "library-import-source-path",
                                            value: custom_path_val.clone(),
                                            placeholder: "/music/old-collection",
                                            no_autocorrect: true,
                                            class: "tabular-nums-mono text-[13px]",
                                            oninput: move |v: String| custom_source_path.set(v),
                                            on_enter: move |_| trigger_rescan(),
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: scanning() || starting() || custom_path_empty,
                                        class: "inline-flex items-center justify-center gap-2 h-10 px-4 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed shrink-0",
                                        onclick: move |_| trigger_rescan(),
                                        IconRefreshCw { size: 14 }
                                        span { "{t.settings_import_rescan()}" }
                                    }
                                }
                                if !scanning() && source_mismatch {
                                    p { class: "text-[12px] text-beet-gold leading-[1.4]",
                                        if custom_path_empty {
                                            "{t.settings_import_enter_path_hint()}"
                                        } else {
                                            "{t.settings_import_click_rescan_hint()}"
                                        }
                                    }
                                }
                                p { class: "text-[12px] text-beet-text-tertiary leading-[1.4]",
                                    "{t.settings_import_approved_root_note()}"
                                }
                            }
                        }
                    }

                    // 3. Mode Radio Cards
                    div { class: "space-y-2",
                        p { class: "text-[13px] font-medium text-beet-text-secondary",
                            "{t.settings_import_mode_heading()}"
                        }
                        if in_place == Some(false) {
                            div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-3 text-[13px] text-beet-text-secondary flex items-start gap-2 leading-[1.4]",
                                IconInfo { size: 15, class: "mt-0.5 shrink-0 text-beet-accent-text".to_string() }
                                span {
                                    "{t.settings_import_external_copy_note()}"
                                }
                            }
                        }
                        div { class: "space-y-2", role: "radiogroup", aria_label: t.settings_import_mode_aria(),
                            for (mode, title, desc) in mode_options {
                                {
                                    let is_external_disabled = is_mode_disabled_for_external(in_place, mode);
                                    let is_selected = current_mode == mode;
                                    let recommended = is_mode_recommended(
                                        in_place,
                                        mode,
                                        total_units,
                                        enrich_total_units,
                                        prefer_organize_default,
                                    );
                                    let card_cls = if is_external_disabled {
                                        "bg-beet-surface-low border-beet-border-subtle opacity-55 cursor-not-allowed"
                                    } else if is_selected {
                                        "bg-beet-accent-surface/50 border-beet-accent/50 cursor-pointer"
                                    } else {
                                        "bg-beet-surface-low hover:bg-beet-surface border-beet-border-subtle cursor-pointer"
                                    };
                                    let input_disabled = starting() || is_external_disabled;
                                    let input_cursor = if input_disabled {
                                        "cursor-not-allowed"
                                    } else {
                                        "cursor-pointer"
                                    };
                                    rsx! {
                                        label {
                                            key: "import-mode-{mode.as_str()}",
                                            class: "block rounded-[12px] border p-4 transition-colors focus-within:ring-2 focus-within:ring-beet-leaf-solid {card_cls}",
                                            div { class: "flex items-start gap-3",
                                                input {
                                                    r#type: "radio",
                                                    name: "library-import-mode",
                                                    value: mode.as_str(),
                                                    checked: is_selected,
                                                    disabled: input_disabled,
                                                    class: "mt-1 accent-beet-leaf-solid shrink-0 {input_cursor}",
                                                    onchange: move |_| {
                                                        if !is_external_disabled {
                                                            user_picked_mode.set(true);
                                                            selected_mode.set(mode);
                                                        }
                                                    },
                                                }
                                                div { class: "min-w-0 flex-1 space-y-1",
                                                    div { class: "flex flex-wrap items-center gap-2",
                                                        span { class: "text-[15px] font-medium leading-[1.45] text-beet-text-primary",
                                                            "{title}"
                                                        }
                                                        if recommended {
                                                            span { class: "px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text tabular-nums-mono text-[11px] font-semibold",
                                                                "{t.settings_import_badge_recommended()}"
                                                            }
                                                        }
                                                    }
                                                    p { class: "text-[13px] text-beet-text-secondary leading-[1.4]",
                                                        "{desc}"
                                                    }

                                                    if should_show_organize_warning(
                                                        mode,
                                                        is_selected,
                                                        in_place,
                                                        prefer_organize_default,
                                                        current_preview.as_ref(),
                                                    ) {
                                                        div { class: "mt-2 rounded-[8px] bg-beet-gold-surface border border-beet-gold/30 p-3 text-[12px] text-beet-gold flex items-start gap-2 leading-[1.4]",
                                                            IconInfo { size: 14, class: "mt-0.5 shrink-0".to_string() }
                                                            span {
                                                                "{t.settings_import_organize_warning()}"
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_mismatch_blocks_unscanned_custom_paths() {
        // Default personal library scan matches personal library mode.
        assert!(!is_source_mismatch(false, "", None));
        // Switching back to personal library while preview is still from a custom folder mismatches.
        assert!(is_source_mismatch(false, "", Some("/music/old")));
        // Enabling custom folder with empty input mismatches personal library preview.
        assert!(is_source_mismatch(true, "", None));
        assert!(is_source_mismatch(true, "   ", None));
        // Typing a path before rescanning mismatches.
        assert!(is_source_mismatch(true, "/music/old", None));
        // Matching trimmed scanned path succeeds.
        assert!(!is_source_mismatch(true, "/music/old", Some("/music/old")));
        assert!(!is_source_mismatch(
            true,
            "  /music/old  ",
            Some("/music/old")
        ));
        // Editing the path after a scan mismatches again until rescanned.
        assert!(is_source_mismatch(true, "/music/new", Some("/music/old")));
    }

    #[test]
    fn external_folders_disable_in_place_modes_only() {
        assert!(!is_mode_disabled_for_external(
            Some(false),
            LibraryImportMode::TagAndOrganize
        ));
        assert!(is_mode_disabled_for_external(
            Some(false),
            LibraryImportMode::TagInPlace
        ));
        assert!(is_mode_disabled_for_external(
            Some(false),
            LibraryImportMode::RegisterAsIs
        ));
        assert!(is_mode_disabled_for_external(
            Some(false),
            LibraryImportMode::EnrichInPlace
        ));
        for mode in [
            LibraryImportMode::TagAndOrganize,
            LibraryImportMode::TagInPlace,
            LibraryImportMode::RegisterAsIs,
            LibraryImportMode::EnrichInPlace,
        ] {
            assert!(!is_mode_disabled_for_external(Some(true), mode));
            assert!(!is_mode_disabled_for_external(None, mode));
        }
    }

    #[test]
    fn recommended_mode_matches_source_location() {
        // Default Settings/Activity behavior (prefer_organize_default = false).
        assert!(is_mode_recommended(
            Some(true),
            LibraryImportMode::TagInPlace,
            3,
            10,
            false,
        ));
        assert!(!is_mode_recommended(
            Some(true),
            LibraryImportMode::EnrichInPlace,
            3,
            10,
            false,
        ));
        assert!(is_mode_recommended(
            Some(true),
            LibraryImportMode::EnrichInPlace,
            0,
            10,
            false,
        ));
        assert!(!is_mode_recommended(
            Some(true),
            LibraryImportMode::TagInPlace,
            0,
            10,
            false,
        ));
        assert!(!is_mode_recommended(
            Some(true),
            LibraryImportMode::TagAndOrganize,
            3,
            10,
            false,
        ));
        assert!(!is_mode_recommended(
            Some(true),
            LibraryImportMode::RegisterAsIs,
            3,
            10,
            false,
        ));

        // Empty-library onboarding default (prefer_organize_default = true).
        assert!(is_mode_recommended(
            Some(true),
            LibraryImportMode::TagAndOrganize,
            3,
            10,
            true,
        ));
        assert!(!is_mode_recommended(
            Some(true),
            LibraryImportMode::TagInPlace,
            3,
            10,
            true,
        ));
        // Enrich-only libraries still recommend EnrichInPlace even when prefer_organize_default is true.
        assert!(is_mode_recommended(
            Some(true),
            LibraryImportMode::EnrichInPlace,
            0,
            10,
            true,
        ));
        assert!(!is_mode_recommended(
            Some(true),
            LibraryImportMode::TagAndOrganize,
            0,
            10,
            true,
        ));

        for prefer_organize in [false, true] {
            assert!(is_mode_recommended(
                Some(false),
                LibraryImportMode::TagAndOrganize,
                3,
                0,
                prefer_organize,
            ));
            assert!(!is_mode_recommended(
                Some(false),
                LibraryImportMode::TagInPlace,
                3,
                0,
                prefer_organize,
            ));
            assert!(!is_mode_recommended(
                Some(false),
                LibraryImportMode::RegisterAsIs,
                3,
                0,
                prefer_organize,
            ));
            assert!(!is_mode_recommended(
                Some(false),
                LibraryImportMode::EnrichInPlace,
                3,
                0,
                prefer_organize,
            ));

            for mode in [
                LibraryImportMode::TagAndOrganize,
                LibraryImportMode::TagInPlace,
                LibraryImportMode::RegisterAsIs,
                LibraryImportMode::EnrichInPlace,
            ] {
                assert!(!is_mode_recommended(None, mode, 3, 10, prefer_organize));
            }
        }
    }

    #[test]
    fn ordered_modes_hoists_organize_only_for_preferred_in_place_non_enrich() {
        let standard = [
            LibraryImportMode::TagInPlace,
            LibraryImportMode::EnrichInPlace,
            LibraryImportMode::TagAndOrganize,
            LibraryImportMode::RegisterAsIs,
        ];
        let organize_first = [
            LibraryImportMode::TagAndOrganize,
            LibraryImportMode::TagInPlace,
            LibraryImportMode::EnrichInPlace,
            LibraryImportMode::RegisterAsIs,
        ];

        assert_eq!(ordered_import_modes(Some(true), 3, 10, false), standard);
        assert_eq!(ordered_import_modes(Some(true), 3, 10, true), organize_first);
        assert_eq!(ordered_import_modes(Some(true), 0, 0, true), organize_first);
        // Enrich-only keeps standard order.
        assert_eq!(ordered_import_modes(Some(true), 0, 10, true), standard);
        // External and unknown keep standard order.
        assert_eq!(ordered_import_modes(Some(false), 3, 0, true), standard);
        assert_eq!(ordered_import_modes(None, 0, 0, true), standard);
    }

    #[test]
    fn initial_source_path_and_default_personal_mode_normalize_cleanly() {
        assert_eq!(normalize_initial_source_path(None), None);
        assert_eq!(normalize_initial_source_path(Some("")), None);
        assert_eq!(normalize_initial_source_path(Some("   \t\n ")), None);
        assert_eq!(
            normalize_initial_source_path(Some("  /music/old-collection  ")),
            Some("/music/old-collection".to_string())
        );

        assert_eq!(
            default_personal_mode(None, false),
            LibraryImportMode::TagInPlace
        );
        assert_eq!(
            default_personal_mode(None, true),
            LibraryImportMode::TagAndOrganize
        );
        assert_eq!(
            default_personal_mode(Some(LibraryImportMode::EnrichInPlace), true),
            LibraryImportMode::EnrichInPlace
        );
        assert_eq!(
            default_personal_mode(Some(LibraryImportMode::RegisterAsIs), false),
            LibraryImportMode::RegisterAsIs
        );
    }

    #[test]
    fn organize_warning_hides_for_empty_library_onboarding_with_zero_indexed_files() {
        let make_preview = |already_indexed_files: u64| LibraryScanPreview {
            source_path: "/music/user".into(),
            target_path: "/music/user".into(),
            in_place: true,
            total_units: 2,
            album_units: 2,
            singleton_units: 0,
            total_files: 12,
            already_indexed_files,
            enrich_total_units: 0,
            enrich_album_units: 0,
            enrich_singleton_units: 0,
            enrich_total_files: 0,
            sample_units: Vec::new(),
        };
        let empty_preview = make_preview(0);
        let indexed_preview = make_preview(15);

        assert!(!should_show_organize_warning(
            LibraryImportMode::TagAndOrganize,
            true,
            Some(true),
            true,
            Some(&empty_preview),
        ));
        assert!(should_show_organize_warning(
            LibraryImportMode::TagAndOrganize,
            true,
            Some(true),
            true,
            Some(&indexed_preview),
        ));
        assert!(should_show_organize_warning(
            LibraryImportMode::TagAndOrganize,
            true,
            Some(true),
            false,
            Some(&empty_preview),
        ));
        assert!(!should_show_organize_warning(
            LibraryImportMode::TagAndOrganize,
            true,
            Some(false),
            false,
            Some(&indexed_preview),
        ));
    }
}
