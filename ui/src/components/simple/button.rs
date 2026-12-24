use dioxus::prelude::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonVariant {
    #[default]
    Primary,
    Secondary,
    Accent,
    Ghost,
    Danger,
    DangerSolid,
    KeepSoft,
    /// The one thing something waits for its listener to do.
    Gold,
    /// What comes next, before it can be done.
    NotYet,
}

impl ButtonVariant {
    pub fn classes(self) -> &'static str {
        match self {
            ButtonVariant::Primary => {
                "bg-beet-leaf-solid text-beet-leaf-ink font-semibold hover:brightness-105 active:scale-[0.98]"
            }
            ButtonVariant::Secondary => {
                "bg-beet-surface-high border border-beet-border-default text-beet-text-primary font-medium hover:bg-beet-surface-highest hover:border-beet-border-strong"
            }
            ButtonVariant::Accent => {
                "bg-beet-accent-surface border border-beet-accent-solid/45 text-beet-accent-text font-semibold hover:bg-beet-accent-solid hover:text-beet-text-primary"
            }
            ButtonVariant::Ghost => {
                "bg-transparent text-beet-text-secondary font-medium hover:bg-beet-surface-high hover:text-beet-text-primary"
            }
            ButtonVariant::Danger => {
                "bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text font-semibold hover:bg-beet-crimson-solid hover:text-beet-text-primary active:scale-[0.98]"
            }
            ButtonVariant::DangerSolid => {
                "bg-beet-crimson-solid text-beet-text-primary font-semibold hover:brightness-110 active:scale-[0.98]"
            }
            ButtonVariant::KeepSoft => {
                "bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text font-semibold hover:bg-beet-leaf-solid hover:text-beet-leaf-ink active:scale-[0.98]"
            }
            ButtonVariant::Gold => {
                "bg-beet-gold border border-transparent text-beet-sunken font-semibold hover:brightness-105 active:scale-[0.98]"
            }
            ButtonVariant::NotYet => {
                "bg-beet-surface-high border border-transparent text-beet-text-tertiary font-semibold"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonSize {
    Sm,
    #[default]
    Md,
    Lg,
    IconSm,
    IconMd,
    IconLg,
}

impl ButtonSize {
    pub fn classes(self) -> &'static str {
        match self {
            ButtonSize::Sm => "min-h-[36px] h-9 px-3 text-[12px] gap-1.5",
            ButtonSize::Md => "min-h-[40px] h-10 px-4 text-[14px] gap-2",
            ButtonSize::Lg => "min-h-[44px] h-11 px-5 text-[14px] gap-2",
            ButtonSize::IconSm => "min-w-[36px] min-h-[36px] w-9 h-9 p-0",
            ButtonSize::IconMd => "min-w-[40px] min-h-[40px] w-10 h-10 p-0",
            ButtonSize::IconLg => "min-w-[44px] min-h-[44px] w-11 h-11 p-0",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ButtonShape {
    #[default]
    Rounded,
    Pill,
}

impl ButtonShape {
    pub fn classes(self) -> &'static str {
        match self {
            ButtonShape::Rounded => "rounded-[8px]",
            ButtonShape::Pill => "rounded-full",
        }
    }
}

const BASE_BUTTON_CLASSES: &str = "inline-flex items-center justify-center transition-[color,background-color,border-color,filter,transform] duration-150";

/// Returns the canonical Studio button utility classes for the requested variant, size, and shape.
pub fn button_classes(variant: ButtonVariant, size: ButtonSize, shape: ButtonShape) -> String {
    format!(
        "{BASE_BUTTON_CLASSES} cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none {} {} {}",
        variant.classes(),
        size.classes(),
        shape.classes(),
    )
}

#[derive(Props, Clone, PartialEq)]
pub struct Props {
    children: Element,
    /// Leave out for a submit button, whose form handles the press.
    #[props(optional)]
    onclick: Option<EventHandler<MouseEvent>>,
    #[props(optional, default)]
    variant: ButtonVariant,
    #[props(optional, default)]
    size: ButtonSize,
    #[props(optional, default)]
    shape: ButtonShape,
    #[props(optional, default)]
    disabled: bool,
    /// Submits the form it is in.
    #[props(optional, default)]
    submit: bool,
    /// The action it started is under way: disabled, with wait cursor and non-dimmed busy state.
    #[props(optional, default)]
    busy: bool,
    #[props(default, into)]
    aria_label: Option<String>,
    #[props(default, into)]
    title: Option<String>,
    #[props(optional, into)]
    class: String,
}

#[component]
pub fn Button(props: Props) -> Element {
    let disabled = props.disabled || props.busy;
    let base_classes = if props.busy {
        format!(
            "{BASE_BUTTON_CLASSES} opacity-80 cursor-wait pointer-events-none {} {} {}",
            props.variant.classes(),
            props.size.classes(),
            props.shape.classes(),
        )
    } else {
        button_classes(props.variant, props.size, props.shape)
    };
    let class = if props.class.is_empty() {
        base_classes
    } else {
        format!("{base_classes} {}", props.class)
    };
    let onclick = props.onclick;

    rsx! {
        button {
            class,
            // Preserves the `search_bar.rs` unit-test selector without applying legacy `.retro-btn` CSS.
            "data-button": (props.variant == ButtonVariant::Primary).then_some("retro-btn"),
            r#type: if props.submit { "submit" } else { "button" },
            aria_label: props.aria_label,
            title: props.title,
            aria_busy: props.busy.then_some("true"),
            onclick: move |evt| {
                if let (false, Some(onclick)) = (disabled, onclick) {
                    onclick.call(evt)
                }
            },
            disabled,
            {props.children}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_classes_covers_all_variants_sizes_and_shapes() {
        let variants = [
            (ButtonVariant::Primary, "bg-beet-leaf-solid"),
            (ButtonVariant::Secondary, "bg-beet-surface-high"),
            (ButtonVariant::Accent, "bg-beet-accent-surface"),
            (ButtonVariant::Ghost, "bg-transparent"),
            (ButtonVariant::Danger, "bg-beet-crimson-surface"),
            (ButtonVariant::DangerSolid, "bg-beet-crimson-solid"),
            (ButtonVariant::KeepSoft, "bg-beet-leaf-surface"),
            (ButtonVariant::Gold, "bg-beet-gold border border-transparent"),
            (ButtonVariant::NotYet, "bg-beet-surface-high border border-transparent"),
        ];
        for (variant, expected) in variants {
            let cls = button_classes(variant, ButtonSize::Md, ButtonShape::Rounded);
            assert!(cls.contains(expected), "{variant:?}: {cls}");
            assert!(cls.contains("disabled:opacity-50"), "{variant:?}: {cls}");
            assert!(
                cls.contains("disabled:cursor-not-allowed"),
                "{variant:?}: {cls}"
            );
            assert!(
                !cls.contains("focus-visible:outline-none"),
                "should rely on global focus ring: {cls}"
            );
        }

        let sizes = [
            (ButtonSize::Sm, "min-h-[36px] h-9 px-3 text-[12px] gap-1.5"),
            (ButtonSize::Md, "min-h-[40px] h-10 px-4 text-[14px] gap-2"),
            (ButtonSize::Lg, "min-h-[44px] h-11 px-5 text-[14px] gap-2"),
            (
                ButtonSize::IconSm,
                "min-w-[36px] min-h-[36px] w-9 h-9 p-0",
            ),
            (
                ButtonSize::IconMd,
                "min-w-[40px] min-h-[40px] w-10 h-10 p-0",
            ),
            (
                ButtonSize::IconLg,
                "min-w-[44px] min-h-[44px] w-11 h-11 p-0",
            ),
        ];
        for (size, expected) in sizes {
            let cls = button_classes(ButtonVariant::Primary, size, ButtonShape::Rounded);
            assert!(cls.contains(expected), "{size:?}: {cls}");
        }

        assert!(button_classes(
            ButtonVariant::Primary,
            ButtonSize::Md,
            ButtonShape::Rounded
        )
        .contains("rounded-[8px]"));
        assert!(button_classes(
            ButtonVariant::Primary,
            ButtonSize::Md,
            ButtonShape::Pill
        )
        .contains("rounded-full"));
    }

    #[test]
    fn button_renders_busy_and_accessibility_attributes() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                Button {
                    variant: ButtonVariant::DangerSolid,
                    size: ButtonSize::Sm,
                    shape: ButtonShape::Pill,
                    busy: true,
                    aria_label: "Deleting track",
                    title: "Please wait",
                    "Deleting"
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("type=\"button\""), "{html}");
        assert!(html.contains("disabled=true"), "{html}");
        assert!(html.contains("aria-busy=\"true\""), "{html}");
        assert!(html.contains("aria-label=\"Deleting track\""), "{html}");
        assert!(html.contains("title=\"Please wait\""), "{html}");
        assert!(html.contains("cursor-wait"), "{html}");
        assert!(html.contains("opacity-80"), "{html}");
        assert!(html.contains("bg-beet-crimson-solid"), "{html}");
        assert!(html.contains("rounded-full"), "{html}");
        assert!(!html.contains("data-button"), "{html}");
    }
}
