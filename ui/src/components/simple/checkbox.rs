use dioxus::prelude::*;

/// Only its look: the row around it is what is pressed.
#[component]
pub fn Checkbox(
    is_selected: bool,
    /// Some of what it stands for is selected.
    #[props(default)]
    is_mixed: bool,
) -> Element {
    let filled = is_selected || is_mixed;
    rsx! {
      div {
        class: "w-[20px] h-[20px] shrink-0 border-[1.5px] rounded-[6px] flex items-center justify-center transition-colors duration-200",
        class: if filled { "border-beet-leaf-solid bg-beet-leaf-solid text-beet-leaf-ink" } else { "border-beet-text-tertiary bg-transparent" },
        if filled {
          svg {
            class: "w-[14px] h-[14px]",
            fill: "none",
            stroke: "currentColor",
            view_box: "0 0 24 24",
            path {
              stroke_linecap: "round",
              stroke_linejoin: "round",
              stroke_width: "4",
              d: if is_mixed { "M6 12h12" } else { "M5 13l4 4L19 7" },
            }
          }
        }
      }
    }
}
