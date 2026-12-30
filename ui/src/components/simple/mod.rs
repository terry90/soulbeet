mod button;
mod changing_words;
mod checkbox;
mod chevron;
mod choice_row;
mod disclosure;
mod list_message;
mod moved;
mod own_text;
mod own_width;
mod press_place;
mod row_action;
mod show_whole;
#[cfg(test)]
pub(crate) mod testing;
mod text_input;
mod text_tabs;
mod toggle;

pub use button::{button_classes, Button, ButtonShape, ButtonSize, ButtonVariant};
pub use changing_words::ChangingWords;
pub use checkbox::Checkbox;
pub use chevron::Chevron;
pub use choice_row::{Choice, ChoiceRow};
#[cfg(test)]
pub(crate) use disclosure::ToggleDriver;
pub use disclosure::{use_open_handler, Disclosure, DisclosureLook};
pub(crate) use list_message::{focus_script, ListRoom};
pub use list_message::{ListHint, ListMessage};
pub(crate) use moved::{use_moved, HELD};
pub use own_text::{use_own_text, KeptInput, KeptTextarea, OwnText};
pub(crate) use own_width::own_width;
#[cfg(test)]
pub(crate) use press_place::later;
pub use press_place::{use_held_ms, use_press_place, PressPlace};
pub use row_action::{RowAction, RowActionVariant};
pub use show_whole::show_whole;
#[cfg(test)]
pub(crate) use testing::{
    change, click, click_and_find, click_later, come_into_view, element_with, elements_with,
    fail_to_load, focus_in, focus_into, focus_out, give_focus, key_down, leave_view, listeners, listening_to,
    load, mount, opening_tag, press, press_escape, resize,
    seen, settle, settle_and_find, settle_to_vec, submit_form, type_text, type_words, Buttons,
};
pub use text_input::{submitted_text, Autofill, FieldKind, FieldLook, TextInput, FIELD_CLASS};
pub use text_tabs::{tab_after_key, TextTabs};
pub use toggle::Toggle;

/// What a small control looks like when it has keyboard focus.
pub const FOCUS_RING: &str =
    "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-beet-leaf";
