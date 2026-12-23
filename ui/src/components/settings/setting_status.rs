//! What became of a changed setting, in a place that was there before.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::folder_manager::DETAIL;
use crate::{IconAlertCircle, IconLoader};

/// Runs like the text it covers, so that it needs no more lines, with Retry as its last word.
#[component]
pub fn SettingStatus(
    #[props(default)] saving: bool,
    /// Short words for what went wrong.
    #[props(default)]
    problem: String,
    #[props(default)] reason: String,
    #[props(default)] on_retry: Option<EventHandler<()>>,
    /// What Retry asks for again, if it switches the deletion of files. See `deletion_press`.
    #[props(default)]
    starts_deletion: Option<bool>,
) -> Element {
    let t = use_i18n();
    if saving {
        return rsx! {
            p { role: "status", class: "{DETAIL} flex items-center gap-[8px]",
                IconLoader { size: 16 }
                "{t.settings_common_saving()}"
            }
        };
    }
    rsx! {
        div { class: DETAIL,
            span { role: "alert",
                IconAlertCircle { size: 16, class: "inline-block align-[-3px] mr-[6px] text-beet-crimson-text" }
                span { class: "text-beet-crimson-text", "{problem}" }
                if !reason.is_empty() { " {reason}" }
            }
            if let Some(retry) = on_retry {
                " "
                button {
                    r#type: "button",
                    "data-starts-deletion": starts_deletion.map(|on| on.to_string()),
                    // One word for the eye, 44 high for the finger.
                    class: "relative whitespace-nowrap font-semibold text-beet-leaf-text underline underline-offset-4 cursor-pointer before:absolute before:-inset-x-[8px] before:top-1/2 before:h-[44px] before:-translate-y-1/2",
                    onclick: move |_| retry.call(()),
                    "{t.errors_retry()}"
                }
            }
        }
    }
}

/// `status` lies in the place of a sentence that keeps its room, so nothing moves when it comes
/// or goes.
#[component]
pub fn InPlaceOf(
    #[props(default)] id: Option<&'static str>,
    sentence: String,
    status: Option<Element>,
    /// For a status that is usually over before anybody could read it.
    #[props(default)]
    late: bool,
) -> Element {
    let (below, above) = match (&status, late) {
        (None, _) => ("", ""),
        (Some(_), true) => ("beet-gives-way", "beet-comes-late"),
        (Some(_), false) => ("invisible", ""),
    };
    rsx! {
        div { class: "grid",
            p { id, class: "{DETAIL} col-start-1 row-start-1 {below}", "{sentence}" }
            if let Some(status) = status {
                div { class: "col-start-1 row-start-1 min-w-0 {above}", {status} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(props: InPlaceOfProps) -> String {
        let mut dom = VirtualDom::new_with_props(InPlaceOf, props);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn place(status: Option<Element>, late: bool) -> String {
        render(InPlaceOfProps {
            id: Some("why"),
            sentence: "A song stays".into(),
            status,
            late,
        })
    }

    #[test]
    fn a_status_covers_the_sentence_and_keeps_its_room() {
        let (sentence, covered) = (place(None, false), place(Some(rsx! { "Not saved" }), false));
        assert!(!sentence.contains("invisible") && !sentence.contains("Not saved"));
        assert!(covered.contains("invisible") && covered.contains("Not saved"));
        assert!(covered.contains("A song stays"));
        let late = place(Some(rsx! { "Checking" }), true);
        assert!(late.contains("beet-gives-way") && late.contains("beet-comes-late"));
    }

    #[test]
    fn a_status_says_what_went_wrong_once_and_offers_retry() {
        let html = |props: SettingStatusProps| {
            let mut dom = VirtualDom::new_with_props(SettingStatus, props);
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let dom = VirtualDom::new(|| rsx! {});
        let on_retry = dom.in_scope(ScopeId::ROOT, || EventHandler::new(|()| {}));
        let status = SettingStatusProps {
            saving: false,
            problem: "Couldn’t save.".into(),
            reason: "The server is busy.".into(),
            on_retry: Some(on_retry),
            starts_deletion: Some(true),
        };
        let refused = html(status.clone());
        assert_eq!(refused.matches("The server is busy.").count(), 1, "{refused}");
        assert!(refused.contains("Retry") && refused.contains("data-starts-deletion=\"true\""));
        let saving = html(SettingStatusProps { saving: true, ..status });
        assert!(saving.contains("Saving...") && !saving.contains("Retry"), "{saving}");
    }
}
