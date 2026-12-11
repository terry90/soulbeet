//! Accessible two-column `?` Keyboard Shortcuts reference modal shared across Web and Desktop.

use dioxus::prelude::*;

use crate::{IconCommand, Modal};

struct ShortcutRow {
    keys: &'static [&'static str],
    description: &'static str,
}

struct ShortcutGroup {
    title: &'static str,
    rows: &'static [ShortcutRow],
}

const SHORTCUT_GROUPS: &[ShortcutGroup] = &[
    ShortcutGroup {
        title: "Playback",
        rows: &[
            ShortcutRow {
                keys: &["Space"],
                description: "Play or pause",
            },
            ShortcutRow {
                keys: &["Left", "Right"],
                description: "Seek back or forward 5 seconds",
            },
            ShortcutRow {
                keys: &["Shift", "Left"],
                description: "Previous track",
            },
            ShortcutRow {
                keys: &["Shift", "Right"],
                description: "Next track",
            },
            ShortcutRow {
                keys: &["Up", "Down"],
                description: "Adjust volume",
            },
            ShortcutRow {
                keys: &["M"],
                description: "Mute or unmute",
            },
        ],
    },
    ShortcutGroup {
        title: "Navigation",
        rows: &[
            ShortcutRow {
                keys: &["Ctrl", "K"],
                description: "Open Command Palette",
            },
            ShortcutRow {
                keys: &["/"],
                description: "Focus search or filter input",
            },
            ShortcutRow {
                keys: &["?"],
                description: "Show keyboard shortcuts",
            },
            ShortcutRow {
                keys: &["Esc"],
                description: "Close modal or panel",
            },
        ],
    },
    ShortcutGroup {
        title: "Curation",
        rows: &[
            ShortcutRow {
                keys: &["S"],
                description: "Favorite or unfavorite current track",
            },
            ShortcutRow {
                keys: &["1", "5"],
                description: "Rate current track 1 to 5 stars",
            },
            ShortcutRow {
                keys: &["P"],
                description: "Keep current discovery pick",
            },
            ShortcutRow {
                keys: &["X"],
                description: "Drop or remove current track",
            },
            ShortcutRow {
                keys: &["R"],
                description: "Start Track Radio from current track",
            },
        ],
    },
    ShortcutGroup {
        title: "Panels",
        rows: &[
            ShortcutRow {
                keys: &["Q"],
                description: "Toggle Up Next queue",
            },
            ShortcutRow {
                keys: &["L"],
                description: "Toggle synced lyrics",
            },
            ShortcutRow {
                keys: &["I"],
                description: "Toggle Track Inspector",
            },
        ],
    },
];

/// Modal displaying all global keyboard shortcuts grouped by category.
#[component]
pub fn ShortcutsModal(is_open: bool, on_close: EventHandler<()>) -> Element {
    if !is_open {
        return rsx! {};
    }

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
                            "Keyboard Shortcuts"
                        }
                        p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                            "Quick controls available anywhere outside text fields."
                        }
                    }
                }
            },
            footer: rsx! {
                div { class: "flex items-center justify-between gap-3 w-full",
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "Press Esc to close"
                    }
                    button {
                        r#type: "button",
                        class: "min-h-[44px] sm:min-h-0 sm:h-9 px-4 rounded-[8px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[13px] font-semibold text-beet-text-primary transition-colors cursor-pointer",
                        onclick: move |_| on_close.call(()),
                        "Done"
                    }
                }
            },
            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                for group in SHORTCUT_GROUPS {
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
                                                        "to"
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
