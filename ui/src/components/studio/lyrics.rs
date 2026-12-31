//! Synced karaoke lyrics parsing, active-line binary lookup, and reactive [`LyricsPanel`].

use dioxus::prelude::*;
use shared::client::{TrackLyricWord, TrackLyrics};
use soulbeet_i18n::use_i18n;

use super::lyrics_fill::{line_fill, playback_jumped, LitLine, SungLine};
use crate::{sleep_ms, use_one_task, use_player, IconLoader, IconMic2, IconRefreshCw, PlayerState};

/// Normalized lyric line ready for synced or plain display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedLyricLine {
    /// Timestamp in milliseconds from track start when synced.
    pub start_ms: Option<i64>,
    pub text: String,
    /// When each word is sung; empty where only the line is timed.
    pub words: Vec<TrackLyricWord>,
}

/// Parses an LRC timestamp prefix (`[mm:ss.xx]` or `[mm:ss.xxx]` or `[mm:ss]`) from a line.
fn parse_lrc_timestamp_ms(tag: &str) -> Option<i64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let mins: i64 = min_str.trim().parse().ok()?;
    let (secs_str, frac_str) = match sec_part.split_once('.') {
        Some((s, f)) => (s, Some(f)),
        None => match sec_part.split_once(':') {
            Some((s, f)) => (s, Some(f)),
            None => (sec_part, None),
        },
    };
    let secs: i64 = secs_str.trim().parse().ok()?;
    if mins < 0 || !(0..60).contains(&secs) {
        return None;
    }
    let frac_ms: i64 = match frac_str {
        None => 0,
        Some(f) => {
            let digits: String = f.chars().take_while(|c| c.is_ascii_digit()).collect();
            match digits.len() {
                0 => 0,
                1 => digits.parse::<i64>().ok()? * 100,
                2 => digits.parse::<i64>().ok()? * 10,
                _ => digits[..3].parse::<i64>().ok()?,
            }
        }
    };
    let min_ms = mins.checked_mul(60_000)?;
    let sec_ms = secs.checked_mul(1_000)?;
    min_ms.checked_add(sec_ms)?.checked_add(frac_ms)
}

fn line_starts_with_lrc_timestamp(text: &str) -> bool {
    let trimmed = text.trim_start();
    let Some(after_open) = trimmed.strip_prefix('[') else {
        return false;
    };
    let Some((tag, _)) = after_open.split_once(']') else {
        return false;
    };
    parse_lrc_timestamp_ms(tag).is_some()
}

/// Parses LRC-formatted text (supporting multiple timestamps per line, e.g. `[00:12.50][01:02.00]Chorus`)
/// or falls back to unsynced plain lines.
pub fn parse_lrc_lines(raw: &str) -> (bool, Vec<NormalizedLyricLine>) {
    let mut synced_lines = Vec::new();
    let mut plain_lines = Vec::new();

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut rest = trimmed;
        let mut timestamps = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            if let Some((tag, remainder)) = after_open.split_once(']') {
                if let Some(ms) = parse_lrc_timestamp_ms(tag) {
                    timestamps.push(ms);
                    rest = remainder.trim_start();
                    continue;
                }
            }
            break;
        }
        if !timestamps.is_empty() {
            let text = rest.trim().to_string();
            for ts in timestamps {
                synced_lines.push(NormalizedLyricLine {
                    start_ms: Some(ts),
                    text: text.clone(),
                    words: Vec::new(),
                });
            }
        } else if !(trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.contains(':')) {
            plain_lines.push(NormalizedLyricLine {
                start_ms: None,
                text: trimmed.to_string(),
                words: Vec::new(),
            });
        }
    }

    if !synced_lines.is_empty() {
        synced_lines.sort_by_key(|l| l.start_ms.unwrap_or(i64::MAX));
        (true, synced_lines)
    } else {
        (false, plain_lines)
    }
}

/// Selects the best [`TrackLyrics`] entry (preferring synced lyrics with lines),
/// applies `offset_ms`, and normalizes into `(is_synced, lines)`.
pub fn normalize_track_lyrics(entries: &[TrackLyrics]) -> (bool, Vec<NormalizedLyricLine>) {
    let chosen = entries
        .iter()
        .find(|e| e.synced && !e.lines.is_empty())
        .or_else(|| entries.iter().find(|e| !e.lines.is_empty()));

    let Some(entry) = chosen else {
        return (false, Vec::new());
    };

    let offset = entry.offset_ms.unwrap_or(0);
    let has_line_timestamps = entry.synced && entry.lines.iter().any(|l| l.start_ms.is_some());

    if has_line_timestamps {
        let mut lines: Vec<NormalizedLyricLine> = entry
            .lines
            .iter()
            .filter_map(|line| {
                // Per LRC / OpenSubsonic spec: positive offset displays lyrics earlier (ms - offset).
                let shift = |ms: i64| ms.saturating_sub(offset).max(0);
                let ts = line.start_ms.map(shift);
                if line.text.trim().is_empty() && ts.is_none() {
                    None
                } else {
                    Some(NormalizedLyricLine {
                        start_ms: ts,
                        text: line.text.clone(),
                        words: line
                            .words
                            .iter()
                            .map(|word| TrackLyricWord {
                                start_ms: shift(word.start_ms),
                                end_ms: word.end_ms.map(shift),
                                text: word.text.clone(),
                            })
                            .collect(),
                    })
                }
            })
            .collect();
        lines.sort_by_key(|l| l.start_ms.unwrap_or(i64::MAX));
        return (true, lines);
    }

    // Plain/unsynced payloads (single-line or multi-line) may still carry inline LRC timestamps.
    let all_untimed = entry.lines.iter().all(|l| l.start_ms.is_none());
    let has_inline_lrc = all_untimed
        && (entry.lines.len() == 1
            || entry
                .lines
                .iter()
                .any(|l| line_starts_with_lrc_timestamp(&l.text)));
    if has_inline_lrc {
        let joined = entry
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let (is_lrc, parsed) = parse_lrc_lines(&joined);
        if is_lrc {
            let mut shifted: Vec<NormalizedLyricLine> = parsed
                .into_iter()
                .map(|mut l| {
                    if let Some(ms) = l.start_ms {
                        l.start_ms = Some(ms.saturating_sub(offset).max(0));
                    }
                    l
                })
                .collect();
            shifted.sort_by_key(|l| l.start_ms.unwrap_or(i64::MAX));
            return (true, shifted);
        }
        if entry.lines.len() == 1 {
            return (false, parsed);
        }
    }

    let plain: Vec<NormalizedLyricLine> = entry
        .lines
        .iter()
        .map(|l| NormalizedLyricLine {
            start_ms: None,
            text: l.text.clone(),
            words: Vec::new(),
        })
        .collect();
    (false, plain)
}

/// Finds the active synced lyric line index for `position_ms` using binary search (`O(log n)`).
/// Returns `None` when `lines` has no timestamps or `position_ms` precedes the first timed line.
pub fn find_active_lyric_line(lines: &[NormalizedLyricLine], position_ms: i64) -> Option<usize> {
    if lines.is_empty() || position_ms < 0 {
        return None;
    }

    // Fast path for monotonically sorted synced lines (standard case from `normalize_track_lyrics`).
    let mut lo = 0usize;
    let mut hi = lines.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        match lines[mid].start_ms {
            Some(ts) if ts <= position_ms => lo = mid + 1,
            _ => hi = mid,
        }
    }

    if lo == 0 {
        return None;
    }

    // Walk back past any untimed entries if present.
    let mut idx = lo - 1;
    loop {
        if let Some(ts) = lines[idx].start_ms {
            if ts <= position_ms {
                return Some(idx);
            }
        }
        if idx == 0 {
            return None;
        }
        idx -= 1;
    }
}

/// Start the transition early unless the previous line is still filling word by word.
pub const LYRIC_LEAD_MS: i64 = 140;

/// A position tick this far or less before the line a timer just lit keeps that line lit:
/// ticks arrive with uneven delay, and stepping back to the previous line would flicker.
const LYRIC_TICK_SLACK_MS: i64 = 250;

#[derive(Clone, PartialEq)]
struct LyricPlayback {
    track_id: Option<String>,
    playing: bool,
    seek_revision: u64,
}

impl LyricPlayback {
    fn from_state(state: &PlayerState) -> Self {
        Self {
            track_id: state.current_track.as_ref().map(|t| t.id.clone()),
            playing: state.status.is_playing(),
            seek_revision: state.seek_revision,
        }
    }
}

struct TimedLine {
    index: usize,
    playback: LyricPlayback,
    position_ms: i64,
}

impl TimedLine {
    fn still_playing(&self, playback: &LyricPlayback, position_ms: i64) -> bool {
        playback.playing && *playback == self.playback && position_ms >= self.position_ms
    }
}

/// The synced line to light at playback `position_ms` and, when a later timed line exists,
/// that line with the playback milliseconds until it lights up. `shown` is the line lit now;
/// a line a timer lit just before the position caught up stays lit (`LYRIC_TICK_SLACK_MS`).
fn lyric_schedule(
    lines: &[NormalizedLyricLine],
    position_ms: i64,
    shown: Option<usize>,
) -> (Option<usize>, Option<(usize, i64)>) {
    let mut active = find_active_lyric_line(lines, position_ms);
    loop {
        let after = active.map_or(0, |idx| idx + 1);
        let Some(start) = lines.get(after).and_then(|line| line.start_ms) else {
            return (active, None);
        };
        // The last line at a shared timestamp wins, just as on a seek.
        let idx = lines.partition_point(|l| l.start_ms.is_some_and(|ts| ts <= start)) - 1;
        // Switching early would unmount the outgoing line's final word while it is sung.
        let lead = if active.is_some_and(|i| !lines[i].words.is_empty()) {
            0
        } else {
            LYRIC_LEAD_MS
        };
        let wait_ms = start - position_ms - lead;
        let held = shown == Some(idx) && wait_ms <= LYRIC_TICK_SLACK_MS;
        if wait_ms > 0 && !held {
            return (active, Some((idx, wait_ms)));
        }
        active = Some(idx);
    }
}

/// Script that centers the active lyric line in its scroll container.
///
/// Runs through `document::eval` so it works in the desktop webview as well as on the web
/// (the previous `web_sys` path was wasm-only, so the desktop drawer never followed along).
fn scroll_lyric_line_script(idx: usize) -> String {
    format!(
        "const el = document.getElementById('beet-lyric-line-{idx}');\n\
         if (el) {{\n\
           const reduce = Boolean(window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches);\n\
           el.scrollIntoView({{ block: 'center', behavior: reduce ? 'auto' : 'smooth' }});\n\
         }}"
    )
}

/// Under a low cover a line of two rows is still whole: the edges are soft only beside its middle,
/// where the line that is sung stands, and the lines are too far apart to show two at once.
const LOW_BOX: &str = "[@container(max-height:150px)]:py-[calc(50cqh_-_23px)] [@container(max-height:150px)]:space-y-[14px] [@container(max-height:150px)]:[mask-image:linear-gradient(to_bottom,transparent,black_max(4px,50%_-_24px),black_min(100%_-_4px,50%_+_24px),transparent)]";

/// Interactive karaoke / plain lyrics drawer panel.
/// Subscribes directly to `player.position_signal()` so 4-10Hz audio ticks only re-render
/// this panel when visible, never the outer studio shell.
#[component]
pub fn LyricsPanel(
    #[props(into)] lyrics: ReadSignal<Vec<TrackLyrics>>,
    #[props(default)] loading: bool,
    #[props(default)] fetched: bool,
    #[props(default)] error: Option<String>,
    #[props(default)] has_track: bool,
    #[props(default)] on_fetch: Option<EventHandler<()>>,
    /// In the full player: fills its box, the head stays and the text begins on the line of the page.
    #[props(default)]
    in_player: bool,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    // Memoized so 4-10Hz `position_signal()` ticks never re-parse or re-sort lyrics.
    let normalized = use_memo(move || normalize_track_lyrics(&lyrics.read()));
    let playback = use_memo(move || LyricPlayback::from_state(&player.state_signal().read()));

    // Lit from the position at mount, so the first render (and SSR) shows the right line.
    let mut lit = use_signal(move || {
        let pos_ms = (*player.position_signal().peek() * 1000.0).round() as i64;
        let norm = normalized.peek();
        let (is_synced, lines) = &*norm;
        if *is_synced {
            let idx = lyric_schedule(lines, pos_ms, None).0;
            let start_ms = idx.and_then(|i| lines[i].start_ms).unwrap_or(pos_ms);
            LitLine::light(None, idx, pos_ms - start_ms, false)
        } else {
            None
        }
    });
    let line_timer = use_one_task();
    let mut timed_line = use_signal(|| None::<TimedLine>);
    // Track, seek count and position at the last tick, to start the fill again after a jump.
    let last_tick =
        use_hook(|| std::rc::Rc::new(std::cell::Cell::new((None::<(Option<String>, u64)>, 0i64))));
    // Every position tick, play/pause, seek or track change re-anchors the active line and,
    // while playing, arms a one-shot timer for the next line, so lines change on time between
    // ticks. The player exposes no playback rate, so playback time is waited as wall time.
    use_effect(move || {
        let current = playback();
        let pos_ms = (*player.position_signal().read() * 1000.0).round() as i64;
        let norm = normalized.read();
        let (is_synced, lines) = &*norm;

        line_timer.stop();
        let held = timed_line
            .take()
            .filter(|line| line.still_playing(&current, pos_ms));
        let (now, next) = if *is_synced {
            lyric_schedule(lines, pos_ms, held.as_ref().map(|line| line.index))
        } else {
            (None, None)
        };
        if let Some(mut line) = held.filter(|line| {
            now == Some(line.index)
                && lines[line.index]
                    .start_ms
                    .is_some_and(|start| start > pos_ms)
        }) {
            line.position_ms = pos_ms;
            timed_line.set(Some(line));
        }
        let start_ms = now.and_then(|i| lines[i].start_ms).unwrap_or(pos_ms);
        let next = next.and_then(|(idx, wait_ms)| {
            let elapsed_ms = pos_ms + wait_ms - lines[idx].start_ms?;
            Some((idx, wait_ms, elapsed_ms))
        });
        drop(norm);

        let source = Some((current.track_id.clone(), current.seek_revision));
        let (last_source, last_pos_ms) = last_tick.replace((source.clone(), pos_ms));
        let restart = last_source.is_some()
            && (last_source != source || playback_jumped(last_pos_ms, pos_ms));
        let shown = *lit.peek();
        let next_lit = LitLine::light(shown, now, pos_ms - start_ms, restart);
        if shown != next_lit {
            lit.set(next_lit);
        }
        if let Some((idx, wait_ms, elapsed_ms)) = next.filter(|_| current.playing) {
            line_timer.run(async move {
                sleep_ms(u32::try_from(wait_ms).unwrap_or(u32::MAX)).await;
                if LyricPlayback::from_state(&player.state_signal().peek()) != current {
                    return;
                }
                timed_line.set(Some(TimedLine {
                    index: idx,
                    playback: current,
                    position_ms: pos_ms,
                }));
                let shown = *lit.peek();
                lit.set(LitLine::light(shown, Some(idx), elapsed_ms, false));
            });
        }
    });

    let active_idx = use_memo(move || lit().map(|line| line.idx));

    // Auto-scroll active synced line into view inside an effect so render stays side-effect free
    // and respects `prefers-reduced-motion: reduce`. Tracking track ID and normalized lines resets
    // `last_scrolled_idx` on track switches even when the initial active line index matches.
    let mut last_scrolled_idx = use_signal(|| None::<usize>);
    let mut last_scroll_context =
        use_signal(|| (None::<String>, Vec::<NormalizedLyricLine>::new()));
    use_effect(move || {
        let track_id = playback.read().track_id.clone();
        let norm = normalized.read();
        let (is_synced, lines) = &*norm;
        let current = active_idx();

        let context_changed = {
            let prev = last_scroll_context.peek();
            prev.0 != track_id || prev.1 != *lines
        };
        if context_changed {
            last_scroll_context.set((track_id, lines.clone()));
            last_scrolled_idx.set(None);
        }
        let is_synced = *is_synced;
        drop(norm);

        if !is_synced || current == *last_scrolled_idx.peek() {
            return;
        }
        last_scrolled_idx.set(current);
        if let Some(idx) = current {
            document::eval(&scroll_lyric_line_script(idx));
        }
    });

    let (is_synced, lines) = normalized.read().clone();
    // Lyrics can be replaced a moment before the lit line catches up with them.
    let lit = lit().filter(|line| line.idx < lines.len());
    let active_idx = lit.map(|line| line.idx);
    let playing = playback.read().playing;
    // As high as its words at least, so that a low box scrolls to all of them.
    let middle = if in_player {
        "h-full overflow-y-auto studio-scrollbar flex flex-col items-center *:first:mt-auto *:last:mb-auto text-center px-[20px]"
    } else {
        "h-full flex flex-col items-center justify-center text-center px-6 py-12"
    };

    if !has_track {
        return rsx! {
            div { class: "{middle} text-beet-text-tertiary space-y-2",
                IconMic2 { size: 28, class: "text-beet-text-disabled".to_string() }
                p { class: "text-[14px] font-medium text-beet-text-secondary",
                    "{t.player_lyrics_no_track_title()}"
                }
                p { class: "text-[12px]",
                    "{t.player_lyrics_no_track_hint()}"
                }
            }
        };
    }

    if loading {
        return rsx! {
            div { class: if in_player { "h-full overflow-hidden px-[20px] pt-[8px] space-y-3" } else { "p-[16px] space-y-3" },
                div { class: "flex items-center gap-2 text-[12px] tabular-nums-mono text-beet-accent-text",
                    IconLoader { size: 14 }
                    span { "{t.player_lyrics_fetching()}" }
                }
                for i in 0..7 {
                    div {
                        key: "{i}",
                        class: "h-4 rounded bg-beet-surface-high animate-pulse motion-reduce:animate-none",
                        style: format!("width: {}%;", 55 + (i * 11) % 35),
                    }
                }
            }
        };
    }

    if let Some(err) = error {
        return rsx! {
            div { class: "{middle} space-y-3",
                IconMic2 { size: 26, class: "text-beet-crimson-text".to_string() }
                p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                if let Some(fetch_cb) = on_fetch {
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[12px] font-medium cursor-pointer transition-colors",
                        onclick: move |_| fetch_cb.call(()),
                        IconRefreshCw { size: 13 }
                        span { "{t.errors_retry()}" }
                    }
                }
            }
        };
    }

    if lines.is_empty() {
        return rsx! {
            div { class: "{middle} space-y-3",
                IconMic2 { size: 28, class: "text-beet-text-disabled".to_string() }
                div { class: "space-y-1",
                    p { class: "text-[14px] font-medium text-beet-text-primary",
                        if fetched {
                            "{t.player_lyrics_none_found()}"
                        } else {
                            "{t.player_lyrics_none_saved()}"
                        }
                    }
                    p { class: "text-[12px] text-beet-text-tertiary",
                        if fetched {
                            "{t.player_lyrics_none_found_hint()}"
                        } else {
                            "{t.player_lyrics_none_saved_hint()}"
                        }
                    }
                }
                if let Some(fetch_cb) = on_fetch {
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-accent/40 hover:text-beet-accent-text text-[13px] font-medium cursor-pointer transition-colors",
                        onclick: move |_| fetch_cb.call(()),
                        IconRefreshCw { size: 14 }
                        span {
                            if fetched { "{t.player_lyrics_try_again()}" } else { "{t.player_lyrics_fetch()}" }
                        }
                    }
                }
            }
        };
    }

    rsx! {
        div { class: if in_player { "h-full flex flex-col" } else { "p-[16px] space-y-4" },
            div {
                class: "flex items-center justify-between gap-2",
                // The words come first where there is no room for both.
                class: if in_player { "shrink-0 h-[36px] px-[20px] [@container(max-height:110px)]:hidden" } else { "pb-2 border-b border-beet-border-subtle" },
                span { class: "inline-flex items-center gap-1.5 tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                    if is_synced {
                        span { class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-glow" }
                        "{t.player_lyrics_synced_header()}"
                    } else {
                        "{t.player_lyrics_plain_header()}"
                    }
                }
                if let Some(fetch_cb) = on_fetch {
                    button {
                        r#type: "button",
                        title: "{t.player_lyrics_refresh()}",
                        aria_label: "{t.player_lyrics_refresh()}",
                        class: "rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                        // Its arrows, not its target, end on the margin.
                        class: if in_player { "size-[44px] shrink-0 -my-[4px] -mr-[15px]" } else { "w-9 h-9" },
                        onclick: move |_| fetch_cb.call(()),
                        IconRefreshCw { size: 14 }
                    }
                }
            }

            // Reserve room for both the active line's scale and its 4px focus ring.
            div {
                class: "space-y-1.5 overflow-x-clip",
                // Soft edges, so that no line is cut through its letters. The first and the last one
                // stand clear of them.
                class: if in_player {
                    "flex-1 min-h-0 overflow-y-auto studio-scrollbar pt-[12px] pb-[32px] pl-[6px] pr-[calc(4%+6px)] [mask-image:linear-gradient(to_bottom,transparent,black_12px,black_calc(100%-32px),transparent)] {LOW_BOX}"
                } else {
                    "pt-[5px] pb-12 pl-[5px] pr-[calc(4%+4px)] motion-reduce:pr-[5px]"
                },
                for (idx, line) in lines.iter().enumerate() {
                    {
                        let is_active = active_idx == Some(idx);
                        let is_past = active_idx.is_some_and(|a| idx < a);
                        let display_text = if line.text.trim().is_empty() {
                            "···".to_string()
                        } else {
                            line.text.clone()
                        };
                        if let Some(start_ms) = line.start_ms {
                            let seek_secs = (start_ms as f64) / 1000.0;
                            let fill = if is_active {
                                let next_start = lines.get(idx + 1).and_then(|l| l.start_ms);
                                line_fill(line, next_start)
                            } else {
                                None
                            };
                            // Keep line metrics stable so text never wraps differently as playback advances.
                            let line_class = if is_active {
                                "scale-[1.04] motion-reduce:scale-100 text-beet-leaf-text bg-beet-leaf-surface/70 border-beet-leaf-solid"
                            } else if is_past {
                                "scale-100 text-beet-text-tertiary hover:text-beet-text-secondary border-transparent"
                            } else {
                                "scale-100 text-beet-text-secondary hover:text-beet-text-primary border-transparent"
                            };
                            rsx! {
                                button {
                                    key: "{idx}-{start_ms}",
                                    id: "beet-lyric-line-{idx}",
                                    r#type: "button",
                                    class: "w-full text-left rounded-[6px] leading-[1.45] font-semibold text-[16px] border-l-2 pl-[12px] pr-2 py-1.5 cursor-pointer origin-left transition-all duration-[280ms] ease-out motion-reduce:transition-none {line_class}",
                                    class: if in_player { "[@container(max-height:150px)]:py-0" },

                                    onclick: move |_| player.seek(seek_secs),
                                    if let Some((lit, words)) = lit.zip(fill) {
                                        SungLine {
                                            key: "{lit.generation}",
                                            words,
                                            elapsed_ms: lit.elapsed_ms,
                                            playing,
                                        }
                                    } else {
                                        "{display_text}"
                                    }
                                }
                            }
                        } else {
                            rsx! {
                                p {
                                    key: "{idx}",
                                    class: "text-[14px] text-beet-text-secondary leading-[1.55] py-0.5",
                                    class: if in_player { "pl-[14px] pr-[8px]" } else { "px-2" },
                                    "{display_text}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::client::TrackLyricLine;

    #[test]
    fn parses_lrc_lines_including_multi_timestamp_and_metadata_tags() {
        let raw = "\
[ar:Daft Punk]
[ti:Instant Crush]
[00:10.50]I didn't want to be the one to forget
[00:15.00][01:15.25]And we will never be alone again
[00:22.125]Because it doesn't happen every day
";
        let (synced, lines) = parse_lrc_lines(raw);
        assert!(synced);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[0].start_ms, Some(10_500));
        assert_eq!(lines[1].start_ms, Some(15_000));
        assert_eq!(lines[2].start_ms, Some(22_125));
        assert_eq!(lines[3].start_ms, Some(75_250));
        assert_eq!(lines[1].text, lines[3].text);
    }

    #[test]
    fn normalizes_structured_lyrics_with_offset_and_prefers_synced() {
        let entries = vec![
            TrackLyrics {
                display_artist: None,
                display_title: None,
                lang: "en".into(),
                synced: false,
                offset_ms: None,
                lines: vec![TrackLyricLine {
                    start_ms: None,
                    text: "Plain line".into(),
                    words: Vec::new(),
                }],
            },
            TrackLyrics {
                display_artist: Some("Artist".into()),
                display_title: Some("Title".into()),
                lang: "en".into(),
                synced: true,
                offset_ms: Some(500),
                lines: vec![
                    TrackLyricLine {
                        start_ms: Some(5_000),
                        text: "Second".into(),
                        words: Vec::new(),
                    },
                    TrackLyricLine {
                        start_ms: Some(1_000),
                        text: "First".into(),
                        words: Vec::new(),
                    },
                ],
            },
        ];

        let (synced, lines) = normalize_track_lyrics(&entries);
        assert!(synced);
        assert_eq!(lines.len(), 2);
        // Positive offset_ms (500) shifts timestamps earlier: ms - 500
        assert_eq!(lines[0].start_ms, Some(500));
        assert_eq!(lines[0].text, "First");
        assert_eq!(lines[1].start_ms, Some(4_500));
        assert_eq!(lines[1].text, "Second");
    }

    #[test]
    fn guards_against_huge_lrc_timestamps_and_parses_multiline_inline_lrc() {
        assert_eq!(parse_lrc_timestamp_ms("999999999999999:00.00"), None);
        assert_eq!(parse_lrc_timestamp_ms("01:02.50"), Some(62_500));

        let entries = vec![TrackLyrics {
            display_artist: None,
            display_title: None,
            lang: "en".into(),
            synced: false,
            offset_ms: Some(250),
            lines: vec![
                TrackLyricLine {
                    start_ms: None,
                    text: "[00:01.00]Line A".into(),
                    words: Vec::new(),
                },
                TrackLyricLine {
                    start_ms: None,
                    text: "[00:05.50]Line B".into(),
                    words: Vec::new(),
                },
            ],
        }];
        let (synced, lines) = normalize_track_lyrics(&entries);
        assert!(synced);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].start_ms, Some(750));
        assert_eq!(lines[0].text, "Line A");
        assert_eq!(lines[1].start_ms, Some(5_250));
        assert_eq!(lines[1].text, "Line B");
    }

    #[test]
    fn finds_active_lyric_line_accurately_across_boundaries() {
        let lines = vec![
            NormalizedLyricLine {
                start_ms: Some(1_000),
                text: "Line 0".into(),
                words: Vec::new(),
            },
            NormalizedLyricLine {
                start_ms: Some(5_000),
                text: "Line 1".into(),
                words: Vec::new(),
            },
            NormalizedLyricLine {
                start_ms: Some(12_500),
                text: "Line 2".into(),
                words: Vec::new(),
            },
        ];

        assert_eq!(find_active_lyric_line(&lines, -100), None);
        assert_eq!(find_active_lyric_line(&lines, 0), None);
        assert_eq!(find_active_lyric_line(&lines, 999), None);
        assert_eq!(find_active_lyric_line(&lines, 1_000), Some(0));
        assert_eq!(find_active_lyric_line(&lines, 4_999), Some(0));
        assert_eq!(find_active_lyric_line(&lines, 5_000), Some(1));
        assert_eq!(find_active_lyric_line(&lines, 12_499), Some(1));
        assert_eq!(find_active_lyric_line(&lines, 12_500), Some(2));
        assert_eq!(find_active_lyric_line(&lines, 99_000), Some(2));
    }

    #[test]
    fn lead_lights_line_slightly_before_its_timestamp() {
        let lines = vec![
            NormalizedLyricLine {
                start_ms: Some(1_000),
                text: "Line 0".into(),
                words: Vec::new(),
            },
            NormalizedLyricLine {
                start_ms: Some(5_000),
                text: "Line 1".into(),
                words: Vec::new(),
            },
            NormalizedLyricLine {
                start_ms: Some(10_000),
                text: "Line 2".into(),
                words: Vec::new(),
            },
        ];
        let at = |pos: i64| find_active_lyric_line(&lines, pos.saturating_add(LYRIC_LEAD_MS));

        // At 0ms, a line starting after LYRIC_LEAD_MS is not yet active.
        assert_eq!(at(0), None);
        assert_eq!(at(1_000 - LYRIC_LEAD_MS - 1), None);
        assert_eq!(at(1_000 - LYRIC_LEAD_MS), Some(0));

        // Exact boundary for later lines.
        assert_eq!(at(5_000 - LYRIC_LEAD_MS - 1), Some(0));
        assert_eq!(at(5_000 - LYRIC_LEAD_MS), Some(1));

        // Seeking forward and backward updates the active line accurately.
        assert_eq!(at(10_000), Some(2));
        assert_eq!(at(2_000), Some(0));
        assert_eq!(at(0), None);

        // A line starting at 0ms or within LYRIC_LEAD_MS is active immediately at 0ms.
        let immediate = vec![NormalizedLyricLine {
            start_ms: Some(0),
            text: "Intro".into(),
            words: Vec::new(),
        }];
        assert_eq!(
            find_active_lyric_line(&immediate, 0i64.saturating_add(LYRIC_LEAD_MS)),
            Some(0)
        );
    }

    #[test]
    fn last_word_keeps_its_time_until_the_next_line_starts() {
        let mut lines = [1_000, 2_000, 3_000].map(|start| NormalizedLyricLine {
            start_ms: Some(start),
            text: "First phrase".into(),
            words: Vec::new(),
        });
        lines[0].words = [(1_000, "First "), (1_900, "phrase")]
            .map(|(start_ms, text)| TrackLyricWord {
                start_ms,
                end_ms: None,
                text: text.into(),
            })
            .into();

        assert_eq!(
            lyric_schedule(&lines, 1_900, None),
            (Some(0), Some((1, 100)))
        );
        assert_eq!(lyric_schedule(&lines, 1_999, None).0, Some(0));
        assert_eq!(lyric_schedule(&lines, 2_000, None).0, Some(1));
        assert_eq!(lyric_schedule(&lines, 1_960, Some(1)).0, Some(1));
        assert_eq!(
            lyric_schedule(&lines, 3_000 - LYRIC_LEAD_MS, None).0,
            Some(2)
        );
    }

    #[test]
    fn schedule_lights_lines_lead_early_and_holds_a_line_a_timer_lit() {
        let line = |start_ms: Option<i64>| NormalizedLyricLine {
            start_ms,
            text: "Line".into(),
            words: Vec::new(),
        };
        // Two lines share 5s (the last one of a timestamp is the one lit); the untimed sorts last.
        let lines = vec![
            line(Some(1_000)),
            line(Some(5_000)),
            line(Some(5_000)),
            line(Some(10_000)),
            line(None),
        ];

        assert_eq!(
            lyric_schedule(&lines, 0, None),
            (None, Some((0, 1_000 - LYRIC_LEAD_MS)))
        );
        assert_eq!(
            lyric_schedule(&lines, 2_000, None),
            (Some(0), Some((2, 5_000 - LYRIC_LEAD_MS - 2_000)))
        );
        assert_eq!(
            lyric_schedule(&lines, 5_000 - LYRIC_LEAD_MS, None),
            (Some(2), Some((3, 5_000)))
        );
        assert_eq!(lyric_schedule(&lines, 12_000, None), (Some(3), None));

        // A tick slightly behind the line a timer lit keeps it and schedules the one after.
        let behind = 5_000 - LYRIC_LEAD_MS - 60;
        assert_eq!(
            lyric_schedule(&lines, behind, Some(2)),
            (Some(2), Some((3, 10_000 - LYRIC_LEAD_MS - behind)))
        );
        // A seek back further than the slack lights the earlier line again.
        assert_eq!(
            lyric_schedule(&lines, 3_000, Some(2)),
            (Some(0), Some((2, 5_000 - LYRIC_LEAD_MS - 3_000)))
        );
        assert_eq!(lyric_schedule(&[], 3_000, None), (None, None));
    }

    #[test]
    fn timer_slack_requires_continuous_forward_playback_of_the_same_track() {
        use crate::{PlaybackStatus, PlayerCommand, PlayerTrack};

        let mut state = PlayerState::default();
        let tracks = ["a", "b"]
            .into_iter()
            .map(|id| PlayerTrack {
                id: id.into(),
                ..Default::default()
            })
            .collect();
        state.hydrate_restored_session(tracks, 0, PlaybackStatus::Playing);
        let fired = TimedLine {
            index: 1,
            playback: LyricPlayback::from_state(&state),
            position_ms: 4_900,
        };
        let lines = [1_000, 5_300].map(|start| NormalizedLyricLine {
            start_ms: Some(start),
            text: String::new(),
            words: Vec::new(),
        });
        let active = |state: &PlayerState, position_ms| {
            let held = fired
                .still_playing(&LyricPlayback::from_state(state), position_ms)
                .then_some(fired.index);
            lyric_schedule(&lines, position_ms, held).0
        };
        assert_eq!(active(&state, 5_000), Some(1));
        assert!(!fired.still_playing(&LyricPlayback::from_state(&state), 4_899));

        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let remote = Signal::new(state.clone());
            let position = Signal::new(4.9);
            let duration = Signal::new(30.0);
            assert_eq!(
                crate::apply_remote_seek(remote, position, duration, 5.0),
                Some(5_000)
            );
            assert_eq!(active(&remote.peek(), 5_000), Some(0));
        });

        let mut paused = state.clone();
        paused.status = PlaybackStatus::Paused;
        assert_eq!(active(&paused, 5_500), Some(1));
        assert_eq!(active(&paused, 5_000), Some(0));
        state.apply_local_command(&PlayerCommand::Seek(5.0), &mut 5.5, &mut 30.0);
        assert_eq!(active(&state, 5_000), Some(0));

        paused.apply_local_command(&PlayerCommand::TrackEnded, &mut 0.0, &mut 30.0);
        paused.status = PlaybackStatus::Playing;
        assert_eq!(active(&paused, 5_000), Some(0));
    }

    #[test]
    fn scroll_script_guards_match_media_and_respects_reduced_motion() {
        let script = scroll_lyric_line_script(3);
        assert!(script.contains("beet-lyric-line-3"), "{script}");
        assert!(
            script.contains("window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches"),
            "{script}"
        );
        assert!(
            script.contains("behavior: reduce ? 'auto' : 'smooth'"),
            "{script}"
        );
    }

    #[test]
    fn synced_lyrics_render_motion_reduce_classes_and_overflow_guard_without_inline_styles() {
        use crate::{PlayerCommand, PlayerProvider, PlayerState};

        let mut dom = VirtualDom::new(|| {
            let state = use_signal(PlayerState::default);
            // Position 4.9s + 140ms lead = 5040ms -> Line 1 active, Line 0 past, Line 2 upcoming.
            let pos = use_signal(|| 4.9f64);
            let dur = use_signal(|| 30.0f64);
            let lyrics = vec![TrackLyrics {
                display_artist: Some("Artist".into()),
                display_title: Some("Song".into()),
                lang: "en".into(),
                synced: true,
                offset_ms: None,
                lines: vec![
                    TrackLyricLine {
                        start_ms: Some(1_000),
                        text: "Past line".into(),
                        words: Vec::new(),
                    },
                    TrackLyricLine {
                        start_ms: Some(5_000),
                        text: "Active line".into(),
                        words: Vec::new(),
                    },
                    TrackLyricLine {
                        start_ms: Some(10_000),
                        text: "Upcoming line".into(),
                        words: Vec::new(),
                    },
                ],
            }];
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    on_command: move |_: PlayerCommand| {},
                    LyricsPanel {
                        lyrics,
                        has_track: true,
                        fetched: true,
                    }
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        // Joined so Tailwind never sees the class and emits a rule nothing uses.
        let overflow_hidden = ["overflow-x", "hidden"].join("-");
        assert!(html.contains("overflow-x-clip"), "{html}");
        assert!(!html.contains(&overflow_hidden), "{html}");
        assert!(html.contains("pt-[5px]"), "{html}");
        assert!(html.contains("pl-[5px]"), "{html}");
        assert!(html.contains("pr-[calc(4%+4px)]"), "{html}");
        assert!(html.contains("motion-reduce:pr-[5px]"), "{html}");
        assert!(html.contains("pr-2"), "{html}");
        assert!(html.contains("motion-reduce:transition-none"), "{html}");
        assert!(html.contains("motion-reduce:scale-100"), "{html}");
        assert!(html.contains("scale-[1.04]"), "{html}");
        assert!(html.contains("origin-left"), "{html}");
        assert!(html.contains("duration-[280ms]"), "{html}");
        assert!(!html.contains("transform:"), "{html}");
        assert!(!html.contains("transition:"), "{html}");
    }

    #[test]
    fn a_pause_in_the_moment_of_the_next_line_does_not_hang_the_app() {
        use std::{cell::Cell, thread::sleep, time::Duration};

        use crate::components::simple::testing;
        use crate::{PlaybackStatus, PlayerCommand, PlayerProvider, PlayerTrack};

        thread_local! {
            static STATE: Cell<Option<Signal<PlayerState>>> = const { Cell::new(None) };
        }

        fn app() -> Element {
            let state = use_signal(|| {
                let mut state = PlayerState::default();
                state.hydrate_restored_session(
                    vec![PlayerTrack::default()],
                    0,
                    PlaybackStatus::Playing,
                );
                state
            });
            use_hook(|| STATE.set(Some(state)));
            let line = |start_ms| TrackLyricLine {
                start_ms: Some(start_ms),
                text: "Line".into(),
                words: Vec::new(),
            };
            let lyrics = vec![TrackLyrics {
                display_artist: None,
                display_title: None,
                lang: "en".into(),
                synced: true,
                offset_ms: None,
                lines: vec![line(0), line(LYRIC_LEAD_MS + 300)],
            }];
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: use_signal(|| 0.0),
                    duration_secs: use_signal(|| 30.0),
                    on_command: |_: PlayerCommand| {},
                    LyricsPanel { lyrics, has_track: true, fetched: true }
                }
            }
        }

        testing::comes_back(|| {
            let mut dom = VirtualDom::new(app);
            dom.rebuild_in_place();
            testing::settle(&mut dom);
            let mut state = STATE.get().unwrap();
            dom.in_scope(ScopeId::ROOT, || {
                state.write().status = PlaybackStatus::Paused
            });
            testing::before_effects(&dom, || sleep(Duration::from_millis(400)));
            testing::settle(&mut dom);
        });
    }

    #[test]
    fn renders_distinct_empty_copy_before_and_after_fetch() {
        use crate::{PlayerCommand, PlayerProvider, PlayerState};

        let mut before_dom = VirtualDom::new(|| {
            let state = use_signal(PlayerState::default);
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 0.0f64);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    on_command: move |_: PlayerCommand| {},
                    LyricsPanel {
                        lyrics: Vec::<TrackLyrics>::new(),
                        has_track: true,
                        fetched: false,
                        on_fetch: move |_| {},
                    }
                }
            }
        });
        before_dom.rebuild_in_place();
        let before_html = dioxus_ssr::render(&before_dom);
        assert!(
            before_html.contains("No synced lyrics saved yet"),
            "{before_html}"
        );
        assert!(before_html.contains("Fetch Lyrics"), "{before_html}");

        let mut after_dom = VirtualDom::new(|| {
            let state = use_signal(PlayerState::default);
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 0.0f64);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    on_command: move |_: PlayerCommand| {},
                    LyricsPanel {
                        lyrics: Vec::<TrackLyrics>::new(),
                        has_track: true,
                        fetched: true,
                        on_fetch: move |_| {},
                    }
                }
            }
        });
        after_dom.rebuild_in_place();
        let after_html = dioxus_ssr::render(&after_dom);
        assert!(
            after_html.contains("No lyrics found for this track"),
            "{after_html}"
        );
        assert!(
            after_html.contains("No lyrics are available for this track yet."),
            "{after_html}"
        );
        assert!(after_html.contains("Try Again"), "{after_html}");
    }
}
