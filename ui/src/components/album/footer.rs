use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::Button;

#[derive(Props, PartialEq, Clone)]
pub struct Props {
    is_selection_empty: bool,
    on_select: EventHandler,
}

#[component]
pub fn AlbumFooter(props: Props) -> Element {
    let t = use_i18n();
    rsx! {
      div { class: "p-4 border-t border-beet-border-subtle mt-auto",
        Button {
          class: "w-full",
          disabled: props.is_selection_empty,
          onclick: move |_| props.on_select.call(()),
          div { class: "flex items-center justify-center gap-2",
            svg {
              class: "w-4 h-4",
              fill: "none",
              stroke: "currentColor",
              view_box: "0 0 24 24",
              path {
                stroke_linecap: "round",
                stroke_linejoin: "round",
                stroke_width: "2",
                d: "M21 21l-6-6m2-5a7 7 0 11-14 0 7 7 0 0114 0z",
              }
            }
            "{t.modal_search_selected()}"
          }
        }
      }
    }
}
