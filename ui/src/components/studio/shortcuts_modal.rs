//! Accessible two-column `?` Keyboard Shortcuts reference modal shared across Web and Desktop.

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use super::palette_key::{use_palette_key, PaletteKey};
use crate::{IconCommand, Modal};

struct ShortcutRow {
    keys: Vec<&'static str>,
    description: &'static str,
}

struct ShortcutGroup {
    title: &'static str,
    rows: Vec<ShortcutRow>,
}

fn shortcut_groups(t: Translator, palette_key: PaletteKey) -> [ShortcutGroup; 4] {
    [
        ShortcutGroup {
            title: t.shortcuts_group_playback(),
            rows: vec![
                ShortcutRow {
                    keys: vec!["Space"],
                    description: t.shortcuts_play_pause(),
                },
                ShortcutRow {
                    keys: vec!["Left", "Right"],
                    description: t.shortcuts_seek_5s(),
                },
                ShortcutRow {
                    keys: vec!["Shift", "Left"],
                    description: t.shortcuts_prev_track(),
                },
                ShortcutRow {
                    keys: vec!["Shift", "Right"],
                    description: t.shortcuts_next_track(),
                },
                ShortcutRow {
                    keys: vec!["Up", "Down"],
                    description: t.shortcuts_adjust_volume(),
                },
                ShortcutRow {
                    keys: vec!["M"],
                    description: t.shortcuts_mute_unmute(),
                },
            ],
        },
        ShortcutGroup {
            title: t.shortcuts_group_navigation(),
            rows: vec![
                ShortcutRow {
                    keys: palette_key.keys(t),
                    description: t.shortcuts_open_palette(),
                },
                ShortcutRow {
                    keys: vec!["/"],
                    description: t.shortcuts_focus_search(),
                },
                ShortcutRow {
                    keys: vec!["?"],
                    description: t.shortcuts_show_shortcuts(),
                },
                ShortcutRow {
                    keys: vec!["Esc"],
                    description: t.shortcuts_close_modal(),
                },
            ],
        },
        ShortcutGroup {
            title: t.shortcuts_group_curation(),
            rows: vec![
                ShortcutRow {
                    keys: vec!["S"],
                    description: t.shortcuts_favorite(),
                },
                ShortcutRow {
                    keys: vec!["1", "5"],
                    description: t.shortcuts_rate(),
                },
                ShortcutRow {
                    keys: vec!["P"],
                    description: t.shortcuts_keep(),
                },
                ShortcutRow {
                    keys: vec!["X"],
                    description: t.shortcuts_drop_remove(),
                },
                ShortcutRow {
                    keys: vec!["Ctrl", "Z"],
                    description: t.shortcuts_undo(),
                },
                ShortcutRow {
                    keys: vec!["R"],
                    description: t.shortcuts_track_radio(),
                },
            ],
        },
        ShortcutGroup {
            title: t.shortcuts_group_panels(),
            rows: vec![
                ShortcutRow {
                    keys: vec!["Q"],
                    description: t.shortcuts_toggle_queue(),
                },
                ShortcutRow {
                    keys: vec!["L"],
                    description: t.shortcuts_toggle_lyrics(),
                },
                ShortcutRow {
                    keys: vec!["I"],
                    description: t.shortcuts_toggle_inspector(),
                },
            ],
        },
    ]
}

/// Modal displaying all global keyboard shortcuts grouped by category.
#[component]
pub fn ShortcutsModal(is_open: bool, on_close: EventHandler<()>) -> Element {
    let t = use_i18n();
    let palette_key = use_palette_key().unwrap_or(PaletteKey::Unknown);
    if !is_open {
        return rsx! {};
    }

    let groups = shortcut_groups(t, palette_key);

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            max_width_class: Some("max-w-2xl".to_string()),
            header: rsx! {
                div { class: "flex items-center gap-3",
                    div { class: "w-9 h-9 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-leaf-text flex items-center justify-center shrink-0",
                        IconCommand { size: 17 }
                    }
                    div { class: "min-w-0",
                        h2 { class: "text-[17px] font-semibold text-beet-text-primary leading-tight",
                            "{t.shortcuts_title()}"
                        }
                        p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                            "{t.shortcuts_subtitle()}"
                        }
                    }
                }
            },
            footer: rsx! {
                div { class: "flex items-center justify-between gap-3 w-full",
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "{t.shortcuts_esc_hint()}"
                    }
                    button {
                        r#type: "button",
                        class: "min-h-[44px] sm:min-h-0 sm:h-9 px-4 rounded-[8px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[13px] font-semibold text-beet-text-primary transition-colors cursor-pointer",
                        onclick: move |_| on_close.call(()),
                        "{t.modal_done()}"
                    }
                }
            },
            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                for group in groups {
                    div {
                        key: "{group.title}",
                        class: "rounded-[10px] bg-beet-surface-low border border-beet-border-subtle p-3.5 space-y-2.5",
                        h3 { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                            "{group.title}"
                        }
                        div { class: "space-y-2",
                            for row in group.rows {
                                div {
                                    key: "{row.description}",
                                    class: "flex items-center justify-between gap-3 text-[13px] min-w-0",
                                    span { class: "text-beet-text-secondary min-w-0 leading-snug",
                                        "{row.description}"
                                    }
                                    span { class: "inline-flex items-center gap-1 shrink-0",
                                        for (idx, k) in row.keys.iter().enumerate() {
                                            if idx > 0 {
                                                span { class: "text-[10px] text-beet-text-tertiary",
                                                    if row.keys == ["1", "5"] {
                                                        "{t.shortcuts_range_to()}"
                                                    } else if row.keys == ["Left", "Right"] || row.keys == ["Up", "Down"] {
                                                        "/"
                                                    } else {
                                                        "+"
                                                    }
                                                }
                                            }
                                            kbd { class: "px-1.5 py-0.5 min-w-[24px] text-center rounded-[5px] bg-beet-surface-high border border-beet-border-default tabular-nums-mono text-[11px] font-semibold text-beet-text-primary",
                                                "{k}"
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
    fn the_palette_row_shows_the_keys_of_this_system() {
        let t = Translator(crate::Locale::De);
        let keys = |key| shortcut_groups(t, key)[1].rows[0].keys.clone();
        assert_eq!(keys(PaletteKey::Control), ["Strg", "K"]);
        assert_eq!(keys(PaletteKey::Command), ["⌘", "K"]);
        assert!(keys(PaletteKey::Unknown).is_empty());
    }

    #[test]
    fn shortcuts_modal_renders_all_four_groups() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                ShortcutsModal {
                    is_open: true,
                    on_close: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        for title in ["Playback", "Navigation", "Curation", "Panels"] {
            assert!(html.contains(title), "missing group {title}: {html}");
        }
        assert!(html.contains("Keyboard Shortcuts"));
        assert!(!html.contains('\u{2014}'));
    }
}
