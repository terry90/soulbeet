//! The notice with Undo for one star, when the file of the song may be deleted.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::list_status::shorten;
use crate::{IconChevronRight, UndoNotice, UndoWarning, UNDO_MS};

/// Letters of a title with which the sentence keeps to its lines on a phone.
const TITLE_LETTERS: usize = 20;

/// Opens the setting for one-star deletion. Provided by each client, above its notices.
#[derive(Clone, Copy, PartialEq)]
pub struct OpenOneStarDeletion(pub Callback<()>);

/// Two lines are always reserved for the sentence, so the next song changes nothing but words.
#[component]
pub(super) fn WarningSnackbar(
    notice: UndoNotice,
    warning: UndoWarning,
    elapsed: u64,
    on_place: EventHandler<MountedEvent>,
    on_undo: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let open = try_use_context::<OpenOneStarDeletion>();
    let title = shorten(&warning.title, TITLE_LETTERS);
    let shortened = title != warning.title;
    // The dots of a shortened title stand for the full stop after it too.
    let after = match warning.after.strip_prefix('.') {
        Some(rest) if shortened => rest,
        _ => &warning.after,
    };
    let (link, last_word) = match warning.link.rfind(' ') {
        Some(space) => warning.link.split_at(space + 1),
        None => ("", warning.link.as_str()),
    };

    rsx! {
        div {
            onmounted: move |evt| on_place.call(evt),
            class: "beet-undo-in pointer-events-auto relative overflow-hidden rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-lg",
            p {
                aria_hidden: shortened.then_some("true"),
                class: "min-h-[52px] px-[14px] pt-[12px] break-words text-[14px] leading-[20px] font-medium text-beet-text-primary",
                "{warning.before}"
                span { "data-undo-title": "true", title: "{warning.title}", "{title}" }
                "{after}"
            }
            if shortened {
                p { class: "sr-only", "{warning.before}{warning.title}{warning.after}" }
            }
            div { class: "flex items-stretch justify-between min-h-[44px] pl-[14px]",
                if let Some(OpenOneStarDeletion(open)) = open {
                    button {
                        r#type: "button",
                        // Around one line 13 makes 44, and it leaves as much under the letters as beside them.
                        class: "min-w-0 py-[13px] text-left break-words text-[13px] leading-[18px] font-semibold text-beet-text-secondary hover:text-beet-text-primary transition-colors duration-150 cursor-pointer",
                        onclick: move |_| open.call(()),
                        "{link}"
                        // The arrow goes to the next line with the last word, never without it.
                        span { class: "inline-flex items-center gap-[4px]",
                            "{last_word}"
                            IconChevronRight { size: 16, class: "shrink-0 -my-[2px]" }
                        }
                    }
                } else {
                    span {}
                }
                button {
                    r#type: "button",
                    "data-undo": "true",
                    class: "shrink-0 pl-[4px] pr-[14px] text-[14px] leading-[20px] font-semibold text-beet-leaf-text hover:bg-beet-leaf-surface transition-colors duration-150 cursor-pointer",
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
        let shortened = html(long, true);
        let texts: Vec<_> = shortened.split("<p").skip(1).collect();
        assert!(texts[0].contains("aria-hidden=\"true\""), "{shortened}");
        assert!(texts[0].contains("One star for "), "{shortened}");
        assert!(texts[0].contains(">The Very Long Name o…<"), "{shortened}");
        assert!(texts[0].contains(" Gone soon.") && !texts[0].contains(". Gone"), "{shortened}");
        assert!(texts[1].contains("sr-only"), "{shortened}");
        assert!(texts[1].contains(&format!("One star for {long}. Gone soon.")), "{shortened}");

        let whole = html("Song", true);
        assert_eq!(whole.matches("</p>").count(), 1, "{whole}");
        assert!(whole.contains(">Song<") && whole.contains(". Gone soon."), "{whole}");
    }

    #[tokio::test]
    async fn the_link_stands_only_where_the_setting_can_be_opened() {
        let with = html("Song", true);
        assert!(with.contains(">One-star <span"), "{with}");
        assert!(with.contains(">deletion<svg"), "The arrow stays with the last word: {with}");
        let without = html("Song", false);
        assert!(!without.contains(">deletion<") && without.contains("data-undo=\"true\""));
    }
}
