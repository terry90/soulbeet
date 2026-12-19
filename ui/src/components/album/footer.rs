use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{Button, IconSearch};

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
            IconSearch { size: 16, class: "w-4 h-4".to_string() }
            "{t.modal_search_selected()}"
          }
        }
      }
    }
}
