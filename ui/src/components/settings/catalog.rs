//! The optional music catalog of the server, under Settings > System for administrators.

use chrono::{DateTime, Days, NaiveDate, Utc};
use dioxus::prelude::*;
use shared::catalog_admin::{
    CatalogControl, CatalogOffer, CatalogRun, CatalogSnapshot, CatalogStatus, CatalogStep,
    CATALOG_RESERVE_BYTES,
};
use shared::failure::FailureCode;
use soulbeet_i18n::format::{
    format_disk_space, format_relative_days, format_relative_months, format_short_iso_date,
};
use soulbeet_i18n::{use_i18n, Locale, Translator};

use super::clips::ClipSwitch;
use super::folder_manager::{DETAIL, TITLE};
use super::panel::{
    LoadError, Loading, SettingList, SettingRow, SettingsSection, PRIMARY_BUTTON_CLASS,
    REMOVE_BUTTON_CLASS, SECONDARY_BUTTON_CLASS,
};
use crate::auth::use_auth;
use crate::{failure_code, failure_reason, friendly_error, sleep_ms, ConfirmModal, Toggle};

const POLL_MS: u32 = 2000;
/// Two monthly updates in a row did not come.
const OLD_AFTER_DAYS: u64 = 100;

#[component]
pub fn CatalogPanel() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut status = use_signal(|| None::<Result<CatalogStatus, ServerFnError>>);
    let mut asked = use_signal(|| None::<CatalogControl>);
    let mut refused = use_signal(|| None::<String>);
    let mut polls = use_signal(|| 0u32);

    let load = use_callback(move |()| {
        spawn(async move {
            let loaded = auth.call(api::get_catalog_status()).await;
            // One failed look at a running installation is not worth hiding it.
            if loaded.is_ok() || !matches!(&*status.peek(), Some(Ok(_))) {
                status.set(Some(loaded));
            } else {
                status.with_mut(|_| {});
            }
        });
    });
    use_effect(move || load.call(()));
    use_effect(move || {
        let is_running = matches!(&*status.read(), Some(Ok(status)) if status.run.is_some());
        if is_running {
            let turn = polls.peek().wrapping_add(1);
            polls.set(turn);
            spawn(async move {
                sleep_ms(POLL_MS).await;
                if *polls.peek() == turn {
                    load.call(());
                }
            });
        }
    });

    let control = use_callback(move |action: CatalogControl| {
        if asked.peek().is_some() {
            return;
        }
        asked.set(Some(action));
        refused.set(None);
        spawn(async move {
            match auth.call(api::control_catalog(action)).await {
                Ok(new) => status.set(Some(Ok(new))),
                Err(e) => {
                    let problem = failure_code(&e).and_then(|code| problem(code, t));
                    refused.set(Some(match problem {
                        Some(problem) => problem.to_string(),
                        None => failure_reason(&e, t),
                    }));
                    load.call(());
                }
            }
            asked.set(None);
        });
    });

    rsx! {
        SettingsSection { title: t.settings_catalog_title(),
            match &*status.read() {
                None => rsx! {
                    SettingList { SettingRow { Loading {} } }
                },
                Some(Err(e)) => rsx! {
                    SettingList {
                        SettingRow { stack: true,
                            LoadError { message: friendly_error(e), on_retry: move |_| load.call(()) }
                        }
                    }
                },
                Some(Ok(status)) => rsx! {
                    CatalogView {
                        status: status.clone(),
                        asked: asked(),
                        refused: refused(),
                        today: Utc::now().date_naive(),
                        on_control: control,
                    }
                    // Without the catalog nothing is known well enough to find its preview.
                    if status.active.is_some() {
                        ClipSwitch {}
                    }
                },
            }
        }
    }
}

#[component]
fn CatalogView(
    status: CatalogStatus,
    /// What the server was asked to do and has not answered yet.
    asked: Option<CatalogControl>,
    /// Why it did not do the last thing.
    refused: Option<String>,
    today: NaiveDate,
    on_control: EventHandler<CatalogControl>,
) -> Element {
    let t = use_i18n();
    let mut asks_to_remove = use_signal(|| false);
    let is_busy = asked.is_some();
    let space = |bytes| format_disk_space(t.0, bytes);
    let date = |of: &CatalogSnapshot| format_short_iso_date(t.0, &of.source_date);

    let on_disk = |of: &Option<CatalogSnapshot>| of.as_ref().map_or(0, |s| s.installed_bytes);
    let used = space(on_disk(&status.active) + on_disk(&status.previous));
    let shortfall = status.offer.as_ref().and_then(CatalogOffer::shortfall);
    let failure = (status.last_failure.as_ref())
        // The figures of the offer say it better.
        .filter(|f| shortfall.is_none() || f.code != FailureCode::DownloadDiskFull)
        .map(|f| problem(f.code, t).unwrap_or(t.errors_try_again()));
    let has_catalog = status.active.is_some();
    // Not after going back. Generations sort by time.
    let is_newest = has_catalog
        && status.active.as_ref().map(|s| &s.generation)
            >= status.previous.as_ref().map(|s| &s.generation);
    // It still takes its space.
    let has_unusable =
        (status.last_failure.as_ref()).is_some_and(|f| f.code == FailureCode::MetadataUnavailable);
    let is_old = |of: &&CatalogSnapshot| age_in_days(of, today) > OLD_AFTER_DAYS;
    let newest = match &status.offer {
        Some(offer) => Some(&offer.snapshot),
        None => status.active.as_ref().filter(|_| {
            status.run.is_none() && is_newest && status.checked_at.is_some() && failure.is_none()
        }),
    };
    let old = newest.filter(is_old).map(&date);
    let withdrawn = (status.withdrawn.as_ref()).map(|withdrawn| match &status.active {
        Some(active) => t.settings_catalog_withdrawn_back(date(withdrawn), date(active)),
        None => t.settings_catalog_withdrawn_none(date(withdrawn)),
    });
    // The server starts at its next look, which can be a day after the moment it chose.
    let starts_by = (status.starts_at)
        .and_then(|at| DateTime::from_timestamp(at, 0))
        .and_then(|at| at.date_naive().max(today).checked_add_days(Days::new(1)))
        .map(|day| format_short_iso_date(t.0, &day.to_string()));
    let lacks_two_copies = status.offer.as_ref().is_some_and(|offer| {
        offer.replaces_first
            || match has_catalog {
                true => shortfall.is_some(),
                false => shortfall.is_none() && offer.update_shortfall().is_some(),
            }
    });
    let check_label = if asked == Some(CatalogControl::Check) {
        t.settings_catalog_checking()
    } else if status.offer.is_some() || (!has_catalog && (has_unusable || withdrawn.is_some())) {
        t.settings_catalog_check_again()
    } else if has_catalog {
        t.settings_catalog_check_updates()
    } else {
        t.settings_catalog_see_size()
    };

    rsx! {
        SettingList {
            SettingRow { stack: true,
                // Always there, so that a screen reader hears what a press of a button led to. The
                // progress is outside, since it changes all the time.
                div { aria_live: "polite", class: "flex flex-col gap-3",
                    div { class: "space-y-1",
                        if let Some(active) = &status.active {
                            p { class: TITLE, "{t.settings_catalog_installed_ago(date(active), ago(t.0, age_in_days(active, today)))}" }
                            p { class: DETAIL,
                                match &status.previous {
                                    Some(previous) => t.settings_catalog_used_with_previous(&used, date(previous)),
                                    None => t.settings_catalog_used(&used),
                                }
                            }
                        } else {
                            p { class: DETAIL, "{t.settings_catalog_intro()}" }
                        }
                    }

                    if let Some(withdrawn) = &withdrawn {
                        p { class: "text-[13px] leading-normal text-beet-gold", "{withdrawn}" }
                    }

                    if let Some(why) = &refused {
                        p { class: "text-[13px] leading-normal text-beet-crimson-text", "{why}" }
                    } else if let Some(why) = failure {
                        p { class: "text-[13px] leading-normal text-beet-crimson-text",
                            "{why}"
                            if has_catalog {
                                " {t.settings_catalog_still_works()}"
                            }
                        }
                    }

                    if let Some(offer) = &status.offer {
                        if has_catalog {
                            p { class: TITLE, "{t.settings_catalog_new_version(date(&offer.snapshot))}" }
                        }
                        OfferFigures { offer: offer.clone(), has_catalog }
                        if let Some(day) = &starts_by {
                            p { class: DETAIL, "{t.settings_catalog_starts_by(day)}" }
                        }
                    } else if newest.is_some() && old.is_none() && withdrawn.is_none() && refused.is_none() {
                        p { class: "text-[13px] leading-normal text-beet-leaf-text", "{t.settings_catalog_up_to_date()}" }
                    }
                    if let Some(old) = &old {
                        p { class: "text-[13px] leading-normal text-beet-gold", "{t.settings_catalog_old(old)}" }
                    }
                }

                if let Some(run) = &status.run {
                    RunProgress { run: run.clone() }
                    if !has_catalog {
                        p { class: DETAIL, "{t.settings_catalog_meanwhile()}" }
                    }
                }

                div { class: "flex flex-wrap items-center gap-2",
                    if let Some(run) = &status.run {
                        button {
                            r#type: "button",
                            class: SECONDARY_BUTTON_CLASS,
                            disabled: is_busy || run.is_stopping || run.step == CatalogStep::Activating,
                            onclick: move |_| on_control.call(CatalogControl::Cancel),
                            if run.is_stopping { "{t.settings_catalog_stopping()}" } else { "{t.settings_catalog_stop()}" }
                        }
                    } else {
                        if status.offer.is_some() && shortfall.is_none() {
                            button {
                                r#type: "button",
                                class: PRIMARY_BUTTON_CLASS,
                                disabled: is_busy,
                                onclick: move |_| on_control.call(CatalogControl::Install),
                                if has_catalog { "{t.settings_catalog_update()}" } else { "{t.settings_catalog_install()}" }
                            }
                        } else {
                            button {
                                r#type: "button",
                                class: SECONDARY_BUTTON_CLASS,
                                disabled: is_busy,
                                onclick: move |_| on_control.call(CatalogControl::Check),
                                "{check_label}"
                            }
                        }
                        if (status.last_failure.is_some() && !has_unusable)
                            || (withdrawn.is_some() && has_catalog)
                        {
                            button {
                                r#type: "button",
                                class: SECONDARY_BUTTON_CLASS,
                                disabled: is_busy,
                                onclick: move |_| on_control.call(CatalogControl::Cancel),
                                "{t.settings_common_dismiss()}"
                            }
                        }
                        if let Some(previous) = &status.previous {
                            button {
                                r#type: "button",
                                class: SECONDARY_BUTTON_CLASS,
                                disabled: is_busy,
                                onclick: move |_| on_control.call(CatalogControl::GoBack),
                                "{t.settings_catalog_use_version(date(previous))}"
                            }
                        }
                        if has_catalog || has_unusable {
                            button {
                                r#type: "button",
                                class: REMOVE_BUTTON_CLASS,
                                disabled: is_busy,
                                onclick: move |_| asks_to_remove.set(true),
                                "{t.settings_catalog_remove()}"
                            }
                        }
                    }
                }
            }
            if has_catalog || status.offer.is_some() || status.run.is_some() || withdrawn.is_some() {
                SwitchRow {
                    title: t.settings_catalog_auto_title(),
                    detail: t.settings_catalog_auto_detail(),
                    on: status.updates_itself,
                    held: is_busy,
                    on_change: move |on| on_control.call(CatalogControl::UpdateItself(on)),
                }
            }
            if lacks_two_copies || status.may_replace_first {
                SwitchRow {
                    title: t.settings_catalog_replace_title(),
                    detail: t.settings_catalog_replace_detail(),
                    on: status.may_replace_first,
                    held: is_busy,
                    on_change: move |on| on_control.call(CatalogControl::ReplaceFirst(on)),
                }
            }
        }
        if asks_to_remove() {
            ConfirmModal {
                title: t.settings_catalog_remove_title(),
                message: t.settings_catalog_remove_message(),
                confirm_label: t.settings_catalog_remove(),
                danger: true,
                on_confirm: move |_| {
                    asks_to_remove.set(false);
                    on_control.call(CatalogControl::Remove);
                },
                on_cancel: move |_| asks_to_remove.set(false),
            }
        }
    }
}

#[component]
fn SwitchRow(
    title: &'static str,
    detail: &'static str,
    on: bool,
    held: bool,
    on_change: EventHandler<bool>,
) -> Element {
    rsx! {
        div { class: "flex items-center justify-between gap-4 px-4 sm:px-5 py-4",
            div { class: "min-w-0 space-y-1",
                p { class: TITLE, "{title}" }
                p { class: DETAIL, "{detail}" }
            }
            Toggle {
                on,
                on_class: "bg-beet-leaf-solid",
                aria_label: title,
                held,
                onclick: move |_| on_change.call(!on),
            }
        }
    }
}

#[component]
fn OfferFigures(offer: CatalogOffer, has_catalog: bool) -> Element {
    let t = use_i18n();
    let space = |bytes| format_disk_space(t.0, bytes);
    let shortfall = offer.shortfall();
    let missing = shortfall.map(|short| (t.settings_catalog_missing(), short));
    let figures = [
        (t.settings_catalog_transfer(), offer.transfer_bytes),
        (t.settings_catalog_needed(), offer.needed_bytes),
        (t.settings_catalog_free(), offer.free_bytes),
    ];
    rsx! {
        dl { class: "grid grid-cols-[auto_auto] justify-start gap-x-6 gap-y-1 text-[13px] leading-normal",
            for (label, bytes) in figures {
                dt { class: "text-beet-text-secondary", "{label}" }
                dd { class: "tabular-nums-mono text-right text-beet-text-primary", "{space(bytes)}" }
            }
            if let Some((label, bytes)) = missing {
                dt { class: "text-beet-crimson-text", "{label}" }
                dd { class: "tabular-nums-mono text-right font-semibold text-beet-crimson-text", "{space(bytes)}" }
            }
        }
        p { class: DETAIL,
            match shortfall {
                Some(short) => t.settings_catalog_make_room(space(short)),
                None => t.settings_catalog_reserve(space(CATALOG_RESERVE_BYTES)),
            }
        }
        if let Some(quarter) = offer.quarterly_bytes.filter(|_| !has_catalog) {
            p { class: DETAIL,
                match offer.monthly_bytes {
                    Some(month) => t.settings_catalog_downloads(space(month), space(quarter)),
                    None => t.settings_catalog_downloads_small(space(quarter)),
                }
            }
        }
        if shortfall.is_none() && offer.replaces_first {
            p { class: DETAIL, "{t.settings_catalog_replaces()}" }
        }
        if shortfall.is_none() && !has_catalog {
            p { class: DETAIL,
                match offer.update_shortfall() {
                    Some(short) => t.settings_catalog_later_updates_missing(space(offer.snapshot.installed_bytes), space(short)),
                    None => t.settings_catalog_later_updates(space(offer.snapshot.installed_bytes)),
                }
            }
        }
    }
}

#[component]
fn RunProgress(run: CatalogRun) -> Element {
    let t = use_i18n();
    let space = |bytes| format_disk_space(t.0, bytes);
    let words = match run.step {
        CatalogStep::Downloading => {
            t.settings_catalog_downloading(space(run.done_bytes), space(run.total_bytes))
        }
        CatalogStep::Checking => t.settings_catalog_checking_file().to_string(),
        CatalogStep::Activating => t.settings_catalog_activating().to_string(),
    };
    let percent = (run.done_bytes.saturating_mul(100))
        .checked_div(run.total_bytes)
        .map_or(100, |percent| percent.min(100));
    rsx! {
        div { class: "space-y-2",
            p { class: "tabular-nums text-[13px] leading-normal text-beet-text-primary", "{words}" }
            div {
                role: "progressbar",
                aria_label: t.settings_catalog_title(),
                aria_valuemin: "0",
                aria_valuemax: "100",
                aria_valuenow: "{percent}",
                aria_valuetext: "{words}",
                class: "w-full h-1.5 rounded-full bg-beet-sunken overflow-hidden",
                div {
                    class: "h-full rounded-full bg-beet-leaf-solid transition-[width] duration-300",
                    style: "width: {percent}%;",
                }
            }
        }
    }
}

fn age_in_days(of: &CatalogSnapshot, today: NaiveDate) -> u64 {
    let from: Option<NaiveDate> = of.source_date.parse().ok();
    let days = from.map_or(0, |from| (today - from).num_days());
    u64::try_from(days).unwrap_or(0)
}

fn ago(locale: Locale, days: u64) -> String {
    let ago = match days {
        0..=60 => format_relative_days(locale, days),
        _ => format_relative_months(locale, days / 30),
    };
    // Kept on one line.
    ago.replace(' ', "\u{a0}")
}

/// None for a failure that says nothing about the catalog.
fn problem(code: FailureCode, t: Translator) -> Option<&'static str> {
    Some(match code {
        FailureCode::TransferConnectionFailed => t.settings_catalog_problem_download(),
        FailureCode::TransferChecksumMismatch => t.settings_catalog_problem_damaged(),
        FailureCode::TransferDisappeared | FailureCode::MetadataNotFound => {
            t.settings_catalog_problem_none()
        }
        FailureCode::BackendResponseUnreadable => t.settings_catalog_problem_newer(),
        FailureCode::DownloadDiskFull => t.settings_catalog_problem_space(),
        FailureCode::ImportTargetUnwritable => t.settings_catalog_problem_write(),
        FailureCode::BackendNotConfigured => t.settings_catalog_problem_settings(),
        FailureCode::MetadataUnavailable => t.settings_catalog_problem_unusable(),
        FailureCode::AlreadyRunning => t.settings_catalog_problem_busy(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::{Failure, RetryAdvice, Stage};

    const GB: u64 = 1_000_000_000;

    fn snapshot(date: &str) -> CatalogSnapshot {
        CatalogSnapshot {
            generation: format!("{}-002619-1", date.replace('-', "")),
            source_date: date.into(),
            installed_bytes: 6 * GB,
        }
    }

    fn offer(free_bytes: u64) -> Option<CatalogOffer> {
        Some(CatalogOffer {
            snapshot: snapshot("2027-01-30"),
            transfer_bytes: 2_900_000_000,
            needed_bytes: 8 * GB,
            free_bytes,
            replaces_first: false,
            quarterly_bytes: Some(2_900_000_000),
            monthly_bytes: Some(90_000_000),
        })
    }

    fn nothing() -> CatalogStatus {
        CatalogStatus {
            active: None,
            previous: None,
            offer: None,
            run: None,
            last_failure: None,
            checked_at: None,
            updates_itself: true,
            starts_at: None,
            may_replace_first: false,
            withdrawn: None,
        }
    }

    fn installed() -> CatalogStatus {
        CatalogStatus {
            active: Some(snapshot("2026-12-30")),
            checked_at: Some(1_798_600_000),
            ..nothing()
        }
    }

    fn failed(code: FailureCode) -> Option<Failure> {
        let advice = RetryAdvice::SameSourceLater;
        Some(Failure::new(code, Stage::Transfer, advice, "raw words"))
    }

    fn render(status: CatalogStatus) -> String {
        render_on("2027-01-10", status)
    }

    fn render_on(today: &str, status: CatalogStatus) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(status, today): (CatalogStatus, NaiveDate)| {
                rsx! {
                    CatalogView { status, asked: None, refused: None, today, on_control: |_| {} }
                }
            },
            (status, today.parse().unwrap()),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn buttons(html: &str) -> Vec<String> {
        (html.split("<button").skip(1))
            .filter(|button| !button.contains("role=\"switch\""))
            .filter_map(|button| {
                let (_, rest) = button.split_once('>')?;
                Some(rest.split_once("</button")?.0.replace("<!--node-id-->", ""))
            })
            .collect()
    }

    #[test]
    fn before_an_install_there_is_one_thing_to_do() {
        let html = render(nothing());
        assert_eq!(buttons(&html), ["See what it needs"]);
        assert!(!html.contains("role=\"switch\""), "{html}");
    }

    #[test]
    fn an_offer_shows_what_it_costs_before_it_is_installed() {
        let html = render(CatalogStatus {
            offer: offer(200 * GB),
            ..nothing()
        });
        for figure in ["2.9 GB", "8.0 GB", "200.0 GB", "2.0 GB"] {
            assert!(html.contains(figure), "{figure}: {html}");
        }
        assert!(!html.contains("Missing"), "{html}");
        assert!(
            html.contains("another 6.0 GB") && html.contains("There is room"),
            "{html}"
        );
        assert!(!html.contains("Remove the old catalog"), "{html}");
        assert_eq!(buttons(&html), ["Install"]);
    }

    #[test]
    fn before_an_install_the_downloads_that_follow_are_told() {
        let render = |monthly_bytes, active| {
            let offer = CatalogOffer {
                monthly_bytes,
                ..offer(200 * GB).unwrap()
            };
            render(CatalogStatus {
                offer: Some(offer),
                active,
                ..nothing()
            })
        };
        let html = render(Some(90_000_000), None);
        assert!(html.contains("about 90.0 MB"), "{html}");
        assert!(html.contains("about 2.9 GB every three months"), "{html}");
        let html = render(None, None);
        assert!(html.contains("a small download"), "{html}");
        let html = render(None, Some(snapshot("2026-12-30")));
        assert!(!html.contains("every three months"), "it is known: {html}");
    }

    #[test]
    fn an_offer_that_does_not_fit_says_how_much_is_missing_and_cannot_be_installed() {
        let html = render(CatalogStatus {
            offer: offer(5 * GB),
            last_failure: failed(FailureCode::DownloadDiskFull),
            ..installed()
        });
        assert!(
            html.contains("Missing") && html.contains("3.0 GB"),
            "{html}"
        );
        assert!(!html.contains("not enough free space"), "said once: {html}");
        assert_eq!(buttons(&html), ["Check again", "Dismiss", "Remove"]);
    }

    #[test]
    fn an_installation_can_be_stopped_until_it_takes_over() {
        let run = |step, is_stopping| CatalogStatus {
            run: Some(CatalogRun {
                step,
                generation: "20270130-002619-1".into(),
                done_bytes: GB,
                total_bytes: 4 * GB,
                is_stopping,
            }),
            ..installed()
        };
        let html = render(run(CatalogStep::Downloading, false));
        assert!(html.contains("Downloading 1.0 GB of 4.0 GB"), "{html}");
        assert!(html.contains("aria-valuenow=\"25\""), "{html}");
        assert_eq!(buttons(&html), ["Stop"]);
        assert!(!html.contains(" disabled="), "{html}");
        let html = render(run(CatalogStep::Checking, true));
        assert_eq!(buttons(&html), ["Stopping..."]);
        assert!(render(run(CatalogStep::Activating, false)).contains(" disabled="));
    }

    #[test]
    fn an_installed_catalog_is_quiet_and_says_what_it_takes() {
        let html = render(CatalogStatus {
            previous: Some(snapshot("2026-11-30")),
            ..installed()
        });
        assert!(
            html.contains("12.0 GB") && html.contains("the newest catalog"),
            "{html}"
        );
        let buttons = buttons(&html);
        assert_eq!(buttons.len(), 3, "{buttons:?}");
        assert_eq!(
            (&*buttons[0], &*buttons[2]),
            ("Check for updates", "Remove")
        );
        assert!(buttons[1].starts_with("Use the version from "));
        assert!(html.contains("removed after a week"), "{html}");
    }

    #[test]
    fn a_screen_reader_hears_what_a_check_found() {
        let is_told = |html: &str, words: &str| {
            let (_, region) = html.split_once("aria-live=\"polite\"").unwrap();
            region.split_once("<button").unwrap().0.contains(words)
        };
        let html = render(installed());
        assert!(is_told(&html, "the newest catalog"), "{html}");
        let html = render(CatalogStatus {
            offer: offer(200 * GB),
            ..nothing()
        });
        assert!(is_told(&html, "Space needed"), "{html}");
    }

    #[test]
    fn a_server_that_went_back_is_not_called_up_to_date() {
        let html = render(CatalogStatus {
            previous: Some(snapshot("2027-01-30")),
            ..installed()
        });
        assert!(!html.contains("the newest catalog"), "{html}");
    }

    #[test]
    fn a_catalog_that_no_longer_opens_can_still_be_removed() {
        let html = render(CatalogStatus {
            last_failure: failed(FailureCode::MetadataUnavailable),
            ..nothing()
        });
        assert_eq!(buttons(&html), ["Check again", "Remove"]);
        assert!(html.contains("disk"), "it may only be away: {html}");
    }

    #[test]
    fn a_failed_update_is_told_in_plain_words_next_to_what_still_works() {
        let html = render(CatalogStatus {
            last_failure: failed(FailureCode::TransferConnectionFailed),
            ..installed()
        });
        assert!(html.contains("could not be downloaded"), "{html}");
        assert!(html.contains("keep using the installed catalog"), "{html}");
        assert!(
            !html.contains("raw words") && !html.contains("the newest catalog"),
            "{html}"
        );
    }

    #[test]
    fn an_installed_catalog_tells_its_age_and_when_nothing_newer_comes() {
        let html = render(installed());
        assert!(html.contains("(11\u{a0}days\u{a0}ago)"), "{html}");
        assert!(!html.contains("may be missing"), "{html}");
        assert!(!render_on("2027-04-05", installed()).contains("No newer catalog"));
        assert!(render_on("2027-04-20", installed()).contains("No newer catalog"));
        let html = render_on("2027-07-20", installed());
        assert!(html.contains("(6\u{a0}months\u{a0}ago)"), "{html}");
        assert!(html.contains("No newer catalog"), "{html}");
        assert!(!html.contains("the newest catalog"), "{html}");
        // Nobody looked, so nobody knows.
        let unseen = CatalogStatus {
            checked_at: None,
            ..installed()
        };
        assert!(!render_on("2027-07-20", unseen).contains("No newer catalog"));
        let old_offer = CatalogStatus {
            offer: offer(200 * GB),
            ..nothing()
        };
        assert!(render_on("2027-12-01", old_offer).contains("No newer catalog"));
    }

    #[test]
    fn a_disk_for_one_copy_is_told_before_the_install_and_can_be_allowed_for() {
        let html = render(CatalogStatus {
            offer: offer(9 * GB),
            ..nothing()
        });
        assert!(html.contains("5.0 GB are missing"), "{html}");
        assert!(
            html.contains("Remove the old catalog before an update"),
            "{html}"
        );
        assert_eq!(buttons(&html), ["Install"]);

        let html = render(CatalogStatus {
            offer: offer(5 * GB),
            ..installed()
        });
        assert!(
            html.contains("Remove the old catalog before an update"),
            "{html}"
        );

        let mut replacing = offer(5 * GB).unwrap();
        (replacing.needed_bytes, replacing.replaces_first) = (2 * GB, true);
        let html = render(CatalogStatus {
            offer: Some(replacing),
            may_replace_first: true,
            ..installed()
        });
        assert!(html.contains("is removed first"), "{html}");
        assert_eq!(buttons(&html), ["Update", "Remove"]);
    }

    #[test]
    fn an_offer_says_by_when_it_is_installed_without_being_asked_for() {
        let html = render(CatalogStatus {
            offer: offer(200 * GB),
            // 14 January 2027.
            starts_at: Some(1_799_900_000),
            ..installed()
        });
        assert!(html.contains("by itself by Jan 15, 2027"), "{html}");
    }

    #[test]
    fn a_withdrawn_catalog_is_told_in_plain_words() {
        let back = CatalogStatus {
            withdrawn: Some(snapshot("2027-01-05")),
            ..installed()
        };
        let html = render(back);
        assert!(html.contains("Jan 5, 2027 had mistakes"), "{html}");
        assert!(html.contains("one from Dec 30, 2026 again"), "{html}");
        assert_eq!(buttons(&html), ["Check for updates", "Dismiss", "Remove"]);

        let html = render(CatalogStatus {
            withdrawn: Some(snapshot("2027-01-05")),
            ..nothing()
        });
        assert!(
            html.contains("until a corrected one is installed"),
            "{html}"
        );
        assert_eq!(buttons(&html), ["Check again"]);
        assert!(html.contains("role=\"switch\""), "{html}");
    }
}
