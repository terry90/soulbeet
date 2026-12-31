//! The index wait: after an import, whether Navidrome lists the imported files (design 11.7).

use super::delete_guard::paths;
use super::library::SongFacts;
use super::scan::{self, ScanStart};
use crate::auth::UserId;
use crate::globals::send_user_event;
use crate::ledger::store::{self, IndexingSlot};
use crate::ledger::{IndexWait, JobEvent, JobState, Ledger, LedgerError, ScanBaseline, SlotResult};
use crate::services::NavidromeLookupError;
use async_trait::async_trait;
use shared::download::{
    DownloadEvent, DownloadProgress, IndexState, JobSlot, LibraryCheck, LibraryLook,
    LibraryLookAnswer,
};
use shared::failure::{
    Failure, FailureCode, RetryAdvice, Service, Stage, UserAction, UserActionCode,
};
use soulbeet::navidrome::models::NativeSong;
use soulbeet::navidrome::{NavidromeClient, ScanStatus};
use soulbeet::{ImportedItem, NavidromeError};
use sqlx::SqlitePool;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, warn};

const INDEX_POLL: Duration = Duration::from_secs(5);
const INDEX_GIVE_UP_SECS: i64 = 10 * 60;
/// The same for songs their listener asked to look for again, who waits for the answer.
const LOOK_GIVE_UP_SECS: i64 = 60;
/// Number of automatic retry scans after a transient Navidrome scan failure (e.g. busy/locked/timeout).
const MAX_TRANSIENT_SCAN_RETRIES: u8 = 2;
/// Number of automatic retry scans when the first scan completes without listing the new file
/// (for example due to a concurrent watcher scan race).
const MAX_MISS_SCAN_RETRIES: u8 = 1;
pub(crate) const LOOKUP_PAGE: u32 = 100;
/// How many pages of the songs Navidrome added last a file no text finds is looked for in.
const NEWEST_PAGES: u32 = 3;

pub(crate) enum Step {
    Wait(IndexWait),
    StartScan(IndexWait),
    Fail(Failure),
}

/// Wakes the loop before its next poll.
static LOOK: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Looks in Navidrome again for the songs of `looks` it did not list after their import. It only
/// asks Navidrome to scan: nothing is searched, downloaded or imported, and no file changes.
pub(crate) async fn look_again(
    ledger: &Ledger,
    user: &UserId,
    looks: Vec<LibraryLook>,
    now: i64,
) -> Result<LibraryLookAnswer, LedgerError> {
    let untold = ledger.untold(looks.iter().map(|look| look.job_id.clone()).collect());
    let looked = ledger.look_again(user, looks, now).await?;
    if !looked.moved.is_empty() {
        send_user_event(user, DownloadEvent::Progress(looked.moved)).await;
        drop(untold);
        LOOK.notify_one();
    }
    Ok(looked.answer)
}

/// What to do with songs Navidrome does not list, given the scan status just read and whether the
/// wait gave up (D8): scanning: Wait unchanged; no baseline: StartScan with the baseline set from
/// status (last_scan, last_start); ended_after(baseline.last_scan): Fail(not_found_after_scan);
/// last_start later than baseline.started, and error set or last_start later than last_scan:
/// Fail(scan_failed(&error)); gave up: Fail(no_scan_possible); else Wait unchanged.
pub(crate) fn next_step(wait: &IndexWait, status: &ScanStatus, gave_up: bool) -> Step {
    // None while Navidrome scans: a scan already running may have walked past the file.
    let Some(started) = status.last_start() else {
        return Step::Wait(wait.clone());
    };
    match wait.baseline {
        None => Step::StartScan(IndexWait {
            baseline: Some(ScanBaseline {
                last_scan: status.last_scan,
                started,
            }),
            ..wait.clone()
        }),
        Some(baseline) if status.ended_after(baseline.last_scan) => {
            Step::Fail(not_found_after_scan())
        }
        // A scan begun after the baseline, Navidrome idle and lastScan unchanged, failed. A
        // failed phase stores its error and leaves lastScan as it was; failing to prepare the
        // libraries stores no error (scanner/scanner.go:130-135), and then the start is later
        // than lastScan: a completed scan sets lastScan after its start (scanner/scanner.go:
        // 292-326, persistence/library_repository.go:169-174), and a status read while one
        // completes still counts elapsedTime from its start (scanner/controller.go:126-147).
        // An error from before the baseline, with no scan begun since, is stale.
        Some(baseline)
            if started > baseline.started
                && (!status.error.is_empty() || started > status.last_scan) =>
        {
            Step::Fail(scan_failed(&status.error))
        }
        _ if gave_up => Step::Fail(no_scan_possible()),
        _ => Step::Wait(wait.clone()),
    }
}

/// Whether `song` is the imported file at `item` (relative to its library) of `size` bytes:
/// their paths are of one file (`is_same_path`) and the sizes are equal.
pub(crate) fn is_imported_file(song: &NativeSong, item: &Path, size: u64) -> bool {
    song.size == size && is_same_path(Path::new(&song.path), item)
}

/// Whether the shorter of the two paths, by components, ends the longer.
pub(crate) fn is_same_path(listed: &Path, item: &Path) -> bool {
    // Every path ends with the empty one.
    let named = |path: &Path| path.components().next().is_some();
    named(listed) && named(item) && (listed.ends_with(item) || item.ends_with(listed))
}

/// What Navidrome's text sanitizer drops besides white space (utils/str/sanitize_strings.go:14-28):
/// slashes become spaces, the typographic quotes Clear maps to `'` and `"` (utils/str/str.go:9-12)
/// and the quotes, brackets, braces, parentheses and commas of ignoredCharsRegex go. Removing
/// accents (sanitize.Accents) only ever writes letters, and the words are split on white space.
const NAVIDROME_DROPS: [char; 28] = [
    '\\', '/', '\'', '"', '[', ']', '(', ')', '{', '}', ',', '\u{2018}', '\u{2019}', '\u{201b}',
    '\u{2032}', '\u{201c}', '\u{201d}', '\u{ff02}', '\u{3003}', '\u{2ee}', '\u{5f2}', '\u{1cd3}',
    '\u{2033}', '\u{2036}', '\u{2f6}', '\u{2ba}', '\u{2dd}', '\u{201f}',
];

/// Whether Navidrome's full-text filter keeps a word of `text`. A text it keeps nothing of is no
/// filter: Navidrome drops it and lists every song (persistence/sql_restful.go:26-35). The native
/// `title` filter is the MBID match or the search backend's (sql_restful.go:109-117). The legacy
/// backend drops a text SanitizeStrings leaves nothing of (persistence/sql_search_like.go:51-58),
/// which is this rule; the default FTS backend (conf/configuration.go:1001) searches a text with
/// no FTS token by LIKE without its quotes and drops it only when that is empty
/// (persistence/sql_search_fts.go:358-370), so this rule covers it too. Any other symbol is kept,
/// so the band `!!!` is a word.
pub(crate) fn navidrome_keeps(text: &str) -> bool {
    text.chars()
        .any(|c| !c.is_whitespace() && !NAVIDROME_DROPS.contains(&c))
}

/// The words Navidrome's full-text filter finds `item` by, as Navidrome's full_text holds the
/// title, album and artist names it shows (persistence/mediafile_repository.go:59-62), each word a
/// word prefix there (persistence/sql_search.go:62-76): "{artist} {title}" when Navidrome keeps a
/// word of it, else the album when it keeps one of that. None when it keeps nothing of either.
fn lookup_text(item: &ImportedItem) -> Option<String> {
    [
        format!("{} {}", item.artist, item.title),
        item.album.clone(),
    ]
    .into_iter()
    .find(|text| navidrome_keeps(text))
    .map(|text| text.trim().to_string())
}

/// The song Navidrome lists for each item of `import` its slots wait for (library_songs, the first
/// in id order), beside the item, in the items' order, and the error that ended the look early. A
/// slot that waits for every item is not found without one of them, so the look ends at the first
/// not listed. Every song library_songs took for an item's file teaches where the libraries are on
/// this machine (paths::learn_in), so a library with two such songs, on one page or on two, teaches
/// nothing.
async fn listed(
    db: &SqlitePool,
    navi: &NavidromeClient,
    import: &Import,
) -> (Vec<(usize, NativeSong)>, Option<NavidromeError>) {
    let wait = &import.wait;
    let own = import.own_items();
    let mut listed = Vec::with_capacity(wait.items.len());
    for (at, item) in wait.items.iter().enumerate() {
        if own.as_ref().is_some_and(|own| !own.contains(&at)) {
            continue;
        }
        let found = match library_songs(navi, &wait.library, item).await {
            Ok(found) => found,
            Err(e) => return (listed, Some(e)),
        };
        let Some(first) = found.first().cloned() else {
            match own {
                Some(_) => continue,
                None => break,
            }
        };
        let local = wait.library.join(&item.path);
        if let Err(e) = paths::learn_in(db, &found, &local).await {
            warn!(
                "Could not learn where Navidrome's libraries are on this machine from {}: {e}",
                local.display()
            );
        }
        listed.push((at, first));
    }
    (listed, None)
}

/// Every song Navidrome lists that is `item`'s file in `library`, in id order: looked up by its
/// recording MBID, then by lookup_text (D7), paging LOOKUP_PAGE at a time until a short page, or,
/// with no text Navidrome keeps, among the NEWEST_PAGES pages of the songs it added last, where a
/// file just imported is. Each candidate is checked with is_imported_file against the size of
/// library.join(item.path) on disk. Empty when none is or the file cannot be read.
pub(crate) async fn library_songs(
    navi: &NavidromeClient,
    library: &Path,
    item: &ImportedItem,
) -> Result<Vec<NativeSong>, NavidromeError> {
    let Ok(file) = tokio::fs::metadata(library.join(&item.path)).await else {
        return Ok(vec![]);
    };
    let size = file.len();
    let mut found = match &item.recording_mbid {
        Some(mbid) => lists(navi, mbid, &item.path, size).await?,
        None => vec![],
    };
    if found.is_empty() {
        found = match lookup_text(item) {
            Some(text) => lists(navi, &text, &item.path, size).await?,
            None => among_newest(navi, &item.path, size).await?,
        };
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(found)
}

/// Every song of the NEWEST_PAGES pages of LOOKUP_PAGE songs Navidrome added last (up to a short
/// page) that is the file at `item` of `size` bytes, each once (by id).
async fn among_newest(
    navi: &NavidromeClient,
    item: &Path,
    size: u64,
) -> Result<Vec<NativeSong>, NavidromeError> {
    let mut found = Found::default();
    for page in 0..NEWEST_PAGES {
        let start = page * LOOKUP_PAGE;
        let songs = navi.newest_songs(start, start + LOOKUP_PAGE).await?;
        let short = songs.len() < LOOKUP_PAGE as usize;
        found.add(songs, item, size);
        if short {
            break;
        }
    }
    Ok(found.songs)
}

/// Every song of every page the native `title` filter matches for `text` that is the file at
/// `item` of `size` bytes, each once (by id).
async fn lists(
    navi: &NavidromeClient,
    text: &str,
    item: &Path,
    size: u64,
) -> Result<Vec<NativeSong>, NavidromeError> {
    let mut found = Found::default();
    page_through(navi, text, |page| found.add(page, item, size)).await?;
    Ok(found.songs)
}

/// The songs a lookup took for an imported file so far, and their ids.
#[derive(Default)]
struct Found {
    songs: Vec<NativeSong>,
    ids: HashSet<String>,
}

impl Found {
    /// Adds each song of `page` that is_imported_file takes for the file at `item` of `size`
    /// bytes and that is not added yet.
    fn add(&mut self, page: Vec<NativeSong>, item: &Path, size: u64) {
        for song in page {
            if is_imported_file(&song, item, size) && self.ids.insert(song.id.clone()) {
                self.songs.push(song);
            }
        }
    }
}

/// Every present song the user of `navi` sees that may be `item`: each page of the native
/// `title` filter for its recording MBID, then for lookup_text, each song once. None when
/// Navidrome's filter keeps nothing of either, since no search can then show every song that
/// may be the item.
pub(crate) async fn candidates(
    navi: &NavidromeClient,
    item: &ImportedItem,
) -> Result<Option<Vec<NativeSong>>, NavidromeError> {
    let texts: Vec<String> = item
        .recording_mbid
        .iter()
        .filter(|mbid| navidrome_keeps(mbid))
        .cloned()
        .chain(lookup_text(item))
        .collect();
    if texts.is_empty() {
        return Ok(None);
    }
    let (mut songs, mut seen) = (Vec::new(), HashSet::new());
    for text in &texts {
        page_through(navi, text, |page| {
            songs.extend(page.into_iter().filter(|song| seen.insert(song.id.clone())));
        })
        .await?;
    }
    Ok(Some(songs))
}

/// Upper bound on pages read by `page_through` so a broad title query or stuck pagination cannot
/// stall the global `IndexRunner` indefinitely.
const MAX_LOOKUP_PAGES: u32 = 20;

/// Hands `take` each page of LOOKUP_PAGE songs the native `title` filter matches for `text`,
/// in order, up to a short page or `MAX_LOOKUP_PAGES`.
async fn page_through(
    navi: &NavidromeClient,
    text: &str,
    mut take: impl FnMut(Vec<NativeSong>),
) -> Result<(), NavidromeError> {
    let mut start = 0;
    for _ in 0..MAX_LOOKUP_PAGES {
        let page = navi.find_songs(text, start, start + LOOKUP_PAGE).await?;
        let short = page.len() < LOOKUP_PAGE as usize;
        take(page);
        if short {
            return Ok(());
        }
        start += LOOKUP_PAGE;
    }
    warn!(
        "Index lookup for '{}' hit MAX_LOOKUP_PAGES ({}); stopping pagination",
        text, MAX_LOOKUP_PAGES
    );
    Ok(())
}

pub(crate) fn not_found_after_scan() -> Failure {
    Failure::new(
        FailureCode::IndexNotFoundAfterScan,
        Stage::Index,
        RetryAdvice::NotRetryable,
        "Navidrome scanned the library after this import and does not list the file",
    )
}

pub(crate) fn no_scan_possible() -> Failure {
    Failure::new(
        FailureCode::IndexNoScanPossible,
        Stage::Index,
        RetryAdvice::NeedsUser,
        "Navidrome has not scanned for 10 minutes since this import, and no Navidrome account linked to Soulbeet may start a scan",
    )
    .with_user_action(UserAction::new(
        UserActionCode::EnableIndexing,
        "Sign in to Soulbeet once as a Navidrome admin, enable Navidrome's file watcher, or set a scan schedule",
        "Soulbeet sign-in or Navidrome",
    ))
}

/// As `no_scan_possible`, for a look that waits for nobody.
fn nobody_may_scan() -> Failure {
    Failure {
        message: "Navidrome does not list the file, and no Navidrome account linked to Soulbeet may start a scan".into(),
        ..no_scan_possible()
    }
}

/// Navidrome's last scan failed with `error`, empty when Navidrome stored none.
pub(crate) fn scan_failed(error: &str) -> Failure {
    if error.is_empty() {
        return Failure::new(
            FailureCode::ScanFailed,
            Stage::Index,
            RetryAdvice::SameSourceLater,
            "Navidrome's scan failed without giving a reason",
        );
    }
    Failure::new(
        FailureCode::ScanFailed,
        Stage::Index,
        RetryAdvice::SameSourceLater,
        format!("Navidrome's scan failed: {error}"),
    )
    .with_cause(Service::Navidrome, None, error)
}

/// Where a round gets a user's Navidrome. The server's is navidrome_client_for_user.
#[async_trait]
pub(crate) trait NavidromeOf: Send + Sync {
    async fn navidrome_of(
        &self,
        user: &UserId,
    ) -> Result<Arc<NavidromeClient>, NavidromeLookupError>;

    /// Dedicated Navidrome admin service account `(username, client)`, if configured.
    async fn navidrome_admin(
        &self,
    ) -> Result<Option<(String, Arc<NavidromeClient>)>, NavidromeLookupError> {
        Ok(None)
    }
}

/// The server's Navidrome per user: the cached client navidrome_client_for_user builds.
pub(crate) struct ServerNavidrome;

#[async_trait]
impl NavidromeOf for ServerNavidrome {
    async fn navidrome_of(
        &self,
        user: &UserId,
    ) -> Result<Arc<NavidromeClient>, NavidromeLookupError> {
        crate::services::navidrome_client_for_user(&user.to_string()).await
    }

    async fn navidrome_admin(
        &self,
    ) -> Result<Option<(String, Arc<NavidromeClient>)>, NavidromeLookupError> {
        crate::services::navidrome_admin_client().await
    }
}

/// How many automatic retry scans `IndexRunner` allows for `failure` before failing the wait.
fn scan_retry_limit(failure: &Failure) -> u8 {
    match failure.code {
        FailureCode::ScanFailed => MAX_TRANSIENT_SCAN_RETRIES,
        FailureCode::IndexNotFoundAfterScan => MAX_MISS_SCAN_RETRIES,
        _ => 0,
    }
}

/// What a runner holds between rounds, by slot: the wait as it last persisted it, or that it
/// ended, so a round never acts on an older copy its own write has not replaced in the database
/// yet; when the runner first held it; whether a failed scan request for it was logged; and how
/// many retry scans have been triggered after a transient scan failure or initial scan miss. A
/// round drops the slots indexing_slots no longer returns.
#[derive(Default)]
pub(crate) struct IndexRunner {
    waits: HashMap<JobSlot, Held>,
    /// On Soulful's clock. A wait a restart interrupted gets its give-up time from here.
    held_since: HashMap<JobSlot, i64>,
    scan_warned: HashSet<JobSlot>,
    scan_retries: HashMap<JobSlot, u8>,
}

/// A slot's wait as the runner holds it.
enum Held {
    Waiting(IndexWait),
    /// The slot ended (Done or Failed) waiting as the wait stored with `since`. A slot moved back
    /// to indexing waits from a later time (a reindex) and is held again.
    Ended {
        since: i64,
    },
}

/// The slots of one import that wait alike, and the wait as the runner knows it.
struct Import {
    wait: IndexWait,
    rows: Vec<DownloadProgress>,
    /// Each slot's result, as stored.
    results: Vec<(JobSlot, SlotResult)>,
    /// The later of when the import ended and when the runner first held it: a downtime does not
    /// count against the wait.
    since: i64,
}

impl Import {
    fn slots(&self) -> Vec<JobSlot> {
        self.rows.iter().filter_map(|row| row.job.clone()).collect()
    }

    /// The item that is each slot's own file, in the slots' order; None when an import does not
    /// say so for each, and every slot waits for every item.
    fn own_items(&self) -> Option<Vec<usize>> {
        (self.results.iter())
            .map(|(slot, result)| match result {
                SlotResult::Imported {
                    slots: Some(slots), ..
                } if slots.len() == self.wait.items.len() => {
                    slots.iter().position(|owner| owner == slot)
                }
                _ => None,
            })
            .collect()
    }

    /// The slots whose files `songs` are, and the others.
    fn split(self, songs: &[(usize, NativeSong)]) -> (Option<Import>, Option<Import>) {
        type Slot = (usize, (DownloadProgress, (JobSlot, SlotResult)));
        let own = self.own_items();
        let whole = songs.len() == self.wait.items.len();
        let slots = self.rows.into_iter().zip(self.results).enumerate();
        let (found, others): (Vec<Slot>, Vec<Slot>) = slots.partition(|(slot, _)| match &own {
            Some(own) => songs.iter().any(|(at, _)| *at == own[*slot]),
            None => whole,
        });
        let part = |slots: Vec<Slot>| {
            let (rows, results): (Vec<_>, Vec<_>) = slots.into_iter().map(|(_, slot)| slot).unzip();
            (!rows.is_empty()).then(|| Import {
                wait: self.wait.clone(),
                rows,
                results,
                since: self.since,
            })
        };
        (part(found), part(others))
    }

    /// Whether its listener asked to look for it again.
    fn asked_for(&self) -> bool {
        self.rows.iter().any(DownloadProgress::is_checking)
    }

    /// When Navidrome was last asked for it, now that the wait ended and `at` was the last time in
    /// it. Always later than the look before, which tells a client that there was another.
    fn looked(&self, at: Option<i64>) -> Option<i64> {
        let last = (self.rows.iter()).find_map(|row| match row.library_check {
            Some(LibraryCheck::Again { last }) => last,
            _ => None,
        });
        match (at, last) {
            (Some(at), Some(last)) => Some(at.max(last + 1)),
            (at, last) => at.or(last),
        }
    }

    /// Whether the wait gave up at `now`.
    fn given_up(&self, now: i64) -> bool {
        let limit = match self.asked_for() {
            true => LOOK_GIVE_UP_SECS,
            false => INDEX_GIVE_UP_SECS,
        };
        now - self.since >= limit
    }
}

/// One round at `now`: reads indexing_slots, groups them by user and import, and for each user
/// asks `navidrome` for a client and reads the scan status once.
///
/// - A slot whose row, wait or result cannot be read ends failed (Unreadable), logged once.
/// - NotLinked/NoServer: the slots are Done, rows with no index (D9).
/// - Another lookup or status error: Wait, and Fail with e.failure(Stage::Index, e.to_string())
///   once INDEX_GIVE_UP_SECS have passed since the import's `since`, counted from no earlier
///   than when the runner first held it.
/// - A slot the runner holds no wait for gets its row sent and recorded (Slots { Indexing })
///   with index Waiting.
/// - listed() runs when Navidrome is idle and its lastScan differs from `checked` (which it
///   then becomes). The slots whose files it finds end at once; the others go on waiting.
/// - StartScan: scan::start_scan_for is called once for every import of the user that asks for
///   it, which starts the scan with the user's own account or another linked one Navidrome lets
///   start it. The scan and getScanStatus are the server's (core::scan), so the baseline read
///   with the user's account holds for a scan another account starts. When no linked account
///   may start one (NoAccount) the wait keeps its baseline and is left to the watcher or a
///   schedule. An error keeps the wait without the new baseline, so the next idle round asks
///   again, and fails it as a status error does once given up; it is logged at warn once per
///   wait, then at debug.
/// - Listed: rows with index Listed, Settled { Done } with each slot's result listing the songs
///   listed() found. Fail(f): rows with index Failed(f), Slots { Failed }. A changed wait:
///   Indexing. Rows go out with send_user_event.
/// - A job whose own rows are still on their way (`Untold`) is left to the next round.
pub(crate) async fn index_round(
    db: &SqlitePool,
    ledger: &Ledger,
    navidrome: &dyn NavidromeOf,
    runner: &mut IndexRunner,
    now: i64,
) {
    let store::Indexing {
        mut slots,
        unreadable,
    } = match store::indexing_slots(db).await {
        Ok(indexing) => indexing,
        Err(e) => {
            warn!("Could not read the imports waiting for Navidrome: {e}");
            return;
        }
    };
    if !unreadable.is_empty() {
        for (slot, e) in &unreadable {
            warn!("Ending the wait for Navidrome of {slot:?}, which cannot be read: {e}");
        }
        ledger.record(JobEvent::Unreadable(
            unreadable.into_iter().map(|(slot, _)| slot).collect(),
        ));
    }
    let present = |held: &JobSlot| slots.iter().any(|s| &s.slot == held);
    runner.waits.retain(|held, _| present(held));
    runner.held_since.retain(|held, _| present(held));
    runner.scan_warned.retain(present);
    runner.scan_retries.retain(|held, _| present(held));
    for slot in &slots {
        runner.held_since.entry(slot.slot.clone()).or_insert(now);
    }
    slots.retain(|held| !ledger.is_untold(&held.slot.job));
    for (user, imports, new) in group(runner, slots) {
        let navi = match navidrome.navidrome_of(&user).await {
            Err(NavidromeLookupError::NotLinked | NavidromeLookupError::NoServer) => {
                for import in imports {
                    end(db, ledger, runner, &user, import, Ending::Unlinked, now).await;
                }
                continue;
            }
            navi => navi,
        };
        if !new.is_empty() {
            let rows = new
                .into_iter()
                .map(|row| match row.is_checking() {
                    true => row,
                    false => DownloadProgress {
                        index: Some(IndexState::Waiting),
                        library_check: None,
                        ..row
                    },
                })
                .collect::<Vec<_>>();
            ledger.record(JobEvent::Slots {
                state: JobState::Indexing,
                rows: rows.clone(),
            });
            send_user_event(&user, DownloadEvent::Progress(rows)).await;
        }
        for import in &imports {
            for slot in import.slots() {
                runner
                    .waits
                    .insert(slot, Held::Waiting(import.wait.clone()));
            }
        }
        let read = match navi {
            Ok(navi) => match navi.get_scan_status().await {
                Ok(status) => Ok((navi, status)),
                Err(e) => Err(e.failure(Stage::Index, e.to_string())),
            },
            Err(e) => Err(e.failure(Stage::Index, e.to_string())),
        };
        match read {
            Ok((navi, status)) => {
                let read = Reading {
                    user: &user,
                    navi: &navi,
                    status: &status,
                };
                let mut scan = Vec::new();
                for import in imports {
                    let next = advance(db, ledger, runner, &read, import, now).await;
                    if let Some(asks) = next {
                        scan.push(asks);
                    }
                }
                if !scan.is_empty() {
                    start_scan(db, navidrome, ledger, runner, &read, scan, now).await;
                }
            }
            Err(failure) => {
                for import in imports {
                    let held = import.wait.clone();
                    give_up_after(db, ledger, runner, &user, import, held, &failure, now).await;
                }
            }
        }
    }
}

/// The slots of a round by user, each user's by import, and the rows of the slots the runner
/// holds no wait for. A slot whose wait the runner ended is left out while it is stored with that
/// wait's `since`.
fn group(
    runner: &IndexRunner,
    slots: Vec<IndexingSlot>,
) -> Vec<(UserId, Vec<Import>, Vec<DownloadProgress>)> {
    let mut users: Vec<(UserId, Vec<Import>, Vec<DownloadProgress>)> = Vec::new();
    for IndexingSlot {
        slot,
        user,
        row,
        wait,
        result,
    } in slots
    {
        let (wait, new) = match runner.waits.get(&slot) {
            Some(Held::Ended { since }) if *since == wait.since => continue,
            Some(Held::Waiting(held)) => (held.clone(), false),
            _ => (wait, true),
        };
        let since = wait
            .since
            .max(runner.held_since.get(&slot).copied().unwrap_or(wait.since));
        let at = match users.iter().position(|(u, ..)| *u == user) {
            Some(at) => at,
            None => {
                users.push((user, Vec::new(), Vec::new()));
                users.len() - 1
            }
        };
        let (_, imports, unheld) = &mut users[at];
        if new {
            unheld.push(row.clone());
        }
        match imports.iter_mut().find(|i| i.wait == wait) {
            Some(import) => {
                import.since = import.since.max(since);
                import.rows.push(row);
                import.results.push((slot, result));
            }
            None => imports.push(Import {
                wait,
                rows: vec![row],
                results: vec![(slot, result)],
                since,
            }),
        }
    }
    users
}

/// An import that asks for a scan: the wait it keeps once the scan is asked for, and the one it
/// keeps when asking fails.
struct ScanAsk {
    import: Import,
    started: IndexWait,
    unasked: IndexWait,
}

/// A user's Navidrome as one round read it: the user, the client and its scan status.
struct Reading<'a> {
    user: &'a UserId,
    navi: &'a Arc<NavidromeClient>,
    status: &'a ScanStatus,
}

/// Looks the import up when Navidrome scanned since it last did, ends the slots it finds, and takes
/// the next step for the others. An import that asks for a scan is given back for start_scan.
async fn advance(
    db: &SqlitePool,
    ledger: &Ledger,
    runner: &mut IndexRunner,
    read: &Reading<'_>,
    mut import: Import,
    now: i64,
) -> Option<ScanAsk> {
    let Reading { user, navi, status } = *read;
    let mut wait = import.wait.clone();
    if !status.scanning && wait.checked != Some(status.last_scan) {
        let (songs, error) = listed(db, navi, &import).await;
        let (found, others) = import.split(&songs);
        if let Some(found) = found {
            end(db, ledger, runner, user, found, Ending::Listed(songs), now).await;
        }
        import = others?;
        if let Some(e) = error {
            let failure = e.failure(Stage::Index, e.to_string());
            give_up_after(db, ledger, runner, user, import, wait, &failure, now).await;
            return None;
        }
        wait.checked = Some(status.last_scan);
    }
    match next_step(&wait, status, import.given_up(now)) {
        Step::Fail(f) => {
            let limit = scan_retry_limit(&f);
            let used = import
                .slots()
                .iter()
                .filter_map(|s| runner.scan_retries.get(s).copied())
                .max()
                .unwrap_or(0);
            if limit > 0 && used < limit && !import.given_up(now) {
                if let Some(started) = status.last_start() {
                    let next_attempt = used + 1;
                    for slot in import.slots() {
                        runner.scan_retries.insert(slot, next_attempt);
                    }
                    warn!(
                        "Navidrome index scan retry {next_attempt}/{limit} for {user} after: {}",
                        f.message
                    );
                    let retry_started = IndexWait {
                        baseline: Some(ScanBaseline {
                            last_scan: status.last_scan,
                            started,
                        }),
                        checked: Some(status.last_scan),
                        ..wait.clone()
                    };
                    let retry_unasked = IndexWait {
                        baseline: None,
                        checked: Some(status.last_scan),
                        ..wait
                    };
                    return Some(ScanAsk {
                        import,
                        started: retry_started,
                        unasked: retry_unasked,
                    });
                }
            }
            let failed = Ending::Failed(f, Some(now));
            end(db, ledger, runner, user, import, failed, now).await;
        }
        Step::StartScan(started) => {
            return Some(ScanAsk {
                import,
                started,
                unasked: wait,
            })
        }
        Step::Wait(wait) => keep(ledger, runner, import, wait),
    }
    None
}

/// Asks for one scan for every import of the user `read` is of in `asks`, with
/// scan::start_scan_for and the linked accounts `navidrome` gives, and keeps or gives up each
/// wait by the answer.
async fn start_scan(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    ledger: &Ledger,
    runner: &mut IndexRunner,
    read: &Reading<'_>,
    asks: Vec<ScanAsk>,
    now: i64,
) {
    let user = read.user;
    match scan::start_scan_for(db, navidrome, &scan::SCAN_ROLES, user, read.navi).await {
        Ok(started) => {
            // Navidrome's watcher or its schedule may still scan.
            if started == ScanStart::NoAccount {
                debug!("No Navidrome account linked to Soulbeet may start a scan for {user}");
            }
            for ask in asks {
                if started == ScanStart::NoAccount && ask.import.asked_for() {
                    let failed = Ending::Failed(nobody_may_scan(), Some(now));
                    end(db, ledger, runner, user, ask.import, failed, now).await;
                } else {
                    keep(ledger, runner, ask.import, ask.started);
                }
            }
        }
        // Without the baseline the next idle round asks again.
        Err(e) => {
            let slots: Vec<JobSlot> = asks.iter().flat_map(|ask| ask.import.slots()).collect();
            if slots.iter().any(|slot| !runner.scan_warned.contains(slot)) {
                warn!("Could not ask Navidrome to scan for {user}: {e}");
            } else {
                debug!("Could not ask Navidrome to scan for {user}: {e}");
            }
            runner.scan_warned.extend(slots);
            let failure = e.failure(Stage::Index, e.to_string());
            for ask in asks {
                give_up_after(db, ledger, runner, user, ask.import, ask.unasked, &failure, now)
                    .await;
            }
        }
    }
}

/// Fails the import with `failure` once the wait gave up; until then it keeps `wait`.
#[allow(clippy::too_many_arguments)]
async fn give_up_after(
    db: &SqlitePool,
    ledger: &Ledger,
    runner: &mut IndexRunner,
    user: &UserId,
    import: Import,
    wait: IndexWait,
    failure: &Failure,
    now: i64,
) {
    if import.given_up(now) {
        // It may have looked before Navidrome stopped answering.
        let looked_at = wait.checked.map(|_| now);
        let failed = Ending::Failed(failure.clone(), looked_at);
        end(db, ledger, runner, user, import, failed, now).await;
    } else {
        keep(ledger, runner, import, wait);
    }
}

/// Records `wait` for the import's slots when it changed.
fn keep(ledger: &Ledger, runner: &mut IndexRunner, import: Import, wait: IndexWait) {
    if wait == import.wait {
        return;
    }
    let slots = import.slots();
    for slot in &slots {
        runner
            .waits
            .insert(slot.clone(), Held::Waiting(wait.clone()));
    }
    ledger.record(JobEvent::Indexing {
        slots,
        wait: Box::new(wait),
    });
}

/// How an import's wait ends.
enum Ending {
    /// Navidrome lists the slots' songs, each beside its applied item: Done, rows with index
    /// Listed, each slot's result listing them.
    Listed(Vec<(usize, NativeSong)>),
    /// Failed, rows with index Failed, and when Navidrome was last asked for the songs, if it was.
    Failed(Failure, Option<i64>),
    /// A user without Navidrome: Done, rows with no index (D9).
    Unlinked,
}

/// Ends the import's slots at `now` as `ending` says and sends the user their rows.
async fn end(
    db: &SqlitePool,
    ledger: &Ledger,
    runner: &mut IndexRunner,
    user: &UserId,
    import: Import,
    ending: Ending,
    now: i64,
) {
    for slot in import.slots() {
        runner.waits.insert(
            slot,
            Held::Ended {
                since: import.wait.since,
            },
        );
    }
    let indexed = |index: Option<IndexState>, check: Option<LibraryCheck>| {
        (import.rows.iter())
            .map(|row| DownloadProgress {
                index: index.clone(),
                library_check: check,
                ..row.clone()
            })
            .collect::<Vec<_>>()
    };
    let rows = match ending {
        Ending::Unlinked => {
            let rows = indexed(None, Some(LibraryCheck::NotNeeded));
            ledger.record(JobEvent::Slots {
                state: JobState::Done,
                rows: rows.clone(),
            });
            rows
        }
        Ending::Failed(failure, at) => {
            // One nobody asked for does not hold back the first one somebody does.
            if import.asked_for() {
                ledger.note_missed(import.slots(), now);
            }
            let missed = LibraryCheck::Missed {
                at: import.looked(at),
            };
            let rows = indexed(Some(IndexState::Failed(failure)), Some(missed));
            ledger.record(JobEvent::Slots {
                state: JobState::Failed,
                rows: rows.clone(),
            });
            rows
        }
        Ending::Listed(listed) => {
            let items: Vec<ImportedItem> = (listed.iter())
                .map(|(at, _)| import.wait.items[*at].clone())
                .collect();
            let songs: Vec<SongFacts> = (listed.iter())
                .map(|(_, song)| SongFacts::from(song))
                .collect();
            let sonic_ids: Vec<String> = songs.iter().map(|s| s.song_id.clone()).collect();
            let untagged_paths: std::collections::HashSet<&std::path::Path> = import
                .results
                .iter()
                .filter_map(|(_, r)| match r {
                    SlotResult::Imported {
                        applied,
                        untagged: true,
                        ..
                    } => Some(applied.iter().map(|a| a.path.as_path())),
                    _ => None,
                })
                .flatten()
                .collect();
            let untagged_per_item: Vec<bool> = items
                .iter()
                .map(|it| untagged_paths.contains(it.path.as_path()))
                .collect();
            let job_ids: Vec<String> = import.slots().into_iter().map(|s| s.job).collect();
            let rows = indexed(Some(IndexState::Listed), None);
            // Record fast_acquisitions and any AllLossy auto-upgrade BEFORE marking the ledger
            // job Settled/Done so acquire_play::finalize_ready never races against this write.
            crate::core::archival::record_indexed_import_in(
                db,
                user,
                &items,
                &songs,
                &import.rows,
                &untagged_per_item,
                &job_ids,
            )
            .await;
            let results = import
                .results
                .into_iter()
                .map(|(slot, result)| (slot, listing(result, &songs)))
                .collect();
            ledger.record(JobEvent::Settled {
                state: JobState::Done,
                rows: rows.clone(),
                results,
            });
            crate::core::catalog::clear_recently_deleted_songs(user.as_str(), &sonic_ids);
            crate::core::sonic::SONIC.enqueue_song_ids(sonic_ids);
            crate::events::notify_user(
                user,
                &[
                    shared::events::StateDomain::Library,
                    shared::events::StateDomain::Mixes,
                ],
                None,
                None,
            );
            rows
        }
    };
    send_user_event(user, DownloadEvent::Progress(rows)).await;
}

/// `result` with `songs` as what Navidrome lists of its applied items.
fn listing(result: SlotResult, songs: &[SongFacts]) -> SlotResult {
    match result {
        SlotResult::Imported {
            applied,
            untagged,
            replaced,
            not_replaced,
            slots,
            ..
        } => SlotResult::Imported {
            applied,
            untagged,
            listed: Some(songs.to_vec()),
            replaced,
            not_replaced,
            slots,
        },
        // Never waits for Navidrome.
        other @ SlotResult::AlreadyInLibrary { .. } => other,
    }
}

/// Spawns the loop: index_round(&DB, &LEDGER, the server's NavidromeOf, ..) every INDEX_POLL.
/// Recovers from panics inside any single round so server-wide indexing never stalls permanently.
pub fn start() {
    use futures::FutureExt;

    tokio::spawn(async move {
        let mut runner = IndexRunner::default();
        let mut every = tokio::time::interval(INDEX_POLL);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = every.tick() => {}
                () = LOOK.notified() => {}
            }
            let res = std::panic::AssertUnwindSafe(index_round(
                &crate::db::DB,
                &crate::ledger::LEDGER,
                &ServerNavidrome,
                &mut runner,
                chrono::Utc::now().timestamp(),
            ))
            .catch_unwind()
            .await;
            if res.is_err() {
                warn!("Index round panicked; resetting runner state and continuing");
                runner = IndexRunner::default();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::UserId;
    use crate::core::delete_guard::test_support::{mtime, set_mtime};
    use crate::import_queue::test_support::{RecordingDeps, StubImporter};
    use crate::import_queue::{Duplicates, ImportJob, ImportQueue, JobOwner};
    use crate::ledger::{
        store, DuplicateRule, ImportDone, IndexWait, JobEvent, JobKind, JobState, Ledger, NewJob,
        ScanBaseline, SlotResult, StoredImport,
    };
    use crate::models::navidrome_library::NavidromeLibraryRow;
    use crate::server_fns::download::test_support::item;
    use crate::services::NavidromeLookupError;
    use crate::test_navidrome::{user_body, NavidromeEach, NavidromeFor, NavidromeStub};
    use shared::download::{
        DownloadEvent, DownloadProgress, DownloadQuery, DownloadState, IndexState, JobSlot,
    };
    use shared::failure::{FailureCode, Stage, UserActionCode};
    use shared::transfers::{song_status, SongStatus};
    use soulbeet::navidrome::models::NativeSong;
    use soulbeet::navidrome::ScanStatus;
    use soulbeet::{DriverChoice, ImportMode, ImportPlacement, ImportedItem};
    use sqlx::SqlitePool;
    use std::future::Future;
    use std::path::Path;
    use tokio::sync::broadcast;

    fn at(text: &str) -> chrono::DateTime<chrono::Utc> {
        text.parse().unwrap()
    }

    /// An idle status's elapsedTime is lastScan less the stored start (D8); a negative one means a
    /// scan began after the last completed one.
    fn status(scanning: bool, last: &str, elapsed_secs: i64, error: &str) -> ScanStatus {
        ScanStatus {
            scanning,
            count: 1342,
            last_scan: at(last),
            error: error.into(),
            elapsed_time: elapsed_secs * 1_000_000_000,
        }
    }

    const LOCKED: &str = "running GC: purging empty albums: database is locked"; // Task 2's sources

    #[test]
    fn navidrome_keeps_all_but_what_its_sanitizer_removes() {
        for (text, dropped) in [
            ("()", true),
            ("\"\" ()", true),
            (" / \\ ", true),
            ("“[ ]”", true),
            ("!!!", false),
            ("AC/DC", false),
            ("é", false),
            ("? +", false),
        ] {
            assert_eq!(navidrome_keeps(text), !dropped, "{text}");
        }
    }

    fn waiting(since: i64) -> IndexWait {
        IndexWait {
            import: "/downloads/Come Over [1f2e3d4c]/07.flac".into(),
            library: "/music".into(),
            items: vec![ImportedItem {
                path: "Kowloon/Come Over/07 Wake Up.flac".into(),
                recording_mbid: None,
                artist: "Kowloon".into(),
                title: "Wake Up".into(),
                album: "Come Over".into(),
                beets_id: None,
                release_mbid: None,
                match_per_mille: None,
            }],
            since,
            baseline: None,
            checked: None,
        }
    }

    /// Whether an import that waits since `since` gives up at `now`.
    fn given_up(since: i64, now: i64) -> bool {
        let import = Import {
            wait: waiting(since),
            rows: vec![],
            results: vec![],
            since,
        };
        import.given_up(now)
    }

    #[test]
    fn a_scan_already_running_at_the_first_look_is_waited_out_and_not_believed() {
        let first = waiting(1_000);
        assert!(
            matches!(next_step(&first, &status(true, "2026-11-15T10:00:00Z", 9, ""), given_up(1_000, 1_005)), Step::Wait(w) if w == first)
        );
        let Step::StartScan(started) = next_step(
            &first,
            &status(false, "2026-11-15T10:02:00Z", 4, ""),
            given_up(1_000, 1_010),
        ) else {
            panic!("the first idle look starts a scan")
        };
        assert_eq!(
            started.baseline,
            Some(ScanBaseline {
                last_scan: at("2026-11-15T10:02:00Z"),
                started: at("2026-11-15T10:01:56Z")
            })
        );
        assert!(matches!(
            next_step(
                &started,
                &status(false, "2026-11-15T10:02:00Z", 4, ""),
                given_up(1_000, 1_015)
            ),
            Step::Wait(_)
        ));
        assert_eq!(
            match next_step(
                &started,
                &status(false, "2026-11-15T10:03:00Z", 3, ""),
                given_up(1_000, 1_080)
            ) {
                Step::Fail(f) => f,
                _ => panic!("a later scan without the file"),
            },
            not_found_after_scan()
        );
    }

    #[test]
    fn a_scan_that_fails_after_the_import_fails_the_wait_and_an_older_error_does_not() {
        // The scan before the import failed: its error is there at the first look.
        let Step::StartScan(started) = next_step(
            &waiting(1_000),
            &status(false, "2026-11-15T10:02:00Z", -20, LOCKED),
            given_up(1_000, 1_005),
        ) else {
            panic!()
        };
        assert!(matches!(
            next_step(
                &started,
                &status(false, "2026-11-15T10:02:00Z", -20, LOCKED),
                given_up(1_000, 1_010)
            ),
            Step::Wait(_)
        ));
        // The scan Soulful asked for began at 10:02:30 and failed: lastScan unchanged, a later start.
        let Step::Fail(f) = next_step(
            &started,
            &status(false, "2026-11-15T10:02:00Z", -30, LOCKED),
            given_up(1_000, 1_015),
        ) else {
            panic!("a scan that began after the import failed")
        };
        assert_eq!(f, scan_failed(LOCKED));
        assert_eq!(
            (f.code, f.message.as_str()),
            (
                FailureCode::ScanFailed,
                "Navidrome's scan failed: running GC: purging empty albums: database is locked"
            )
        );
    }

    #[test]
    fn a_scan_that_fails_without_an_error_fails_the_wait_and_one_that_completes_does_not() {
        let Step::StartScan(started) = next_step(
            &waiting(1_000),
            &status(false, "2026-11-15T10:02:00Z", 4, ""),
            given_up(1_000, 1_005),
        ) else {
            panic!()
        };
        // Read while the scan begun at 10:02:30 completed: lastScan not yet moved, elapsedTime
        // counted from that start.
        assert!(matches!(
            next_step(
                &started,
                &status(false, "2026-11-15T10:02:00Z", 1, ""),
                given_up(1_000, 1_010)
            ),
            Step::Wait(_)
        ));
        // The scan begun at 10:02:30 failed preparing the libraries: no error stored.
        let Step::Fail(f) = next_step(
            &started,
            &status(false, "2026-11-15T10:02:00Z", -30, ""),
            given_up(1_000, 1_015),
        ) else {
            panic!("a scan that began after the import failed")
        };
        assert_eq!(
            (f.code, f.retry, f.message.as_str(), f.cause),
            (
                FailureCode::ScanFailed,
                RetryAdvice::SameSourceLater,
                "Navidrome's scan failed without giving a reason",
                None
            )
        );
    }

    #[test]
    fn a_wait_without_a_scan_is_given_up_after_its_time() {
        let started = IndexWait {
            baseline: Some(ScanBaseline {
                last_scan: at("2026-11-15T10:02:00Z"),
                started: at("2026-11-15T10:01:56Z"),
            }),
            ..waiting(1_000)
        };
        assert!(matches!(
            next_step(
                &started,
                &status(false, "2026-11-15T10:02:00Z", 4, ""),
                given_up(1_000, 1_000 + INDEX_GIVE_UP_SECS - 1)
            ),
            Step::Wait(_)
        ));
        let Step::Fail(f) = next_step(
            &started,
            &status(false, "2026-11-15T10:02:00Z", 4, ""),
            given_up(1_000, 1_000 + INDEX_GIVE_UP_SECS),
        ) else {
            panic!()
        };
        assert_eq!(f, no_scan_possible());
        assert_eq!(
            f.user_action.map(|a| a.code),
            Some(UserActionCode::EnableIndexing)
        );
    }

    #[test]
    fn only_the_imported_file_counts_as_listed() {
        let song = |path: &str, size| NativeSong {
            id: "f2c4d1a8b0e94c37a6d5e8b1c2a3f405".into(),
            path: path.into(),
            title: "Song Number 1".into(),
            size,
            library_id: 1,
            library_path: "/music".into(),
            missing: false,
            updated_at: mtime(),
            artist: "Zzqx Artist".into(),
            album: "Qzz Album".into(),
            album_artist: "Zzqx Artist".into(),
            rating: 0,
            average_rating: None,
            mbz_recording_id: None,
            album_id: String::new(),
            track_number: 0,
            year: 0,
            duration: 0.0,
            suffix: "mp3".into(),
            bit_rate: 0,
            starred: false,
            starred_at: None,
            rated_at: None,
            play_count: 0,
            play_date: None,
            mbz_artist_id: None,
            mbz_album_artist_id: None,
            participants: Default::default(),
            rg_album_gain: None,
            rg_album_peak: None,
            rg_track_gain: None,
            rg_track_peak: None,
            bpm: 0,
            original_year: 0,
            release_year: 0,
            tags: Default::default(),
        };
        let item = Path::new("Zzqx Artist/Qzz Album/01 Song Number 1.mp3");
        assert!(is_imported_file(
            &song("Zzqx Artist/Qzz Album/01 Song Number 1.mp3", 32032),
            item,
            32032
        ));
        assert!(is_imported_file(
            &song("alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3", 32032),
            item,
            32032
        ));
        assert!(is_imported_file(
            &song("Qzz Album/01 Song Number 1.mp3", 32032),
            item,
            32032
        ));
        assert!(!is_imported_file(
            &song("Zzqx Artist/Qzz Album/01 Song Number 1.mp3", 41000),
            item,
            32032
        ));
        assert!(!is_imported_file(
            &song("Zzqx Artist/Best Of/01 Song Number 1.mp3", 32032),
            item,
            32032
        ));
        assert!(!is_imported_file(
            &song("Zzqx Artist/Qzz Album/x01 Song Number 1.mp3", 32032),
            item,
            32032
        ));
    }

    /// A native song row (model/mediafile.go json tags, as Task 2's fixture), of a file last
    /// modified at test_support's mtime().
    fn song_json(path: &str, size: u64) -> String {
        format!(
            r#"[{{"id":"f2c4d1a8b0e94c37a6d5e8b1c2a3f405","libraryId":1,"libraryPath":"/music","path":"{path}",
        "title":"Song Number 1","album":"Qzz Album","artist":"Zzqx Artist","albumArtist":"Zzqx Artist","size":{size},"suffix":"mp3","missing":false,
        "updatedAt":"2026-11-15T10:01:30.123456789Z"}}]"#
        )
    }

    /// `library` holding the imported file (4 bytes) and a wait for it, imported with a recording MBID.
    fn imported_in(library: &Path) -> IndexWait {
        let path = Path::new("Zzqx Artist/Qzz Album/01 Song Number 1.mp3");
        std::fs::create_dir_all(library.join(path).parent().unwrap()).unwrap();
        std::fs::write(library.join(path), b"mp3!").unwrap();
        set_mtime(&library.join(path), mtime());
        IndexWait {
            library: library.to_path_buf(),
            items: vec![ImportedItem {
                path: path.into(),
                recording_mbid: Some("dfeb96a7-f78a-4b04-93ce-c39e28c9a173".into()),
                artist: "Zzqx Artist".into(),
                title: "Song Number 1".into(),
                album: "Qzz Album".into(),
                beets_id: None,
                release_mbid: None,
                match_per_mille: None,
            }],
            ..waiting(1_000)
        }
    }

    /// What beets applied, as its import's slots hold it before Navidrome lists it.
    fn applied(items: &[ImportedItem], slots: Option<Vec<JobSlot>>) -> SlotResult {
        SlotResult::Imported {
            applied: items.to_vec(),
            untagged: false,
            listed: None,
            replaced: vec![],
            not_replaced: vec![],
            slots,
        }
    }

    fn slot(slot: u32) -> JobSlot {
        JobSlot {
            job: "j1".into(),
            slot,
        }
    }

    /// Whether Navidrome lists the one song of `wait`.
    async fn is_listed(db: &SqlitePool, navi: &NavidromeStub, wait: &IndexWait) -> bool {
        let import = Import {
            wait: wait.clone(),
            rows: vec![],
            results: vec![(slot(0), applied(&wait.items, None))],
            since: 0,
        };
        let (songs, error) = listed(db, &navi.client(), &import).await;
        assert!(error.is_none(), "{error:?}");
        songs.len() == 1
    }

    #[tokio::test]
    async fn another_copy_of_the_recording_is_not_the_imported_file() {
        let library = tempfile::tempdir().unwrap();
        let wait = imported_in(library.path());
        let db = crate::db::test_db::migrated().await;
        let navi = NavidromeStub::start();
        // The MBID finds a copy of another size; the text finds one in another album.
        navi.answer(
            "/api/song",
            &[
                &song_json("Zzqx Artist/Qzz Album/01 Song Number 1.mp3", 41000),
                &song_json("Zzqx Artist/Best Of/01 Song Number 1.mp3", 4),
            ],
        );
        assert!(!is_listed(&db, &navi, &wait).await);
        navi.answer(
            "/api/song",
            &[&song_json(
                "alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
                4,
            )],
        );
        assert!(is_listed(&db, &navi, &wait).await);
    }

    #[tokio::test]
    async fn two_songs_of_one_library_on_two_pages_that_may_each_be_the_file_teach_nothing() {
        let library = tempfile::tempdir().unwrap();
        let wait = imported_in(library.path());
        let db = crate::db::test_db::migrated().await;
        let navi = NavidromeStub::start();
        let row = |id: usize, path: &str| {
            let song = song_json(path, 4).replace(
                "f2c4d1a8b0e94c37a6d5e8b1c2a3f405",
                &format!("f2c4d1a8b0e94c37a6d5e8b1c2a3{id:04}"),
            );
            song[1..song.len() - 1].to_string()
        };
        // The recording's MBID matches a full page holding another user's copy of the same size at
        // the item's own path, then a short page holding the imported file's own song.
        let mut first: Vec<String> = (0..LOOKUP_PAGE as usize - 1)
            .map(|n| row(n, &format!("Other/{n:03}.mp3")))
            .collect();
        first.push(row(99, "Zzqx Artist/Qzz Album/01 Song Number 1.mp3"));
        let second = row(100, "alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3");
        navi.answer(
            "/api/song",
            &[&format!("[{}]", first.join(",")), &format!("[{second}]")],
        );
        assert!(is_listed(&db, &navi, &wait).await);
        assert_eq!(song_lookups(&navi).len(), 2);
        assert_eq!(NavidromeLibraryRow::get_in(&db, 1).await.unwrap(), None);
    }

    #[tokio::test]
    async fn an_item_is_looked_up_by_recording_then_by_artist_and_title() {
        let navi = NavidromeStub::start();
        let record = |id: &str, path: &str| {
            format!(
                r#"{{"id":"{id}","libraryId":1,"libraryPath":"/music","path":"{path}","title":"O Holy Night",
                "album":"Winter Songs","artist":"Marrow Choir","albumArtist":"Marrow Choir","size":5,"suffix":"flac","missing":false,
                "updatedAt":"2026-11-15T10:01:30.123456789Z"}}"#
            )
        };
        let first = record(
            "3sG8kPq0WmZ1xYbN4vTcDe",
            "Marrow Choir/Winter Songs/03.flac",
        );
        let second = record("7hJ2mNq4RtX9vBc1LkWsAe", "Marrow Choir/Best Of/11.flac");
        navi.answer(
            "/api/song",
            &[&format!("[{first}]"), &format!("[{first},{second}]")],
        );
        let item = ImportedItem {
            path: "Marrow Choir/Winter Songs/03.flac".into(),
            recording_mbid: Some("0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c".into()),
            artist: "Marrow Choir".into(),
            title: "O Holy Night".into(),
            album: "Winter Songs".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        let found = candidates(&navi.client(), &item).await.unwrap().unwrap();
        assert_eq!(
            found.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
            vec!["3sG8kPq0WmZ1xYbN4vTcDe", "7hJ2mNq4RtX9vBc1LkWsAe"]
        );
        let asked: Vec<String> = navi
            .asked_with_queries()
            .into_iter()
            .filter(|target| target.starts_with("/api/song?"))
            .collect();
        assert_eq!(asked.len(), 2, "{asked:?}");
        for (target, title) in asked.iter().zip([
            "title=0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c",
            "title=Marrow+Choir+O+Holy+Night",
        ]) {
            assert!(
                target.split(['?', '&']).any(|p| p == title)
                    && target.split(['?', '&']).any(|p| p == "missing=false"),
                "{target}"
            );
        }
        // Nothing Navidrome's filter keeps: no search can show that no other song has the file.
        let bare = ImportedItem {
            recording_mbid: None,
            artist: "(".into(),
            title: ")".into(),
            album: "[]".into(),
            ..item
        };
        assert!(candidates(&navi.client(), &bare).await.unwrap().is_none());
    }

    const IDLE: &str = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.59.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":1342,"folderCount":120,"lastScan":"2026-11-15T10:02:00Z","scanType":"quick","elapsedTime":4000000000}}}"#;

    /// Records the import of `row`'s slot ending as the import queue's finish() records an
    /// import of `wait`'s items: waiting for Navidrome, with what beets applied as its result.
    fn imported_as(ledger: &Ledger, row: DownloadProgress, wait: IndexWait) {
        import_done(ledger, vec![row], wait, None);
    }

    /// `imported_as` for the rows of one import, whose items are the files of `slots`.
    fn import_done(
        ledger: &Ledger,
        rows: Vec<DownloadProgress>,
        wait: IndexWait,
        slots: Option<Vec<JobSlot>>,
    ) {
        let rows: Vec<DownloadProgress> = (rows.into_iter())
            .map(|row| DownloadProgress {
                index: Some(IndexState::Waiting),
                ..row
            })
            .collect();
        let of = |row: &DownloadProgress| row.job.clone().unwrap();
        ledger.record(JobEvent::ImportDone(Box::new(ImportDone {
            import: StoredImport {
                stamps: None,
                sources: vec![wait.import.clone().into()],
                files: vec![wait.import.clone().into()],
                target: wait.library.clone(),
                album: false,
                cleanup_root: None,
                choices: None,
                choice: DriverChoice::Auto,
                duplicates: DuplicateRule::Guarded,
                last_run: None,
                automatic_runs: Default::default(),
                rows: rows.iter().map(|row| (of(row), row.clone())).collect(),
            },
            next: JobState::Indexing,
            results: (rows.iter())
                .map(|row| (of(row), applied(&wait.items, slots.clone())))
                .collect(),
            rows,
            index: Some(wait),
        })));
    }

    /// A user of its own (the user channels are process-wide) with job j1 whose slot 0 is
    /// imported and waiting as `wait`, its row as finish() sends it.
    async fn indexing(
        wait: IndexWait,
    ) -> (
        Ledger,
        SqlitePool,
        broadcast::Receiver<DownloadEvent>,
        UserId,
    ) {
        let (ledger, db, rx, user) = queued_job(1).await;
        let row = DownloadProgress::queued("t-01".into(), "peer_a".into(), "01.mp3".into(), 4)
            .with_state(DownloadState::Imported)
            .with_job(slot(0));
        imported_as(&ledger, row, wait);
        ledger.settled().await;
        (ledger, db, rx, user)
    }

    /// A user of its own with job j1 of `slots` files.
    async fn queued_job(
        slots: u32,
    ) -> (
        Ledger,
        SqlitePool,
        broadcast::Receiver<DownloadEvent>,
        UserId,
    ) {
        let db = crate::db::test_db::migrated().await;
        let user = format!("alice-{}", uuid::Uuid::new_v4());
        let folder = crate::core::folder_of(&db, &user).await;
        let ledger = Ledger::start(db.clone());
        let user = UserId::new(&user);
        let rx = crate::globals::get_or_create_user_channel(&user)
            .await
            .subscribe();
        ledger
            .create(
                NewJob {
                    id: "j1".into(),
                    user: user.clone(),
                    folder_id: folder,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: ImportMode::Singleton,
                    state: JobState::Queued,
                    search_id: None,
                    picked: vec![],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: (0..slots)
                .map(|n| (n, item("peer_a", "Song Number 1", &format!("{n}.mp3"))))
                .collect(),
        });
        ledger.settled().await;
        (ledger, db, rx, user)
    }

    /// The songs of the album job j1, in slot order.
    const ALBUM: [&str; 3] = ["Lantern", "Harbour", "Evergreen"];

    /// `title`'s file in the library folder, `n` bytes longer than the one before.
    fn album_file(title: &str) -> (String, u64) {
        let n = ALBUM.iter().position(|it| *it == title).unwrap() as u64;
        (format!("Zzqx Artist/Qzz Album/{title}.mp3"), 4 + n)
    }

    /// Navidrome lists `title`, or does not.
    fn lists(navi: &NavidromeStub, title: &str) {
        let (path, size) = album_file(title);
        let song = song_json(&path, size)
            .replace("f2c4d1a8b0e94c37a6d5e8b1c2a3f405", &format!("id-{title}"))
            .replace("Song Number 1", title);
        navi.answer_when("/api/song", title, 200, &song);
    }

    /// Navidrome's status when its last scan ended at `minute` past ten.
    fn scanned_at(navi: &NavidromeStub, minute: u32) {
        let status = IDLE.replace("10:02:00Z", &format!("10:{minute:02}:00Z"));
        navi.answer("/rest/getScanStatus", &[&status]);
    }

    /// Job j1, whose three files one import brought into `library`, waiting for Navidrome. beets
    /// applied them in another order than their slots, and named them when `named`.
    async fn album(
        library: &Path,
        named: bool,
    ) -> (
        Ledger,
        SqlitePool,
        broadcast::Receiver<DownloadEvent>,
        UserId,
    ) {
        let order = [2, 0, 1];
        let items: Vec<ImportedItem> = (order.iter())
            .map(|&n| {
                let (path, size) = album_file(ALBUM[n]);
                std::fs::create_dir_all(library.join(&path).parent().unwrap()).unwrap();
                std::fs::write(library.join(&path), vec![b'a'; size as usize]).unwrap();
                set_mtime(&library.join(&path), mtime());
                ImportedItem {
                    path: path.into(),
                    recording_mbid: None,
                    artist: "Zzqx Artist".into(),
                    title: ALBUM[n].into(),
                    album: "Qzz Album".into(),
                    beets_id: None,
                    release_mbid: None,
                    match_per_mille: None,
                }
            })
            .collect();
        let wait = IndexWait {
            library: library.to_path_buf(),
            items,
            ..waiting(1_000)
        };
        let slots = named.then(|| order.iter().map(|&n| slot(n as u32)).collect());
        let (ledger, db, rx, user) = queued_job(ALBUM.len() as u32).await;
        let rows: Vec<DownloadProgress> = (ALBUM.iter().zip(0..))
            .map(|(title, n)| DownloadProgress {
                index: Some(IndexState::Waiting),
                ..DownloadProgress::queued(title.to_string(), "peer_a".into(), title.to_string(), 4)
                    .with_state(DownloadState::Imported)
                    .with_job(slot(n))
            })
            .collect();
        import_done(&ledger, rows, wait, slots);
        ledger.settled().await;
        (ledger, db, rx, user)
    }

    /// Where the songs of j1 stand, in slot order.
    async fn standing(db: &SqlitePool) -> Vec<SongStatus> {
        (store::tracks_of(db, "j1").await.unwrap().iter())
            .map(|track| song_status(track.row.as_ref().unwrap()))
            .collect()
    }

    /// The titles Navidrome was asked for since the last call.
    fn titles_asked(navi: &NavidromeStub, before: &mut usize) -> Vec<&'static str> {
        let asked = song_lookups(navi).split_off(*before);
        *before += asked.len();
        (asked.iter())
            .filter_map(|target| ALBUM.into_iter().find(|title| target.contains(title)))
            .collect()
    }

    #[tokio::test]
    async fn a_song_the_library_does_not_list_leaves_the_others_of_its_album_in_the_library() {
        use SongStatus::{Adding, InLibrary, NeedsAttention};
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, _rx, user) = album(library.path(), true).await;
        let navi = NavidromeStub::start();
        navi.answer("/api/song", &["[]"]);
        navi.answer("/rest/getUser", &[&user_body(true)]);
        lists(&navi, "Lantern");
        lists(&navi, "Evergreen");
        let navidrome = NavidromeFor(Ok(navi.client()));
        let mut runner = IndexRunner::default();
        let mut asked = 0;

        scanned_at(&navi, 2);
        index_round(&db, &ledger, &navidrome, &mut runner, 1_005).await;
        ledger.settled().await;
        assert_eq!(standing(&db).await, [InLibrary, Adding, InLibrary]);
        assert_eq!(
            titles_asked(&navi, &mut asked),
            ["Evergreen", "Lantern", "Harbour"]
        );
        // One scan more after the first that did not find it.
        for (minute, status) in [(5, Adding), (8, NeedsAttention)] {
            scanned_at(&navi, minute);
            let now = 1_005 + i64::from(minute);
            index_round(&db, &ledger, &navidrome, &mut runner, now).await;
            ledger.settled().await;
            assert_eq!(standing(&db).await, [InLibrary, status, InLibrary]);
            assert_eq!(titles_asked(&navi, &mut asked), ["Harbour"]);
        }

        lists(&navi, "Harbour");
        looked_for((&ledger, &db, &user), &navi, &["Harbour"], 2_000).await;
        assert_eq!(standing(&db).await, [InLibrary; 3]);
        assert_eq!(titles_asked(&navi, &mut asked), ["Harbour"]);
        let songs: Vec<Vec<String>> = (store::tracks_of(&db, "j1").await.unwrap())
            .into_iter()
            .map(|track| match track.result {
                Some(SlotResult::Imported {
                    listed: Some(songs),
                    ..
                }) => songs.into_iter().map(|song| song.song_id).collect(),
                other => panic!("{other:?}"),
            })
            .collect();
        let first = ["id-Evergreen", "id-Lantern"].map(String::from).to_vec();
        assert_eq!(songs, [first.clone(), vec!["id-Harbour".into()], first]);
        assert_eq!(acquired(&db).await, ["Evergreen", "Harbour", "Lantern"]);
    }

    /// The titles recorded as downloaded.
    async fn acquired(db: &SqlitePool) -> Vec<String> {
        sqlx::query_scalar("SELECT title FROM fast_acquisitions ORDER BY title")
            .fetch_all(db)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_restart_goes_on_with_the_songs_of_an_album_the_library_does_not_list_yet() {
        use SongStatus::{Adding, InLibrary};
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = album(library.path(), true).await;
        let navi = NavidromeStub::start();
        navi.answer("/api/song", &["[]"]);
        navi.answer("/rest/getUser", &[&user_body(true)]);
        lists(&navi, "Lantern");
        let navidrome = NavidromeFor(Ok(navi.client()));
        scanned_at(&navi, 2);
        index_round(&db, &ledger, &navidrome, &mut IndexRunner::default(), 1_005).await;
        ledger.settled().await;
        assert_eq!(standing(&db).await, [InLibrary, Adding, Adding]);
        while rx.try_recv().is_ok() {}
        let mut asked = song_lookups(&navi).len();

        let restarted = Ledger::start(db.clone());
        lists(&navi, "Harbour");
        lists(&navi, "Evergreen");
        scanned_at(&navi, 5);
        index_round(
            &db,
            &restarted,
            &navidrome,
            &mut IndexRunner::default(),
            9_000,
        )
        .await;
        restarted.settled().await;
        assert_eq!(standing(&db).await, [InLibrary; 3]);
        assert_eq!(titles_asked(&navi, &mut asked), ["Evergreen", "Harbour"]);
        let sent: Vec<String> = std::iter::from_fn(|| rx.try_recv().ok())
            .flat_map(|event| match event {
                DownloadEvent::Progress(rows) => rows,
                _ => vec![],
            })
            .map(|row| row.item)
            .collect();
        assert!(!sent.contains(&"Lantern".to_string()), "{sent:?}");
        assert_eq!(acquired(&db).await, ["Evergreen", "Harbour", "Lantern"]);
    }

    /// Asks for `titles` of j1 again at `now`, and has `navi` looked at once.
    async fn looked_for(
        (ledger, db, user): (&Ledger, &SqlitePool, &UserId),
        navi: &NavidromeStub,
        titles: &[&str],
        now: i64,
    ) {
        let looks = (titles.iter())
            .map(|title| LibraryLook {
                job_id: "j1".into(),
                item: title.to_string(),
            })
            .collect();
        look_again(ledger, user, looks, now).await.unwrap();
        let navidrome = NavidromeFor(Ok(navi.client()));
        index_round(db, ledger, &navidrome, &mut IndexRunner::default(), now + 1).await;
        ledger.settled().await;
    }

    #[tokio::test]
    async fn an_album_whose_files_are_not_known_waits_for_all_its_songs() {
        use SongStatus::{Adding, InLibrary, NeedsAttention};
        let library = tempfile::tempdir().unwrap();
        // As versions before this one stored it.
        let (ledger, db, _rx, user) = album(library.path(), false).await;
        let navi = NavidromeStub::start();
        navi.answer("/api/song", &["[]"]);
        navi.answer("/rest/getUser", &[&user_body(true)]);
        lists(&navi, "Lantern");
        lists(&navi, "Evergreen");
        let navidrome = NavidromeFor(Ok(navi.client()));
        let mut runner = IndexRunner::default();
        for (minute, status) in [(2, Adding), (5, Adding), (8, NeedsAttention)] {
            scanned_at(&navi, minute);
            let now = 1_005 + i64::from(minute);
            index_round(&db, &ledger, &navidrome, &mut runner, now).await;
            ledger.settled().await;
            assert_eq!(standing(&db).await, [status; 3]);
        }
        lists(&navi, "Harbour");
        looked_for((&ledger, &db, &user), &navi, &ALBUM, 2_000).await;
        assert_eq!(standing(&db).await, [InLibrary; 3]);
        assert_eq!(acquired(&db).await, ["Evergreen", "Harbour", "Lantern"]);
    }

    #[tokio::test]
    async fn an_older_version_run_in_between_loses_no_song_of_an_album() {
        use SongStatus::{Adding, InLibrary, NeedsAttention};
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, _rx, user) = album(library.path(), true).await;
        let navi = NavidromeStub::start();
        navi.answer("/api/song", &["[]"]);
        navi.answer("/rest/getUser", &[&user_body(true)]);
        lists(&navi, "Evergreen");
        let navidrome = NavidromeFor(Ok(navi.client()));
        scanned_at(&navi, 2);
        index_round(&db, &ledger, &navidrome, &mut IndexRunner::default(), 1_005).await;
        ledger.settled().await;
        assert_eq!(standing(&db).await, [Adding, Adding, InLibrary]);
        // What the older version writes of a result it read.
        sqlx::query("UPDATE job_tracks SET result = json_remove(result, '$.imported.slots')")
            .execute(&db)
            .await
            .unwrap();
        lists(&navi, "Lantern");
        let mut runner = IndexRunner::default();
        for (minute, status) in [(5, Adding), (8, NeedsAttention)] {
            scanned_at(&navi, minute);
            let now = 1_005 + i64::from(minute);
            index_round(&db, &ledger, &navidrome, &mut runner, now).await;
            ledger.settled().await;
            assert_eq!(standing(&db).await, [status, status, InLibrary]);
        }
        lists(&navi, "Harbour");
        looked_for((&ledger, &db, &user), &navi, &ALBUM[..2], 2_000).await;
        assert_eq!(standing(&db).await, [InLibrary; 3]);
    }

    #[tokio::test]
    async fn songs_found_before_navidrome_stopped_answering_are_in_the_library() {
        use SongStatus::{Adding, InLibrary, NeedsAttention};
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, _rx, _) = album(library.path(), true).await;
        let navi = NavidromeStub::start();
        lists(&navi, "Evergreen");
        lists(&navi, "Harbour");
        navi.answer_with_status("/api/song", &[(500, "down")]);
        let navidrome = NavidromeFor(Ok(navi.client()));
        let mut runner = IndexRunner::default();
        scanned_at(&navi, 2);
        index_round(&db, &ledger, &navidrome, &mut runner, 1_005).await;
        ledger.settled().await;
        assert_eq!(standing(&db).await, [Adding, Adding, InLibrary]);
        let late = 1_005 + INDEX_GIVE_UP_SECS;
        index_round(&db, &ledger, &navidrome, &mut runner, late).await;
        ledger.settled().await;
        assert_eq!(
            standing(&db).await,
            [NeedsAttention, NeedsAttention, InLibrary]
        );
    }

    /// Slot 0 of job j1's stored result.
    async fn result_of(db: &SqlitePool) -> SlotResult {
        let result: Option<String> =
            sqlx::query_scalar("SELECT result FROM job_tracks WHERE job_id = 'j1' AND slot = 0")
                .fetch_one(db)
                .await
                .unwrap();
        serde_json::from_str(&result.unwrap()).unwrap()
    }

    /// The native record Navidrome sends for imported_in's file (every field of
    /// model/mediafile.go:53-57 that SongFacts reads; Navidrome writes bitDepth 0 for a lossy
    /// file).
    fn listed_mp3(path: &str, size: u64) -> String {
        format!(
            r#"[{{"id":"f2c4d1a8b0e94c37a6d5e8b1c2a3f405","libraryId":1,"libraryPath":"/music","path":"{path}",
        "title":"Song Number 1","album":"Qzz Album","artist":"Zzqx Artist","albumArtist":"Zzqx Artist","size":{size},
        "suffix":"mp3","duration":263.4,"bitRate":320,"sampleRate":44100,"bitDepth":0,
        "mbzRecordingID":"dfeb96a7-f78a-4b04-93ce-c39e28c9a173","missing":false,
        "updatedAt":"2026-11-15T10:01:30.123456789Z"}}]"#
        )
    }

    #[test]
    fn a_listed_import_keeps_what_it_replaced() {
        let library = tempfile::tempdir().unwrap();
        let applied = imported_in(library.path()).items;
        let replaced = vec![crate::ledger::Replacement {
            existing: applied.clone(),
            outcome: crate::ledger::ReplacementOutcome::Replaced,
        }];
        let imported = SlotResult::Imported {
            applied: applied.clone(),
            untagged: false,
            listed: None,
            replaced: replaced.clone(),
            not_replaced: vec!["s2".into()],
            slots: None,
        };
        assert_eq!(
            listing(imported, &[]),
            SlotResult::Imported {
                applied,
                untagged: false,
                listed: Some(vec![]),
                replaced,
                not_replaced: vec!["s2".into()],
                slots: None,
            }
        );
    }

    #[tokio::test]
    async fn a_listed_import_stores_the_file_navidrome_lists_and_what_beets_applied() {
        let library = tempfile::tempdir().unwrap();
        let wait = imported_in(library.path());
        let applied = wait.items.clone();
        let (ledger, db, _rx, _) = indexing(wait).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        let body = listed_mp3("alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3", 4);
        navi.answer("/api/song", &[&body]);
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut IndexRunner::default(),
            1_005,
        )
        .await;
        ledger.settled().await;
        let SlotResult::Imported {
            applied: got,
            untagged: false,
            listed: Some(songs),
            ..
        } = result_of(&db).await
        else {
            panic!()
        };
        assert_eq!(got, applied);
        let [file] = &songs[..] else {
            panic!("{songs:?}")
        };
        assert_eq!(
            (
                file.song_id.as_str(),
                file.format.as_deref(),
                file.bitrate_kbps,
                file.size_bytes,
                file.duration_s,
                file.path.as_deref()
            ),
            (
                "f2c4d1a8b0e94c37a6d5e8b1c2a3f405",
                Some("mp3"),
                Some(320),
                Some(4),
                Some(263),
                Some("alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3")
            )
        );
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
    }

    #[tokio::test]
    async fn a_slot_moved_back_to_indexing_after_it_ended_waits_again() {
        let library = tempfile::tempdir().unwrap();
        // Waiting again from 2_000, as a reindex leaves it.
        let (ledger, db, mut rx, _) = indexing(IndexWait {
            since: 2_000,
            ..imported_in(library.path())
        })
        .await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer(
            "/api/song",
            &[&song_json(
                "alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
                4,
            )],
        );
        let slot = JobSlot {
            job: "j1".into(),
            slot: 0,
        };
        let mut runner = IndexRunner::default();
        // The runner ended this slot's earlier wait, from 1_000, in a round before.
        runner
            .waits
            .insert(slot.clone(), Held::Ended { since: 1_000 });
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            2_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        assert_eq!(
            indexes(&mut rx),
            vec![Some(IndexState::Waiting), Some(IndexState::Listed)]
        );
    }

    #[tokio::test]
    async fn a_slot_whose_wait_ended_is_not_looked_up_again() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = indexing(imported_in(library.path())).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        let mut runner = IndexRunner::default();
        // This wait ended in a round whose write the database does not hold yet.
        runner.waits.insert(
            JobSlot {
                job: "j1".into(),
                slot: 0,
            },
            Held::Ended { since: 1_000 },
        );
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        assert!(navi.asked().is_empty(), "{:?}", navi.asked());
        assert!(indexes(&mut rx).is_empty());
    }

    /// `indexing`, whose song the library did not list, and what its listener asks for then.
    async fn not_listed(
        library: &Path,
    ) -> (
        Ledger,
        SqlitePool,
        broadcast::Receiver<DownloadEvent>,
        UserId,
        Vec<LibraryLook>,
    ) {
        let (ledger, db, rx, user) = indexing(imported_in(library)).await;
        let row = store::indexing_slots(&db)
            .await
            .unwrap()
            .slots
            .remove(0)
            .row;
        ledger.record(JobEvent::Slots {
            state: JobState::Failed,
            rows: vec![DownloadProgress {
                index: Some(IndexState::Failed(not_found_after_scan())),
                library_check: Some(LibraryCheck::Missed { at: Some(1_700) }),
                ..row
            }],
        });
        ledger.settled().await;
        let looks = vec![LibraryLook {
            job_id: "j1".into(),
            item: "01.mp3".into(),
        }];
        (ledger, db, rx, user, looks)
    }

    /// `not_listed`, asked for again by its listener at 2_000.
    async fn asked_for_again(
        library: &Path,
    ) -> (
        Ledger,
        SqlitePool,
        broadcast::Receiver<DownloadEvent>,
        UserId,
    ) {
        let (ledger, db, mut rx, user, looks) = not_listed(library).await;
        let answer = look_again(&ledger, &user, looks, 2_000).await.unwrap();
        assert_eq!(answer.rows.len(), 1);
        let again = LibraryCheck::Again { last: Some(1_700) };
        assert_eq!(checks(&mut rx), [(true, Some(again))]);
        (ledger, db, rx, user)
    }

    /// Whether each row sent was missed, and what it says of the look at the library.
    fn checks(rx: &mut broadcast::Receiver<DownloadEvent>) -> Vec<(bool, Option<LibraryCheck>)> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .flat_map(|e| match e {
                DownloadEvent::Progress(rows) => rows,
                _ => vec![],
            })
            .map(|row| (row.is_missed(), row.library_check))
            .collect()
    }

    const AGAIN: (bool, Option<LibraryCheck>) =
        (true, Some(LibraryCheck::Again { last: Some(1_700) }));

    #[tokio::test]
    async fn a_song_looked_for_again_is_found_without_another_scan_or_a_library_root() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = asked_for_again(library.path()).await;
        let files = || {
            let mut files: Vec<_> = walkdir(library.path());
            files.sort();
            files
        };
        let before = files();
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        let found = song_json("alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3", 4)
            .replace(r#""libraryPath":"/music","#, "");
        navi.answer("/api/song", &[&found]);
        let navidrome = NavidromeFor(Ok(navi.client()));
        index_round(&db, &ledger, &navidrome, &mut IndexRunner::default(), 2_001).await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        // It is not said to be on its way in between.
        assert_eq!(checks(&mut rx), [AGAIN, (false, None)]);
        assert_eq!(scans_asked(&navi), 0);
        assert!(!navi.asked().contains(&"/api/library".to_string()));
        assert!(NavidromeLibraryRow::all_in(&db).await.unwrap().is_empty());
        assert_eq!(files(), before);
    }

    fn walkdir(dir: &Path) -> Vec<(std::path::PathBuf, std::time::SystemTime)> {
        (std::fs::read_dir(dir).unwrap())
            .flat_map(|entry| {
                let path = entry.unwrap().path();
                match path.is_dir() {
                    true => walkdir(&path),
                    false => vec![(path.clone(), path.metadata().unwrap().modified().unwrap())],
                }
            })
            .collect()
    }

    #[tokio::test]
    async fn a_song_nobody_can_scan_for_is_missed_again_at_once() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = asked_for_again(library.path()).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer("/api/song", &["[]"]);
        navi.answer("/rest/getUser", &[&user_body(false)]);
        let navidrome = NavidromeFor(Ok(navi.client()));
        index_round(&db, &ledger, &navidrome, &mut IndexRunner::default(), 2_001).await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        let missed = LibraryCheck::Missed { at: Some(2_001) };
        assert_eq!(checks(&mut rx), [AGAIN, (true, Some(missed))]);
    }

    #[tokio::test]
    async fn a_song_missed_a_moment_ago_is_not_looked_for_so_soon_again() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, user) = asked_for_again(library.path()).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer("/api/song", &["[]"]);
        navi.answer("/rest/getUser", &[&user_body(false)]);
        let navidrome = NavidromeFor(Ok(navi.client()));
        index_round(&db, &ledger, &navidrome, &mut IndexRunner::default(), 2_001).await;
        ledger.settled().await;
        checks(&mut rx);
        let ask = |now| {
            let look = LibraryLook {
                job_id: "j1".into(),
                item: "01.mp3".into(),
            };
            look_again(&ledger, &user, vec![look], now)
        };
        let missed = Some(LibraryCheck::Missed { at: Some(2_001) });
        let answer = ask(2_001 + 5).await.unwrap();
        assert_eq!(answer.rows[0].library_check, missed);
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        assert!(checks(&mut rx).is_empty());
        ask(2_001 + 6).await.unwrap();
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
    }

    #[tokio::test]
    async fn a_song_missed_after_its_import_is_looked_for_as_soon_as_its_listener_asks() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, _rx, user) = indexing(imported_in(library.path())).await;
        let navidrome = NavidromeFor(Err(|| NavidromeLookupError::Database("down".into())));
        let mut runner = IndexRunner::default();
        let missed = 1_005 + INDEX_GIVE_UP_SECS;
        for now in [1_005, missed] {
            index_round(&db, &ledger, &navidrome, &mut runner, now).await;
        }
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        let look = LibraryLook {
            job_id: "j1".into(),
            item: "01.mp3".into(),
        };
        look_again(&ledger, &user, vec![look], missed + 1)
            .await
            .unwrap();
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
    }

    #[tokio::test]
    async fn a_look_navidrome_does_not_answer_gives_up_soon_and_keeps_the_time_of_the_last_one() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = asked_for_again(library.path()).await;
        let navidrome = NavidromeFor(Err(|| NavidromeLookupError::Database("down".into())));
        let mut runner = IndexRunner::default();
        index_round(&db, &ledger, &navidrome, &mut runner, 2_001).await;
        ledger.settled().await;
        assert_eq!(checks(&mut rx), [AGAIN]);
        let late = 2_001 + LOOK_GIVE_UP_SECS;
        index_round(&db, &ledger, &navidrome, &mut runner, late).await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        let missed = LibraryCheck::Missed { at: Some(1_700) };
        assert_eq!(checks(&mut rx), [(true, Some(missed))]);
    }

    fn indexes(rx: &mut broadcast::Receiver<DownloadEvent>) -> Vec<Option<IndexState>> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .flat_map(|e| match e {
                DownloadEvent::Progress(rows) => rows.into_iter().map(|r| r.index).collect(),
                _ => vec![],
            })
            .collect()
    }

    #[tokio::test]
    async fn an_import_navidrome_lists_ends_done_and_its_row_says_so() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = indexing(imported_in(library.path())).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer(
            "/api/song",
            &[&song_json(
                "alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
                4,
            )],
        );
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut IndexRunner::default(),
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        assert_eq!(
            indexes(&mut rx),
            vec![Some(IndexState::Waiting), Some(IndexState::Listed)]
        );
        assert!(!navi.asked().contains(&"/rest/startScan".to_string()));
    }

    #[tokio::test]
    async fn a_listed_file_teaches_where_its_navidrome_library_is() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, _rx, _) = indexing(imported_in(library.path())).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer(
            "/api/song",
            &[&song_json("Zzqx Artist/Qzz Album/01 Song Number 1.mp3", 4)],
        );
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut IndexRunner::default(),
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        assert_eq!(
            NavidromeLibraryRow::get_in(&db, 1).await.unwrap(),
            Some(NavidromeLibraryRow {
                library_id: 1,
                navidrome_path: "/music".into(),
                local_path: library.path().to_str().unwrap().into(),
            })
        );
    }

    #[tokio::test]
    async fn an_import_not_yet_listed_asks_for_a_scan_and_waits() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = indexing(imported_in(library.path())).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer("/api/song", &["[]"]);
        navi.answer("/rest/getUser", &[&user_body(true)]);
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut IndexRunner::default(),
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        assert!(navi.asked().contains(&"/rest/startScan".to_string()));
        let [slot] = &store::indexing_slots(&db).await.unwrap().slots[..] else {
            panic!()
        };
        assert_eq!(
            slot.wait.baseline.map(|b| b.started),
            Some("2026-11-15T10:01:56Z".parse().unwrap())
        );
        assert_eq!(indexes(&mut rx), vec![Some(IndexState::Waiting)]);
    }

    fn scans_asked(navi: &NavidromeStub) -> usize {
        navi.asked()
            .iter()
            .filter(|path| *path == "/rest/startScan")
            .count()
    }

    #[tokio::test]
    async fn an_account_refused_a_scan_is_not_asked_again() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, _rx, _) = indexing(imported_in(library.path())).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer("/api/song", &["[]"]);
        // An admin when Navidrome last said so, refused since:
        // StartScan's ErrorAuthorizationFail (server/subsonic/library_scanning.go:43-44, responses/errors.go:20).
        navi.answer(
            "/rest/startScan",
            &[r#"{"subsonic-response":{"status":"failed","version":"1.16.1","type":"navidrome","serverVersion":"0.59.0","openSubsonic":true,"error":{"code":50,"message":"User is not authorized for the given operation"}}}"#],
        );
        navi.answer("/rest/getUser", &[&user_body(true)]);
        let mut runner = IndexRunner::default();
        for now in [1_005, 1_010] {
            index_round(
                &db,
                &ledger,
                &NavidromeFor(Ok(navi.client())),
                &mut runner,
                now,
            )
            .await;
            ledger.settled().await;
        }
        assert_eq!(scans_asked(&navi), 1);
        let [slot] = &store::indexing_slots(&db).await.unwrap().slots[..] else {
            panic!()
        };
        assert!(slot.wait.baseline.is_some());
    }

    #[tokio::test]
    async fn an_account_navidrome_says_is_no_admin_is_not_asked_to_scan_and_the_wait_keeps_its_baseline(
    ) {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, _rx, _) = indexing(imported_in(library.path())).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer("/api/song", &["[]"]);
        navi.answer("/rest/getUser", &[&user_body(false)]);
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut IndexRunner::default(),
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(scans_asked(&navi), 0);
        let [slot] = &store::indexing_slots(&db).await.unwrap().slots[..] else {
            panic!()
        };
        assert!(slot.wait.baseline.is_some());
    }

    #[tokio::test]
    async fn a_scan_another_linked_admin_starts_is_waited_for_with_the_users_own_account() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, _rx, user) = indexing(imported_in(library.path())).await;
        let admin = UserId::new(&format!("bob-{}", uuid::Uuid::new_v4()));
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, navidrome_token) VALUES (?, ?, 'x', 'cipher')",
        )
        .bind(admin.to_string())
        .bind(admin.to_string())
        .execute(&db)
        .await
        .unwrap();
        let (own, other) = (NavidromeStub::start(), NavidromeStub::start());
        own.answer("/rest/getScanStatus", &[IDLE]);
        own.answer("/api/song", &["[]"]);
        own.answer("/rest/getUser", &[&user_body(false)]);
        let navidrome = NavidromeEach::of(&[(&user, &own), (&admin, &other)]);
        let mut runner = IndexRunner::default();
        index_round(&db, &ledger, &navidrome, &mut runner, 1_005).await;
        ledger.settled().await;
        assert_eq!(scans_asked(&own), 0);
        // The other account is asked only to scan.
        assert_eq!(other.asked(), vec!["/rest/startScan"]);
        let [slot] = &store::indexing_slots(&db).await.unwrap().slots[..] else {
            panic!()
        };
        // The baseline is the user's own read of the server's scan status.
        assert_eq!(
            slot.wait.baseline.map(|b| b.started),
            Some(at("2026-11-15T10:01:56Z"))
        );
        // That scan ended at 10:03 and listed the file, as the user's own account reads it.
        own.answer(
            "/rest/getScanStatus",
            &[&IDLE.replace("10:02:00Z", "10:03:00Z")],
        );
        own.answer(
            "/api/song",
            &[&song_json(
                "alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
                4,
            )],
        );
        index_round(&db, &ledger, &navidrome, &mut runner, 1_010).await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        assert_eq!(other.asked(), vec!["/rest/startScan"]);
    }

    #[tokio::test]
    async fn a_scan_request_that_fails_otherwise_is_asked_again_until_the_wait_gives_up() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = indexing(imported_in(library.path())).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer("/api/song", &["[]"]);
        // StartScan's ErrorGeneric (server/subsonic/library_scanning.go:40).
        navi.answer(
            "/rest/startScan",
            &[r#"{"subsonic-response":{"status":"failed","version":"1.16.1","type":"navidrome","serverVersion":"0.59.0","openSubsonic":true,"error":{"code":0,"message":"Internal error"}}}"#],
        );
        navi.answer("/rest/getUser", &[&user_body(true)]);
        let mut runner = IndexRunner::default();
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_005,
        )
        .await;
        ledger.settled().await;
        let [slot] = &store::indexing_slots(&db).await.unwrap().slots[..] else {
            panic!()
        };
        assert_eq!(
            (slot.wait.baseline, slot.wait.checked),
            (None, Some(at("2026-11-15T10:02:00Z")))
        );
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_010,
        )
        .await;
        ledger.settled().await;
        assert_eq!(scans_asked(&navi), 2);
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_005 + INDEX_GIVE_UP_SECS,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        let failed = indexes(&mut rx).into_iter().last().flatten();
        assert!(
            matches!(failed, Some(IndexState::Failed(ref f)) if f.stage == Stage::Index && f.message.contains("Internal error")),
            "{failed:?}"
        );
    }

    #[tokio::test]
    async fn a_user_without_navidrome_is_told_the_import_waits_for_nothing() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = indexing(imported_in(library.path())).await;
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Err(|| NavidromeLookupError::NotLinked)),
            &mut IndexRunner::default(),
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        assert_eq!(indexes(&mut rx), [None]);
        assert!(matches!(
            result_of(&db).await,
            SlotResult::Imported { listed: None, .. }
        ));
    }

    #[tokio::test]
    async fn how_the_wait_ends_is_told_after_the_import() {
        let dir = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, user) = queued_job(1).await;
        let deps = RecordingDeps::into_ledger(Arc::new(StubImporter::new()), ledger.clone());
        let nobody = || NavidromeFor(Err(|| NavidromeLookupError::NotLinked));
        // The loop comes by once the import is stored, before its row is out.
        let (its_db, its_ledger) = (db.clone(), ledger.clone());
        deps.set_on_applied(move || {
            let (db, ledger) = (its_db.clone(), its_ledger.clone());
            Box::pin(async move {
                let mut runner = IndexRunner::default();
                index_round(&db, &ledger, &nobody(), &mut runner, 1_005).await;
            })
        });
        let staged = dir.path().join("downloads/0.mp3");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"aaaa").unwrap();
        let row = DownloadProgress::queued("t-01".into(), "peer_a".into(), "0.mp3".into(), 4)
            .with_job(slot(0));
        let import = ImportJob {
            stamps: None,
            sources: vec![staged.clone()],
            files: vec![staged],
            target: dir.path().join("library"),
            mode: ImportMode::Singleton,
            owner: Some(JobOwner {
                user_id: user.clone(),
                rows: vec![row],
            }),
            snapshot_target: false,
            cleanup_root: Some(dir.path().join("downloads")),
            choice: DriverChoice::Auto,
            choices: None,
            duplicates: Duplicates::AsConfigured,
            last_run: None,
            automatic_runs: Default::default(),
            placement: ImportPlacement::CopyOnly,
        };
        let queue = ImportQueue::new(deps.clone());
        queue.submit(import).await.wait().await;
        let told = deps.rows_for(&user).pop().unwrap();
        assert_eq!(told[0].index, Some(IndexState::Waiting));
        assert!(checks(&mut rx).is_empty());

        let mut runner = IndexRunner::default();
        index_round(&db, &ledger, &nobody(), &mut runner, 1_010).await;
        ledger.settled().await;
        assert_eq!(checks(&mut rx), [(false, Some(LibraryCheck::NotNeeded))]);
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
    }

    #[tokio::test]
    async fn a_song_is_told_to_be_looked_for_before_what_the_look_finds() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, _db, _rx, user, looks) = not_listed(library.path()).await;
        let mut look = std::pin::pin!(look_again(&ledger, &user, looks, 2_000));
        let mut waited = false;
        std::future::poll_fn(|cx| {
            let polled = look.as_mut().poll(cx);
            if polled.is_pending() {
                waited = true;
                assert!(ledger.is_untold("j1"));
            }
            polled
        })
        .await
        .unwrap();
        assert!(waited && !ledger.is_untold("j1"));
    }

    #[tokio::test]
    async fn a_navidrome_that_cannot_be_read_fails_the_wait_once_it_gives_up() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = indexing(imported_in(library.path())).await;
        let navi = NavidromeStub::start();
        // getLastScanTime's error, as discovery's test stub answers it (server/subsonic/library_scanning.go:16-21).
        let unreadable = r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":0,"message":"Internal Error"}}}"#;
        navi.answer("/rest/getScanStatus", &[unreadable]);
        let mut runner = IndexRunner::default();
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_005 + INDEX_GIVE_UP_SECS,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        let failed = indexes(&mut rx).into_iter().last().flatten();
        assert!(
            matches!(failed, Some(IndexState::Failed(ref f)) if f.stage == Stage::Index && f.message.contains("Internal Error")),
            "{failed:?}"
        );
    }

    #[test]
    fn an_empty_path_is_never_the_imported_file() {
        let song = |path: &str| NativeSong {
            id: "f2c4d1a8b0e94c37a6d5e8b1c2a3f405".into(),
            path: path.into(),
            title: "Song Number 1".into(),
            size: 4,
            library_id: 1,
            library_path: "/music".into(),
            missing: false,
            updated_at: mtime(),
            artist: "Zzqx Artist".into(),
            album: "Qzz Album".into(),
            album_artist: "Zzqx Artist".into(),
            rating: 0,
            average_rating: None,
            mbz_recording_id: None,
            album_id: String::new(),
            track_number: 0,
            year: 0,
            duration: 0.0,
            suffix: "mp3".into(),
            bit_rate: 0,
            starred: false,
            starred_at: None,
            rated_at: None,
            play_count: 0,
            play_date: None,
            mbz_artist_id: None,
            mbz_album_artist_id: None,
            participants: Default::default(),
            rg_album_gain: None,
            rg_album_peak: None,
            rg_track_gain: None,
            rg_track_peak: None,
            bpm: 0,
            original_year: 0,
            release_year: 0,
            tags: Default::default(),
        };
        let item = Path::new("Zzqx Artist/Qzz Album/01 Song Number 1.mp3");
        assert!(!is_imported_file(&song(""), item, 4));
        assert!(!is_imported_file(
            &song("Zzqx Artist/Qzz Album/01 Song Number 1.mp3"),
            Path::new(""),
            4
        ));
    }

    /// `wait` with its one item tagged `artist`, `title` and `album`, without an MBID.
    fn tagged(mut wait: IndexWait, artist: &str, title: &str, album: &str) -> IndexWait {
        wait.items[0] = ImportedItem {
            recording_mbid: None,
            artist: artist.into(),
            title: title.into(),
            album: album.into(),
            ..wait.items[0].clone()
        };
        wait
    }

    /// The query of each native song lookup `navi` was asked.
    fn song_lookups(navi: &NavidromeStub) -> Vec<String> {
        navi.asked_with_queries()
            .into_iter()
            .filter(|target| target.starts_with("/api/song?"))
            .collect()
    }

    #[tokio::test]
    async fn an_artist_of_symbols_is_looked_up_by_its_name_and_title() {
        let library = tempfile::tempdir().unwrap();
        let wait = tagged(imported_in(library.path()), "!!!", "?!", "");
        let (ledger, db, mut rx, _) = indexing(wait).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer(
            "/api/song",
            &[&song_json(
                "alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
                4,
            )],
        );
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut IndexRunner::default(),
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        assert_eq!(
            indexes(&mut rx),
            vec![Some(IndexState::Waiting), Some(IndexState::Listed)]
        );
        let lookups = song_lookups(&navi);
        assert_eq!(lookups.len(), 1);
        assert!(
            lookups[0].contains("&title=%21%21%21+%3F%21&"),
            "{}",
            lookups[0]
        );
    }

    /// An item none of whose text Navidrome's sanitizer keeps.
    fn wordless(wait: IndexWait) -> IndexWait {
        tagged(wait, "\u{201c}\u{201d}", "(/)", "[ , ]")
    }

    #[tokio::test]
    async fn an_item_navidrome_keeps_no_word_of_is_found_among_the_newest_songs() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, mut rx, _) = indexing(wordless(imported_in(library.path()))).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        // A full page of songs added since, then the imported one.
        let others: Vec<String> = (0..LOOKUP_PAGE)
            .map(|n| {
                let song = song_json(&format!("Other/{n:03}.mp3"), 4);
                song[1..song.len() - 1].to_string()
            })
            .collect();
        let newer = format!("[{}]", others.join(","));
        navi.answer(
            "/api/song",
            &[
                &newer,
                &song_json("alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3", 4),
            ],
        );
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut IndexRunner::default(),
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        assert_eq!(
            indexes(&mut rx),
            vec![Some(IndexState::Waiting), Some(IndexState::Listed)]
        );
        assert_eq!(
            song_lookups(&navi),
            vec![
                "/api/song?_start=0&_end=100&_sort=created_at&_order=DESC&missing=false",
                "/api/song?_start=100&_end=200&_sort=created_at&_order=DESC&missing=false",
            ]
        );
    }

    #[tokio::test]
    async fn an_item_navidrome_keeps_no_word_of_and_does_not_list_ends_not_found_after_scan() {
        let library = tempfile::tempdir().unwrap();
        // A scan was asked for at 10:01, and Navidrome has completed one since (IDLE).
        let wait = IndexWait {
            baseline: Some(ScanBaseline {
                last_scan: at("2026-11-15T10:00:00Z"),
                started: at("2026-11-15T09:59:50Z"),
            }),
            ..wordless(imported_in(library.path()))
        };
        let (ledger, db, mut rx, _) = indexing(wait).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getUser", &[&user_body(true)]);
        navi.answer(
            "/rest/getScanStatus",
            &[IDLE, &IDLE.replace("10:02:00Z", "10:03:00Z")],
        );
        navi.answer(
            "/api/song",
            &[&song_json("Other/001.mp3", 4), &song_json("Other/001.mp3", 4)],
        );
        let mut runner = IndexRunner::default();
        // Round 1: first scan missed the file -> automatically retries scan once.
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        assert_eq!(scans_asked(&navi), 1);

        // Round 2: retry scan completed at 10:03 and still does not list the file -> Fails.
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_010,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        assert_eq!(
            indexes(&mut rx),
            vec![
                Some(IndexState::Waiting),
                Some(IndexState::Failed(not_found_after_scan()))
            ]
        );
        assert_eq!(
            song_lookups(&navi),
            vec![
                "/api/song?_start=0&_end=100&_sort=created_at&_order=DESC&missing=false",
                "/api/song?_start=0&_end=100&_sort=created_at&_order=DESC&missing=false",
            ]
        );
    }

    #[tokio::test]
    async fn first_scan_miss_retries_once_and_recovers_on_second_scan() {
        let library = tempfile::tempdir().unwrap();
        let wait = IndexWait {
            baseline: Some(ScanBaseline {
                last_scan: at("2026-11-15T10:00:00Z"),
                started: at("2026-11-15T09:59:50Z"),
            }),
            ..imported_in(library.path())
        };
        let (ledger, db, mut rx, _) = indexing(wait).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getUser", &[&user_body(true)]);
        navi.answer(
            "/rest/getScanStatus",
            &[IDLE, &IDLE.replace("10:02:00Z", "10:03:00Z")],
        );
        // Round 1 misses (empty on MBID + text lookups); Round 2 finds the file!
        navi.answer(
            "/api/song",
            &[
                "[]",
                "[]",
                &song_json("alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3", 4),
            ],
        );
        let mut runner = IndexRunner::default();
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        assert_eq!(scans_asked(&navi), 1);

        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_010,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        assert_eq!(
            indexes(&mut rx),
            vec![Some(IndexState::Waiting), Some(IndexState::Listed)]
        );
    }

    #[tokio::test]
    async fn transient_scan_failure_retries_scan_and_recovers_when_next_scan_lists_file() {
        let library = tempfile::tempdir().unwrap();
        let wait = IndexWait {
            baseline: Some(ScanBaseline {
                last_scan: at("2026-11-15T10:02:00Z"),
                started: at("2026-11-15T10:01:56Z"),
            }),
            checked: Some(at("2026-11-15T10:02:00Z")),
            ..imported_in(library.path())
        };
        let (ledger, db, mut rx, _) = indexing(wait).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getUser", &[&user_body(true)]);
        // Scan 1 failed with transient SQLite lock (elapsedTime negative -> started at 10:02:30).
        // Scan 2 completed cleanly at 10:03:00.
        let locked_status = r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.59.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":1342,"folderCount":120,"lastScan":"2026-11-15T10:02:00Z","scanType":"quick","error":"database is locked","elapsedTime":-30000000000}}}"#;
        navi.answer(
            "/rest/getScanStatus",
            &[locked_status, &IDLE.replace("10:02:00Z", "10:03:00Z")],
        );
        navi.answer(
            "/api/song",
            &[&song_json(
                "alice/Zzqx Artist/Qzz Album/01 Song Number 1.mp3",
                4,
            )],
        );
        let mut runner = IndexRunner::default();
        // Round 1 sees transient `database is locked` -> retries scan instead of failing!
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        assert_eq!(scans_asked(&navi), 1);

        // Round 2 sees completed retry scan and finds the file -> Done!
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_010,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Done));
        assert_eq!(
            indexes(&mut rx),
            vec![Some(IndexState::Waiting), Some(IndexState::Listed)]
        );
    }

    #[tokio::test]
    async fn repeated_transient_scan_failures_eventually_fail_after_retry_budget() {
        let library = tempfile::tempdir().unwrap();
        let wait = IndexWait {
            baseline: Some(ScanBaseline {
                last_scan: at("2026-11-15T10:02:00Z"),
                started: at("2026-11-15T10:01:56Z"),
            }),
            checked: Some(at("2026-11-15T10:02:00Z")),
            ..imported_in(library.path())
        };
        let (ledger, db, mut rx, _) = indexing(wait).await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getUser", &[&user_body(true)]);
        let fail_at = |neg_secs: i64| {
            format!(
                r#"{{"subsonic-response":{{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.59.0","openSubsonic":true,"scanStatus":{{"scanning":false,"count":1342,"folderCount":120,"lastScan":"2026-11-15T10:02:00Z","scanType":"quick","error":"database is locked","elapsedTime":{}}}}}}}"#,
                neg_secs * 1_000_000_000
            )
        };
        let s1 = fail_at(-30);
        let s2 = fail_at(-60);
        let s3 = fail_at(-90);
        navi.answer("/rest/getScanStatus", &[&s1, &s2, &s3]);
        let mut runner = IndexRunner::default();

        // Retries 1 and 2 stay Indexing.
        for now in [1_005, 1_010] {
            index_round(
                &db,
                &ledger,
                &NavidromeFor(Ok(navi.client())),
                &mut runner,
                now,
            )
            .await;
            ledger.settled().await;
            assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Indexing));
        }
        assert_eq!(scans_asked(&navi), 2);

        // 3rd consecutive scan failure exhausts MAX_TRANSIENT_SCAN_RETRIES -> Failed.
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            1_015,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
        let last = indexes(&mut rx).into_iter().last().flatten();
        assert!(
            matches!(last, Some(IndexState::Failed(ref f)) if f.code == FailureCode::ScanFailed),
            "{last:?}"
        );
    }

    #[tokio::test]
    async fn a_wait_a_restart_interrupted_has_its_whole_time_again() {
        let library = tempfile::tempdir().unwrap();
        // The import ended long before this process started.
        let (ledger, db, _rx, _) = indexing(IndexWait {
            since: 0,
            ..imported_in(library.path())
        })
        .await;
        let navi = NavidromeStub::start();
        let unreadable = r#"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":0,"message":"Internal Error"}}}"#;
        navi.answer("/rest/getScanStatus", &[unreadable]);
        let mut runner = IndexRunner::default();
        for now in [50_000, 50_000 + INDEX_GIVE_UP_SECS - 1] {
            index_round(
                &db,
                &ledger,
                &NavidromeFor(Ok(navi.client())),
                &mut runner,
                now,
            )
            .await;
            ledger.settled().await;
            assert_eq!(
                store::job_state(&db, "j1").await,
                Some(JobState::Indexing),
                "{now}"
            );
        }
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut runner,
            50_000 + INDEX_GIVE_UP_SECS,
        )
        .await;
        ledger.settled().await;
        assert_eq!(store::job_state(&db, "j1").await, Some(JobState::Failed));
    }

    #[tokio::test]
    async fn one_scan_is_asked_for_every_import_of_a_user() {
        let library = tempfile::tempdir().unwrap();
        let (ledger, db, _rx, _) = indexing(imported_in(library.path())).await;
        // A second import of the same job's user, waiting on its own.
        let slot = JobSlot {
            job: "j1".into(),
            slot: 1,
        };
        ledger.record(JobEvent::Picked {
            job: "j1".into(),
            items: vec![(1, item("peer_a", "Song Number 2", "02.mp3"))],
        });
        imported_as(
            &ledger,
            DownloadProgress::queued("t-02".into(), "peer_a".into(), "02.mp3".into(), 4)
                .with_state(DownloadState::Imported)
                .with_job(slot),
            IndexWait {
                import: "/downloads/Come Over [1f2e3d4c]/02.flac".into(),
                ..imported_in(library.path())
            },
        );
        ledger.settled().await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getScanStatus", &[IDLE]);
        navi.answer("/api/song", &["[]"]);
        navi.answer("/rest/getUser", &[&user_body(true)]);
        index_round(
            &db,
            &ledger,
            &NavidromeFor(Ok(navi.client())),
            &mut IndexRunner::default(),
            1_005,
        )
        .await;
        ledger.settled().await;
        assert_eq!(scans_asked(&navi), 1);
        let waits = store::indexing_slots(&db).await.unwrap().slots;
        assert_eq!(waits.len(), 2);
        assert!(waits.iter().all(|s| s.wait.baseline.is_some()));
    }

    #[tokio::test]
    async fn a_wait_that_cannot_be_read_ends_and_the_others_go_on() {
        // A wait that does not parse, and one stored without its import's result.
        for broken in ["index_wait = '{'", "result = NULL"] {
            let library = tempfile::tempdir().unwrap();
            let (ledger, db, _rx, _) = indexing(imported_in(library.path())).await;
            sqlx::query(&format!(
                "UPDATE job_tracks SET {broken} WHERE job_id = 'j1'"
            ))
            .execute(&db)
            .await
            .unwrap();
            let indexing = store::indexing_slots(&db).await.unwrap();
            assert!(indexing.slots.is_empty(), "{broken}");
            assert_eq!(indexing.unreadable.len(), 1, "{broken}");
            index_round(
                &db,
                &ledger,
                &NavidromeFor(Err(|| NavidromeLookupError::NotLinked)),
                &mut IndexRunner::default(),
                1_005,
            )
            .await;
            ledger.settled().await;
            assert_eq!(
                store::job_state(&db, "j1").await,
                Some(JobState::Failed),
                "{broken}"
            );
        }
    }
}
