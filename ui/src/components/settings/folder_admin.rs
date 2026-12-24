use std::collections::{HashMap, HashSet};

use api::folder_policy::{ConflictKind, FolderConflict, FolderLabel};
use api::{
    add_folder_root, check_navidrome_admin, delete_any_folder, dismiss_legacy_folder,
    get_folder_admin, get_legacy_folders, get_legacy_migration_status,
    get_legacy_migration_statuses, get_navidrome_admin_settings, get_navidrome_library_warning,
    migrate_legacy_folder_fn, remove_folder_root, sync_navidrome_libraries,
    update_navidrome_admin_settings, LegacyFolderGroupDto, LegacyMigrationStatusDto,
    MigrateLegacyResponseDto, NavidromeAdminCheckReport, NavidromeAdminSettings,
    NavidromeAdminSettingsUpdate, NavidromeLibrarySyncReportDto, NavidromeLibraryWarningDto,
};
use dioxus::prelude::*;
use soulbeet_i18n::RichSegment;

use super::panel::{
    BadgeTone, ListRow, LoadError, Loading, Messages, Panel, SecretInput, SectionTitle,
    SettingBadge, SettingList, SettingRow, SettingsSection, COMPACT_PRIMARY_BUTTON_CLASS,
    FORM_REMOVE_BUTTON_CLASS, FORM_SECONDARY_BUTTON_CLASS, LABEL_CLASS, PRIMARY_BUTTON_CLASS,
    REMOVE_BUTTON_CLASS, SECONDARY_BUTTON_CLASS,
};
use crate::auth::{use_auth, Auth};
use crate::components::error_display::current_translator;
use crate::{friendly_error, submitted_text, use_i18n, ConfirmModal, FieldLook, TextInput};

fn folder_label(label: &FolderLabel) -> String {
    current_translator().settings_folder_admin_folder_label(&label.owner, &label.name)
}

/// What the Delete button asks before it removes another user's folder entry.
fn delete_prompt(label: &FolderLabel) -> String {
    current_translator().settings_folder_admin_delete_confirm(folder_label(label))
}

/// What the Migrate to Hardlinks button asks before deleting legacy source files.
fn migrate_remove_source_prompt(path: &str) -> String {
    current_translator().settings_folder_admin_migrate_remove_confirm(path)
}

/// A folder the admin asked to delete, waiting for confirmation.
#[derive(Clone, PartialEq)]
struct PendingDelete {
    id: String,
    label: FolderLabel,
}

/// One line describing a conflict, naming the folders and their owners.
pub fn conflict_text(conflict: &FolderConflict<FolderLabel>) -> String {
    let t = current_translator();
    let folder = folder_label(&conflict.folder);
    match &conflict.kind {
        ConflictKind::SameAsOther(other) => {
            t.settings_folder_admin_conflict_same(folder, folder_label(other))
        }
        ConflictKind::ContainsOther(other) => {
            t.settings_folder_admin_conflict_contains(folder, folder_label(other))
        }
        ConflictKind::InsideOther(other) => {
            t.settings_folder_admin_conflict_inside(folder, folder_label(other))
        }
        ConflictKind::OutsideApprovedRoots => t.settings_folder_admin_conflict_outside(folder),
        ConflictKind::Unresolvable { error } => {
            t.settings_folder_admin_conflict_unresolvable(folder, error)
        }
    }
}

/// Polls the detached legacy migration status endpoint until the job reaches a
/// terminal state, tolerating brief transient network glitches along the way.
async fn poll_legacy_migration(
    auth: Auth,
    path: String,
    mut running_paths: Signal<HashSet<String>>,
    mut legacy_error: Signal<String>,
    mut legacy_reports: Signal<HashMap<String, MigrateLegacyResponseDto>>,
    mut legacy_resource: Resource<Result<Vec<LegacyFolderGroupDto>, ServerFnError>>,
) {
    let mut consecutive_errors = 0u32;
    loop {
        crate::sleep_ms(2000).await;
        match auth.call(get_legacy_migration_status(path.clone())).await {
            Ok(LegacyMigrationStatusDto::Running { .. }) => {
                consecutive_errors = 0;
            }
            Ok(LegacyMigrationStatusDto::Completed(report)) => {
                legacy_reports.write().insert(path.clone(), report);
                legacy_resource.restart();
                running_paths.write().remove(&path);
                break;
            }
            Ok(LegacyMigrationStatusDto::Failed { error, .. }) => {
                legacy_error.set(error);
                legacy_resource.restart();
                running_paths.write().remove(&path);
                break;
            }
            Ok(LegacyMigrationStatusDto::Idle) => {
                legacy_error.set(
                    current_translator()
                        .settings_folder_admin_migration_status_lost()
                        .to_string(),
                );
                legacy_resource.restart();
                running_paths.write().remove(&path);
                break;
            }
            Err(e) => {
                let auth_or_forbidden = matches!(
                    e,
                    ServerFnError::ServerError {
                        code: 401 | 403,
                        ..
                    }
                );
                consecutive_errors += 1;
                if auth_or_forbidden || consecutive_errors >= 5 {
                    legacy_error.set(friendly_error(&e));
                    running_paths.write().remove(&path);
                    break;
                }
            }
        }
    }
}

fn folder_overlap_warning(
    t: soulbeet_i18n::Translator,
    warn: &NavidromeLibraryWarningDto,
) -> Element {
    rsx! {
        div { class: "p-4 rounded-[8px] bg-beet-gold-surface border border-beet-gold/40 text-beet-gold space-y-2 text-[13px]",
            p { class: "font-semibold", "{t.settings_folder_admin_overlap_heading()}" }
            p { class: "tabular-nums-mono text-[12px] opacity-90 break-all",
                "{t.settings_folder_admin_overlap_default_path(&warn.default_library_path)}"
            }
            if !warn.overlapping_user_paths.is_empty() {
                p { class: "tabular-nums-mono text-[12px] opacity-90 break-all",
                    "{t.settings_folder_admin_overlap_user_paths(warn.overlapping_user_paths.join(\", \"))}"
                }
            }
            p { class: "text-[13px] leading-[1.5] pt-1",
                for seg in t.settings_folder_admin_overlap_fix_hint(warn.default_library_path.trim_end_matches('/')) {
                    match seg {
                        RichSegment::Text(text) | RichSegment::Link(text) => rsx! { "{text}" },
                        RichSegment::Strong(text) => rsx! { strong { "{text}" } },
                        RichSegment::Code(text) => rsx! {
                            code { class: "px-1 py-0.5 rounded-[6px] bg-beet-surface-low text-beet-text-primary tabular-nums-mono [overflow-wrap:anywhere]",
                                "{text}"
                            }
                        },
                    }
                }
            }
        }
    }
}

/// Admin-only panel for approved folder roots, user libraries, folder conflicts,
/// Navidrome library isolation sync, and legacy folder migration.
#[component]
pub fn FolderAdminPanel() -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut view = use_resource(move || async move { auth.call(get_folder_admin()).await });
    let mut warning_resource =
        use_resource(move || async move { auth.call(get_navidrome_library_warning()).await });
    let mut legacy_resource =
        use_resource(move || async move { auth.call(get_legacy_folders()).await });

    let mut new_root = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut pending_delete = use_signal(|| None::<PendingDelete>);

    // Navidrome library isolation sync state
    let mut syncing_libraries = use_signal(|| false);
    let mut sync_error = use_signal(String::new);
    let mut sync_report = use_signal(|| None::<NavidromeLibrarySyncReportDto>);

    // Legacy folder migration state
    let mut remove_source_flags = use_signal(HashMap::<String, bool>::new);
    let mut busy_path = use_signal(|| None::<String>);
    let mut running_paths = use_signal(HashSet::<String>::new);
    let mut legacy_error = use_signal(String::new);
    let mut legacy_reports = use_signal(HashMap::<String, MigrateLegacyResponseDto>::new);
    let mut pending_migrate_delete = use_signal(|| None::<String>);

    // Re-attach to any detached legacy migrations already running on the server and
    // restore recently completed reports when opening or reloading this panel.
    use_future(move || async move {
        if let Ok(statuses) = auth.call(get_legacy_migration_statuses()).await {
            let mut to_poll = Vec::new();
            for status in statuses {
                match status {
                    LegacyMigrationStatusDto::Running { legacy_path, .. } => {
                        if running_paths.write().insert(legacy_path.clone()) {
                            to_poll.push(legacy_path);
                        }
                    }
                    LegacyMigrationStatusDto::Completed(report) => {
                        legacy_reports
                            .write()
                            .entry(report.legacy_path.clone())
                            .or_insert(report);
                    }
                    LegacyMigrationStatusDto::Failed { legacy_path, error } => {
                        if legacy_error.peek().is_empty() {
                            legacy_error.set(format!("{legacy_path}: {error}"));
                        }
                    }
                    LegacyMigrationStatusDto::Idle => {}
                }
            }
            for path in to_poll {
                spawn(async move {
                    poll_legacy_migration(
                        auth,
                        path,
                        running_paths,
                        legacy_error,
                        legacy_reports,
                        legacy_resource,
                    )
                    .await;
                });
            }
        }
    });

    let run_migration = move |p: String, rm: bool| {
        if busy_path.peek().is_some() || running_paths.peek().contains(&p) {
            return;
        }
        let mut busy_path = busy_path;
        let mut running_paths = running_paths;
        let mut legacy_error = legacy_error;
        let mut legacy_reports = legacy_reports;
        let mut legacy_resource = legacy_resource;
        // Set busy state synchronously before spawning so rapid double clicks
        // cannot dispatch duplicate start requests before the task is polled.
        busy_path.set(Some(p.clone()));
        legacy_error.set(String::new());
        spawn(async move {
            match auth
                .call(migrate_legacy_folder_fn(p.clone(), rm, false))
                .await
            {
                Ok(LegacyMigrationStatusDto::Running { .. }) => {
                    busy_path.set(None);
                    if running_paths.write().insert(p.clone()) {
                        poll_legacy_migration(
                            auth,
                            p,
                            running_paths,
                            legacy_error,
                            legacy_reports,
                            legacy_resource,
                        )
                        .await;
                    }
                }
                Ok(LegacyMigrationStatusDto::Completed(resp)) => {
                    legacy_reports.write().insert(p, resp);
                    legacy_resource.restart();
                    busy_path.set(None);
                }
                Ok(LegacyMigrationStatusDto::Failed { error, .. }) => {
                    legacy_error.set(error);
                    legacy_resource.restart();
                    busy_path.set(None);
                }
                Ok(LegacyMigrationStatusDto::Idle) => {
                    busy_path.set(None);
                }
                Err(e) => {
                    legacy_error.set(friendly_error(&e));
                    busy_path.set(None);
                }
            }
        });
    };

    // Every change reloads the view, so the lists and conflicts stay current.
    let mut finish = move |result: Result<(), ServerFnError>| {
        match result {
            Ok(()) => error.set(String::new()),
            Err(e) => error.set(friendly_error(&e)),
        }
        view.restart();
    };

    let active_warning: Option<NavidromeLibraryWarningDto> = sync_report
        .read()
        .as_ref()
        .and_then(|r| r.warning.clone())
        .or_else(|| {
            warning_resource
                .read()
                .as_ref()
                .and_then(|res| res.as_ref().ok())
                .and_then(|opt| opt.clone())
        });

    let legacy_groups = legacy_resource
        .read()
        .as_ref()
        .and_then(|res| res.as_ref().ok())
        .cloned()
        .unwrap_or_default();

    rsx! {
        Panel { title: t.settings_folder_admin_title(),
            Messages { error: error() }
            match &*view.read() {
                None => rsx! { Loading {} },
                Some(Err(e)) => rsx! {
                    LoadError { message: friendly_error(e), on_retry: move |_| view.restart() }
                },
                Some(Ok(data)) => rsx! {
                    SectionTitle { title: t.settings_folder_admin_roots_title() }
                    p { class: "text-[13px] text-beet-text-secondary mb-3 leading-[1.4]",
                        "{t.settings_folder_admin_roots_desc()}"
                    }
                    if data.roots.is_empty() {
                        p { class: "text-[13px] text-beet-text-tertiary mb-4", "{t.settings_folder_admin_roots_empty()}" }
                    } else {
                        ul { class: "space-y-2 mb-4",
                            for root in data.roots.clone() {
                                ListRow {
                                    div { class: "flex justify-between items-center gap-3",
                                        span { class: "min-w-0 text-beet-text-primary text-[12px] tabular-nums-mono break-all", "{root}" }
                                        button {
                                            r#type: "button",
                                            class: "{REMOVE_BUTTON_CLASS} shrink-0",
                                            onclick: move |_| {
                                                let root = root.clone();
                                                async move { finish(auth.call(remove_folder_root(root)).await) }
                                            },
                                            "{t.settings_common_remove()}"
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "flex flex-col sm:flex-row sm:items-center gap-2 mb-6",
                        div { class: "min-w-0 flex-1",
                            TextInput {
                                id: "approved-folder-root",
                                aria_label: t.settings_folder_admin_root_path_aria(),
                                look: FieldLook::Form,
                                value: new_root(),
                                oninput: move |v| new_root.set(v),
                                placeholder: "/music",
                                no_autocorrect: true,
                                class: "min-h-[44px] bg-beet-sunken text-[13px] tabular-nums-mono focus:bg-beet-surface",
                            }
                        }
                        button {
                            r#type: "button",
                            class: PRIMARY_BUTTON_CLASS,
                            onclick: move |_| async move {
                                let raw_root = new_root();
                                let trimmed = raw_root.trim().to_string();
                                if trimmed.is_empty() {
                                    error.set(t.settings_folder_admin_path_empty_error().to_string());
                                    return;
                                }
                                let result = auth.call(add_folder_root(trimmed)).await;
                                if result.is_ok() && *new_root.peek() == raw_root {
                                    new_root.set(String::new());
                                }
                                finish(result);
                            },
                            "{t.settings_folder_admin_add_root_btn()}"
                        }
                    }

                    SectionTitle { title: t.settings_folder_admin_user_folders_title() }
                    if data.folders.is_empty() {
                        p { class: "text-[13px] text-beet-text-tertiary mb-6", "{t.settings_folder_admin_user_folders_empty()}" }
                    } else {
                        ul { class: "space-y-2 mb-6",
                            for entry in data.folders.clone() {
                                ListRow {
                                    div { class: "flex justify-between items-center gap-3",
                                        div { class: "min-w-0",
                                            span { class: "font-medium text-beet-text-primary block font-display text-[15px]", "{entry.folder.name}" }
                                            span { class: "text-beet-text-tertiary text-[12px] tabular-nums-mono block break-all", "{entry.folder.path}" }
                                            span { class: "text-beet-text-secondary text-[13px]", "{t.settings_folder_admin_owner_label(&entry.owner)}" }
                                        }
                                        div { class: "flex items-center gap-3 shrink-0",
                                            button {
                                                r#type: "button",
                                                class: REMOVE_BUTTON_CLASS,
                                                onclick: {
                                                    let pending = PendingDelete {
                                                        id: entry.folder.id.clone(),
                                                        label: FolderLabel {
                                                            owner: entry.owner.clone(),
                                                            name: entry.folder.name.clone(),
                                                        },
                                                    };
                                                    move |_| pending_delete.set(Some(pending.clone()))
                                                },
                                                "{t.settings_common_delete()}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    SectionTitle { title: t.settings_folder_admin_conflicts_title() }
                    if data.conflicts.is_empty() {
                        p { class: "text-[13px] text-beet-text-secondary mb-6", "{t.settings_folder_admin_conflicts_empty()}" }
                    } else {
                        ul { class: "list-disc pl-4 space-y-2 text-[13px] text-beet-gold mb-3",
                            for conflict in data.conflicts.iter() {
                                li { "{conflict_text(conflict)}" }
                            }
                        }
                        p { class: "text-[13px] text-beet-text-tertiary leading-[1.4] mb-6",
                            "{t.settings_folder_admin_conflicts_hint()}"
                        }
                    }

                    // Navidrome Library Isolation
                    SectionTitle { title: t.settings_folder_admin_isolation_title() }
                    div { class: "space-y-3 mb-6",
                        p { class: "text-[13px] text-beet-text-secondary leading-[1.4]",
                            "{t.settings_folder_admin_isolation_desc()}"
                        }

                        if let Some(warn) = active_warning {
                            {folder_overlap_warning(t, &warn)}
                        }

                        if !sync_error().is_empty() {
                            div { class: "px-4 py-3 bg-beet-crimson-surface border border-beet-crimson-solid/40 rounded-[8px] text-beet-crimson-text text-[13px] leading-[1.4]",
                                "{sync_error}"
                            }
                        }

                        div { class: "flex flex-wrap items-center gap-2",
                            button {
                                r#type: "button",
                                disabled: syncing_libraries(),
                                class: PRIMARY_BUTTON_CLASS,
                                onclick: move |_| async move {
                                    syncing_libraries.set(true);
                                    sync_error.set(String::new());
                                    match auth.call(sync_navidrome_libraries()).await {
                                        Ok(report) => {
                                            sync_report.set(Some(report));
                                            warning_resource.restart();
                                        }
                                        Err(e) => sync_error.set(friendly_error(&e)),
                                    }
                                    syncing_libraries.set(false);
                                },
                                if syncing_libraries() {
                                    "{t.settings_folder_admin_syncing_libraries()}"
                                } else {
                                    "{t.settings_folder_admin_sync_libraries_btn()}"
                                }
                            }
                        }

                        if let Some(report) = sync_report.read().clone() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle overflow-hidden",
                                if !report.has_admin {
                                    p { class: "p-4 text-[13px] text-beet-gold",
                                        "{t.settings_folder_admin_no_admin_creds()}"
                                    }
                                } else if report.entries.is_empty() {
                                    p { class: "p-4 text-[13px] text-beet-text-tertiary",
                                        "{t.settings_folder_admin_no_folders_to_sync()}"
                                    }
                                } else {
                                    div { class: "overflow-x-auto",
                                        table { class: "w-full text-left text-[13px]",
                                            thead { class: "bg-beet-surface-low border-b border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold",
                                                tr {
                                                    th { class: "px-3 py-2 font-semibold", "{t.settings_folder_admin_col_user()}" }
                                                    th { class: "px-3 py-2 font-semibold", "{t.settings_folder_admin_col_folder_path()}" }
                                                    th { class: "px-3 py-2 font-semibold", "{t.settings_folder_admin_col_library_id()}" }
                                                    th { class: "px-3 py-2 font-semibold", "{t.settings_folder_admin_col_status()}" }
                                                }
                                            }
                                            tbody { class: "divide-y divide-beet-border-subtle",
                                                for entry in report.entries.iter() {
                                                    tr { key: "sync-{entry.user_id}",
                                                        td { class: "px-3 py-2 font-medium text-beet-text-primary whitespace-nowrap",
                                                            "{entry.username}"
                                                        }
                                                        td { class: "px-3 py-2 text-[12px] tabular-nums-mono text-beet-text-secondary break-all",
                                                            "{entry.folder_path}"
                                                        }
                                                        td { class: "px-3 py-2 text-[12px] tabular-nums-mono text-beet-text-tertiary whitespace-nowrap",
                                                            match entry.navidrome_library_id {
                                                                Some(id) => format!("#{id}"),
                                                                None => t.settings_common_none().to_string(),
                                                            }
                                                        }
                                                        td { class: "px-3 py-2 text-beet-text-secondary",
                                                            "{entry.status}"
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

                    // Legacy Folder Migration (shown when unmigrated legacy folders exist)
                    if !legacy_groups.is_empty() || !legacy_reports.read().is_empty() {
                        SectionTitle { title: t.settings_folder_admin_legacy_title() }
                        div { class: "space-y-3",
                            p { class: "text-[13px] text-beet-text-secondary leading-[1.4]",
                                "{t.settings_folder_admin_legacy_desc()}"
                            }
                            p { class: "text-[11px] text-beet-text-tertiary leading-relaxed",
                                "{t.settings_folder_admin_legacy_caveat()}"
                            }
                            if !legacy_error().is_empty() {
                                div { class: "px-4 py-3 bg-beet-crimson-surface border border-beet-crimson-solid/40 rounded-[8px] text-beet-crimson-text text-[13px] leading-[1.4]",
                                    "{legacy_error}"
                                }
                            }

                            for group in legacy_groups.iter() {
                                {
                                    let group_path = group.path.clone();
                                    let path_for_check = group.path.clone();
                                    let path_for_preview = group.path.clone();
                                    let path_for_migrate = group.path.clone();
                                    let dismiss_ids: Vec<String> = group
                                        .recipients
                                        .iter()
                                        .map(|r| r.legacy_id.clone())
                                        .collect();
                                    let remove_source = remove_source_flags
                                        .read()
                                        .get(&group_path)
                                        .copied()
                                        .unwrap_or(false);
                                    let is_running = running_paths.read().contains(&group_path);
                                    let is_busy = busy_path().as_deref() == Some(group_path.as_str())
                                        || is_running;
                                    let any_busy = busy_path().is_some()
                                        || !running_paths.read().is_empty();
                                    let report_opt = legacy_reports.read().get(&group_path).cloned();
                                    let (badge_tone, badge_text) = if group.was_shared {
                                        (BadgeTone::Accent, t.settings_folder_admin_badge_shared())
                                    } else {
                                        (BadgeTone::Muted, t.settings_folder_admin_badge_extra())
                                    };

                                    rsx! {
                                        div {
                                            key: "legacy-{group.path}",
                                            class: "py-4 border-t border-beet-border-subtle first:border-t-0 space-y-3",
                                            div { class: "flex flex-wrap items-start justify-between gap-2",
                                                div { class: "min-w-0 space-y-1",
                                                    div { class: "flex flex-wrap items-center gap-2",
                                                        SettingBadge { label: badge_text, tone: badge_tone, mono: true }
                                                        span { class: "text-[12px] font-semibold text-beet-text-primary tabular-nums-mono break-all",
                                                            "{group.path}"
                                                        }
                                                    }
                                                    if !group.recipients.is_empty() {
                                                        div { class: "text-[13px] text-beet-text-secondary space-y-1 pt-1",
                                                            for recip in group.recipients.iter() {
                                                                p { key: "recip-{recip.legacy_id}",
                                                                    span { class: "font-medium text-beet-text-primary", "{recip.username}" }
                                                                    span { class: "text-beet-text-tertiary", " -> " }
                                                                    span { class: "tabular-nums-mono text-[12px] break-all", "{recip.target_path}" }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }

                                            label { class: "flex items-center gap-2 min-h-[36px] py-1 text-[13px] text-beet-text-secondary cursor-pointer select-none",
                                                input {
                                                    r#type: "checkbox",
                                                    class: "w-4 h-4 shrink-0 accent-beet-leaf-solid cursor-pointer",
                                                    checked: remove_source,
                                                    disabled: any_busy,
                                                    onchange: move |e: Event<FormData>| {
                                                        remove_source_flags
                                                            .write()
                                                            .insert(path_for_check.clone(), e.checked());
                                                    },
                                                }
                                                "{t.settings_folder_admin_remove_source_label()}"
                                            }

                                            div { class: "flex flex-wrap items-center gap-2",
                                                button {
                                                    r#type: "button",
                                                    disabled: any_busy,
                                                    class: SECONDARY_BUTTON_CLASS,
                                                    onclick: move |_| {
                                                        let p = path_for_preview.clone();
                                                        let rm = remove_source_flags.peek().get(&p).copied().unwrap_or(false);
                                                        async move {
                                                            busy_path.set(Some(p.clone()));
                                                            legacy_error.set(String::new());
                                                            match auth.call(migrate_legacy_folder_fn(p.clone(), rm, true)).await {
                                                                Ok(LegacyMigrationStatusDto::Completed(resp)) => {
                                                                    legacy_reports.write().insert(p, resp);
                                                                }
                                                                Ok(LegacyMigrationStatusDto::Failed { error, .. }) => {
                                                                    legacy_error.set(error);
                                                                }
                                                                Ok(
                                                                    LegacyMigrationStatusDto::Running { .. }
                                                                    | LegacyMigrationStatusDto::Idle,
                                                                ) => {}
                                                                Err(e) => legacy_error.set(friendly_error(&e)),
                                                            }
                                                            busy_path.set(None);
                                                        }
                                                    },
                                                    if is_busy { "{t.settings_folder_admin_working()}" } else { "{t.settings_folder_admin_preview_migration_btn()}" }
                                                }
                                                button {
                                                    r#type: "button",
                                                    disabled: any_busy,
                                                    class: COMPACT_PRIMARY_BUTTON_CLASS,
                                                    onclick: move |_| {
                                                        let p = path_for_migrate.clone();
                                                        let rm = remove_source_flags.peek().get(&p).copied().unwrap_or(false);
                                                        if rm {
                                                            pending_migrate_delete.set(Some(p));
                                                        } else {
                                                            run_migration(p, false);
                                                        }
                                                    },
                                                    if is_busy { "{t.settings_folder_admin_migrating()}" } else { "{t.settings_folder_admin_migrate_hardlinks_btn()}" }
                                                }
                                                button {
                                                    r#type: "button",
                                                    disabled: any_busy,
                                                    class: REMOVE_BUTTON_CLASS,
                                                    onclick: move |_| {
                                                        let ids = dismiss_ids.clone();
                                                        let p = group_path.clone();
                                                        async move {
                                                            busy_path.set(Some(p.clone()));
                                                            legacy_error.set(String::new());
                                                            let mut dismissed_ok = true;
                                                            for id in ids {
                                                                if let Err(e) = auth.call(dismiss_legacy_folder(id)).await {
                                                                    legacy_error.set(friendly_error(&e));
                                                                    dismissed_ok = false;
                                                                    break;
                                                                }
                                                            }
                                                            if dismissed_ok {
                                                                legacy_reports.write().remove(&p);
                                                                remove_source_flags.write().remove(&p);
                                                            }
                                                            legacy_resource.restart();
                                                            busy_path.set(None);
                                                        }
                                                    },
                                                    "{t.settings_common_dismiss()}"
                                                }
                                            }

                                            if is_running {
                                                p { class: "text-[13px] text-beet-accent-text",
                                                    "{t.settings_folder_admin_migration_background()}"
                                                }
                                            }

                                            if let Some(report) = report_opt {
                                                LegacyMigrationReportCard { report }
                                            }
                                        }
                                    }
                                }
                            }

                            // Show reports for paths that were just migrated and removed from the pending list
                            for (path, report) in legacy_reports.read().iter() {
                                if !legacy_groups.iter().any(|g| g.path == *path) {
                                    div {
                                        key: "legacy-done-{path}",
                                        class: "p-4 rounded-[12px] bg-beet-surface border border-beet-leaf-solid/30 space-y-2",
                                        p { class: "text-[12px] font-semibold text-beet-leaf-text tabular-nums-mono break-all",
                                            "{t.settings_folder_admin_migrated_path(path)}"
                                        }
                                        LegacyMigrationReportCard { report: report.clone() }
                                    }
                                }
                            }
                        }
                    }
                },
            }
        }
        if let Some(pending) = pending_delete() {
            ConfirmModal {
                message: delete_prompt(&pending.label),
                confirm_label: t.settings_common_delete(),
                danger: true,
                on_confirm: move |_| {
                    let id = pending.id.clone();
                    pending_delete.set(None);
                    spawn(async move { finish(auth.call(delete_any_folder(id)).await) });
                },
                on_cancel: move |_| pending_delete.set(None),
            }
        }
        if let Some(path) = pending_migrate_delete() {
            ConfirmModal {
                message: migrate_remove_source_prompt(&path),
                confirm_label: t.settings_folder_admin_migrate_remove_btn(),
                danger: true,
                on_confirm: move |_| {
                    let p = path.clone();
                    pending_migrate_delete.set(None);
                    run_migration(p, true);
                },
                on_cancel: move |_| pending_migrate_delete.set(None),
            }
        }
    }
}

#[component]
fn LegacyMigrationReportCard(report: MigrateLegacyResponseDto) -> Element {
    let t = use_i18n();
    let heading = if report.dry_run {
        t.settings_folder_admin_report_preview()
    } else {
        t.settings_folder_admin_report_complete()
    };
    let border_cls = if report.failed_count > 0 {
        "border-beet-gold/35 bg-beet-gold-surface/50"
    } else if report.dry_run {
        "border-beet-accent-solid/35 bg-beet-accent-surface/40"
    } else {
        "border-beet-leaf-solid/30 bg-beet-leaf-surface/40"
    };

    rsx! {
        div { class: "p-3 rounded-[8px] border text-[13px] space-y-2 {border_cls}",
            p { class: "font-semibold text-beet-text-primary", "{heading}" }
            div { class: "flex flex-wrap gap-x-3 gap-y-1 tabular-nums-mono text-[12px] text-beet-text-secondary",
                span { "{t.settings_folder_admin_stat_audio_files(report.total_audio_files as u64)}" }
                span { "{t.settings_folder_admin_stat_linked(report.linked_count)}" }
                span { "{t.settings_folder_admin_stat_already_present(report.already_present_count)}" }
                if report.failed_count > 0 {
                    span { class: "text-beet-crimson-text font-semibold", "{t.settings_folder_admin_stat_failed(report.failed_count)}" }
                }
                if report.hardlink_count > 0 {
                    span { "{t.settings_folder_admin_stat_hardlink(report.hardlink_count)}" }
                }
                if report.reflink_count > 0 {
                    span { "{t.settings_folder_admin_stat_reflink(report.reflink_count)}" }
                }
                if report.copy_count > 0 {
                    span { "{t.settings_folder_admin_stat_copy(report.copy_count)}" }
                }
                if report.annotations_restored > 0 {
                    span { "{t.settings_folder_admin_stat_annotations(report.annotations_restored)}" }
                }
                if report.removed_source_count > 0 {
                    span { "{t.settings_folder_admin_stat_removed_sources(report.removed_source_count)}" }
                }
            }
            if !report.warnings.is_empty() {
                ul { class: "list-disc pl-4 space-y-1 text-[12px] text-beet-gold",
                    for w in report.warnings.iter() {
                        li { "{w}" }
                    }
                }
            }
        }
    }
}

const NAVIDROME_ADMIN_USER_FIELD: &str = "navidrome_admin_username";
const NAVIDROME_ADMIN_PASS_FIELD: &str = "navidrome_admin_password";

/// Standalone admin section for the dedicated Navidrome Admin Service Account,
/// mounted under Settings > Connections.
#[component]
pub fn NavidromeAdminServicePanel() -> Element {
    rsx! {
        NavidromeAdminServiceSection { on_saved: move |_| {} }
    }
}

/// Admin-only configuration for the dedicated Navidrome Admin Service Account.
/// Lets household listeners stay non-admins in Navidrome while Soulbeet still runs
/// library scans, per-user library sync, and multi-user deletion checks.
#[component]
fn NavidromeAdminServiceSection(on_saved: EventHandler<()>) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut stored =
        use_resource(move || async move { auth.call(get_navidrome_admin_settings()).await });

    let mut error = use_signal(String::new);
    let mut success = use_signal(String::new);
    let mut saving = use_signal(|| false);
    let mut checking = use_signal(|| false);
    let mut check_report = use_signal(|| None::<NavidromeAdminCheckReport>);
    // Incremented on save/clear so the form remounts with an empty password field.
    let mut saves = use_signal(|| 0u32);

    let settings = match &*stored.read() {
        None => {
            return rsx! {
                SettingsSection { title: t.settings_nd_admin_title(),
                    SettingList { SettingRow { Loading {} } }
                }
            };
        }
        Some(Err(e)) => {
            return rsx! {
                SettingsSection { title: t.settings_nd_admin_title(),
                    SettingList {
                        SettingRow { stack: true,
                            LoadError { message: friendly_error(e), on_retry: move |_| stored.restart() }
                        }
                    }
                }
            };
        }
        Some(Ok(settings)) => settings.clone(),
    };

    let configured = !settings.username.is_empty() && settings.has_password;

    let submit = move |e: Event<FormData>| {
        e.prevent_default();
        if *saving.peek() {
            return;
        }
        let username = submitted_text(&e, NAVIDROME_ADMIN_USER_FIELD)
            .trim()
            .to_string();
        let password = submitted_text(&e, NAVIDROME_ADMIN_PASS_FIELD);
        let update = NavidromeAdminSettingsUpdate {
            username,
            password: (!password.is_empty()).then_some(password),
        };
        error.set(String::new());
        success.set(String::new());
        check_report.set(None);
        saving.set(true);
        spawn(async move {
            match auth.call(update_navidrome_admin_settings(update)).await {
                Ok(NavidromeAdminSettings {
                    username,
                    has_password,
                }) => {
                    stored.restart();
                    saves += 1;
                    if username.is_empty() {
                        success.set(t.settings_nd_admin_cleared().to_string());
                    } else if has_password {
                        success.set(t.settings_nd_admin_saved_and_synced(&username));
                    } else {
                        success.set(t.settings_nd_admin_saved_needs_password(&username));
                    }
                    on_saved.call(());
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            saving.set(false);
        });
    };

    let clear_account = move |_| {
        if *saving.peek() {
            return;
        }
        error.set(String::new());
        success.set(String::new());
        check_report.set(None);
        saving.set(true);
        spawn(async move {
            let update = NavidromeAdminSettingsUpdate {
                username: String::new(),
                password: None,
            };
            match auth.call(update_navidrome_admin_settings(update)).await {
                Ok(_) => {
                    stored.restart();
                    saves += 1;
                    success.set(t.settings_nd_admin_cleared().to_string());
                    on_saved.call(());
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            saving.set(false);
        });
    };

    let run_check = move |_| {
        if *checking.peek() {
            return;
        }
        error.set(String::new());
        success.set(String::new());
        checking.set(true);
        spawn(async move {
            match auth.call(check_navidrome_admin()).await {
                Ok(report) => check_report.set(Some(report)),
                Err(e) => {
                    check_report.set(None);
                    error.set(friendly_error(&e));
                }
            }
            checking.set(false);
        });
    };

    rsx! {
        SettingsSection {
            title: t.settings_nd_admin_title(),
            header_right: configured.then(|| rsx! {
                SettingBadge { label: t.settings_status_configured(), tone: BadgeTone::Leaf, dot: true }
            }),
            Messages { error: error(), success: success() }
            SettingList {
                SettingRow { stack: true,
                    p { class: "text-[12.5px] text-beet-text-secondary leading-[1.45]",
                        "{t.settings_nd_admin_desc()}"
                    }

                    for count in [saves()] {
                        form { key: "nd-admin-{count}", method: "post", class: "space-y-4", onsubmit: submit,
                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3.5",
                                div {
                                    label { r#for: "navidrome-admin-username", class: LABEL_CLASS, "{t.settings_nd_admin_username_label()}" }
                                    TextInput {
                                        id: "navidrome-admin-username",
                                        name: NAVIDROME_ADMIN_USER_FIELD,
                                        value: settings.username.clone(),
                                        placeholder: "navidrome-admin",
                                        aria_label: t.settings_nd_admin_username_label(),
                                        no_autocorrect: true,
                                        class: "min-h-[44px] bg-beet-sunken text-[13px] focus:bg-beet-surface",
                                    }
                                }
                                div {
                                    label { r#for: "navidrome-admin-password", class: LABEL_CLASS, "{t.settings_nd_admin_password_label()}" }
                                    SecretInput {
                                        id: "navidrome-admin-password",
                                        name: NAVIDROME_ADMIN_PASS_FIELD,
                                        aria_describedby: settings.has_password.then(|| "navidrome-password-hint".to_string()),
                                        aria_label: t.settings_nd_admin_password_label(),
                                        autocomplete: "new-password",
                                    }
                                    if settings.has_password {
                                        p { id: "navidrome-password-hint", class: "mt-1.5 text-[12.5px] leading-[1.45] text-beet-text-secondary",
                                            "{t.settings_nd_admin_password_stored()}"
                                        }
                                    }
                                }
                            }
                            div { class: "flex flex-wrap items-center gap-2.5",
                                button {
                                    r#type: "submit",
                                    disabled: saving(),
                                    class: PRIMARY_BUTTON_CLASS,
                                    if saving() { "{t.settings_common_saving()}" } else { "{t.settings_nd_admin_save_btn()}" }
                                }
                                button {
                                    r#type: "button",
                                    disabled: checking() || !configured,
                                    class: FORM_SECONDARY_BUTTON_CLASS,
                                    onclick: run_check,
                                    if checking() { "{t.settings_nd_admin_testing()}" } else { "{t.settings_nd_admin_test_btn()}" }
                                }
                                if configured || !settings.username.is_empty() {
                                    button {
                                        r#type: "button",
                                        disabled: saving(),
                                        class: FORM_REMOVE_BUTTON_CLASS,
                                        onclick: clear_account,
                                        "{t.settings_common_clear()}"
                                    }
                                }
                            }
                        }
                    }

                    if let Some(report) = check_report() {
                        if report.ok {
                            div { class: "px-3.5 py-2.5 rounded-[8px] bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[12.5px]",
                                "{report.message}"
                            }
                        } else {
                            div { class: "px-3.5 py-2.5 rounded-[8px] bg-beet-gold-surface border border-beet-gold/30 text-beet-gold text-[12.5px]",
                                "{report.message}"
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
    fn overlap_warning_shows_one_fix_under_the_actual_library_path() {
        let mut dom = VirtualDom::new(|| {
            folder_overlap_warning(
                use_i18n(),
                &NavidromeLibraryWarningDto {
                    default_library_path: "/media/music/".into(),
                    overlapping_user_paths: vec!["/media/music/ann".into()],
                    message: "Duplicate instruction ND_MUSICFOLDER".into(),
                },
            )
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert_eq!(html.matches("ND_MUSICFOLDER").count(), 1);
        assert!(html.contains("ND_MUSICFOLDER=/media/music/_default"));
        assert!(html.contains("/media/music/ann"));
        assert!(html.contains("Sync Navidrome Libraries"));
    }

    fn label(owner: &str, name: &str) -> FolderLabel {
        FolderLabel {
            owner: owner.into(),
            name: name.into(),
        }
    }

    fn conflict(kind: ConflictKind<FolderLabel>) -> FolderConflict<FolderLabel> {
        FolderConflict {
            folder: label("bob", "Bob"),
            kind,
        }
    }

    #[test]
    fn conflict_text_names_both_folders() {
        let c = conflict(ConflictKind::InsideOther(label("alice", "Main")));
        assert_eq!(
            conflict_text(&c),
            "bob's folder Bob is inside alice's folder Main"
        );
    }

    #[test]
    fn deleting_a_folder_asks_first_and_says_the_files_stay() {
        assert_eq!(
            delete_prompt(&label("bob", "Bob")),
            "Delete bob's folder Bob? This removes only the folder entry, not its files."
        );
    }

    #[test]
    fn migrating_with_source_removal_asks_first_and_names_the_path() {
        assert_eq!(
            migrate_remove_source_prompt("/music/shared"),
            "Migrate /music/shared and remove the original legacy source files after verifying copies? This deletes the source files once hardlinks or copies are verified."
        );
    }

    #[test]
    fn conflict_text_for_a_rootless_folder() {
        let c = conflict(ConflictKind::OutsideApprovedRoots);
        assert_eq!(
            conflict_text(&c),
            "bob's folder Bob is not inside an approved root"
        );
    }

    #[test]
    fn conflict_text_for_each_other_kind() {
        let same = conflict(ConflictKind::SameAsOther(label("alice", "Main")));
        assert_eq!(
            conflict_text(&same),
            "bob's folder Bob has the same path as alice's folder Main"
        );
        let contains = conflict(ConflictKind::ContainsOther(label("alice", "Main")));
        assert_eq!(
            conflict_text(&contains),
            "bob's folder Bob contains alice's folder Main"
        );
        let bad = conflict(ConflictKind::Unresolvable {
            error: "no such directory".into(),
        });
        assert_eq!(
            conflict_text(&bad),
            "bob's folder Bob cannot be resolved: no such directory"
        );
    }
}
