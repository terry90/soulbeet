use dioxus::prelude::*;

#[derive(Clone, PartialEq, Props)]
pub struct Props {
    is_selected: bool,
}

#[component]
pub fn Checkbox(props: Props) -> Element {
    rsx! {
      div {
        class: "w-[20px] h-[20px] shrink-0 border rounded-[6px] flex items-center justify-center transition-colors duration-200",
        class: if props.is_selected { "border-beet-leaf-solid bg-beet-leaf-solid text-beet-leaf-ink" } else { "border-beet-border-strong bg-transparent" },
        if props.is_selected {
          svg {
            class: "w-[12px] h-[12px]",
            fill: "none",
            stroke: "currentColor",
            view_box: "0 0 24 24",
            path {
              stroke_linecap: "round",
              stroke_linejoin: "round",
              stroke_width: "4",
              d: "M5 13l4 4L19 7",
            }
          }
        }
      }
    }
}
