use dioxus::prelude::*;

use crate::{Locale, Translator};

/// Provide a reactive `Signal<Locale>` to descendant components and return it.
pub fn use_provide_i18n(initial: Locale) -> Signal<Locale> {
    use_context_provider(|| Signal::new(initial))
}

/// Read the active locale from Dioxus context, falling back to `Locale::En`.
pub fn use_i18n() -> Translator {
    let locale = try_use_context::<Signal<Locale>>()
        .map(|sig| sig())
        .unwrap_or(Locale::En);
    Translator(locale)
}

/// Access the underlying `Signal<Locale>` if provided by an ancestor component.
pub fn use_locale_signal() -> Option<Signal<Locale>> {
    try_use_context::<Signal<Locale>>()
}
