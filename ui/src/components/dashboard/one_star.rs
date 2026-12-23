use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, RichSegment};

use crate::{ChangingWords, IconChevronRight, OneStarDeletion};

const ACTION: &str = "col-start-1 row-start-1 inline-flex items-center justify-end gap-[4px] min-w-[44px] text-[14px] leading-[20px] font-semibold text-beet-leaf-text hover:underline underline-offset-4 cursor-pointer";

/// Says under the rating chart whether songs rated one star are deleted. It only tells, and leads
/// to the setting. Its sentences lie in one cell and its buttons in another, so neither the height
/// of the row nor the place where a line ends depends on the state.
#[component]
pub fn OneStarState(
    deletion: OneStarDeletion,
    on_manage: EventHandler<()>,
    on_retry: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let on = t.dashboard_one_star_on();
    let on_words: String = on.iter().map(words).collect();
    let checking = t.dashboard_one_star_checking().to_string();
    let off = t.dashboard_one_star_off().to_string();
    let unknown = t.dashboard_one_star_unknown().to_string();
    let is_on = deletion == OneStarDeletion::On;
    let showing = match deletion {
        OneStarDeletion::Checking => checking.clone(),
        OneStarDeletion::On => String::new(),
        OneStarDeletion::Off => off.clone(),
        OneStarDeletion::Unknown => unknown.clone(),
    };
    rsx! {
        div { class: "flex min-h-[44px] items-stretch justify-between gap-[12px] text-[14px] leading-[20px] font-medium",
            div { role: "status", class: "grid min-w-0 items-center py-[8px] text-beet-text-primary",
                div { class: "col-start-1 row-start-1 min-w-0 [overflow-wrap:anywhere]",
                    ChangingWords {
                        words: vec![checking, on_words, off, unknown],
                        showing,
                        align: "items-center justify-items-start",
                    }
                }
                if is_on {
                    span { class: "col-start-1 row-start-1 min-w-0 [overflow-wrap:anywhere]",
                        for segment in on {
                            if let RichSegment::Strong(state) = segment {
                                strong { class: "font-semibold text-beet-gold", "{state}" }
                            } else {
                                "{words(&segment)}"
                            }
                        }
                    }
                }
            }
            div { class: "grid shrink-0 justify-items-end",
                for (place, arrow) in [(t.dashboard_one_star_manage(), true), (t.errors_retry(), false)] {
                    span { class: "{ACTION} invisible", aria_hidden: "true",
                        "{place}"
                        if arrow {
                            IconChevronRight { size: 16, class: "shrink-0 -mr-[5px]" }
                        }
                    }
                }
                match deletion {
                    OneStarDeletion::Checking => rsx! {},
                    OneStarDeletion::Unknown => rsx! {
                        button { r#type: "button", class: ACTION, onclick: move |_| on_retry.call(()),
                            "{t.errors_retry()}"
                        }
                    },
                    OneStarDeletion::On | OneStarDeletion::Off => rsx! {
                        button { r#type: "button", class: ACTION, onclick: move |_| on_manage.call(()),
                            "{t.dashboard_one_star_manage()}"
                            // The edge of the drawn chevron, not of its box, ends on the line above.
                            IconChevronRight { size: 16, class: "shrink-0 -mr-[5px]" }
                        }
                    },
                }
            }
        }
    }
}

fn words(segment: &RichSegment) -> &str {
    match segment {
        RichSegment::Text(text)
        | RichSegment::Strong(text)
        | RichSegment::Code(text)
        | RichSegment::Link(text) => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(deletion: OneStarDeletion) -> String {
        let mut dom = VirtualDom::new_with_props(
            |deletion: OneStarDeletion| {
                rsx! { OneStarState { deletion, on_manage: |_| {}, on_retry: |_| {} } }
            },
            deletion,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// What is seen and read, without the sentences that only hold the place.
    fn said(html: &str) -> String {
        let mut said = String::new();
        let mut hidden = false;
        for piece in html.split('<') {
            let (tag, text) = piece.split_once('>').unwrap_or(("", piece));
            if !tag.starts_with('/') {
                hidden = tag.contains("invisible");
            }
            if !hidden {
                said.push_str(text);
            }
        }
        said
    }

    #[test]
    fn each_state_says_only_what_is_known_and_offers_one_way_on() {
        use OneStarDeletion::*;
        let checking = said(&render(Checking));
        assert_eq!(checking, "Checking one-star deletion…");
        assert_eq!(said(&render(On)), "One-star deletion is onManage");
        assert_eq!(said(&render(Off)), "One-star deletion is offManage");
        let unknown = said(&render(Unknown));
        assert_eq!(unknown, "Couldn’t check deletion settingsRetry");
    }

    #[test]
    fn every_state_holds_the_place_of_all_the_others() {
        use OneStarDeletion::*;
        for deletion in [Checking, On, Off, Unknown] {
            let html = render(deletion);
            for sentence in [
                "Checking one-star deletion…",
                "One-star deletion is on<",
                "One-star deletion is off<",
                "Couldn’t check deletion settings",
                ">Manage<",
                ">Retry<",
            ] {
                assert!(html.contains(sentence), "{sentence} in {html}");
            }
        }
    }
}
