use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{Button, ButtonShape, ButtonSize, ButtonVariant, Modal, FIELD_CLASS};

/// Asks for the name of a playlist made from the queue. The app that shows it holds the songs as
/// they were when it opened, and saves them.
#[component]
pub fn SaveQueueDialog(
    song_count: usize,
    saving: bool,
    /// Why the last try failed. The name stays, so it can be tried again.
    #[props(default)]
    error: Option<String>,
    /// Why nothing can be saved right now.
    #[props(default)]
    blocked: Option<String>,
    on_save: EventHandler<String>,
    on_close: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let mut name = use_signal(|| t.playlists_queue_playlist_default().to_string());
    let ready = !saving && blocked.is_none() && !name.read().trim().is_empty();
    let close = move |_| {
        if !saving {
            on_close.call(());
        }
    };

    rsx! {
        Modal {
            on_close: move |_| close(()),
            max_width_class: "max-w-[400px]",
            header: rsx! {
                h2 { class: "text-[17px] leading-[24px] font-semibold text-beet-text-primary",
                    "{t.playlists_save_playlist_btn()}"
                }
                p { class: "text-[13px] leading-[18px] text-beet-text-secondary",
                    "{t.playlists_songs_in_order(song_count as u64)}"
                }
            },
            footer: rsx! {
                div { class: "flex items-center justify-between gap-[8px]",
                    Button {
                        variant: ButtonVariant::Ghost,
                        size: ButtonSize::Lg,
                        disabled: saving,
                        onclick: move |_| on_close.call(()),
                        "{t.modal_cancel()}"
                    }
                    button {
                        r#type: "submit",
                        form: "save-queue",
                        disabled: !ready,
                        class: crate::button_classes(ButtonVariant::Primary, ButtonSize::Lg, ButtonShape::Pill),
                        if saving {
                            "{t.modal_saving()}"
                        } else if error.is_some() {
                            "{t.modal_retry()}"
                        } else {
                            "{t.settings_save()}"
                        }
                    }
                }
            },
            form {
                id: "save-queue",
                onsubmit: move |evt| {
                    evt.prevent_default();
                    if ready {
                        on_save.call(name.read().trim().to_string());
                    }
                },
                input {
                    r#type: "text",
                    aria_label: "{t.playlists_name_label()}",
                    value: "{name}",
                    maxlength: "255",
                    autofocus: true,
                    disabled: saving,
                    class: "{FIELD_CLASS} min-h-[44px]",
                    oninput: move |evt| name.set(evt.value()),
                }
                if let Some(problem) = error.or(blocked) {
                    p { role: "alert", class: "mt-[8px] text-[13px] leading-[18px] text-beet-crimson-text", "{problem}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[component]
    fn App(saving: bool, error: Option<String>, blocked: Option<String>) -> Element {
        rsx! {
            SaveQueueDialog {
                song_count: 4,
                saving,
                error,
                blocked,
                on_save: |_| {},
                on_close: |_| {},
            }
        }
    }

    fn html(saving: bool, error: Option<&str>, blocked: Option<&str>) -> String {
        let props = AppProps {
            saving,
            error: error.map(str::to_string),
            blocked: blocked.map(str::to_string),
        };
        let mut dom = VirtualDom::new_with_props(App, props);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_failed_save_says_why_and_offers_to_retry() {
        let first = html(false, None, None);
        assert!(first.contains("Save playlist</h2>"), "{first}");
        assert!(first.contains("4 songs in queue order"), "{first}");
        assert!(first.contains(">Save</button>") && !first.contains("role=\"alert\""), "{first}");
        let failed = html(false, Some("Navidrome did not answer"), None);
        assert!(failed.contains("Navidrome did not answer</p>"), "{failed}");
        assert!(failed.contains(">Retry</button>"), "{failed}");
    }

    #[test]
    fn nothing_is_sent_twice_or_while_it_cannot_be_saved() {
        for html in [html(true, None, None), html(false, None, Some("Offline"))] {
            let submit = &html[html.find("type=\"submit\"").unwrap()..];
            assert!(submit[..submit.find('>').unwrap()].contains("disabled"), "{html}");
        }
    }
}
