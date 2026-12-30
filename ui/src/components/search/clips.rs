//! The button that plays a clip of a song the listener does not own. It has its place in the row
//! from the start, so nothing moves when the server has answered.

use std::pin::pin;

use dioxus::core::{current_scope_id, Task};
use dioxus::prelude::*;
use futures::future::{select, Either};
use shared::clips::{Clip, ClipNext, ClipPhase, ClipRows, RowClip, CLIP_WAIT_SECS};
use shared::freshness::Freshness;
use soulbeet_i18n::use_i18n;

use crate::{monotonic_ms, sleep_ms, use_freshness, ClipHost, IconPlay, FOCUS_RING};

/// The clips of the rows on one page.
#[derive(Clone, Copy)]
struct ClipView {
    rows: CopyValue<ClipRows>,
    /// Changes when a row can have another state.
    answers: Signal<u64>,
    seen: CopyValue<Vec<(ScopeId, String)>>,
    /// Every button and its song, in sight or not.
    shown: CopyValue<Vec<(ScopeId, String)>>,
    /// Changes when a button has another song or is gone.
    changes: Signal<u64>,
    drive: Callback<()>,
}

impl ClipView {
    fn state(&self, key: Option<&str>) -> RowClip {
        self.answers.read();
        self.rows.peek().state(key)
    }

    fn clip(&self, key: &str) -> Option<Clip> {
        self.answers.read();
        self.rows.peek().clip(key).cloned()
    }

    /// `row` shows `key`, or is out of sight.
    fn see(mut self, row: ScopeId, key: Option<String>) {
        let keys = {
            let mut seen = self.seen.write();
            let at = seen.iter().position(|(id, _)| *id == row);
            match (at, key) {
                (Some(at), Some(key)) => seen[at].1 = key,
                (Some(at), None) => drop(seen.remove(at)),
                (None, Some(key)) => seen.push((row, key)),
                (None, None) => return,
            }
            seen.iter().map(|(_, key)| key.clone()).collect()
        };
        self.rows.write().see(keys, monotonic_ms());
        self.drive.call(());
    }

    /// The button of `row` is for `key` now. None when it is gone.
    fn show(mut self, row: ScopeId, key: Option<String>) {
        let mut shown = self.shown.write();
        shown.retain(|(id, _)| *id != row);
        shown.extend(key.map(|key| (row, key)));
    }
}

/// What the pages of Search know of their clips while another page covers them.
#[derive(Clone, Copy)]
struct CoveredPages {
    /// The numbers of the open pages, that of the results first and that of the one on top last.
    open: CopyValue<Vec<u64>>,
    known: CopyValue<Vec<(u64, ClipRows)>>,
}

impl CoveredPages {
    fn set_open(mut self, over_results: Vec<u64>) {
        let open: Vec<u64> = [0].into_iter().chain(over_results).collect();
        self.known.write().retain(|(page, _)| open.contains(page));
        self.open.set(open);
    }

    fn top(&self) -> u64 {
        self.open.peek().last().copied().unwrap_or_default()
    }

    fn uncover(mut self, page: u64) -> Option<ClipRows> {
        let mut known = self.known.write();
        let at = known.iter().position(|(of, _)| *of == page)?;
        Some(known.swap_remove(at).1)
    }

    fn cover(mut self, page: u64, mut rows: ClipRows) {
        if self.open.peek().contains(&page) {
            rows.cover();
            self.known.write().push((page, rows));
        }
    }
}

/// Asks for the clips of the rows below that can be seen. `words` are those of a search, once
/// `is_settled` says that the rows are theirs.
pub(super) fn use_clips(is_settled: bool, words: Option<String>) {
    let host = try_use_context::<ClipHost>();
    let place = use_hook(|| try_consume_context::<CoveredPages>().map(|pages| (pages, pages.top())));
    let mut rows = use_hook(|| {
        let known = place.and_then(|(pages, page)| pages.uncover(page));
        let new = || host.map_or_else(|| ClipRows::new(None), |host| host.new_rows());
        CopyValue::new(known.unwrap_or_else(new))
    });
    use_drop(move || {
        if let Some(host) = host {
            host.leave();
        }
        if let Some((pages, page)) = place {
            pages.cover(page, rows.take());
        }
    });
    let shown = use_hook(|| CopyValue::new(Vec::<(ScopeId, String)>::new()));
    let changes = use_signal(|| 0u64);
    // Once the page is drawn, because a row can move to another list.
    use_effect(move || {
        changes.read();
        if let Some(host) = host {
            host.leave_without(|key| shown.peek().iter().any(|(_, of)| of == key));
        }
    });
    let mut answers = use_signal(|| 0u64);
    let mut waiting = use_hook(|| CopyValue::new(None::<Task>));
    let mut again = use_hook(|| CopyValue::new(None::<Callback<()>>));
    let drive = use_callback(move |()| {
        let Some(host) = host else {
            return;
        };
        if let Some(task) = waiting.take() {
            task.cancel();
        }
        let next = rows.write().next(monotonic_ms());
        let go_on = move || {
            if let Some(drive) = *again.peek() {
                drive.call(());
            }
        };
        match next {
            ClipNext::Rest => {}
            ClipNext::Wait { ms } => waiting.set(Some(spawn(async move {
                sleep_ms(ms as u32).await;
                // It is this task that the next call would cancel.
                waiting.set(None);
                go_on();
            }))),
            ClipNext::Ask { number, ask } => {
                spawn(async move {
                    let late = pin!(sleep_ms(CLIP_WAIT_SECS as u32 * 1_000));
                    let answer = match select(host.find(ask), late).await {
                        Either::Left((answer, _)) => answer,
                        Either::Right(_) => None,
                    };
                    rows.write().answered(number, answer, monotonic_ms());
                    answers += 1;
                    go_on();
                });
            }
        }
    });
    use_hook(|| again.set(Some(drive)));

    use_effect(use_reactive!(|(is_settled, words)| {
        match is_settled {
            true => rows.write().settle(words.as_deref(), monotonic_ms()),
            false => rows.write().unsettle(),
        }
        answers += 1;
        drive.call(());
    }));
    let is_stale = use_freshness() == Freshness::Stale;
    use_effect(use_reactive!(|(is_stale,)| {
        rows.write().set_offline(is_stale || host.is_some_and(|host| host.is_offline()));
        answers += 1;
        drive.call(());
    }));

    use_context_provider(|| ClipView {
        rows,
        answers,
        seen: CopyValue::new(Vec::new()),
        shown,
        changes,
        drive,
    });
}

/// For Search, which keeps its pages and only hides them while something else is shown. `open` are
/// the numbers of the pages over the results.
pub fn use_search_clips(is_shown: bool, open: Vec<u64>) {
    let host = try_use_context::<ClipHost>();
    let pages = use_context_provider(|| CoveredPages {
        open: CopyValue::new(Vec::new()),
        known: CopyValue::new(Vec::new()),
    });
    pages.set_open(open);
    use_effect(use_reactive!(|(is_shown,)| {
        if let Some(host) = host.filter(|_| !is_shown) {
            host.leave();
        }
    }));
}

/// What the row of `key` says in its second line while its clip is on, when that is from another
/// edition of the album.
pub(super) fn use_clip_notice(key: &Option<String>) -> Option<String> {
    let host = try_use_context::<ClipHost>();
    let t = use_i18n();
    let edition = use_memo(use_reactive(key, move |key| host?.pressed(&key?)?.other_edition));
    edition().map(|edition| t.clip_other_edition(&edition))
}

/// The place of the button in the row of a song. Songs of the library keep it empty, so the rows of
/// an album stay in line, and without clips there is none.
#[component]
pub(super) fn ClipPlace(clip_key: Option<String>, title: String, owned: bool) -> Element {
    let host = try_use_context::<ClipHost>();
    let view = try_use_context::<ClipView>();
    let Some((host, view)) = host.zip(view).filter(|(host, _)| host.is_offered()) else {
        return rsx! {};
    };
    if owned {
        return rsx! { div { class: "shrink-0 w-[44px]" } };
    }
    rsx! { ClipButton { host: Lent(host), view: Lent(view), clip_key, title } }
}

/// A part of the app that stays the same for as long as the row is there.
#[derive(Clone, Copy)]
struct Lent<T>(T);

impl<T> PartialEq for Lent<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

#[component]
fn ClipButton(
    host: Lent<ClipHost>,
    view: Lent<ClipView>,
    clip_key: ReadSignal<Option<String>>,
    title: String,
) -> Element {
    let (Lent(host), Lent(view)) = (host, view);
    let t = use_i18n();
    let row = current_scope_id();
    let mut in_sight = use_signal(|| false);
    let mut changes = view.changes;
    use_hook(|| view.show(row, clip_key.peek().clone()));
    use_effect(move || {
        view.show(row, clip_key());
        changes += 1;
    });
    use_effect(move || view.see(row, clip_key().filter(|_| in_sight())));
    use_drop(move || {
        view.see(row, None);
        view.show(row, None);
        changes += 1;
    });

    let state = use_memo(move || view.state(clip_key.read().as_deref()));
    let phase = use_memo(move || clip_key.read().as_deref().map_or(ClipPhase::Idle, |key| host.phase(key)));
    let clip = use_memo(move || {
        let key = clip_key.read();
        let key = key.as_deref()?;
        host.pressed(key).or_else(|| view.clip(key))
    });
    let (state, phase) = (state(), phase());
    let hint = clip.read().as_ref().and_then(|clip| {
        let edition = clip.other_edition.as_ref()?;
        Some((format!("clip-hint-{}", row.0), t.clip_other_edition(edition)))
    });
    let is_on = phase != ClipPhase::Idle;
    let label = match state {
        _ if is_on => t.clip_stop(&title),
        RowClip::None => t.clip_none(&title),
        RowClip::Waiting | RowClip::Ready => t.clip_play(&title),
    };
    let is_held = !is_on && state != RowClip::Ready;

    rsx! {
        button {
            r#type: "button",
            aria_label: "{label}",
            aria_describedby: hint.as_ref().map(|(id, _)| id.clone()),
            title: "{label}",
            aria_disabled: is_held,
            aria_busy: phase == ClipPhase::Busy,
            class: "group/clip shrink-0 w-[44px] h-[44px] rounded-[8px] inline-flex items-center justify-center transition-[color,opacity] duration-150 {FOCUS_RING}",
            class: if is_held { "opacity-40 cursor-default" } else { "cursor-pointer hover:text-beet-text-primary" },
            class: if is_on { "text-beet-text-primary" } else { "text-beet-text-secondary" },
            onvisible: move |evt| {
                if let Ok(visible) = evt.is_intersecting() {
                    in_sight.set(visible);
                }
            },
            onclick: move |_| {
                let key = clip_key.peek().clone().unwrap_or_default();
                if is_on {
                    host.stop(&key);
                } else if let Some(clip) = clip.peek().clone() {
                    host.tap(&key, clip);
                }
            },
            span { class: "relative w-[32px] h-[32px] inline-flex items-center justify-center",
                ClipRing { phase, seconds: clip.read().as_ref().map_or(0, |clip| clip.seconds) }
                if is_on {
                    span { aria_hidden: "true", class: "w-[10px] h-[10px] rounded-[2px] bg-current" }
                } else {
                    IconPlay { size: 12, filled: true, class: "ml-[2px]" }
                }
            }
            if let Some((id, text)) = &hint {
                span { id: "{id}", hidden: true, "{text}" }
            }
        }
    }
}

/// The line around the button: the time that has passed, or a piece on its way around.
#[component]
fn ClipRing(phase: ClipPhase, seconds: u32) -> Element {
    rsx! {
        svg {
            width: "32",
            height: "32",
            view_box: "0 0 32 32",
            fill: "none",
            stroke_width: "1.75",
            "aria-hidden": "true",
            class: "absolute inset-0 -rotate-90",
            circle {
                class: "stroke-beet-border-strong transition-[stroke] duration-150",
                class: if phase == ClipPhase::Idle { "group-hover/clip:stroke-current group-aria-disabled/clip:stroke-beet-border-strong" },
                cx: "16",
                cy: "16",
                r: "14",
            }
            if phase == ClipPhase::Playing {
                circle {
                    class: "beet-clip-ring stroke-beet-accent-text",
                    style: "--beet-clip-duration: {seconds}s",
                    cx: "16",
                    cy: "16",
                    r: "14",
                    path_length: "100",
                }
            }
            if phase == ClipPhase::Busy {
                circle {
                    class: "origin-center animate-spin motion-reduce:animate-none stroke-current",
                    cx: "16",
                    cy: "16",
                    r: "14",
                    path_length: "100",
                    stroke_dasharray: "25 75",
                    stroke_linecap: "round",
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
