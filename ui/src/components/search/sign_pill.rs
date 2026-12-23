use dioxus::prelude::*;

/// How a song or an album stands in Search, or what can be done with it. Below 640 px only the sign
/// is seen, since the names need the room. The words are read out then, and are in the tooltip.
#[component]
pub fn SignPill(
    sign: Element,
    #[props(into)] words: String,
    /// What is read out, where that is more than the words.
    #[props(default)]
    name: Option<String>,
    /// The tooltip, where that is more than the words.
    #[props(default)]
    tip: Option<String>,
    /// Its tone, its type and the room around its words.
    #[props(into)]
    class: String,
    #[props(default)] onclick: Option<EventHandler<()>>,
) -> Element {
    const PILL: &str = "w-[36px] h-[36px] sm:w-auto shrink-0 inline-flex items-center justify-center rounded-full whitespace-nowrap";
    let name = name.unwrap_or_else(|| words.clone());
    let tip = tip.unwrap_or_else(|| words.clone());
    let content = rsx! {
        {sign}
        span { class: "hidden sm:block min-w-0 truncate", "{words}" }
    };
    match onclick {
        Some(onclick) => rsx! {
            button {
                r#type: "button",
                class: "{PILL} cursor-pointer {class}",
                aria_label: "{name}",
                title: "{tip}",
                onclick: move |evt: MouseEvent| {
                    evt.stop_propagation();
                    onclick.call(());
                },
                {content}
            }
        },
        None => rsx! {
            span {
                role: "img",
                class: "{PILL} {class}",
                aria_label: "{name}",
                title: "{tip}",
                {content}
            }
        },
    }
}
