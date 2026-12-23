//! What the page says.

use shared::download::{DownloadableItem, QueuedDownload};
use shared::failure::Failure;
use shared::source_pick::{
    answer_for_song, AllQueued, Doubt, Heading, HeadingKind, LeftOut, Missing, NoAnswer, PickBar,
    PickCard, PickResult, PickView, Reason, ReasonKind, RefusalReason, Service, SongAnswer,
    SourceSort,
};
use soulbeet_i18n::format::format_bytes;
use soulbeet_i18n::Translator;

use super::PickHeld;
use crate::components::downloads::{problem_text, RowDetails, SourceFile};
use crate::components::track_row::format_duration;
use crate::failure_code_message;

pub(super) fn sort_name(t: Translator, sort: SourceSort) -> &'static str {
    match sort {
        SourceSort::BestMatch => t.search_sort_recommended(),
        SourceSort::Fastest => t.search_sort_fastest(),
        SourceSort::MostTracks => t.search_sort_most_tracks(),
        SourceSort::FreeSlot => t.search_sort_free_slot(),
        SourceSort::Lossless => t.player_lossless(),
    }
}

/// How many sources there are, and which service did not answer.
pub(super) fn sources_line(t: Translator, view: &PickView) -> String {
    let missing = match &view.unavailable[..] {
        [] => return t.search_n_sources(view.sources as u64),
        [service] => t.search_service_unavailable(&service.name),
        services => t.search_services_unavailable(services.len() as u64),
    };
    format!("{} · {missing}", t.search_n_sources(view.sources as u64))
}

/// Everything that line can say once the search is over.
pub(super) fn sources_lines(t: Translator, view: &PickView) -> Vec<String> {
    let of = |unavailable: &[&String]| {
        let service = |name: &&String| Service {
            id: String::new(),
            name: name.to_string(),
        };
        let view = PickView {
            sources: view.sources.max(10),
            unavailable: unavailable.iter().map(service).collect(),
            ..view.clone()
        };
        sources_line(t, &view)
    };
    let all: Vec<&String> = view.asked.iter().collect();
    let one = all.iter().map(|name| of(&[*name]));
    one.chain((all.len() > 1).then(|| of(&all))).collect()
}

/// The songs another source is looked for: what stands before the name of the only one, the name,
/// and what stands after it.
pub(super) fn for_songs(t: Translator, missing: &Missing) -> (String, String, String) {
    let Some(title) = &missing.title else {
        let songs = t.search_for_songs(missing.songs as u64);
        return (songs, String::new(), String::new());
    };
    const NAME: &str = "\u{0}";
    let line = t.search_for_song(NAME);
    let (before, after) = line.split_once(NAME).unwrap_or((&line, ""));
    (before.to_string(), title.clone(), after.to_string())
}

pub(super) fn held(t: Translator, held: PickHeld) -> &'static str {
    match held {
        PickHeld::OfflineOnly => t.modal_offline_refused(),
        PickHeld::NoConnection => t.search_held_no_connection(),
    }
}

/// What a screen reader is told of while the page changes by itself.
pub(super) fn announced(t: Translator, view: &PickView, is_admin: bool) -> String {
    let is_over = !view.searching && !matches!(view.bar, PickBar::Result(_));
    if let Some((title, detail)) = no_answer(t, view, is_admin).filter(|_| is_over) {
        return format!("{title}. {detail}");
    }
    match (&view.bar, &view.other_source) {
        (PickBar::Result(result), _) => {
            let heading = heading(t, result.heading);
            format!("{heading}. {}", reasons(t, result, false))
        }
        _ if view.searching => t.search_searching_sources().to_string(),
        _ if view.nothing_found => nothing_found(t, view).0.to_string(),
        (_, Some(missing)) => {
            let (before, song, after) = for_songs(t, missing);
            format!("{before}{song}{after}")
        }
        (_, None) => sources_line(t, view),
    }
}

fn why_left_out(t: Translator, view: &PickView) -> Option<&'static str> {
    Some(match view.left_out? {
        LeftOut::Lossy => t.search_lossy_hidden_note(),
        LeftOut::NoDirectSearch => t.search_no_direct_source(),
        LeftOut::NoneOn => t.search_no_source_on_detail(),
    })
}

/// Title and sentence of a page where nobody could say whether there are sources. An admin can
/// switch one on.
pub(super) fn no_answer(
    t: Translator,
    view: &PickView,
    is_admin: bool,
) -> Option<(&'static str, &'static str)> {
    let title = match view.no_answer? {
        NoAnswer::NoneOn => t.search_no_source_on(),
        NoAnswer::NoneFits => t.search_no_source_fits(),
        NoAnswer::TimedOut => t.search_direct_too_long(),
        NoAnswer::Failed => t.search_direct_failed(),
    };
    let detail = match view.left_out {
        Some(LeftOut::NoneOn) if is_admin => t.search_no_source_on_admin(),
        _ => why_left_out(t, view).unwrap_or(t.search_direct_retry()),
    };
    Some((title, detail))
}

/// The first words of the card of a page without any source, and what else there is to say.
pub(super) fn nothing_found(t: Translator, view: &PickView) -> (&'static str, Option<String>) {
    let Some(missing) = &view.other_source else {
        let why = why_left_out(t, view).map(String::from);
        return (t.search_no_results_found(), why);
    };
    let title = match missing.songs {
        1 => t.search_no_other_source_song(),
        _ => t.search_no_other_source_songs(),
    };
    let others = missing.others_queued;
    (
        title,
        (others > 0).then(|| t.search_others_queued(others as u64)),
    )
}

/// What a source has: the songs, when some are missing, the quality, the size and the speed.
pub(super) fn facts(t: Translator, card: &PickCard) -> Vec<String> {
    let missing = (card.expected).filter(|&expected| card.songs.len() < expected as usize);
    [
        missing.map(|expected| t.search_coverage_of_tracks(u64::from(expected), card.songs.len())),
        Some(card.quality.clone()).filter(|quality| !quality.is_empty()),
        size(t, card.bytes),
        speed(t, card),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn size(t: Translator, bytes: u64) -> Option<String> {
    (bytes > 0).then(|| format_bytes(t.0, bytes))
}

fn speed(t: Translator, card: &PickCard) -> Option<String> {
    size(t, card.speed?).map(|bytes| format!("{bytes}/s"))
}

fn joined(parts: impl IntoIterator<Item = Option<String>>) -> Option<String> {
    let parts: Vec<String> = parts.into_iter().flatten().collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub(super) fn details(t: Translator, card: &PickCard) -> RowDetails {
    let place = match (card.free_slot, card.queue) {
        (Some(true), _) => Some(t.search_free_slot().to_string()),
        (_, Some(place)) if place > 0 => Some(t.search_queue_pos(place)),
        _ => None,
    };
    let tracks = match card.expected {
        Some(expected) => t.search_coverage_of_tracks(u64::from(expected), card.songs.len()),
        None => t.player_track_count(card.songs.len() as u64),
    };
    RowDetails {
        title: card.title.clone(),
        service: Some(card.service.name.clone()),
        backend: shared::backends::meta(&card.service.id),
        source: joined([card.owner.clone(), place]),
        size: joined([size(t, card.bytes), Some(tracks)]),
        speed: speed(t, card),
        files: (card.songs.iter())
            .map(|song| SourceFile {
                name: song.file.clone().unwrap_or_else(|| song.title.clone()),
                about: joined([
                    (song.seconds.filter(|&seconds| seconds > 0)).map(format_duration),
                    size(t, song.bytes.unwrap_or(0)),
                ])
                .unwrap_or_default(),
            })
            .collect(),
        page: card.page.clone(),
        ..RowDetails::default()
    }
}

/// What became of a song, at the end of its row.
pub(super) fn state(t: Translator, answer: SongAnswer) -> &'static str {
    match answer {
        SongAnswer::Queued => t.downloads_state_queued(),
        SongAnswer::AlreadyRunning => t.search_state_already_downloading(),
        SongAnswer::Unconfirmed(Doubt::NoAnswer | Doubt::InFlight | Doubt::OtherListener) => {
            t.search_state_not_confirmed()
        }
        SongAnswer::Refused(refusal) => match refusal.reason {
            RefusalReason::NotShared => t.search_state_not_shared(),
            RefusalReason::Busy => t.search_state_busy(),
            RefusalReason::Problem(_) | RefusalReason::Code(_) | RefusalReason::NeverArrived => {
                t.search_state_not_sent()
            }
        },
    }
}

pub(super) fn heading(t: Translator, heading: Heading) -> String {
    let (songs, queued) = (heading.songs as u64, heading.queued);
    match (heading.kind, queued) {
        (HeadingKind::NothingQueued, _) => t.search_result_nothing_queued().to_string(),
        (HeadingKind::NeedsSource, 0) => t.search_result_only_needs_source(songs),
        (HeadingKind::NeedsSource, _) => t.search_result_needs_source(songs, queued),
        (HeadingKind::NotSent, 0) => t.search_result_only_not_sent(songs),
        (HeadingKind::NotSent, _) => t.search_result_not_sent(songs, queued),
        (HeadingKind::NotConfirmed, 0) => t.search_result_only_not_confirmed(songs),
        (HeadingKind::NotConfirmed, _) => t.search_result_not_confirmed(songs, queued),
    }
}

/// Every reason. The time to wait is left out where a screen reader would repeat it each second.
pub(super) fn reasons(t: Translator, result: &PickResult, with_wait: bool) -> String {
    let said = result.reasons.iter().flat_map(|reason| {
        let wait = reason.wait.filter(|_| with_wait);
        [
            Some(why(t, reason)),
            wait.map(|seconds| wait_text(t, seconds)),
        ]
    });
    said.flatten().collect::<Vec<String>>().join(" ")
}

fn why(t: Translator, reason: &Reason) -> String {
    let songs = reason.songs as u64;
    let other = |message: &str| {
        let message = message.trim_end_matches('.');
        match &reason.title {
            Some(title) => t.search_reason_other(title, message),
            None => t.search_reason_other_n(songs, message),
        }
    };
    match (reason.kind, &reason.title) {
        (ReasonKind::NotShared, Some(title)) => t.search_reason_not_shared(title),
        (ReasonKind::NotShared, None) => t.search_reason_not_shared_n(songs),
        (ReasonKind::Busy, Some(title)) => t.search_reason_busy(title),
        (ReasonKind::Busy, None) => t.search_reason_busy_n(songs),
        (ReasonKind::MayBeOnItsWay, Some(title)) => t.search_reason_on_its_way(title),
        (ReasonKind::MayBeOnItsWay, None) => t.search_reason_on_its_way_n(songs),
        (ReasonKind::NeverArrived, Some(title)) => t.search_reason_never_arrived(title),
        (ReasonKind::NeverArrived, None) => t.search_reason_never_arrived_n(songs),
        (ReasonKind::OtherListener, _) => t.errors_code_already_in_flight_other_user().to_string(),
        (ReasonKind::Problem(problem), _) => other(problem_text(t, problem)),
        (ReasonKind::Code(code), _) => other(failure_code_message(code, t)),
    }
}

fn wait_text(t: Translator, seconds: u32) -> String {
    match seconds {
        0..=90 => t.search_reason_wait_seconds(u64::from(seconds)),
        _ => t.search_reason_wait_minutes(u64::from(seconds.div_ceil(60))),
    }
}

/// What to say of a song sent alone: Ok once it is on its way, else why it is not.
pub fn one_song_message(
    t: Translator,
    item: &DownloadableItem,
    answer: Result<&[QueuedDownload], Option<&Failure>>,
) -> Result<String, String> {
    match answer_for_song(item, answer) {
        (_, Some(reason)) => Err(why(t, &reason)),
        (SongAnswer::AlreadyRunning, None) => Ok(t.search_already_downloading(1)),
        (_, None) => Ok(t.search_queued_item_download(&item.title)),
    }
}

/// The usual words of `one_song_message` for a song that is not on its way.
pub(super) fn one_song_refusals(t: Translator, title: &str) -> Vec<String> {
    vec![
        t.search_reason_not_shared(title),
        t.search_reason_busy(title),
        t.search_reason_on_its_way(title),
    ]
}

/// The message once every song is queued, and its second line.
pub(super) fn all_queued(t: Translator, done: &AllQueued) -> (String, Option<String>) {
    let running = || t.search_already_downloading(done.already_running as u64);
    let queued = done.queued as u64;
    let message = match &done.album {
        _ if queued == 0 => return (running(), None),
        Some(album) if queued > 1 => t.search_queued_album_download(queued, album),
        _ => t.search_queued_n_download(queued),
    };
    let detail = match done.services.len() {
        _ if done.already_running > 0 => Some(running()),
        0 | 1 => None,
        _ => Some(t.search_sources_prefix(done.services.join(", "))),
    };
    (message, detail)
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::FailureCode;
    use shared::transfers::TransferProblem;
    use soulbeet_i18n::Locale;

    const EN: Translator = Translator(Locale::En);

    fn reason(kind: ReasonKind, title: Option<&str>, songs: usize) -> Reason {
        Reason {
            kind,
            title: title.map(String::from),
            songs,
            wait: None,
        }
    }

    fn said(reasons_of: Vec<Reason>) -> String {
        let result = PickResult {
            heading: Heading {
                kind: HeadingKind::NotSent,
                queued: 0,
                songs: 1,
            },
            reasons: reasons_of,
            retry: 0,
            wait: None,
            other_source: 0,
            transfers: false,
        };
        reasons(EN, &result, true)
    }

    #[test]
    fn a_reason_names_its_song_or_says_how_many() {
        let song = Some("Rust and Salt");
        let one = |kind| said(vec![reason(kind, song, 1)]);
        let three = |kind| said(vec![reason(kind, None, 3)]);
        assert_eq!(
            one(ReasonKind::NotShared),
            "Rust and Salt is no longer shared."
        );
        assert_eq!(
            three(ReasonKind::NotShared),
            "These 3 songs are no longer shared."
        );
        assert_eq!(
            one(ReasonKind::Busy),
            "The source of Rust and Salt is busy."
        );
        assert_eq!(
            one(ReasonKind::Problem(TransferProblem::SourceOffline)),
            format!(
                "Rust and Salt: {}.",
                EN.downloads_problem_source_offline().trim_end_matches('.')
            )
        );
        let coded = one(ReasonKind::Code(FailureCode::EnqueueFailed));
        assert!(
            coded.starts_with("Rust and Salt: ") && !coded.contains(".."),
            "{coded}"
        );
        assert_eq!(
            one(ReasonKind::OtherListener),
            EN.errors_code_already_in_flight_other_user()
        );
    }

    #[test]
    fn two_reasons_stand_one_after_the_other_and_a_wait_can_be_left_out() {
        let busy = Reason {
            wait: Some(30),
            ..reason(ReasonKind::Busy, Some("Rust and Salt"), 1)
        };
        let gone = reason(ReasonKind::NotShared, Some("Tidal Memory"), 1);
        assert_eq!(
            said(vec![busy, gone]),
            "The source of Rust and Salt is busy. Try again in 30 seconds. \
             Tidal Memory is no longer shared."
        );
        assert_eq!(wait_text(EN, 1), "Try again in 1 second.");
        assert_eq!(wait_text(EN, 121), "Try again in 3 minutes.");
    }

    #[test]
    fn a_heading_leaves_out_a_zero() {
        let of = |kind, queued, songs| {
            heading(
                EN,
                Heading {
                    kind,
                    queued,
                    songs,
                },
            )
        };
        assert_eq!(
            of(HeadingKind::NeedsSource, 2, 1),
            "2 queued, 1 needs a source"
        );
        assert_eq!(of(HeadingKind::NeedsSource, 0, 1), "1 needs a source");
        assert_eq!(of(HeadingKind::NotSent, 1, 2), "1 queued, 2 not sent");
        assert_eq!(
            of(HeadingKind::NotConfirmed, 2, 1),
            "2 queued, 1 not confirmed"
        );
        assert_eq!(of(HeadingKind::NothingQueued, 0, 3), "Nothing was queued");
    }

    #[test]
    fn the_message_names_the_album_and_what_was_running_already() {
        let done = |queued, already_running, album: Option<&str>, services: &[&str]| {
            let services = services.iter().map(|name| name.to_string()).collect();
            all_queued(
                EN,
                &AllQueued {
                    queued,
                    already_running,
                    album: album.map(String::from),
                    services,
                },
            )
        };
        let album = Some("Driftwood Codes");
        assert_eq!(
            done(3, 0, album, &["Soulseek"]),
            (
                r#"Queued "Driftwood Codes" (3 tracks) for download"#.into(),
                None
            )
        );
        assert_eq!(
            done(1, 0, album, &["Soulseek"]),
            ("Queued 1 track for download".into(), None)
        );
        assert_eq!(
            done(2, 1, album, &["Soulseek", "Internet Archive"]).1,
            Some("Track is already downloading".into())
        );
        assert_eq!(
            done(2, 0, None, &["Soulseek", "Internet Archive"]),
            (
                "Queued 2 tracks for download".into(),
                Some("Sources: Soulseek, Internet Archive".into())
            )
        );
        assert_eq!(
            done(0, 2, None, &[]),
            ("2 tracks are already downloading".into(), None)
        );
    }
}
