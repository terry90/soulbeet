use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{button_classes, ButtonShape, ButtonSize, ButtonVariant, ChangingWords, Modal, FIELD_CLASS};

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
    let ready = blocked.is_none() && !name.read().trim().is_empty();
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
                    button {
                        r#type: "button",
                        aria_disabled: saving.then_some("true"),
                        // Its word starts on the line of the title.
                        class: format!(
                            "{} -ml-5",
                            button_classes(ButtonVariant::Ghost, ButtonSize::Lg, ButtonShape::Pill),
                        ),
                        onclick: move |_| close(()),
                        "{t.modal_cancel()}"
                    }
                    button {
                        r#type: "submit",
                        form: "save-queue",
                        disabled: !ready && !saving,
                        aria_busy: saving.then_some("true"),
                        aria_disabled: saving.then_some("true"),
                        class: button_classes(ButtonVariant::Primary, ButtonSize::Lg, ButtonShape::Pill),
                        ChangingWords {
                            words: vec![t.settings_save().into(), t.modal_retry().into()],
                            working: t.modal_saving(),
                            showing: if saving {
                                t.modal_saving()
                            } else if error.is_some() {
                                t.modal_retry()
                            } else {
                                t.settings_save()
                            },
                        }
                    }
                }
            },
            form {
                id: "save-queue",
                onsubmit: move |evt| {
                    evt.prevent_default();
                    if ready && !saving {
                        on_save.call(name.read().trim().to_string());
                    }
                },
                crate::KeptInput {
                    r#type: "text",
                    aria_label: "{t.playlists_name_label()}",
                    value: "{name}",
                    maxlength: "255",
                    autofocus: true,
                    readonly: saving,
                    class: "{FIELD_CLASS} min-h-[44px]",
                    oninput: move |evt: FormEvent| name.set(evt.value()),
                }
                // Always as high as two lines, so that the buttons stay where they are.
                div { role: "alert", class: "mt-[8px] min-h-[36px] text-[13px] leading-[18px] text-beet-crimson-text",
                    if let Some(problem) = error.or(blocked) {
                        p { "{problem}" }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{listeners, opening_tag, submit_form};
    use std::{cell::Cell, rc::Rc};

    const SUBMIT: &str = "type=\"submit\"";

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

    /// What the button that saves says now.
    fn said(html: &str) -> String {
        let button = &html[html.find(SUBMIT).unwrap()..];
        let shown = &button[..button.find("invisible").unwrap()];
        shown.split('<').filter_map(|tag| Some(tag.split_once('>')?.1)).collect()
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
        assert_eq!(said(&first), "Save", "{first}");
        let room = |html: &str| {
            let alert = &html[html.find("role=\"alert\"").unwrap()..];
            alert[..alert.find('>').unwrap()].to_string()
        };
        let failed = html(false, Some("Navidrome did not answer"), None);
        assert!(failed.contains("Navidrome did not answer</p>"), "{failed}");
        assert!(room(&first).contains("min-h-[36px]"), "two lines from the start: {first}");
        assert_eq!(room(&first), room(&failed));
        assert_eq!(said(&failed), "Retry", "{failed}");
    }

    #[test]
    fn saving_holds_the_dialog_without_taking_the_focus_away() {
        let saving = html(true, None, None);
        assert_eq!(said(&saving), "Saving...", "{saving}");
        assert!(opening_tag(&saving, SUBMIT).contains("aria-busy=\"true\""), "{saving}");
        assert!(!opening_tag(&saving, SUBMIT).contains(" disabled=true"), "{saving}");
        assert!(saving.contains("readonly=true"), "{saving}");
        let blocked = html(false, None, Some("Offline"));
        assert!(opening_tag(&blocked, SUBMIT).contains(" disabled=true"), "{blocked}");
    }

    #[test]
    fn enter_saves_once() {
        fn sent(saving: bool) -> u32 {
            let heard = Rc::new(Cell::new(0));
            let mut dom = VirtualDom::new_with_props(
                |(saving, heard): (bool, Rc<Cell<u32>>)| {
                    rsx! {
                        SaveQueueDialog {
                            song_count: 4,
                            saving,
                            on_save: move |_| heard.set(heard.get() + 1),
                            on_close: |_| {},
                        }
                    }
                },
                (saving, heard.clone()),
            );
            let form = listeners(&mut dom, "submit")[0];
            submit_form(&mut dom, form, &[]);
            heard.get()
        }
        assert_eq!((sent(false), sent(true)), (1, 0));
    }
}
