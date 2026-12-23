use api::{UpdateUserSettings, UserSettings};
use dioxus::prelude::*;

use super::panel::Messages;
use crate::{friendly_error, use_settings, Settings};

/// Inputs read confirmed values from Settings. Only editable drafts live in the form.
#[derive(Clone, Copy)]
pub(super) struct SettingSaver {
    settings: Settings,
    pub(super) busy: Signal<bool>,
    error: Signal<String>,
    saved: Signal<bool>,
}

pub(super) fn use_setting_saver() -> SettingSaver {
    SettingSaver {
        settings: use_settings(),
        busy: use_signal(|| false),
        error: use_signal(String::new),
        saved: use_signal(|| false),
    }
}

impl SettingSaver {
    pub(super) fn messages(self) -> Element {
        let t = crate::components::error_display::current_translator();
        rsx! {
            Messages { error: (self.error)() }
            span { role: "status", class: "sr-only",
                if (self.busy)() {
                    "{t.settings_common_saving()}"
                } else if (self.saved)() {
                    "{t.settings_saved()}"
                }
            }
        }
    }

    pub(super) fn clear(mut self) {
        self.error.set(String::new());
        self.saved.set(false);
    }

    pub(super) fn save(self, change: UpdateUserSettings) {
        self.save_with_callback(change, |_| {});
    }

    pub(super) fn save_with_callback(
        mut self,
        change: UpdateUserSettings,
        on_saved: impl FnOnce(UserSettings) + 'static,
    ) {
        if *self.busy.peek() {
            return;
        }
        self.clear();
        self.busy.set(true);
        let request = async move {
            let result = self.settings.update(change).await;
            self.finish(result, on_saved);
        };
        dioxus::core::Runtime::current().in_scope(self.busy.origin_scope(), || spawn(request));
    }

    fn finish(
        mut self,
        result: Result<UserSettings, ServerFnError>,
        on_saved: impl FnOnce(UserSettings),
    ) {
        self.busy.set(false);
        match result {
            Ok(settings) => {
                self.saved.set(true);
                on_saved(settings);
            }
            Err(error) => self.error.set(friendly_error(&error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_confirmed_save_clears_a_draft_and_notifies_the_player() {
        let mut dom = VirtualDom::new(|| {
            let state = use_signal(|| Some(UserSettings::default()));
            let loaded = use_signal(|| true);
            use_context_provider(|| Settings::new(state, loaded));
            let saver = use_setting_saver();
            use_context_provider(|| saver);
            rsx! {}
        });
        dom.rebuild_in_place();
        // Dioxus catches a failed assertion while a component is drawn.
        dom.in_scope(ScopeId::APP, || {
            let saver = consume_context::<SettingSaver>();
            let mut draft = Signal::new(Some("New name"));
            let mut notified = Signal::new(false);
            let on_saved = move |_: UserSettings| {
                draft.set(None);
                notified.set(true);
            };
            saver.finish(
                Err(ServerFnError::ServerError {
                    message: "Folder not found".into(),
                    code: api::REFUSAL_CODE,
                    details: None,
                }),
                on_saved,
            );
            assert_eq!(draft(), Some("New name"));
            assert!(!notified());
            assert!(!(saver.saved)());
            assert!(!(saver.error)().is_empty());
            saver.clear();
            saver.finish(Ok(UserSettings::default()), on_saved);
            assert!(draft().is_none());
            assert!(notified());
            assert!((saver.saved)());
            assert!((saver.error)().is_empty());
        });
    }
}
