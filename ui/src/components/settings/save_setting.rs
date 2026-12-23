use api::{UpdateUserSettings, UserSettings};
use dioxus::prelude::*;

use super::folder_manager::DETAIL;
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
        rsx! {
            Messages { error: (self.error)() }
            {self.aloud((self.busy)())}
        }
    }

    /// Read aloud only, for a row that says itself that it is being saved.
    pub(super) fn said(self) -> Element {
        self.aloud(false)
    }

    fn aloud(self, saving: bool) -> Element {
        let t = crate::components::error_display::current_translator();
        rsx! {
            span { role: "status", class: "sr-only",
                if saving {
                    "{t.settings_common_saving()}"
                } else if (self.saved)() {
                    "{t.settings_saved()}"
                }
            }
        }
    }

    /// What became of the last change, for the place of the row's description. A failed one says
    /// so until the next, or until the server turns out to have it.
    pub(super) fn status(self) -> Option<Element> {
        let t = crate::components::error_display::current_translator();
        if (self.busy)() {
            return Some(rsx! { SettingStatus { saving: true } });
        }
        let reason = (self.error)();
        let change = (self.last)().filter(|_| !reason.is_empty())?;
        if !(self.settings.get()).is_some_and(|now| change.clone().retain_changes(&now)) {
            return None;
        }
        Some(rsx! {
            SettingStatus {
                problem: t.settings_common_not_saved(),
                reason,
                starts_deletion: change.auto_delete_enabled,
                on_retry: move |()| self.save(change.clone()),
            }
        })
    }

    /// The state of the red switch, and what lies in the place of its last sentence. While a
    /// change is on its way the switch stays where it was.
    pub(super) fn one_star(self) -> (OneStarDeletion, Option<Element>) {
        let t = crate::components::error_display::current_translator();
        let settings = self.settings;
        let asked = (self.last)().and_then(|change| change.auto_delete_enabled);
        if let Some(on) = asked.filter(|_| (self.busy)()) {
            return (OneStarDeletion::known(!on), self.status());
        }
        let deletion = settings.one_star_shown();
        let status = if settings.is_offline() {
            Some(rsx! { p { class: DETAIL, "{t.settings_desktop_shares_offline_hint()}" } })
        } else {
            match deletion {
                OneStarDeletion::Checking => Some(rsx! {
                    p { role: "status", class: DETAIL, "{t.dashboard_one_star_checking()}" }
                }),
                OneStarDeletion::Unknown => Some(rsx! {
                    SettingStatus {
                        problem: t.dashboard_one_star_unknown(),
                        on_retry: move |()| settings.check_one_star(),
                    }
                }),
                OneStarDeletion::On | OneStarDeletion::Off => self.status(),
            }
        };
        (deletion, status)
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

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Last {
        Nothing,
        OnItsWay,
        Refused,
    }

    /// `asked` is what the last press wanted, `has` what the server has.
    #[component]
    fn RedRow(last: Last, asked: bool, has: Option<bool>) -> Element {
        let state = use_signal(|| {
            Some(UserSettings {
                auto_delete_enabled: has == Some(true),
                supports_settings_preconditions: has.is_some(),
                ..UserSettings::defaults("u1")
            })
        });
        let loaded = use_signal(|| true);
        use_context_provider(|| {
            let settings = Settings::new(state, loaded);
            settings.line_opened();
            settings
        });
        let mut saver = use_setting_saver();
        use_hook(|| {
            if last != Last::Nothing {
                saver.last.set(Some(UpdateUserSettings {
                    auto_delete_enabled: Some(asked),
                    ..Default::default()
                }));
            }
            saver.busy.set(last == Last::OnItsWay);
            if last == Last::Refused {
                saver.error.set("The server is busy.".into());
            }
        });
        let (deletion, status) = saver.one_star();
        rsx! { "{deletion:?}: " {status} }
    }

    fn red_row(last: Last, asked: bool, has: Option<bool>) -> String {
        let mut dom = VirtualDom::new_with_props(RedRow, RedRowProps { last, asked, has });
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn the_row_says_what_became_of_a_press() {
        let on = Some(true);
        let resting = red_row(Last::Nothing, false, on);
        assert!(resting.contains("On: ") && !resting.contains("<svg"), "{resting}");
        let saving = red_row(Last::OnItsWay, false, on);
        assert!(saving.contains("On: ") && saving.contains("Saving..."), "{saving}");
        let refused = red_row(Last::Refused, false, on);
        for part in ["On: ", "Couldn’t save.", "The server is busy.", "Retry"] {
            assert!(refused.contains(part), "{part} in {refused}");
        }
        assert!(refused.contains("data-starts-deletion=\"false\""));
        let arrived = red_row(Last::Refused, true, on);
        assert!(arrived.contains("On: ") && !arrived.contains("Couldn’t save."), "{arrived}");
        let unknown = red_row(Last::Refused, true, None);
        assert!(unknown.contains("Couldn’t check deletion settings"), "{unknown}");
        assert!(!unknown.contains("Couldn’t save."), "nobody knows: {unknown}");
    }

    #[test]
    fn a_change_on_its_way_shows_what_was_there_before() {
        let turning_on = red_row(Last::OnItsWay, true, None);
        assert!(turning_on.contains("Off: "), "{turning_on}");
        let turning_off = red_row(Last::OnItsWay, false, None);
        assert!(turning_off.contains("On: "), "{turning_off}");
    }
}
