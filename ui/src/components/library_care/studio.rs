//! Library Care: missing covers and lyrics first, then the other things a scan of the library finds.

use std::cell::Cell;
use std::rc::Rc;

use dioxus::prelude::*;
use shared::library_care::{
    AuditedFolderSummary, BackfillEntrySummary, BackfillJobState, BackfillJobStatus,
    BackfillRequest, CareAsset, CareTrackSelection, DuplicatesReport, LibraryAuditReport,
    LowBitrateQuery, LowBitrateReport, ReplacementReviewRequest, DEFAULT_BACKFILL_LIMIT,
};
use shared::system::ReadinessSeverity;
use soulbeet_i18n::use_i18n;

use super::focus::{element, focus_soon, once};
use super::gap_box::{
    Act, Facts, GapBox, Gaps, Pair, DOTS_ID, ROW, ROW_ACTIVE, ROW_COUNT, ROW_NAME, TITLE_ID,
};
use super::loaded::{reason, use_loaded};
use super::press_guard::use_press_guard;
use super::replace_dialog::ReplaceDialog;
use super::server::CareApi;
use super::tools::{DuplicatesTool, FilesTool, MissedTool, QualityTool, UnmatchedTool, LOW_KBPS};
use crate::{
    sleep_ms, use_auth, IconAudioBars, IconChevronLeft, IconChevronRight, IconCopy, IconFolder,
    IconMusic, IconRefreshCw, IconShieldAlert, SelectOption, StudioSelect,
};

/// Songs and albums a scan names in each list.
const SCAN_SAMPLE: usize = 50;
/// How long a run may say nothing before this page asks for it.
const QUIET_MS: u32 = 2_500;
const PAGE_ID: &str = "library-care";
const TOOL_TITLE_ID: &str = "care-tool-title";

/// The run this app saw at work and whose result was not read yet. A result found on opening the
/// page is old news.
static UNREAD: GlobalSignal<Option<String>> = Signal::global(|| None);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tool {
    Duplicates,
    Quality,
    Files,
    Unmatched,
    Missed,
}

impl Tool {
    /// The row that opens it.
    fn row_id(self) -> &'static str {
        match self {
            Tool::Duplicates => "care-issue-duplicates",
            Tool::Quality => "care-issue-quality",
            Tool::Files => "care-issue-files",
            Tool::Unmatched => "care-issue-unmatched",
            Tool::Missed => TITLE_ID,
        }
    }
}

/// The newer of two reports about the listener's runs, which can arrive in any order.
fn newer(known: Option<BackfillJobStatus>, heard: BackfillJobStatus) -> BackfillJobStatus {
    let progress = |run: &BackfillJobStatus| {
        (
            run.state.is_terminal(),
            run.state == BackfillJobState::Scanning,
            run.processed,
            run.stopping,
        )
    };
    match known {
        Some(known) if known.job_id == heard.job_id && progress(&known) > progress(&heard) => known,
        _ => heard,
    }
}

fn written(run: &BackfillJobStatus) -> Gaps {
    Gaps {
        covers: run.artwork_written,
        lyrics: run.lyrics_written,
    }
}

/// What `run` added since a scan that saw `seen` of it.
fn added_since(run: Option<&BackfillJobStatus>, seen: Option<&(String, Gaps)>) -> Gaps {
    let Some(run) = run.filter(|run| !run.replacing) else {
        return Gaps::default();
    };
    let before = seen
        .filter(|(id, _)| *id == run.job_id)
        .map_or(Gaps::default(), |(_, gaps)| *gaps);
    let now = written(run);
    Gaps {
        covers: now.covers.saturating_sub(before.covers),
        lyrics: now.lyrics.saturating_sub(before.lyrics),
    }
}

/// The page on the website, for the signed-in listener.
#[component]
pub fn LibraryCareStudio(
    /// The listener's run as the server last reported it.
    #[props(default)]
    live_backfill: Option<BackfillJobStatus>,
    #[props(default)] on_backfill_update: Option<EventHandler<Option<BackfillJobStatus>>>,
    on_open_retag: EventHandler<String>,
    #[props(default)] on_navigate_route: Option<EventHandler<String>>,
    #[props(default)] on_toast: Option<EventHandler<String>>,
    #[props(default)] refresh_rev: u64,
) -> Element {
    let auth = use_auth();
    let server = use_hook(|| CareApi::new(auth));
    rsx! {
        LibraryCarePage {
            server,
            live_backfill,
            on_backfill_update,
            on_open_retag,
            on_navigate_route,
            on_toast,
            refresh_rev,
        }
    }
}

/// Library Care, talking to `server`. A client gives it a new key for another account.
#[component]
pub fn LibraryCarePage(
    server: CareApi,
    #[props(default)] live_backfill: Option<BackfillJobStatus>,
    /// Told what this page learns about the run before the client hears of it.
    #[props(default)]
    on_backfill_update: Option<EventHandler<Option<BackfillJobStatus>>>,
    /// Opens the dialog that fixes the match of a song.
    on_open_retag: EventHandler<String>,
    /// Opens another page, such as `/activity?tab=imports`.
    #[props(default)]
    on_navigate_route: Option<EventHandler<String>>,
    #[props(default)] on_toast: Option<EventHandler<String>>,
    /// Changes when the library changed.
    #[props(default)]
    refresh_rev: u64,
) -> Element {
    let t = use_i18n();
    let mut tool = use_signal(|| None::<Tool>);
    // The songs without a match that the listener opened, whatever runs meanwhile.
    let mut missed = use_signal(Vec::<BackfillEntrySummary>::new);
    let tool_guard = use_press_guard();
    let box_guard = use_press_guard();
    let mut folder = use_signal(|| None::<String>);
    let mut folders = use_signal(Vec::<AuditedFolderSummary>::new);
    let mut scans = use_signal(|| 0u64);

    let scan = use_loaded::<LibraryAuditReport>();
    let duplicates = use_loaded::<DuplicatesReport>();
    let quality = use_loaded::<LowBitrateReport>();
    let mut unwell = use_signal(|| None::<ReadinessSeverity>);
    // What the run had written when the last scan came in.
    let mut seen_by_scan = use_signal(|| None::<(String, Gaps)>);

    let mut run = use_signal(|| None::<BackfillJobStatus>);
    // Counts what was heard of the run.
    let mut heard = use_signal(|| 0u64);
    // The run started here and the folder it looks at.
    let mut started = use_signal(|| None::<(String, Option<String>)>);
    let mut asked_for_run = use_signal(|| false);
    let mut starting = use_signal(|| false);
    let mut refused = use_signal(|| None::<String>);

    let mut chosen = use_signal(|| Pair::BOTH);
    let mut replacing = use_signal(|| false);
    let mut reviewing = use_signal(|| None::<ReplacementReviewRequest>);
    let frame_seen = use_hook(|| Rc::new(Cell::new(false)));

    let hear = use_callback(move |status: BackfillJobStatus| {
        let known = run.peek().clone();
        let was_running = known
            .as_ref()
            .is_some_and(|known| known.job_id == status.job_id && !known.state.is_terminal());
        let status = newer(known.clone(), status);
        heard += 1;
        if known.as_ref() == Some(&status) {
            return;
        }
        let at = |run: &BackfillJobStatus| (run.job_id.clone(), run.state, run.stopping);
        if known.as_ref().map(at) != Some(at(&status)) {
            // It was about the run as it was before.
            refused.set(None);
        }
        if !status.state.is_terminal() {
            *UNREAD.write() = Some(status.job_id.clone());
        } else if was_running {
            scans += 1;
        }
        run.set(Some(status));
    });
    let ask_for_run = use_callback({
        let server = server.clone();
        move |()| {
            let answer = server.run();
            let before = *heard.peek();
            async move {
                let answer = answer.await;
                // What was heard meanwhile is newer.
                if *heard.peek() != before {
                    return;
                }
                match answer {
                    Ok(Some(status)) => {
                        hear.call(status.clone());
                        if let Some(tell) = on_backfill_update {
                            tell.call(Some(status));
                        }
                    }
                    // The server knows no run any more, so one under way was cut off.
                    Ok(None) => {
                        let cut_off = run.peek().clone().filter(|run| !run.state.is_terminal());
                        if let Some(cut_off) = cut_off {
                            hear.call(BackfillJobStatus {
                                state: BackfillJobState::Failed,
                                ..cut_off
                            });
                        }
                    }
                    Err(_) => {}
                }
            }
        }
    });
    let mut leave_result = move || {
        refused.set(None);
        if run
            .peek()
            .as_ref()
            .is_some_and(|run| run.state.is_terminal())
        {
            *UNREAD.write() = None;
        }
    };
    use_drop(move || {
        if run
            .peek()
            .as_ref()
            .is_some_and(|run| run.state.is_terminal())
        {
            *UNREAD.write() = None;
        }
    });

    use_effect(use_reactive(&live_backfill, move |live| {
        if let Some(status) = live {
            hear.call(status);
        }
    }));

    let running = use_memo(move || {
        (run.read().as_ref())
            .filter(|run| !run.state.is_terminal())
            .map(|run| run.job_id.clone())
    });
    use_effect(move || {
        let Some(id) = running() else { return };
        spawn(async move {
            while running.peek().as_ref() == Some(&id) {
                let before = *heard.peek();
                sleep_ms(QUIET_MS).await;
                if *heard.peek() == before {
                    ask_for_run.call(()).await;
                }
            }
        });
    });

    use_effect({
        let server = server.clone();
        move || {
            let answer = server.readiness();
            spawn(async move {
                if let Ok(found) = answer.await {
                    unwell.set(Some(found.overall).filter(|overall| {
                        matches!(
                            overall,
                            ReadinessSeverity::Attention | ReadinessSeverity::ActionNeeded
                        )
                    }));
                }
            });
        }
    });

    use_effect(use_reactive(&refresh_rev, {
        let server = server.clone();
        move |_| {
            scans();
            let scope = folder();
            let (asks, of) = (server.clone(), scope.clone());
            scan.load(
                async move {
                    // The counts of a scan are read together with the run that changes them.
                    if !*asked_for_run.peek() {
                        ask_for_run.call(()).await;
                        asked_for_run.set(true);
                    }
                    let report = asks.audit(of.clone(), SCAN_SAMPLE).await?;
                    if *folder.peek() == of {
                        let now = run
                            .peek()
                            .as_ref()
                            .map(|run| (run.job_id.clone(), written(run)));
                        seen_by_scan.set(now);
                        if of.is_none() || folders.peek().is_empty() {
                            folders.set(report.folders_audited.clone());
                        }
                    }
                    Ok(report)
                },
                t,
            );
            duplicates.load(server.duplicates(scope.clone()), t);
            quality.load(
                server.low_quality(LowBitrateQuery {
                    folder_id: scope,
                    max_bitrate_kbps: Some(LOW_KBPS),
                    limit: Some(1),
                    ..LowBitrateQuery::default()
                }),
                t,
            );
        }
    }));

    let gaps = scan.known().map(|report| {
        let run = run.read();
        // A run over all folders says nothing about one of them.
        let counts = folder.read().is_none()
            || (started.read().as_ref()).is_some_and(|(id, of)| {
                run.as_ref().is_some_and(|run| run.job_id == *id) && *of == folder()
            });
        let added = added_since(
            run.as_ref().filter(|_| counts),
            seen_by_scan.read().as_ref(),
        );
        Gaps::after(&report.summary, added)
    });
    let shown_run =
        run().filter(|run| !run.state.is_terminal() || UNREAD.read().as_ref() == Some(&run.job_id));
    if shown_run.is_some() || gaps.is_some_and(|gaps| !gaps.none()) {
        frame_seen.set(true);
    }
    let facts = Facts {
        gaps,
        scan_failed: scan.failed().map(|failed| {
            // Only what the listener can act on is worth more than the plain sentence.
            if failed == t.care_server_too_old() {
                failed
            } else {
                t.care_check_failed().to_string()
            }
        }),
        scanning: scan.loading(),
        chosen: chosen(),
        replacing: replacing(),
        run: shown_run.clone(),
        refused: refused(),
        starting: starting(),
        seen: frame_seen.get(),
    };
    let wanted = facts.wanted();
    let shown = facts.show(t);
    let last_act = use_hook(|| Rc::new(Cell::new(None)));
    use_effect(use_reactive(&shown.act(), move |act| {
        if let (before @ Some(_), Some(now)) = (last_act.replace(act), act) {
            let stops = before == Some(Act::Stop) || now == Act::Stop;
            let retried = before == Some(Act::ScanAgain) && now == Act::Find;
            if before != act && (stops || retried) {
                box_guard.start();
            }
        }
    }));

    let took_off = use_callback(move |status: BackfillJobStatus| {
        *UNREAD.write() = Some(status.job_id.clone());
        started.set(Some((status.job_id.clone(), folder.peek().clone())));
        refused.set(None);
        hear.call(status.clone());
        if let Some(tell) = on_backfill_update {
            tell.call(Some(status));
        }
    });
    let asks = server.clone();
    let find = move || {
        if starting() || running.peek().is_some() || !wanted.any() {
            return;
        }
        starting.set(true);
        refused.set(None);
        let answer = asks.add_missing(BackfillRequest {
            selection: CareTrackSelection::AllMissingFromAudit {
                folder_id: folder.peek().clone(),
                limit: DEFAULT_BACKFILL_LIMIT,
            },
            artwork: wanted.covers,
            lyrics: wanted.lyrics,
            overwrite: false,
        });
        spawn(async move {
            match answer.await {
                Ok(status) => took_off.call(status),
                Err(e) => {
                    refused.set(Some(reason(&e, t)));
                    // Another device may have started one, or this one may have started after all.
                    ask_for_run.call(()).await;
                }
            }
            starting.set(false);
        });
    };
    let asks = server.clone();
    let stop = move || {
        if starting() {
            return;
        }
        refused.set(None);
        let answer = asks.stop();
        spawn(async move {
            match answer.await {
                Ok(Some(status)) => hear.call(status),
                Ok(None) => ask_for_run.call(()).await,
                Err(e) => refused.set(Some(reason(&e, t))),
            }
        });
    };

    let mut open = move |next: Tool| {
        remember_place();
        tool_guard.start();
        tool.set(Some(next));
        focus_soon(TOOL_TITLE_ID);
    };
    let mut see_songs = move || {
        missed.set((run.peek().as_ref()).map_or_else(Vec::new, |run| run.missed.clone()));
        open(Tool::Missed);
    };
    let act = {
        let (mut find, mut stop) = (find, stop);
        move |act: Act| match act {
            _ if box_guard.on() => {}
            Act::Find => find(),
            Act::Stop => stop(),
            Act::SeeSongs => see_songs(),
            Act::ScanAgain => {
                if !scan.loading() {
                    scans += 1;
                }
            }
            Act::Review => {
                let Pair { covers, lyrics } = chosen();
                reviewing.set(Some(ReplacementReviewRequest {
                    folder_id: folder.peek().clone(),
                    artwork: covers,
                    lyrics,
                    offset: 0,
                }));
            }
        }
    };
    let rescan = use_callback(move |()| {
        leave_result();
        scans += 1;
    });

    let fix_match = use_callback(move |song_id| {
        if !tool_guard.on() {
            on_open_retag.call(song_id);
        }
    });
    let go = use_callback(move |path| {
        if let (Some(go), false) = (on_navigate_route, tool_guard.on()) {
            go.call(path);
        }
    });
    let go = on_navigate_route.map(|_| go);

    if let Some(now) = tool() {
        let name = match now {
            Tool::Duplicates => t.care_duplicates_title(),
            Tool::Quality => t.care_low_bitrate_title(),
            Tool::Files => t.care_files_title(),
            Tool::Unmatched => t.care_unmatched_title(),
            Tool::Missed => t.care_status_not_found(),
        };
        return rsx! {
            div { id: PAGE_ID, class: "space-y-[12px]",
                div { class: "flex items-center min-h-[44px]",
                    button {
                        r#type: "button",
                        class: "-ml-[14px] -mr-[10px] w-[44px] h-[44px] shrink-0 rounded-full inline-flex items-center justify-center text-beet-text-primary cursor-pointer",
                        aria_label: t.modal_back(),
                        onclick: move |_| {
                            tool.set(None);
                            return_to_place(now.row_id());
                        },
                        IconChevronLeft { size: 20, class: "-translate-x-[5px]" }
                    }
                    h2 {
                        id: TOOL_TITLE_ID,
                        tabindex: "-1",
                        class: "flex-1 min-w-0 outline-none text-[20px] leading-[28px] font-bold text-beet-text-primary [overflow-wrap:anywhere]",
                        "{name}"
                    }
                }
                match now {
                    Tool::Duplicates => rsx! {
                        DuplicatesTool {
                            server,
                            report: duplicates,
                            scope: folder(),
                            guard: tool_guard,
                            on_rescan: rescan,
                            on_toast,
                        }
                    },
                    Tool::Quality => rsx! {
                        QualityTool {
                            server,
                            scope: folder(),
                            refresh: refresh_rev,
                            guard: tool_guard,
                            on_fix_match: fix_match,
                            on_go: go,
                            on_toast,
                        }
                    },
                    Tool::Files => rsx! {
                        FilesTool { scan, on_rescan: rescan, on_go: go }
                    },
                    Tool::Unmatched => rsx! {
                        UnmatchedTool { scan, on_rescan: rescan, on_fix_match: fix_match }
                    },
                    Tool::Missed => rsx! {
                        MissedTool { missed: missed() }
                    },
                }
            }
        };
    }

    let scanning = scan.loading();
    let of_scan =
        |count: fn(&LibraryAuditReport) -> usize| scan.known().map(|report| count(&report));
    let failed = scan.failed().is_some() && scan.known().is_none();

    rsx! {
        div { id: PAGE_ID,
            div { class: "flex flex-wrap items-center gap-x-[16px] min-h-[44px]",
                h2 { class: "md:flex-1 text-[20px] leading-[28px] font-bold text-beet-text-primary",
                    "{t.care_title()}"
                }
                if folders.read().len() > 1 {
                    div { class: "order-last w-full mt-[8px] md:order-none md:w-[192px] md:mt-0",
                        StudioSelect {
                            aria_label: Some(t.care_filter_folder_aria().to_string()),
                            value: folder().unwrap_or_default(),
                            options: std::iter::once(SelectOption::new("", t.care_all_my_folders()))
                                .chain(folders.read().iter().map(|f| SelectOption::new(&f.folder_id, &f.name)))
                                .collect::<Vec<_>>(),
                            on_change: move |id: String| {
                                leave_result();
                                scan.forget();
                                duplicates.forget();
                                quality.forget();
                                folder.set(Some(id).filter(|id| !id.is_empty()));
                            },
                        }
                    }
                }
                // The word gives way to the title: it wraps out of the button.
                div { class: "flex-1 md:flex-none min-w-[44px] flex justify-end",
                    button {
                        r#type: "button",
                        class: "min-w-0 h-[44px] -mr-[8px] md:-ml-[8px] px-[8px] rounded-[8px] grid grid-cols-[minmax(0,auto)] *:col-start-1 *:row-start-1 text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                        aria_label: t.care_scan_again(),
                        title: t.care_scan_again(),
                        aria_busy: scanning,
                        onclick: move |_| {
                            if !scan.loading() {
                                rescan.call(());
                            }
                        },
                        // Not ChangingWords: on a narrow phone only the icon stays.
                        for (now, word) in [(!scanning, t.care_scan_again()), (scanning, t.care_scanning())] {
                            span {
                                key: "{word}",
                                class: "h-[44px] overflow-hidden flex flex-wrap justify-end gap-x-[8px]",
                                class: if !now { "invisible" },
                                aria_hidden: !now,
                                span { class: "h-[44px] min-w-[28px] md:min-w-0 inline-flex items-center justify-end",
                                    IconRefreshCw { size: 16, class: if scanning { "animate-spin" } else { "" } }
                                }
                                span { class: "h-[44px] inline-flex items-center", "{word}" }
                            }
                        }
                    }
                }
            }

            div { class: "mt-[12px] grid items-start gap-x-[32px] gap-y-[7px] grid-cols-[repeat(auto-fit,minmax(min(100%,312px),1fr))]",
                GapBox {
                    shown,
                    dimmed: scanning,
                    on_choose: move |asset: CareAsset| {
                        let mut chosen = chosen.write();
                        let on = chosen.get_mut(asset);
                        *on = !*on;
                    },
                    on_act: act,
                    on_replace: move |on| {
                        leave_result();
                        replacing.set(on);
                        if !on {
                            box_guard.start();
                        }
                    },
                    on_songs: move |()| see_songs(),
                }

                section { class: "pt-[9px]",
                    h3 { class: "flex items-center min-h-[44px] text-[16px] leading-[22px] font-semibold text-beet-text-primary",
                        "{t.care_other_issues()}"
                    }
                    IssueRow {
                        id: Tool::Duplicates.row_id(),
                        icon: rsx! { IconCopy { size: 20 } },
                        name: t.care_duplicates_title(),
                        count: duplicates.known().map(|r| (r.total_groups, t.care_n_groups(r.total_groups as u64))),
                        failed: duplicates.failed().is_some(),
                        dimmed: duplicates.loading(),
                        on_open: move |_| open(Tool::Duplicates),
                    }
                    IssueRow {
                        id: Tool::Quality.row_id(),
                        icon: rsx! { IconAudioBars { size: 20 } },
                        name: t.care_low_bitrate_title(),
                        count: quality.known().map(|r| (r.total, t.care_n_songs(r.total as u64))),
                        failed: quality.failed().is_some(),
                        dimmed: quality.loading(),
                        on_open: move |_| open(Tool::Quality),
                    }
                    IssueRow {
                        id: Tool::Files.row_id(),
                        icon: rsx! { IconFolder { size: 20 } },
                        name: t.care_files_title(),
                        count: of_scan(|r| r.summary.split_albums + r.summary.untracked_on_disk + r.summary.missing_in_navidrome)
                            .map(|n| (n, t.care_n_issues(n as u64))),
                        failed,
                        dimmed: scanning,
                        on_open: move |_| open(Tool::Files),
                    }
                    IssueRow {
                        id: Tool::Unmatched.row_id(),
                        icon: rsx! { IconMusic { size: 20 } },
                        name: t.care_unmatched_title(),
                        count: of_scan(|r| r.summary.missing_mbids).map(|n| (n, t.care_n_songs(n as u64))),
                        failed,
                        dimmed: scanning,
                        on_open: move |_| open(Tool::Unmatched),
                    }
                    if let (Some(severity), Some(go)) = (unwell(), on_navigate_route) {
                        button {
                            r#type: "button",
                            class: "{ROW} {ROW_ACTIVE}",
                            onclick: move |_| go.call("/settings?tab=account&focus=status".to_string()),
                            IconShieldAlert { size: 20, class: "text-beet-gold" }
                            span { class: ROW_NAME, "{t.care_readiness_title()}" }
                            span { class: "{ROW_COUNT} text-beet-gold",
                                if severity == ReadinessSeverity::ActionNeeded {
                                    "{t.care_readiness_action()}"
                                } else {
                                    "{t.care_readiness_attention()}"
                                }
                            }
                            IconChevronRight { size: 16, class: "-ml-[4px] -mr-[5px] text-beet-text-secondary" }
                        }
                    }
                }
            }

            if let Some(request) = reviewing() {
                ReplaceDialog {
                    server,
                    request,
                    on_started: move |status| {
                        reviewing.set(None);
                        replacing.set(false);
                        took_off.call(status);
                    },
                    on_unsure: move |()| {
                        spawn(async move { ask_for_run.call(()).await });
                    },
                    on_close: move |had_files: bool| {
                        reviewing.set(None);
                        replacing.set(had_files);
                        if !had_files {
                            box_guard.start();
                            focus_soon(DOTS_ID);
                        }
                    },
                }
            }
        }
    }
}

/// One of the other things a scan finds. At 0 there is nothing to open.
#[component]
fn IssueRow(
    id: &'static str,
    icon: Element,
    name: &'static str,
    count: Option<(usize, String)>,
    failed: bool,
    dimmed: bool,
    on_open: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let opens = failed || count.as_ref().is_some_and(|(n, _)| *n > 0);
    rsx! {
        button {
            id,
            r#type: "button",
            class: "{ROW}",
            class: if opens { "{ROW_ACTIVE}" },
            disabled: !opens,
            onclick: move |_| on_open.call(()),
            span { class: "shrink-0 text-beet-text-secondary", {icon} }
            span { class: ROW_NAME, "{name}" }
            if failed {
                span { class: "{ROW_COUNT} text-beet-gold", "{t.care_not_checked()}" }
            } else if let Some((n, count)) = count {
                span {
                    class: "{ROW_COUNT} transition-opacity",
                    class: if n == 0 { "text-beet-text-tertiary" } else { "text-beet-text-secondary" },
                    class: if dimmed { "opacity-70" },
                    "{count}"
                }
            }
            span { class: "w-[16px] shrink-0 -ml-[4px] -mr-[5px] text-beet-text-secondary",
                if opens {
                    IconChevronRight { size: 16 }
                }
            }
        }
    }
}

/// Finds what scrolls around the page.
const PANE: &str = r#"let pane = document.getElementById("library-care")?.parentElement;
    while (pane && !/auto|scroll/.test(getComputedStyle(pane).overflowY)) pane = pane.parentElement;
    pane ??= document.scrollingElement;"#;

/// A tool starts at its top, wherever the page was.
fn remember_place() {
    document::eval(&format!("{PANE} window.careTop = pane.scrollTop;"));
    once(
        &element(TOOL_TITLE_ID),
        &format!(
            r#"{PANE}
            const page = document.getElementById("library-care").getBoundingClientRect();
            const over = page.top - Math.max(0, pane.getBoundingClientRect().top);
            if (over < 0) pane.scrollTop += over;"#
        ),
    );
}

fn return_to_place(row_id: &str) {
    once(
        &format!("!{}", element(TOOL_TITLE_ID)),
        &format!(
            r#"{PANE}
            pane.scrollTop = window.careTop ?? 0;
            {}?.focus({{ preventScroll: true }});"#,
            element(row_id)
        ),
    );
}
