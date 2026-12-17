//! Multi-Listener Household Delete Protection batch preview & confirm modal for Duplicate Cleanup.

use dioxus::prelude::*;
use shared::client::ListenerProtectionKind;
use shared::library_care::{BatchDeleteConfirmation, BatchDeletePreview};
use soulbeet_i18n::format::format_bytes;
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    classify_guard_mode, GuardModalMode, IconLoader, IconShieldAlert, IconShieldCheck, IconTrash2,
    Modal,
};

fn localized_protection_kind(t: Translator, kind: ListenerProtectionKind) -> &'static str {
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

/// Displays the live Multi-Listener Delete Guard preview across selected duplicate copies
/// before any file is removed. Protected and blocked tracks are always left untouched.
#[component]
pub fn BatchDeleteGuardModal(
    preview: BatchDeletePreview,
    #[props(default)] busy: bool,
    #[props(default)] error: Option<String>,
    on_confirm: EventHandler<BatchDeleteConfirmation>,
    on_cancel: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    // Send only the exact rows marked "Will remove" in this rendered review.
    let confirmation = preview.confirmation.as_ref().filter(|confirmation| {
        confirmation.song_ids.len() == preview.deletable_count
            && preview
                .entries
                .iter()
                .filter(|entry| classify_guard_mode(&entry.guard) == GuardModalMode::PermanentDelete)
                .map(|entry| &entry.song_id)
                .eq(&confirmation.song_ids)
    }).cloned();
    let can_confirm = preview.deletable_count > 0 && confirmation.is_some() && error.is_none();

    rsx! {
        Modal {
            on_close: move |_| {
                if !busy {
                    on_cancel.call(());
                }
            },
            max_width_class: Some("max-w-xl".to_string()),
            header: rsx! {
                div { class: "flex items-center gap-3",
                    div {
                        class: if preview.deletable_count > 0 {
                            "w-9 h-9 rounded-[8px] bg-beet-crimson-surface text-beet-crimson-text flex items-center justify-center shrink-0"
                        } else {
                            "w-9 h-9 rounded-[8px] bg-beet-gold-surface text-beet-gold flex items-center justify-center shrink-0"
                        },
                        if preview.deletable_count > 0 {
                            IconTrash2 { size: 18 }
                        } else {
                            IconShieldAlert { size: 18 }
                        }
                    }
                    div { class: "min-w-0",
                        h2 { class: "text-[17px] font-semibold text-beet-text-primary leading-tight",
                            "{t.care_batch_title()}"
                        }
                        p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                            if preview.deletable_count > 0 {
                                "{t.care_batch_sub_removable()}"
                            } else {
                                "{t.care_batch_sub_none()}"
                            }
                        }
                    }
                }
            },
            footer: rsx! {
                div { class: "flex flex-wrap items-center justify-between gap-3 w-full",
                    p { class: "tabular-nums-mono text-[12px] text-beet-text-secondary",
                        if can_confirm {
                            "{t.care_batch_reclaims(format_bytes(t.0, preview.reclaimable_bytes))}"
                        } else if preview.deletable_count > 0 {
                            "{t.care_batch_review_again()}"
                        } else {
                            "{t.care_batch_none_removable()}"
                        }
                    }
                    div { class: "flex items-center gap-2 ml-auto",
                        button {
                            r#type: "button",
                            disabled: busy,
                            class: "min-h-[44px] sm:min-h-0 sm:h-9 px-4 rounded-[8px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-50 transition-colors cursor-pointer",
                            onclick: move |_| on_cancel.call(()),
                            if can_confirm { "{t.modal_cancel()}" } else { "{t.care_batch_back_copies()}" }
                        }
                        if can_confirm {
                            button {
                                r#type: "button",
                                disabled: busy,
                                class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-9 px-4 rounded-[8px] bg-beet-crimson-solid text-beet-text-primary hover:brightness-110 disabled:opacity-50 text-[13px] font-semibold transition-[filter] cursor-pointer",
                                onclick: move |_| {
                                    if let Some(review) = &confirmation {
                                        on_confirm.call(review.clone());
                                    }
                                },
                                if busy {
                                    IconLoader { size: 14 }
                                    span { "{t.modal_removing()}" }
                                } else {
                                    IconTrash2 { size: 14 }
                                    span {
                                        "{t.care_batch_remove_n(preview.deletable_count as u64)}"
                                    }
                                }
                            }
                        }
                    }
                }
            },

            div { class: "space-y-4",
                // Summary metrics
                div { class: "grid grid-cols-3 gap-2",
                    div { class: "flex flex-col justify-between rounded-[10px] bg-beet-surface border border-beet-border-subtle p-2.5 sm:p-3 min-w-0",
                        p { class: "tabular-nums-mono text-[10px] sm:text-[11px] leading-tight uppercase tracking-wider text-beet-text-tertiary",
                            "{t.care_batch_will_remove_header()}"
                        }
                        p { class: "mt-1.5 tabular-nums-mono text-[15px] sm:text-[18px] font-bold text-beet-crimson-text whitespace-nowrap",
                            "{preview.deletable_count}"
                        }
                    }
                    div { class: "flex flex-col justify-between rounded-[10px] bg-beet-surface border border-beet-border-subtle p-2.5 sm:p-3 min-w-0",
                        p { class: "tabular-nums-mono text-[10px] sm:text-[11px] leading-tight uppercase tracking-wider text-beet-text-tertiary",
                            "{t.care_batch_protected_header()}"
                        }
                        p { class: "mt-1.5 tabular-nums-mono text-[15px] sm:text-[18px] font-bold text-beet-gold whitespace-nowrap",
                            "{preview.protected_count + preview.blocked_count}"
                        }
                    }
                    div { class: "flex flex-col justify-between rounded-[10px] bg-beet-surface border border-beet-border-subtle p-2.5 sm:p-3 min-w-0",
                        p { class: "tabular-nums-mono text-[10px] sm:text-[11px] leading-tight uppercase tracking-wider text-beet-text-tertiary",
                            "{t.care_batch_space_saved()}"
                        }
                        p { class: "mt-1.5 tabular-nums-mono text-[15px] sm:text-[18px] font-bold text-beet-leaf-text whitespace-nowrap",
                            "{format_bytes(t.0, preview.reclaimable_bytes)}"
                        }
                    }
                }

                if preview.protected_count + preview.blocked_count > 0 {
                    div { class: "rounded-[10px] bg-beet-gold-surface border border-beet-gold/30 p-3 flex items-start gap-2.5 text-[12px] text-beet-gold",
                        IconShieldAlert { size: 16, class: "shrink-0 mt-0.5".to_string() }
                        p { class: "leading-relaxed",
                            "{t.care_batch_protected_note()}"
                        }
                    }
                }

                if let Some(err) = error.as_deref().filter(|s| !s.is_empty()) {
                    div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[12px] text-beet-crimson-text",
                        "{err}"
                    }
                }

                // Per-copy list
                div { class: "space-y-2",
                    for entry in preview.entries.iter() {
                        {
                            let mode = classify_guard_mode(&entry.guard);
                            let format_label = match (entry.format.as_deref(), entry.bitrate_kbps) {
                                (Some(fmt), Some(br)) if br > 0 => format!("{} {br} kbps", fmt.to_ascii_uppercase()),
                                (Some(fmt), _) => fmt.to_ascii_uppercase(),
                                _ => t.care_audio_fallback().to_string(),
                            };
                            let (pill_cls, pill_label) = match mode {
                                GuardModalMode::PermanentDelete => (
                                    "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text",
                                    t.care_batch_badge_will_remove(),
                                ),
                                GuardModalMode::ListenerProtected => (
                                    "bg-beet-gold-surface border-beet-gold/30 text-beet-gold",
                                    t.care_batch_badge_kept_safe(),
                                ),
                                _ => (
                                    "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
                                    t.care_status_skipped(),
                                ),
                            };
                            rsx! {
                                div {
                                    key: "{entry.song_id}",
                                    class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-3 space-y-1.5",
                                    div { class: "flex items-start justify-between gap-2 min-w-0",
                                        div { class: "min-w-0 flex-1",
                                            p { class: "text-[13px] font-semibold text-beet-text-primary truncate",
                                                "{entry.title}"
                                            }
                                            p { class: "text-[12px] text-beet-text-secondary truncate",
                                                "{entry.artist} · {entry.album}"
                                            }
                                        }
                                        span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold shrink-0 {pill_cls}",
                                            if mode == GuardModalMode::PermanentDelete {
                                                IconTrash2 { size: 10 }
                                            } else {
                                                IconShieldCheck { size: 10 }
                                            }
                                            "{pill_label}"
                                        }
                                    }
                                    div { class: "flex flex-wrap items-center justify-between gap-2 text-[11px] tabular-nums-mono text-beet-text-tertiary",
                                        span { "{format_label} · {format_bytes(t.0, entry.file_size_bytes)}" }
                                        if !entry.guard.own_playlists.is_empty() && mode == GuardModalMode::PermanentDelete {
                                            span { class: "text-beet-gold",
                                                "{t.care_batch_in_playlists(entry.guard.own_playlists.len() as u64)}"
                                            }
                                        }
                                    }
                                    if !entry.guard.other_listeners.is_empty() {
                                        div { class: "pt-1 space-y-1",
                                            for (idx, prot) in entry.guard.other_listeners.iter().enumerate() {
                                                div {
                                                    key: "{idx}",
                                                    class: "flex items-center justify-between gap-2 px-2 py-1 rounded-[6px] bg-beet-surface-high text-[11px] min-w-0",
                                                    span { class: "text-beet-text-secondary truncate min-w-0", "{prot.summary}" }
                                                    span { class: "tabular-nums-mono uppercase text-beet-gold shrink-0",
                                                        "{localized_protection_kind(t, prot.kind)}"
                                                    }
                                                }
                                            }
                                        }
                                    } else if let Some(reason) = entry.guard.block_reason.as_deref() {
                                        if mode != GuardModalMode::PermanentDelete {
                                            p { class: "text-[11px] text-beet-text-secondary", "{reason}" }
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
