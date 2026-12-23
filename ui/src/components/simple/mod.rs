mod button;
mod changing_words;
mod checkbox;
mod chevron;
mod disclosure;
mod list_message;
mod press_place;
mod row_action;
mod show_whole;
#[cfg(test)]
mod testing;
mod text_input;

pub use button::{button_classes, Button, ButtonShape, ButtonSize, ButtonVariant};
pub use changing_words::ChangingWords;
pub use checkbox::Checkbox;
pub use chevron::Chevron;
#[cfg(test)]
pub(crate) use disclosure::ToggleDriver;
pub use disclosure::{use_open_handler, Disclosure, DisclosureLook};
pub use list_message::ListMessage;
pub use press_place::{use_press_place, PressPlace};
pub use row_action::{RowAction, RowActionVariant};
pub use show_whole::show_whole;
#[cfg(test)]
pub(crate) use testing::{
    change, click, click_and_find, click_later, focus_into, listeners, listening_to, mount,
    opening_tag, press_escape, resize, settle, settle_and_find, settle_to_vec, submit_form,
    type_text,
};
pub use text_input::{submitted_text, Autofill, FieldKind, FieldLook, TextInput, FIELD_CLASS};

/// What a small control looks like when it has keyboard focus.
pub const FOCUS_RING: &str =
    "focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-beet-leaf";
