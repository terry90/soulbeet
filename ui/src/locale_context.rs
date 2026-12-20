//! Shared reactive locale state, platform locale detection, and Midnight Studio language pickers
//! used across Web (`dioxus-web`) and Desktop (`dioxus-desktop`).

use std::sync::atomic::{AtomicUsize, Ordering};

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, use_provide_i18n, Locale, Translator};

use crate::{
    find_selected_index, step_highlight_index, IconCheck, IconChevronDown, IconGlobe, SelectOption,
    StudioSelect,
};

/// `localStorage` key persisting the browser's explicit UI locale preference (`"en"`, `"fr"`, `"de"`, `"es"`, `"ru"`).
pub const LOCALE_STORAGE_KEY: &str = "soulbeet_locale";

const AUTO_VALUE: &str = "auto";
static NEXT_PICKER_ID: AtomicUsize = AtomicUsize::new(0);

/// Parses a POSIX locale environment variable (`LC_ALL`, `LC_MESSAGES`, `LANG`) such as
/// `"fr_FR.UTF-8"`, `"de_DE@euro"`, `"es_ES.UTF-8@euro"`, or `"ru_RU.UTF-8"` into a supported non-pseudo [`Locale`].
pub fn parse_posix_locale(raw: &str) -> Option<Locale> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_modifier = trimmed.split('@').next().unwrap_or("");
    let without_charset = without_modifier.split('.').next().unwrap_or("").trim();
    if without_charset.is_empty()
        || without_charset.eq_ignore_ascii_case("c")
        || without_charset.eq_ignore_ascii_case("posix")
    {
        return None;
    }
    let bcp47 = without_charset.replace('_', "-");
    Locale::from_bcp47(&bcp47).filter(|loc| !loc.is_pseudo())
}

/// Extracts a `?lang=...` locale override from a URL search string (e.g. `"?tab=general&lang=fr"`).
///
/// Supports all shipped locales (`en`, `fr`, `de`, `es`, `ru`, plus regional variants like `fr-CA`),
/// and in debug / `pseudo-locale` builds also accepts `pseudo` / `en-x-pseudo`.
pub fn parse_locale_from_query(search: &str) -> Option<Locale> {
    let query = search.strip_prefix('?').unwrap_or(search);
    for pair in query.split('&') {
        let mut parts = pair.splitn(2, '=');
        let key = parts.next()?.trim();
        if key != "lang" {
            continue;
        }
        let val = parts.next().unwrap_or("").trim();
        if let Some(loc) = Locale::from_bcp47(val) {
            return Some(loc);
        }
    }
    None
}

/// Detects the operating system or browser preferred [`Locale`], falling back to [`Locale::En`].
///
/// On native targets this inspects `LC_ALL`, `LC_MESSAGES`, and `LANG` via `std::env::var` only
/// and NEVER calls C `setlocale()` so `libmpv`'s `LC_NUMERIC=C` invariant stays intact.
#[cfg(target_arch = "wasm32")]
pub fn detect_system_locale() -> Locale {
    let Some(window) = web_sys::window() else {
        return Locale::En;
    };
    let navigator = window.navigator();
    let languages = navigator.languages();
    for idx in 0..languages.length() {
        if let Some(tag) = languages.get(idx).as_string() {
            if let Some(loc) = Locale::from_bcp47(&tag).filter(|l| !l.is_pseudo()) {
                return loc;
            }
        }
    }
    if let Some(lang) = navigator.language() {
        if let Some(loc) = Locale::from_bcp47(&lang).filter(|l| !l.is_pseudo()) {
            return loc;
        }
    }
    Locale::En
}

/// Detects the operating system or browser preferred [`Locale`], falling back to [`Locale::En`].
///
/// Reads `LC_ALL`, `LC_MESSAGES`, and `LANG` via `std::env::var` without ever calling `setlocale()`.
#[cfg(not(target_arch = "wasm32"))]
pub fn detect_system_locale() -> Locale {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(raw) = std::env::var(var) {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(loc) = parse_posix_locale(trimmed) {
                return loc;
            }
            let base = trimmed.split(['.', '@']).next().unwrap_or("");
            if base.eq_ignore_ascii_case("c") || base.eq_ignore_ascii_case("posix") {
                return Locale::En;
            }
        }
    }
    Locale::En
}

/// Reads a `?lang=...` query override from `window.location.search` on WASM (`None` on native).
pub fn parse_locale_query_param() -> Option<Locale> {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.location().search().ok())
            .and_then(|search| parse_locale_from_query(&search))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

/// Reads the persisted non-pseudo locale tag from browser `localStorage` (`None` on native).
pub fn read_stored_locale() -> Option<Locale> {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(LOCALE_STORAGE_KEY).ok().flatten())
            .as_deref()
            .and_then(Locale::from_bcp47)
            .filter(|loc| !loc.is_pseudo())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

/// Persists an explicit non-pseudo locale preference to browser `localStorage`, or removes the
/// key when `pref` is `None` (Auto/System). Never persists dev-only pseudo-localization.
pub fn write_stored_locale(pref: Option<Locale>) {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(loc) = pref {
            if loc.is_pseudo() {
                return;
            }
            if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten())
            {
                let _ = storage.set_item(LOCALE_STORAGE_KEY, loc.bcp47());
            }
        } else {
            clear_stored_locale();
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = pref;
    }
}

/// Removes any persisted browser locale preference from `localStorage`.
pub fn clear_stored_locale() {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.remove_item(LOCALE_STORAGE_KEY);
        }
    }
}

/// Reactive locale state provided by [`LocaleProvider`].
///
/// `locale` is the exact `Signal<Locale>` registered via `soulbeet_i18n::use_provide_i18n`,
/// so every component calling [`use_i18n`] subscribes automatically.
#[derive(Clone, Copy, Debug)]
pub struct LocaleContext {
    /// Active resolved UI locale (`en`, `fr`, `de`, `es`, `ru`, or dev `Pseudo`).
    pub locale: Signal<Locale>,
    /// User's explicit persisted preference (`None` = Auto/System, never `Pseudo`).
    pub preference: Signal<Option<Locale>>,
}

impl LocaleContext {
    /// Resolves the effective runtime [`Locale`] from an optional user preference and a detected
    /// system locale, ignoring any pseudo-locale preference.
    pub fn resolve_effective(pref: Option<Locale>, system: Locale) -> Locale {
        match pref {
            Some(loc) if !loc.is_pseudo() => loc,
            _ => {
                if system.is_pseudo() {
                    Locale::En
                } else {
                    system
                }
            }
        }
    }

    /// Sets the user's explicit preference (`None` = Auto/System) and immediately updates the
    /// active `locale` signal. Dev-only pseudo-locale values are ignored here; use [`Self::set_override`].
    pub fn set_preference(&mut self, pref: Option<Locale>) {
        let sanitized = pref.filter(|loc| !loc.is_pseudo());
        self.preference.set(sanitized);
        let effective = Self::resolve_effective(sanitized, detect_system_locale());
        self.locale.set(effective);
    }

    /// Forces an active runtime [`Locale`] override (such as `?lang=pseudo` or the dev Pseudo toggle)
    /// without mutating the user's persisted `preference`.
    pub fn set_override(&mut self, loc: Locale) {
        self.locale.set(loc);
    }
}

/// Accesses the [`LocaleContext`] provided by an ancestor [`LocaleProvider`].
pub fn use_locale_context() -> LocaleContext {
    use_context::<LocaleContext>()
}

/// Optionally accesses the [`LocaleContext`] when mounted inside a [`LocaleProvider`].
pub fn try_use_locale_context() -> Option<LocaleContext> {
    try_use_context::<LocaleContext>()
}

/// Provides both `soulbeet_i18n`'s `Signal<Locale>` and [`LocaleContext`] to descendant components.
#[component]
pub fn LocaleProvider(
    initial_locale: Locale,
    initial_preference: Option<Locale>,
    children: Element,
) -> Element {
    let locale = use_provide_i18n(initial_locale);
    let preference = use_signal(|| initial_preference.filter(|loc| !loc.is_pseudo()));
    use_context_provider(|| LocaleContext { locale, preference });

    rsx! { {children} }
}

fn selected_option_value(active: Locale, preference: Option<Locale>) -> String {
    if active.is_pseudo() {
        active.bcp47().to_string()
    } else if let Some(pref) = preference {
        pref.bcp47().to_string()
    } else {
        AUTO_VALUE.to_string()
    }
}

fn build_language_options(t: Translator) -> Vec<SelectOption> {
    let mut options = Vec::with_capacity(Locale::ALL.len() + 1);
    options.push(
        SelectOption::new(AUTO_VALUE, t.settings_language_auto())
            .with_description(detect_system_locale().native_name()),
    );
    for &loc in Locale::selectable() {
        options.push(SelectOption::new(loc.bcp47(), loc.native_name()));
    }
    if let Some(pseudo) = Locale::ALL.iter().copied().find(|loc| loc.is_pseudo()) {
        options.push(SelectOption::new(
            pseudo.bcp47(),
            t.settings_language_pseudo(),
        ));
    }
    options
}

fn parse_selection_value(raw: &str) -> Option<Locale> {
    if raw == AUTO_VALUE {
        None
    } else {
        Locale::from_bcp47(raw)
    }
}

fn apply_locale_selection(ctx: Option<LocaleContext>, choice: Option<Locale>) {
    let Some(mut ctx) = ctx else {
        return;
    };
    match choice {
        Some(loc) if loc.is_pseudo() => ctx.set_override(loc),
        other => ctx.set_preference(other),
    }
}

/// Midnight Studio language selector row for Web & Desktop Settings screens.
///
/// Updates [`LocaleContext`] immediately on change and emits `on_select` with:
/// - `None` for Auto (System)
/// - `Some(Locale)` for an explicit language (`en`, `fr`, `de`, `es`, `ru`) or dev-only `Locale::Pseudo`
#[component]
pub fn LanguageSelector(
    #[props(default = "settings-language-select".to_string(), into)] id: String,
    #[props(default)] scope: Option<&'static str>,
    #[props(default)] disabled: bool,
    #[props(default)] on_select: Option<EventHandler<Option<Locale>>>,
) -> Element {
    let t = use_i18n();
    let locale_ctx = try_use_locale_context();
    let active = locale_ctx.map(|ctx| (ctx.locale)()).unwrap_or(t.locale());
    let pref = locale_ctx.and_then(|ctx| (ctx.preference)());

    let current_value = selected_option_value(active, pref);
    let options = build_language_options(t);
    let label = t.settings_language_label();
    let description = scope.unwrap_or_else(|| t.settings_language_description());

    rsx! {
        div { class: "flex flex-col sm:flex-row sm:items-center justify-between gap-3 sm:gap-5",
            div { class: "min-w-0 flex-1 space-y-1",
                label {
                    r#for: "{id}",
                    class: "block text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                    "{label}"
                }
                p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                    "{description}"
                }
            }
            StudioSelect {
                id: id.clone(),
                aria_label: label,
                value: current_value,
                options,
                disabled,
                align_right: true,
                class: "w-full sm:w-64 shrink-0",
                on_change: move |val: String| {
                    let choice = parse_selection_value(&val);
                    apply_locale_selection(locale_ctx, choice);
                    if let Some(handler) = on_select {
                        handler.call(choice);
                    }
                },
            }
        }
    }
}

/// Compact globe-pill language picker for unauthenticated surfaces (Web Login & Desktop Setup).
#[component]
pub fn CompactLanguagePicker(
    #[props(default)] open_upward: bool,
    #[props(default)] align_right: bool,
    #[props(default)] disabled: bool,
    #[props(default)] on_select: Option<EventHandler<Option<Locale>>>,
    #[props(default, into)] class: String,
) -> Element {
    let base_id = use_hook(|| {
        format!(
            "compact-lang-picker-{}",
            NEXT_PICKER_ID.fetch_add(1, Ordering::Relaxed)
        )
    });
    let mut open = use_signal(|| false);
    let mut highlighted_idx = use_signal(|| 0usize);

    let t = use_i18n();
    let locale_ctx = try_use_locale_context();
    let active = locale_ctx.map(|ctx| (ctx.locale)()).unwrap_or(t.locale());
    let pref = locale_ctx.and_then(|ctx| (ctx.preference)());

    let current_value = selected_option_value(active, pref);
    let options = build_language_options(t);
    let total_options = options.len();
    let is_open = open() && !disabled && total_options > 0;
    let selected_idx = find_selected_index(&options, &current_value);
    let clamped_highlight = if total_options == 0 {
        0
    } else {
        highlighted_idx().min(total_options - 1)
    };

    let listbox_id = format!("{base_id}-listbox");
    let active_descendant = if is_open && total_options > 0 {
        Some(format!("{base_id}-opt-{clamped_highlight}"))
    } else {
        None
    };

    let trigger_label = active.native_name();

    let popover_pos = match (open_upward, align_right) {
        (true, true) => "right-0 bottom-full mb-1.5",
        (true, false) => "left-1/2 -translate-x-1/2 bottom-full mb-1.5",
        (false, true) => "right-0 top-full mt-1.5",
        (false, false) => "left-1/2 -translate-x-1/2 top-full mt-1.5",
    };

    let chevron_cls = if is_open {
        "text-beet-text-primary rotate-180 transition-transform duration-150"
    } else {
        "text-beet-text-tertiary transition-transform duration-150"
    };

    let options_for_key = options.clone();
    let current_for_key = current_value.clone();
    let aria_label = t.settings_language_label();

    rsx! {
        div {
            class: if class.is_empty() {
                "relative inline-block".to_string()
            } else {
                format!("relative inline-block {class}")
            },
            onkeydown: move |evt: KeyboardEvent| {
                if disabled || options_for_key.is_empty() {
                    return;
                }
                let currently_open = open();
                let len = options_for_key.len();
                let cur = highlighted_idx().min(len - 1);

                match evt.key() {
                    Key::ArrowDown => {
                        evt.prevent_default();
                        evt.stop_propagation();
                        if currently_open {
                            highlighted_idx.set(step_highlight_index(cur, len, 1));
                        } else {
                            highlighted_idx.set(
                                find_selected_index(&options_for_key, &current_for_key)
                                    .unwrap_or(0),
                            );
                            open.set(true);
                        }
                    }
                    Key::ArrowUp => {
                        evt.prevent_default();
                        evt.stop_propagation();
                        if currently_open {
                            highlighted_idx.set(step_highlight_index(cur, len, -1));
                        } else {
                            highlighted_idx.set(
                                find_selected_index(&options_for_key, &current_for_key)
                                    .unwrap_or(len - 1),
                            );
                            open.set(true);
                        }
                    }
                    Key::Home if currently_open => {
                        evt.prevent_default();
                        evt.stop_propagation();
                        highlighted_idx.set(0);
                    }
                    Key::End if currently_open => {
                        evt.prevent_default();
                        evt.stop_propagation();
                        highlighted_idx.set(len - 1);
                    }
                    Key::Enter => {
                        evt.prevent_default();
                        evt.stop_propagation();
                        if currently_open {
                            if let Some(opt) = options_for_key.get(cur) {
                                if opt.value != current_for_key {
                                    let choice = parse_selection_value(&opt.value);
                                    apply_locale_selection(locale_ctx, choice);
                                    if let Some(handler) = on_select {
                                        handler.call(choice);
                                    }
                                }
                            }
                            open.set(false);
                        } else {
                            highlighted_idx.set(
                                find_selected_index(&options_for_key, &current_for_key)
                                    .unwrap_or(0),
                            );
                            open.set(true);
                        }
                    }
                    Key::Character(ref s) if s == " " => {
                        evt.prevent_default();
                        evt.stop_propagation();
                        if currently_open {
                            if let Some(opt) = options_for_key.get(cur) {
                                if opt.value != current_for_key {
                                    let choice = parse_selection_value(&opt.value);
                                    apply_locale_selection(locale_ctx, choice);
                                    if let Some(handler) = on_select {
                                        handler.call(choice);
                                    }
                                }
                            }
                            open.set(false);
                        } else {
                            highlighted_idx.set(
                                find_selected_index(&options_for_key, &current_for_key)
                                    .unwrap_or(0),
                            );
                            open.set(true);
                        }
                    }
                    Key::Escape if currently_open => {
                        evt.prevent_default();
                        evt.stop_propagation();
                        open.set(false);
                    }
                    Key::Tab if currently_open => {
                        open.set(false);
                    }
                    _ => {}
                }
            },

            button {
                r#type: "button",
                role: "combobox",
                aria_haspopup: "listbox",
                aria_expanded: if is_open { "true" } else { "false" },
                aria_controls: is_open.then(|| listbox_id.clone()),
                aria_activedescendant: active_descendant,
                aria_label: "{aria_label}",
                disabled,
                class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-[36px] sm:h-9 px-3 rounded-full bg-beet-surface-low border border-beet-border-subtle hover:border-beet-border-default hover:bg-beet-surface text-[12.5px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                onclick: move |evt: MouseEvent| {
                    evt.stop_propagation();
                    if disabled || total_options == 0 {
                        return;
                    }
                    if open() {
                        open.set(false);
                    } else {
                        highlighted_idx.set(selected_idx.unwrap_or(0));
                        open.set(true);
                    }
                },
                IconGlobe { size: 14, class: "text-beet-text-tertiary shrink-0".to_string() }
                span { class: "whitespace-nowrap", "{trigger_label}" }
                IconChevronDown { size: 13, class: chevron_cls.to_string() }
            }

            if is_open {
                div {
                    class: "fixed inset-0 z-40",
                    aria_hidden: "true",
                    onclick: move |evt: MouseEvent| {
                        evt.prevent_default();
                        evt.stop_propagation();
                        open.set(false);
                    },
                }

                div {
                    id: "{listbox_id}",
                    role: "listbox",
                    aria_label: "{aria_label}",
                    class: "absolute {popover_pos} z-50 min-w-[200px] w-max max-w-[min(18rem,calc(100vw-2rem))] max-h-64 overflow-y-auto studio-scrollbar rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-2xl p-1.5 space-y-0.5",
                    onclick: move |evt: MouseEvent| evt.stop_propagation(),

                    for (idx, opt) in options.iter().enumerate() {
                        {
                            let is_selected = opt.value == current_value;
                            let is_highlighted = idx == clamped_highlight;
                            let opt_id = format!("{base_id}-opt-{idx}");
                            let opt_value = opt.value.clone();
                            let cur_val = current_value.clone();
                            let row_cls = match (is_selected, is_highlighted) {
                                (true, true) => "bg-beet-leaf-surface text-beet-text-primary border-beet-leaf-solid/45",
                                (true, false) => "bg-beet-leaf-surface text-beet-text-primary border-beet-leaf-solid/25",
                                (false, true) => "bg-beet-surface-highest text-beet-text-primary border-transparent",
                                (false, false) => "bg-transparent text-beet-text-secondary border-transparent hover:bg-beet-surface-highest hover:text-beet-text-primary",
                            };

                            rsx! {
                                button {
                                    key: "{opt.value}",
                                    id: "{opt_id}",
                                    r#type: "button",
                                    role: "option",
                                    tabindex: "-1",
                                    aria_selected: if is_selected { "true" } else { "false" },
                                    class: "w-full min-h-[44px] sm:min-h-0 flex items-center justify-between gap-3 px-3 py-2 rounded-[8px] border text-left transition-colors duration-100 cursor-pointer {row_cls}",
                                    onmousedown: move |evt: MouseEvent| evt.prevent_default(),
                                    onmouseenter: move |_| highlighted_idx.set(idx),
                                    onclick: move |evt: MouseEvent| {
                                        evt.stop_propagation();
                                        if opt_value != cur_val {
                                            let choice = parse_selection_value(&opt_value);
                                            apply_locale_selection(locale_ctx, choice);
                                            if let Some(handler) = on_select {
                                                handler.call(choice);
                                            }
                                        }
                                        open.set(false);
                                    },
                                    div { class: "min-w-0 flex-1",
                                        span { class: "block text-[13px] font-medium leading-snug whitespace-nowrap truncate",
                                            "{opt.label}"
                                        }
                                        if let Some(desc) = opt.description.as_deref() {
                                            span { class: "block text-[11px] text-beet-text-tertiary leading-snug mt-0.5",
                                                "{desc}"
                                            }
                                        }
                                    }
                                    span { class: "w-4 h-4 flex items-center justify-center shrink-0",
                                        if is_selected {
                                            IconCheck {
                                                size: 14,
                                                class: "text-beet-leaf-text".to_string(),
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;
    use crate::components::simple::{click, click_and_find, listeners};

    #[test]
    fn parse_posix_locale_strips_encoding_and_modifiers() {
        assert_eq!(parse_posix_locale("fr_FR.UTF-8"), Some(Locale::Fr));
        assert_eq!(parse_posix_locale("de_DE@euro"), Some(Locale::De));
        assert_eq!(parse_posix_locale("es_MX.UTF-8@modern"), Some(Locale::Es));
        assert_eq!(parse_posix_locale("ru_RU.UTF-8"), Some(Locale::Ru));
        assert_eq!(parse_posix_locale("en_GB"), Some(Locale::En));
        assert_eq!(parse_posix_locale("C"), None);
        assert_eq!(parse_posix_locale("C.UTF-8"), None);
        assert_eq!(parse_posix_locale("POSIX"), None);
        assert_eq!(parse_posix_locale("ja_JP.UTF-8"), None);
        assert_eq!(parse_posix_locale("pseudo"), None);
        assert_eq!(parse_posix_locale("en-x-pseudo"), None);
        assert_eq!(parse_posix_locale(""), None);
    }

    #[test]
    fn parse_locale_from_query_supports_shipped_and_debug_pseudo() {
        assert_eq!(parse_locale_from_query("?lang=fr"), Some(Locale::Fr));
        assert_eq!(
            parse_locale_from_query("?tab=general&lang=de-AT&foo=bar"),
            Some(Locale::De)
        );
        assert_eq!(parse_locale_from_query("lang=es"), Some(Locale::Es));
        assert_eq!(parse_locale_from_query("?lang=ru"), Some(Locale::Ru));
        assert_eq!(parse_locale_from_query("?lang=ja"), None);
        assert_eq!(parse_locale_from_query("?tab=general"), None);

        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        {
            assert_eq!(parse_locale_from_query("?lang=pseudo"), Some(Locale::Pseudo));
            assert_eq!(
                parse_locale_from_query("?lang=en-x-pseudo"),
                Some(Locale::Pseudo)
            );
        }
    }

    #[test]
    fn resolve_effective_respects_preference_and_rejects_pseudo_preference() {
        assert_eq!(
            LocaleContext::resolve_effective(Some(Locale::Fr), Locale::En),
            Locale::Fr
        );
        assert_eq!(
            LocaleContext::resolve_effective(None, Locale::De),
            Locale::De
        );

        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        {
            assert_eq!(
                LocaleContext::resolve_effective(Some(Locale::Pseudo), Locale::Es),
                Locale::Es
            );
            assert_eq!(
                LocaleContext::resolve_effective(None, Locale::Pseudo),
                Locale::En
            );
        }
    }

    #[test]
    fn language_selector_updates_i18n_context_and_emits_choices() {
        let emitted: Rc<RefCell<Vec<Option<Locale>>>> = Rc::new(RefCell::new(Vec::new()));
        let emitted_prop = emitted.clone();

        #[component]
        fn Probe() -> Element {
            let t = use_i18n();
            rsx! {
                span { id: "probe-title", "{t.settings_title()}" }
            }
        }

        let mut dom = VirtualDom::new_with_props(
            |emitted: Rc<RefCell<Vec<Option<Locale>>>>| {
                rsx! {
                    LocaleProvider {
                        initial_locale: Locale::En,
                        initial_preference: None,
                        Probe {}
                        LanguageSelector {
                            on_select: move |choice| emitted.borrow_mut().push(choice),
                        }
                    }
                }
            },
            emitted_prop,
        );

        let initial_clicks = listeners(&mut dom, "click");
        assert_eq!(initial_clicks.len(), 1);
        let before = dioxus_ssr::render(&dom);
        assert!(before.contains("Settings"), "{before}");
        assert!(before.contains("Display language"), "{before}");

        // Open selector and pick Français (index 2 in options: Auto=0, English=1, Français=2).
        let opened = click_and_find(&mut dom, initial_clicks[0], "click");
        // Opened clicks: backdrop(0), listbox(1), Auto(2), En(3), Fr(4), De(5), Es(6), Ru(7), [Pseudo(8)].
        click(&mut dom, opened[4]);

        let after_fr = dioxus_ssr::render(&dom);
        assert!(after_fr.contains("Paramètres"), "{after_fr}");
        assert!(after_fr.contains("Langue d&#39;affichage"), "{after_fr}");
        assert_eq!(*emitted.borrow(), vec![Some(Locale::Fr)]);
    }

    #[test]
    fn compact_language_picker_renders_and_switches_locale() {
        let emitted: Rc<RefCell<Vec<Option<Locale>>>> = Rc::new(RefCell::new(Vec::new()));
        let emitted_prop = emitted.clone();

        let mut dom = VirtualDom::new_with_props(
            |emitted: Rc<RefCell<Vec<Option<Locale>>>>| {
                rsx! {
                    LocaleProvider {
                        initial_locale: Locale::En,
                        initial_preference: Some(Locale::En),
                        CompactLanguagePicker {
                            open_upward: true,
                            on_select: move |choice| emitted.borrow_mut().push(choice),
                        }
                    }
                }
            },
            emitted_prop,
        );

        let triggers = listeners(&mut dom, "click");
        assert_eq!(triggers.len(), 1);
        let opened = click_and_find(&mut dom, triggers[0], "click");
        // Pick Deutsch (Auto=2, En=3, Fr=4, De=5).
        click(&mut dom, opened[5]);

        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Deutsch"), "{html}");
        assert_eq!(*emitted.borrow(), vec![Some(Locale::De)]);
    }
}
