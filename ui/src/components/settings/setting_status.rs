//! What became of a changed setting, in a place that was there before.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{IconAlertCircle, IconLoader};

/// One line, 24 high. Where it is narrow the words give way to the sign beside them and are only
/// read aloud, Retry never does.
#[component]
pub fn SettingStatus(
    #[props(default)] saving: bool,
    /// Said aloud only. The switch shows it.
    #[props(default)]
    saved: bool,
    /// Short words for what went wrong.
    #[props(default)]
    problem: Option<String>,
    /// Why, for whoever has the room or asks.
    #[props(default)]
    reason: String,
    #[props(default)] on_retry: Option<EventHandler<()>>,
    /// What Retry asks for again, if it switches the deletion of files. See `deletion_press`.
    #[props(default)]
    starts_deletion: Option<bool>,
    #[props(default = "justify-end")] align: &'static str,
) -> Element {
    let t = use_i18n();
    let shown = saving || problem.is_some();
    rsx! {
        div { class: "@container min-w-0",
            div {
                "data-status": shown.then_some("shown"),
                class: "flex h-[24px] items-center gap-[8px] text-[13px] leading-[18px] {align}",
                span { role: "status", class: "sr-only",
                    if saving {
                        "{t.settings_common_saving()}"
                    } else if saved {
                        "{t.settings_saved()}"
                    }
                }
                if saving {
                    IconLoader { size: 16 }
                    span {
                        aria_hidden: "true",
                        class: "whitespace-nowrap text-beet-text-secondary @max-[150px]:hidden",
                        "{t.settings_common_saving()}"
                    }
                } else if let Some(problem) = problem {
                    div { role: "alert", title: "{reason}", class: "flex min-w-0 items-center gap-[6px] text-beet-crimson-text",
                        IconAlertCircle { size: 16, class: "shrink-0" }
                        // With the reason two lines, as high as Retry beside them.
                        p { class: "min-w-0 leading-[16px] line-clamp-2 @max-[560px]:line-clamp-1 @max-[190px]:sr-only",
                            "{problem} "
                            span { class: "text-beet-text-secondary @max-[560px]:sr-only", "{reason}" }
                        }
                    }
                    if let Some(retry) = on_retry {
                        button {
                            r#type: "button",
                            "data-starts-deletion": starts_deletion.map(|on| on.to_string()),
                            // 32 high for the eye, 44 for the finger, upwards where nothing is.
                            class: "relative shrink-0 h-[32px] px-[12px] rounded-full bg-beet-surface-high border border-beet-border-default text-[13px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest transition-colors duration-150 cursor-pointer before:absolute before:inset-x-0 before:-bottom-px before:h-[44px]",
                            onclick: move |_| retry.call(()),
                            "{t.errors_retry()}"
                        }
                    }
                }
            }
        }
    }
}
