use api::{get_deletion_blocks, get_navidrome_music_path_problem, get_unreadable_listeners};
use dioxus::prelude::*;
use shared::navidrome::{BlockedDeletion, UnreadableListener};
use soulbeet_i18n::use_i18n;
use std::{cell::Cell, rc::Rc};

use super::panel::{
    BadgeTone, LoadError, Loading, SectionTitle, SettingBadge, SettingList, SettingRow,
    SettingsSection,
};
use crate::auth::use_auth;
use crate::friendly_error;

/// What auto-delete kept and why; for admins also a NAVIDROME_MUSIC_PATH that is no folder and
/// the accounts the deletion check cannot read.
/// Stays completely quiet (hidden) when there are no active blocks, warnings, or unreadable accounts,
/// unless auto-delete is currently enabled. Once shown it stays until the page is left, so that
/// nothing moves under the finger that turned auto-delete off.
#[component]
pub fn DeletionChecksPanel() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let settings = try_use_context::<crate::Settings>();
    let auto_delete_on = settings
        .and_then(|s| s.get())
        .is_some_and(|s| s.auto_delete_enabled);

    let music_path = use_resource(move || async move {
        if auth.is_admin() {
            auth.call(get_navidrome_music_path_problem())
                .await
                .ok()
                .flatten()
        } else {
            None
        }
    });
    let mut kept = use_resource(move || async move { auth.call(get_deletion_blocks()).await });
    let mut unreadable = use_resource(move || async move {
        if auth.is_admin() {
            auth.call(get_unreadable_listeners()).await.map(Some)
        } else {
            Ok(None)
        }
    });

    let shown = use_hook(|| Rc::new(Cell::new(false)));
    let mp = music_path.read().clone().flatten();
    let kept_val = kept.read().clone();
    let unreadable_val = unreadable.read().clone();

    let has_warning = mp.is_some()
        || matches!(&kept_val, Some(Ok(k)) if !k.is_empty())
        || matches!(&kept_val, Some(Err(_)))
        || matches!(&unreadable_val, Some(Ok(Some(l))) if !l.is_empty())
        || matches!(&unreadable_val, Some(Err(_)));

    if auto_delete_on || has_warning {
        shown.set(true);
    }
    if !shown.get() {
        return rsx! {};
    }

    let badge = if has_warning {
        rsx! { SettingBadge { label: t.settings_status_attention(), tone: BadgeTone::Gold, dot: true } }
    } else {
        rsx! { SettingBadge { label: t.settings_deletion_badge_clear(), tone: BadgeTone::Leaf, dot: true } }
    };

    rsx! {
        SettingsSection {
            title: t.settings_deletion_title(),
            header_right: Some(badge),
            SettingList {
                if let Some(problem) = mp {
                    SettingRow { stack: true,
                        MusicPathProblem { problem: Some(problem) }
                    }
                }
                SettingRow { stack: true,
                    match kept_val {
                        None => rsx! { Loading {} },
                        Some(Err(e)) => rsx! {
                            LoadError { message: friendly_error(&e), on_retry: move |_| kept.restart() }
                        },
                        Some(Ok(k)) => rsx! { KeptList { kept: k } },
                    }
                }
                match unreadable_val {
                    None | Some(Ok(None)) => rsx! {},
                    Some(Err(e)) => rsx! {
                        SettingRow { stack: true,
                            LoadError { message: friendly_error(&e), on_retry: move |_| unreadable.restart() }
                        }
                    },
                    Some(Ok(Some(l))) => rsx! {
                        SettingRow { stack: true,
                            UnreadableList { listeners: l }
                        }
                    },
                }
            }
        }
    }
}

#[component]
fn MusicPathProblem(problem: Option<String>) -> Element {
    rsx! {
        if let Some(problem) = problem {
            p {
                role: "alert",
                class: "px-4 py-3 rounded-[8px] bg-beet-gold-surface border border-beet-gold/25 text-[13px] leading-[1.4] text-beet-gold mb-4",
                "{problem}"
            }
        }
    }
}

#[component]
fn KeptList(kept: Vec<BlockedDeletion>) -> Element {
    let t = use_i18n();
    rsx! {
        SectionTitle { title: t.settings_deletion_kept_heading() }
        if kept.is_empty() {
            p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                "{t.settings_deletion_kept_empty()}"
            }
        } else {
            ul { class: "list-disc pl-6 space-y-2 text-[13px] leading-[1.4] text-beet-gold",
                for row in kept {
                    li { "{row.title} - {row.artist}: {row.message}" }
                }
            }
        }
    }
}

#[component]
fn UnreadableList(listeners: Vec<UnreadableListener>) -> Element {
    let t = use_i18n();
    rsx! {
        SectionTitle { title: t.settings_deletion_unreadable_heading() }
        if listeners.is_empty() {
            p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                "{t.settings_deletion_unreadable_empty()}"
            }
        } else {
            p { class: "text-[13px] leading-[1.4] text-beet-text-secondary mb-3",
                "{t.settings_deletion_unreadable_note()}"
            }
            ul { class: "list-disc pl-6 space-y-2 text-[13px] leading-[1.4] text-beet-gold",
                for l in listeners {
                    li { "{t.settings_deletion_unreadable_row(&l.username, &l.error, &l.since)}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render_kept(kept: Vec<BlockedDeletion>) -> String {
        let mut dom = VirtualDom::new_with_props(
            |kept: Vec<BlockedDeletion>| rsx! { KeptList { kept } },
            kept,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn render_unreadable(listeners: Vec<UnreadableListener>) -> String {
        let mut dom = VirtualDom::new_with_props(
            |listeners: Vec<UnreadableListener>| rsx! { UnreadableList { listeners } },
            listeners,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_music_path_problem_is_shown_when_there_is_one() {
        let render = |problem: Option<String>| {
            let mut dom = VirtualDom::new_with_props(
                |problem: Option<String>| rsx! { MusicPathProblem { problem } },
                problem,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        assert!(render(Some("NAVIDROME_MUSIC_PATH is /media/music".into()))
            .contains("NAVIDROME_MUSIC_PATH is /media/music"));
        assert!(!render(None).contains("NAVIDROME_MUSIC_PATH"));
    }

    #[test]
    fn each_kept_track_shows_its_reason() {
        let kept = vec![BlockedDeletion {
            title: "Silent Night".into(),
            artist: "Marrow Choir".into(),
            message: "Another listener rated this track or has it in their favorites or a playlist"
                .into(),
        }];
        let html = render_kept(kept);
        assert!(
            html.contains(
                "Silent Night - Marrow Choir: Another listener rated this track or has it in their favorites or a playlist"
            ),
            "{html}"
        );
        assert!(render_kept(vec![]).contains("No song with one star was kept."));
    }

    #[test]
    fn admins_see_each_account_that_cannot_be_read() {
        let html = render_unreadable(vec![UnreadableListener {
            username: "bob".into(),
            error: "Navidrome appears unavailable (circuit breaker open)".into(),
            since: "2026-11-15 20:58:00".into(),
        }]);
        assert!(
            html.contains(
                "bob: Navidrome appears unavailable (circuit breaker open) (since 2026-11-15 20:58:00)"
            ),
            "{html}"
        );
        assert!(html
            .contains("While an account cannot be read, no file it might have rated is deleted."));
        assert!(render_unreadable(vec![]).contains("Soulbeet can read every linked account."));
    }
}
