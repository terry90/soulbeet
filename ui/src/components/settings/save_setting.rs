use api::{UpdateUserSettings, UserSettings};
use dioxus::prelude::*;

use super::panel::Messages;
use super::setting_status::SettingStatus;
use crate::{friendly_error, use_settings, OneStarDeletion, Settings};

/// Inputs read confirmed values from Settings. Only editable drafts live in the form.
#[derive(Clone, Copy)]
pub(super) struct SettingSaver {
    settings: Settings,
    pub(super) busy: Signal<bool>,
    error: Signal<String>,
    saved: Signal<bool>,
    last: Signal<Option<UpdateUserSettings>>,
}

pub(super) fn use_setting_saver() -> SettingSaver {
    SettingSaver {
        settings: use_settings(),
        busy: use_signal(|| false),
        error: use_signal(String::new),
        saved: use_signal(|| false),
        last: use_signal(|| None),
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

    /// The same in one line that is always there, with Retry. A failed save says so until the next
    /// one, and before anything was saved the line tells that the settings could not be read.
    pub(super) fn status(self) -> Element {
        let t = crate::components::error_display::current_translator();
        let error = (self.error)();
        let settings = self.settings;
        let (problem, reason) = if !error.is_empty() {
            (Some(t.settings_common_not_saved()), error)
        } else if settings.one_star_deletion() == OneStarDeletion::Unknown {
            (Some(t.settings_load_failed()), String::new())
        } else {
            (None, String::new())
        };
        let last = (self.last)().filter(|_| !(self.error)().is_empty());
        let starts_deletion = last.as_ref().and_then(|change| change.auto_delete_enabled);
        rsx! {
            SettingStatus {
                starts_deletion,
                saving: (self.busy)(),
                saved: (self.saved)(),
                problem: problem.map(str::to_string),
                reason,
                on_retry: move |()| match &last {
                    Some(change) => self.save(change.clone()),
                    None => settings.refresh_silently(),
                },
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
        self.last.set(Some(change.clone()));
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
            let mut draft = use_signal(|| Some("New name"));
            let mut notified = use_signal(|| false);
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
            rsx! {}
        });
        dom.rebuild_in_place();
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Shown {
        Resting,
        Saving,
        Refused,
        Unread,
    }

    #[component]
    fn Line(shown: Shown) -> Element {
        let state = use_signal(|| (shown != Shown::Unread).then(|| UserSettings::defaults("u1")));
        let loaded = use_signal(|| true);
        use_context_provider(|| Settings::new(state, loaded));
        let mut saver = use_setting_saver();
        use_hook(|| {
            saver.last.set(Some(UpdateUserSettings::default()));
            saver.busy.set(shown == Shown::Saving);
            if shown == Shown::Refused {
                saver.error.set("The server is busy.".into());
            }
        });
        saver.status()
    }

    fn line(shown: Shown) -> String {
        let mut dom = VirtualDom::new_with_props(Line, LineProps { shown });
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn the_line_is_there_in_every_state_and_tells_what_went_wrong() {
        for shown in [Shown::Resting, Shown::Saving, Shown::Refused, Shown::Unread] {
            assert_eq!(line(shown).matches("h-[24px]").count(), 1);
        }
        assert!(!line(Shown::Resting).contains("Retry"));
        assert!(line(Shown::Saving).contains("Saving..."));
        let refused = line(Shown::Refused);
        assert!(refused.contains("Couldn’t save.") && refused.contains("The server is busy."));
        assert!(refused.contains("Retry"));
        let unread = line(Shown::Unread);
        assert!(unread.contains("Couldn’t load your settings.") && unread.contains("Retry"));
    }
}
