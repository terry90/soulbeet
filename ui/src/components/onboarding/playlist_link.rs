//! The form that takes a public playlist link and only looks at it.

use super::*;
use crate::{use_i18n, ChangingWords, FieldKind, FieldLook, IconChevronRight, TextInput};

pub(super) const FIELD: &str = "first-songs-link";
const NOTES: &str = "first-songs-notes";
const LINE: &str = "col-start-1 row-start-1";

/// What keeps songs of a playlist out of the library, said before the listener tries.
fn notice(
    t: Translator,
    state: NavidromeOnboardingState,
    is_admin: bool,
    no_folder: bool,
) -> Option<(&'static str, Option<GuideSettings>)> {
    use NavidromeOnboardingState::*;
    Some(match state {
        Unconfigured if is_admin => (t.home_onboarding_playlist_admin_notice(), None),
        Unconfigured => (t.home_onboarding_playlist_unconfigured_notice(), None),
        NotLinked => (
            t.home_onboarding_playlist_navidrome_notice(),
            Some(GuideSettings::Account),
        ),
        Offline => (t.home_onboarding_playlist_offline_notice(), None),
        Connected if !no_folder => return None,
        Connected => (folder_notice(t, is_admin), Some(GuideSettings::Library)),
    })
}

fn folder_notice(t: Translator, is_admin: bool) -> &'static str {
    if is_admin {
        t.home_onboarding_no_folder_admin_notice()
    } else {
        t.home_onboarding_no_folder_notice()
    }
}

/// The first grey line. As high as the longest it can say, because a missing folder is noticed a
/// moment late and a missing link only after the press.
#[component]
pub(super) fn NotesRoom(is_admin: bool, children: Element) -> Element {
    let t = use_i18n();
    let settings = t.home_onboarding_open_settings();
    let hidden = [
        t.home_onboarding_playlist_services().to_string(),
        t.home_onboarding_playlist_empty_url_hint().to_string(),
        format!("{} {settings}", folder_notice(t, is_admin)),
    ];
    rsx! {
        div { class: "grid min-w-0 grid-cols-1",
            for words in hidden {
                p { class: "{LINE} invisible", aria_hidden: "true", "{words}" }
            }
            p { class: "{LINE} min-w-0", {children} }
        }
    }
}

#[component]
pub(super) fn PlaylistLinkForm(
    link: Signal<String>,
    navidrome_state: NavidromeOnboardingState,
    is_admin: bool,
    no_folder: bool,
    on_preview: EventHandler<String>,
    on_settings: EventHandler<GuideSettings>,
) -> Element {
    let t = use_i18n();
    let mut missing = use_signal(|| false);
    let missing_link = missing();
    let notice = notice(t, navidrome_state, is_admin, no_folder);
    let services = !missing_link && notice.is_none();
    rsx! {
        p { class: "mt-[4px] text-[13px] leading-[19.5px] text-beet-text-secondary break-words",
            "{t.home_onboarding_playlist_sentence()}"
        }
        form {
            novalidate: true,
            class: "@container mt-[16px] min-w-0",
            onsubmit: move |event: FormEvent| {
                event.prevent_default();
                match normalize_playlist_url(&link.peek()) {
                    Some(link) => on_preview.call(link),
                    None => {
                        missing.set(true);
                        focus_element_by_id(FIELD);
                    }
                }
            },
            label {
                r#for: FIELD,
                class: "mb-[4px] block text-[13px] leading-[18px] font-semibold text-beet-text-primary",
                "{t.home_onboarding_playlist_link()}"
            }
            div { class: "flex min-w-0 flex-col gap-[8px] @min-[440px]:flex-row",
                TextInput {
                    id: FIELD,
                    look: FieldLook::Tall,
                    kind: FieldKind::Link,
                    no_autocorrect: true,
                    enterkeyhint: "go",
                    class: "min-w-0 text-ellipsis @min-[440px]:flex-1",
                    placeholder: t.home_onboarding_playlist_url_placeholder(),
                    invalid: missing_link,
                    described_by: NOTES,
                    value: link(),
                    oninput: move |text| {
                        link.set(text);
                        if *missing.peek() {
                            missing.set(false);
                        }
                    },
                }
                button { r#type: "submit", class: "{PILL} {PRIMARY} shrink-0",
                    span { class: "grid min-w-0 place-items-center",
                        span { class: "col-start-1 row-start-1 inline-flex min-w-0 items-center gap-[8px]",
                            "{t.home_onboarding_playlist_preview_btn()}"
                            IconChevronRight { size: 16 }
                        }
                        span { class: "invisible col-start-1 row-start-1 min-w-0", aria_hidden: "true",
                            ChangingWords { words: button_words(t), showing: "", icon: rsx! {} }
                        }
                    }
                }
            }
            div {
                id: NOTES,
                class: "mt-[12px] text-[13px] leading-[18px] text-beet-text-tertiary break-words",
                NotesRoom { is_admin,
                    if services {
                        "{t.home_onboarding_playlist_services()}"
                    }
                    if missing_link {
                        span { role: "alert", class: "text-beet-crimson-text", "{t.home_onboarding_playlist_empty_url_hint()}" }
                    }
                    if let Some((text, settings)) = notice.filter(|_| !missing_link) {
                        span { class: "text-beet-gold",
                            "{text} "
                            if let Some(settings) = settings {
                                button {
                                    r#type: "button",
                                    // 44 high to the finger, one line to the eye.
                                    class: "relative rounded-[4px] font-semibold underline underline-offset-2 hover:text-beet-text-primary cursor-pointer after:absolute after:-inset-x-[8px] after:-top-[12px] after:-bottom-[14px]",
                                    onclick: move |_| on_settings.call(settings),
                                    "{t.home_onboarding_open_settings()}"
                                }
                            }
                        }
                    }
                }
                p { class: "mt-[4px]", "{t.home_onboarding_playlist_limits()}" }
            }
        }
    }
}
