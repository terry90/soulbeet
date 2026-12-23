use dioxus::prelude::*;

/// A sliding switch; `on_class` is the track colour while it is on.
/// Renders inside a 44x44px touch-safe button wrapper with `role="switch"` and `aria-checked`.
#[component]
pub fn Toggle(
    on: bool,
    on_class: &'static str,
    onclick: EventHandler<MouseEvent>,
    #[props(default, into)] aria_label: Option<String>,
    #[props(default, into)] aria_describedby: Option<String>,
    #[props(default)] disabled: bool,
    #[props(default, into)] id: Option<String>,
    /// Neither on nor off, because nobody could ask.
    #[props(default)]
    unknown: bool,
    /// A press does nothing now. Unlike a disabled switch it can have the focus and keeps it.
    #[props(default)]
    held: bool,
    /// For a switch that lets files be deleted, whether the next press turns that on. See
    /// `deletion_press`.
    #[props(default)]
    starts_deletion: Option<bool>,
) -> Element {
    let track_class = if on {
        format!("border border-transparent {on_class}")
    } else {
        "bg-beet-surface-highest border border-beet-border-default".to_string()
    };
    let knob_offset = match (unknown, on) {
        (true, _) => "translate-x-[10px]",
        (false, true) => "translate-x-[20px]",
        (false, false) => "",
    };
    // Unknown for the blink of an eye, while the server is asked, is not worth a movement.
    let late = if unknown || held { "delay-200" } else { "" };

    rsx! {
        button {
            id,
            r#type: "button",
            role: (!unknown).then_some("switch"),
            aria_checked: (!unknown).then_some(if on { "true" } else { "false" }),
            aria_label: aria_label,
            aria_describedby: aria_describedby,
            aria_disabled: held.then_some("true"),
            disabled,
            "data-starts-deletion": starts_deletion.map(|on| on.to_string()),
            class: "group inline-flex items-center justify-center min-w-[44px] min-h-[44px] rounded-[8px] cursor-pointer shrink-0 disabled:opacity-50 disabled:cursor-not-allowed aria-disabled:opacity-50 aria-disabled:cursor-default transition-opacity {late}",
            onclick: move |e| if !held { onclick.call(e) },
            span {
                class: "relative inline-flex items-center w-[44px] h-[24px] rounded-full transition-colors {late} {track_class}",
                span {
                    class: "absolute top-1/2 -translate-y-1/2 left-[1px] w-[20px] h-[20px] bg-beet-text-primary rounded-full transition-transform {late} {knob_offset}",
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(app: fn() -> Element) -> String {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_toggle_shows_its_state() {
        let on = render(|| {
            rsx! { Toggle { on: true, on_class: "bg-beet-crimson-solid", onclick: |_| {} } }
        });
        assert!(on.contains("bg-beet-crimson-solid") && on.contains("translate-x-[20px]"));
        let off = render(|| {
            rsx! { Toggle { on: false, on_class: "bg-beet-crimson-solid", onclick: |_| {} } }
        });
        assert!(off.contains("bg-beet-surface-highest") && !off.contains("translate-x-[20px]"));
    }

    #[test]
    fn a_held_switch_can_have_the_focus_and_an_unknown_one_says_neither_on_nor_off() {
        let html = render(|| {
            rsx! { Toggle { on: false, unknown: true, held: true, on_class: "", onclick: |_| {} } }
        });
        let tag = crate::opening_tag(&html, "type=\"button\"");
        assert!(tag.contains("aria-disabled=\"true\"") && !tag.contains(" disabled="), "{html}");
        assert!(!html.contains("role=\"switch\"") && !html.contains("aria-checked"), "{html}");
    }
}
