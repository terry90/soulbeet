//! The notice with Undo for one star, when the file of the song may be deleted.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{IconChevronRight, UndoNotice, UndoWarning, UNDO_MS};

/// Opens the setting for one-star deletion. Provided by each client, above its notices.
#[derive(Clone, Copy, PartialEq)]
pub struct OpenOneStarDeletion(pub Callback<()>);

/// Two lines are always reserved for the sentence, so the next song changes nothing but words.
#[component]
pub(super) fn WarningSnackbar(
    notice: UndoNotice,
    warning: UndoWarning,
    elapsed: u64,
    on_undo: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let open = try_use_context::<OpenOneStarDeletion>();

    rsx! {
        div { class: "beet-undo-in pointer-events-auto relative overflow-hidden rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-lg",
            p { class: "min-h-[52px] px-[14px] pt-[12px] break-words text-[14px] leading-[20px] font-medium text-beet-text-primary",
                "{warning.before}"
                span {
                    "data-undo-title": "true",
                    class: "inline-block max-w-[52%] truncate align-bottom",
                    title: "{warning.title}",
                    "{warning.title}"
                }
                "{warning.after}"
            }
            div { class: "flex items-stretch justify-between min-h-[44px] pl-[14px]",
                if let Some(OpenOneStarDeletion(open)) = open {
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-[4px] min-w-0 text-left text-[13px] leading-[18px] font-semibold text-beet-text-secondary hover:text-beet-text-primary transition-colors duration-150 cursor-pointer",
                        onclick: move |_| open.call(()),
                        span { class: "min-w-0 break-words", "{warning.link}" }
                        IconChevronRight { size: 16, class: "shrink-0".to_string() }
                    }
                } else {
                    span {}
                }
                button {
                    r#type: "button",
                    "data-undo": "true",
                    class: "shrink-0 px-[14px] text-[14px] leading-[20px] font-semibold text-beet-leaf-text hover:bg-beet-leaf-surface transition-colors duration-150 cursor-pointer",
                    onclick: move |_| on_undo.call(notice.key.clone()),
                    "{t.modal_undo()}"
                }
            }
            div {
                aria_hidden: "true",
                class: "absolute inset-x-0 bottom-0 h-[2px] bg-beet-leaf-solid beet-countdown-rail",
                style: "--beet-countdown-duration:{UNDO_MS}ms;animation-delay:-{elapsed}ms;",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{use_undo_host, UndoNotices, UndoOffer, UndoPlace};

    #[component]
    fn Shell(title: String, #[props(default)] links: bool) -> Element {
        let host = use_undo_host();
        if links {
            use_context_provider(|| OpenOneStarDeletion(Callback::new(|()| {})));
        }
        use_hook(|| {
            host.offer(UndoOffer::new("a", format!("One star for {title}. Gone soon.")).warning(
                UndoWarning {
                    before: "One star for ".into(),
                    title: title.clone(),
                    after: ". Gone soon.".into(),
                    link: "One-star deletion".into(),
                },
            ));
        });
        rsx! { UndoNotices { place: UndoPlace::Page } }
    }

    fn html(title: &str, links: bool) -> String {
        let mut dom = VirtualDom::new_with_props(Shell, ShellProps { title: title.into(), links });
        dom.rebuild_in_place();
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        dioxus_ssr::render(&dom)
    }

    #[tokio::test]
    async fn only_the_title_is_shortened_and_it_is_read_in_full() {
        let long = "The Very Long Name of a Song That Never Seems to End";
        let html = html(long, true);
        let sentence = html.split("<p").nth(1).unwrap().split("</p>").next().unwrap();
        let (before, rest) = sentence.split_once("<span").unwrap();
        let (span, after) = rest.split_once("</span>").unwrap();
        assert!(before.ends_with("One star for "), "{sentence}");
        assert!(span.contains("truncate") && span.ends_with(long), "{sentence}");
        assert!(after.contains(". Gone soon."), "{sentence}");
        assert!(!sentence.split('>').next().unwrap().contains("truncate"));
    }

    #[tokio::test]
    async fn the_link_stands_only_where_the_setting_can_be_opened() {
        assert!(html("Song", true).contains("One-star deletion"));
        let without = html("Song", false);
        assert!(!without.contains("One-star deletion") && without.contains("data-undo=\"true\""));
    }
}
