//! The songs of playlist imports that are on their way or need their listener, on the Activity
//! page of the website and of the desktop app.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use shared::download::{ImportChoice, MatchChoices};
use shared::freshness::Freshness;
use shared::playlist_import::ImportJobSummary;
use soulbeet_i18n::use_i18n;

mod rows;
#[cfg(test)]
mod tests;
use rows::{import_details, import_job_row, is_on_its_way, needs_its_listener};

use crate::components::downloads::{
    as_request, use_freshness, use_held, ListByItself, Request, HELD_LOOK, WIDE_LIST_PX,
};
use crate::components::library_imports::{own_width, LoadFailed};
use crate::health_context::is_document_hidden;
use crate::{
    sleep_ms, ChoicesLoader, DiagnosticsLoader, ImportHandler, ImportsMessage, ListHandlers,
    LiveDetails, Notices, RefreshIcon, TabBadge, TabBadgeTone, TransferAction, TransferList,
};

const ASKS_AGAIN_MS: u32 = 8_000;

/// The answer of the server, or why there is none, in words for the listener.
pub type PlaylistAnswer<T> = Pin<Box<dyn Future<Output = Result<T, String>>>>;

/// What the section asks of the server.
#[derive(Clone, Copy, PartialEq)]
pub struct PlaylistRequests {
    pub list: Callback<(), PlaylistAnswer<Vec<ImportJobSummary>>>,
    pub load_choices: Callback<String, PlaylistAnswer<MatchChoices>>,
    pub import: Callback<(String, ImportChoice), PlaylistAnswer<()>>,
    /// Takes the source at this place for a song. None goes on without the song.
    pub pick_source: Callback<(String, Option<usize>), PlaylistAnswer<()>>,
    pub retry: Callback<String, PlaylistAnswer<()>>,
    /// Takes a failed song off the list.
    pub remove: Callback<String, PlaylistAnswer<()>>,
    /// Takes everything that is over off the list, and says how much that was.
    pub clear: Callback<(), PlaylistAnswer<u64>>,
}

/// The songs something was asked for, by job, and whether the server has answered. They wait until
/// the list that comes after the answer is there. A request goes on when its page is left, so
/// nothing it writes may belong to the page.
static ASKED_JOBS: GlobalSignal<HashMap<String, bool>> = Signal::global(HashMap::new);

/// Notes that something is asked for the song. False while a request for it is on its way.
fn begins(job: &str) -> bool {
    if ASKED_JOBS.peek().contains_key(job) {
        return false;
    }
    ASKED_JOBS.write().insert(job.to_string(), false);
    true
}

async fn answer_for<T>(job: &str, request: impl Future<Output = T>) -> T {
    let answer = request.await;
    ASKED_JOBS.write().insert(job.to_string(), true);
    answer
}

fn answered_jobs(asked: &HashMap<String, bool>) -> HashSet<String> {
    let answered = asked.iter().filter(|(_, is_answered)| **is_answered);
    answered.map(|(job, _)| job.clone()).collect()
}

/// The list and what is on its way for it. It lives as long as the page, for the badge of the tab.
#[derive(Clone, Copy, PartialEq)]
pub struct PlaylistImports {
    jobs: Signal<Vec<ImportJobSummary>>,
    is_known: Signal<bool>,
    /// Why the list could not be read the last time.
    refused: Signal<Option<String>>,
    is_clearing: Signal<bool>,
    /// The song whose details are open.
    shown: Signal<Option<String>>,
    list: Resource<()>,
    /// Something may have changed that nobody heard of, and the list with it did not come yet.
    loads_again: bool,
    on_action: Callback<(String, TransferAction)>,
    pick_source: Callback<(String, Option<usize>)>,
    load_choices: ChoicesLoader,
    import: ImportHandler,
    clear: Callback<()>,
}

/// `account` is whose imports they are. Those of another one are forgotten. None while there is
/// nobody to ask for. `lists` counts the complete lists of transfers that came.
pub fn use_playlist_imports<A: Clone + PartialEq + 'static>(
    account: Option<A>,
    lists: u32,
    requests: PlaylistRequests,
) -> PlaylistImports {
    let t = use_i18n();
    let notices = use_context::<Notices>();
    let mut jobs = use_signal(Vec::<ImportJobSummary>::new);
    let mut is_known = use_signal(|| false);
    let mut refused = use_signal(|| None::<String>);
    let mut is_clearing = use_signal(|| false);
    let mut shown = use_signal(|| None::<String>);
    let mut owner = use_hook(|| CopyValue::new(account.clone()));

    // Asking again after an answer ends an older request.
    let mut list = use_resource(use_reactive!(|(account,)| async move {
        if *owner.peek() != account {
            owner.set(account.clone());
            jobs.write().clear();
            is_known.set(false);
            refused.set(None);
            shown.set(None);
        }
        if account.is_none() {
            return;
        }
        let answered = answered_jobs(&ASKED_JOBS.peek());
        match requests.list.call(()).await {
            Ok(now) => {
                jobs.set(now);
                if !answered.is_empty() {
                    ASKED_JOBS.write().retain(|job, _| !answered.contains(job));
                }
                is_known.set(true);
                refused.set(None);
            }
            Err(reason) => refused.set(Some(reason)),
        }
    }));
    let answered = use_memo(|| answered_jobs(&ASKED_JOBS.read()));
    use_effect(move || {
        if !answered.read().is_empty() {
            list.restart();
        }
    });
    // What changed before a complete list may have been missed, also after a sleep. The first one
    // says nothing new, unless it came late.
    let freshness = use_freshness();
    let mut loaded_at = use_signal(|| lists.max(1));
    let mut is_loading_again = use_signal(|| false);
    use_effect(use_reactive!(|(freshness, lists)| {
        if freshness == Freshness::Unanswered {
            loaded_at.set(0);
        } else if lists > 0 && lists != *loaded_at.peek() {
            loaded_at.set(lists);
            is_loading_again.set(true);
            list.restart();
        }
    }));
    use_effect(move || {
        let is_loading = *list.state().read() == UseResourceState::Pending;
        if is_loading_again() && !is_loading {
            is_loading_again.set(false);
        }
    });
    let is_behind = lists > 0 && lists != loaded_at();
    let loads_again = freshness == Freshness::Live && (is_behind || is_loading_again());
    use_future(move || async move {
        loop {
            sleep_ms(ASKS_AGAIN_MS).await;
            // Without the list after its answer, a song would wait for ever.
            let changes = refused.peek().is_some()
                || !answered.peek().is_empty()
                || jobs.peek().iter().any(is_on_its_way);
            if changes && !is_document_hidden() && !list.pending() {
                list.restart();
            }
        }
    });

    let import = use_callback(move |(job, choice): (String, ImportChoice)| {
        if !begins(&job) {
            return Box::pin(async { Ok(()) }) as Request;
        }
        let request = as_request(requests.import.call((job.clone(), choice)));
        Box::pin(async move { answer_for(&job, request).await }) as Request
    });
    let pick_source = use_callback(move |(job, place): (String, Option<usize>)| {
        if !begins(&job) {
            return;
        }
        let request = requests.pick_source.call((job.clone(), place));
        spawn_forever(async move {
            if let Err(reason) = answer_for(&job, request).await {
                notices.show(t.activity_err_update_job(reason));
            }
        });
    });
    let on_action = use_callback(
        move |(job, action): (String, TransferAction)| match action {
            TransferAction::Details => shown.set(Some(job)),
            TransferAction::TryAgain => {
                if !begins(&job) {
                    return;
                }
                let request = requests.retry.call(job.clone());
                spawn_forever(async move {
                    match answer_for(&job, request).await {
                        Ok(()) => notices.show(t.activity_job_retry_queued().to_string()),
                        Err(reason) => notices.show(t.activity_retry_failed(reason)),
                    }
                });
            }
            TransferAction::RemoveFromList => {
                if !begins(&job) {
                    return;
                }
                let request = requests.remove.call(job.clone());
                spawn_forever(async move {
                    if let Err(reason) = answer_for(&job, request).await {
                        notices.show(t.activity_err_update_job(reason));
                    }
                });
            }
            _ => {}
        },
    );
    let clear = use_callback(move |()| {
        if *is_clearing.peek() {
            return;
        }
        is_clearing.set(true);
        spawn(async move {
            match requests.clear.call(()).await {
                Ok(removed) => {
                    list.restart();
                    if removed > 0 {
                        notices.show(t.activity_cleared_finished(removed));
                    }
                }
                Err(reason) => notices.show(t.activity_clear_failed(reason)),
            }
            is_clearing.set(false);
        });
    });
    PlaylistImports {
        jobs,
        is_known,
        refused,
        is_clearing,
        shown,
        list,
        loads_again,
        on_action,
        pick_source,
        load_choices: requests.load_choices,
        import,
        clear,
    }
}

/// What the tab of all imports says: the songs that need their listener, or else what is on its
/// way.
pub fn imports_tab_badge(
    open_songs: usize,
    unfinished: usize,
    playlists: PlaylistImports,
) -> Option<TabBadge> {
    let jobs = playlists.jobs.read();
    let count = |of: fn(&ImportJobSummary) -> bool| jobs.iter().filter(|job| of(job)).count();
    TabBadge::first([
        (
            open_songs.saturating_add(count(needs_its_listener)),
            TabBadgeTone::Attention,
        ),
        (
            unfinished.saturating_add(count(is_on_its_way)),
            TabBadgeTone::Active,
        ),
    ])
}

#[component]
pub fn PlaylistImportsSection(
    imports: PlaylistImports,
    /// What stands there while nothing was imported.
    none: &'static str,
    is_offline: bool,
    /// None asks the server of the page.
    #[props(!optional)]
    load_diagnostics: Option<DiagnosticsLoader>,
) -> Element {
    let t = use_i18n();
    let PlaylistImports {
        jobs,
        is_known,
        mut shown,
        mut list,
        ..
    } = imports;
    let mut wide = use_signal(|| false);
    // The page can be gone before the section is.
    use_drop(move || {
        if let Ok(mut shown) = shown.try_write() {
            *shown = None;
        }
    });
    let is_asking = *list.state().read() == UseResourceState::Pending;
    let refused = (imports.refused)();
    let sources = use_callback(move |job: String| {
        rsx! {
            Sources { imports, job }
        }
    });
    rsx! {
        ListByItself { loads_again: imports.loads_again,
            section {
                class: "space-y-[12px]",
                onresize: move |e: Event<ResizeData>| {
                    let is_wide = own_width(&e).is_some_and(|width| width >= WIDE_LIST_PX);
                    if is_wide != *wide.peek() {
                        wide.set(is_wide);
                    }
                },
                div { class: "flex items-center justify-between gap-[12px]",
                    h2 { class: "min-w-0 text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary [overflow-wrap:anywhere]",
                        "{t.activity_playlist_imports()}"
                    }
                    RefreshIcon {
                        name: t.activity_refresh_playlist_imports(),
                        busy: is_asking,
                        held: is_offline.then(|| t.downloads_reconnecting()),
                        onclick: move |()| list.restart(),
                    }
                }
                if is_known() && refused.is_some() && !is_offline {
                    p {
                        role: "status",
                        class: "text-[13px] leading-[1.5] text-beet-text-secondary -mt-[6px]",
                        "{t.activity_refresh_failed()}"
                    }
                }
                TransferList {
                    rows: (jobs.read().iter())
                        .map(|job| import_job_row(t, job, ASKED_JOBS.read().contains_key(&job.job_id)))
                        .collect::<Vec<_>>(),
                    empty: Some(match refused {
                        _ if is_known() => rsx! {
                            ImportsMessage { text: none }
                        },
                        Some(reason) => rsx! {
                            LoadFailed {
                                wide: wide(),
                                reason,
                                busy: is_asking,
                                on_again: move |()| list.restart(),
                            }
                        },
                        None => rsx! {
                            ImportsMessage { text: t.activity_loading_playlist_imports(), loading: true }
                        },
                    }),
                    handlers: ListHandlers {
                        on_action: imports.on_action,
                        stop: None,
                        check: None,
                        load_choices: imports.load_choices,
                        import: imports.import,
                        sources: Some(sources),
                    },
                    on_clear: move |()| imports.clear.call(()),
                    clearing: (imports.is_clearing)(),
                    nested: true,
                }
                if let Some(job) = shown() {
                    LiveDetails {
                        key: "{job}",
                        details: (jobs.read().iter()).find(|now| now.job_id == job).map(|job| import_details(t, job)),
                        load_diagnostics,
                        on_close: move |()| shown.set(None),
                    }
                }
            }
        }
    }
}

/// The sources of a song that nobody could decide on, inside its card.
#[component]
fn Sources(imports: PlaylistImports, job: String) -> Element {
    let t = use_i18n();
    let jobs = imports.jobs.read();
    let Some(now) = jobs.iter().find(|now| now.job_id == job) else {
        return rsx! {};
    };
    let busy = ASKED_JOBS.read().contains_key(&job);
    let held = use_held();
    let look = match held {
        Some(_) => HELD_LOOK,
        None => "cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
    };
    let pick = use_callback(move |place: Option<usize>| {
        if held.is_none() {
            imports.pick_source.call((job.clone(), place));
        }
    });
    rsx! {
        div { class: "mt-[14px] pt-[14px] border-t border-beet-border-subtle flex flex-wrap items-center gap-[8px]",
            for source in now.candidates.iter() {
                button {
                    key: "{source.candidate_index}",
                    r#type: "button",
                    disabled: busy,
                    aria_disabled: held.is_some(),
                    title: held.map_or_else(|| source.label.clone(), str::to_string),
                    class: "inline-flex flex-wrap items-center gap-x-[8px] min-h-[44px] px-[16px] py-[6px] rounded-[22px] bg-beet-surface-high border border-beet-border-default not-aria-disabled:hover:bg-beet-surface-highest not-aria-disabled:hover:border-beet-border-strong text-[13px] text-left text-beet-text-primary transition-colors {look}",
                    onclick: {
                        let place = source.candidate_index;
                        move |_| pick.call(Some(place))
                    },
                    span { class: "font-medium [overflow-wrap:anywhere]", "{source.source}" }
                    span { class: "tabular-nums-mono text-[12px] text-beet-text-secondary", "{source.quality}" }
                    if source.is_lossy {
                        span { class: "px-[8px] py-[2px] rounded-full bg-beet-gold-surface text-beet-gold tabular-nums-mono text-[11px] font-semibold",
                            "{t.activity_lossy_badge()}"
                        }
                    }
                }
            }
            button {
                r#type: "button",
                disabled: busy,
                aria_disabled: held.is_some(),
                title: held,
                class: "inline-flex items-center min-h-[44px] px-[16px] rounded-full text-[13px] font-medium text-beet-text-secondary not-aria-disabled:hover:text-beet-text-primary not-aria-disabled:hover:bg-beet-surface-high transition-colors {look}",
                onclick: move |_| pick.call(None),
                "{t.activity_skip()}"
            }
        }
    }
}
