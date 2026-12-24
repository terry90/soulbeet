use std::collections::HashMap;
use std::rc::Rc;

use dioxus::prelude::*;
use shared::download::{MatchCandidate, MatchKind};
use shared::matching::MatchKey;
use soulbeet_i18n::{use_i18n, Translator};

use super::super::focus;

/// What a match says about itself, in two lines that become one where there is room.
#[derive(Debug, Default, PartialEq)]
struct Facts {
    first: Vec<String>,
    second: Vec<String>,
}

/// `names_source` where the matches come from more than one.
fn facts(t: Translator, kind: MatchKind, candidate: &MatchCandidate, names_source: bool) -> Facts {
    let c = candidate;
    let known = |parts: Vec<Option<String>>| -> Vec<String> {
        (parts.into_iter().flatten())
            .filter(|part| !part.trim().is_empty())
            .collect()
    };
    let (artist, year) = (Some(c.artist.clone()), c.year.map(|year| year.to_string()));
    let source = names_source.then(|| c.data_source.clone());
    match kind {
        MatchKind::Album => Facts {
            first: known(vec![artist, year, c.country.clone(), source]),
            second: known(vec![
                c.disambig.clone(),
                (c.tracks).map(|fit| t.downloads_picker_matched_of(fit.total as u64, fit.matched)),
                (c.tracks.filter(|fit| fit.extra_files > 0))
                    .map(|fit| t.downloads_picker_left_behind(fit.extra_files as u64)),
            ]),
        },
        MatchKind::Track => Facts {
            first: known(vec![artist, c.album.clone()]),
            second: known(vec![year, c.country.clone(), source, c.disambig.clone()]),
        },
    }
}

/// Facts one behind the other. One that does not fit goes to the next line as a whole.
#[component]
pub(in super::super) fn FactLine(facts: Vec<String>) -> Element {
    let last = facts.len().saturating_sub(1);
    rsx! {
        for (nth, fact) in facts.into_iter().enumerate() {
            if nth > 0 {
                " "
            }
            span { class: "inline-block max-w-full",
                "{fact}"
                if nth < last {
                    "\u{a0}·"
                }
            }
        }
    }
}

/// The matches of one import, one of which can be picked.
#[component]
pub(super) fn Choices(
    kind: MatchKind,
    candidates: Vec<MatchCandidate>,
    names_source: bool,
    picked: Option<MatchKey>,
    locked: bool,
    wide: bool,
    /// The match that takes the keyboard focus once it is there.
    focused: Signal<Option<usize>>,
    /// Whether a press comes so soon after the list grew that it was meant for something else.
    is_too_soon: Callback<(), bool>,
    on_pick: EventHandler<MatchKey>,
) -> Element {
    let t = use_i18n();
    // The drawer and Activity can show the same download at once.
    let group = dioxus::core::current_scope_id().0;
    let mut focused = focused;
    let mut radios = use_hook(|| CopyValue::new(HashMap::<MatchKey, Rc<MountedData>>::new()));
    let keys: Vec<MatchKey> = candidates.iter().map(MatchCandidate::key).collect();
    // One that is not built yet takes the focus itself, once it is.
    use_effect(use_reactive((&keys,), move |(keys,)| {
        let radio = focused().and_then(|nth| radios.peek().get(keys.get(nth)?).cloned());
        if radio.is_some() {
            focused.set(None);
            focus(radio);
        }
    }));
    rsx! {
        div {
            role: "radiogroup",
            aria_label: t.downloads_choose_match(),
            class: "grid gap-[8px]",
            // An arrow key and the space bar are clicks as well. Without one the radio stays as it
            // is.
            onclick: move |e: MouseEvent| {
                if is_too_soon.call(()) {
                    e.prevent_default();
                }
            },
            for (nth, candidate) in candidates.into_iter().enumerate() {
                {
                    let key = candidate.key();
                    let is_picked = picked.as_ref() == Some(&key);
                    let Facts { mut first, mut second } = facts(t, kind, &candidate, names_source);
                    if wide {
                        first.append(&mut second);
                    }
                    let length = candidate.length_secs.map(|secs| format!("{}:{:02}", secs / 60, secs % 60));
                    let differs = t.match_difference(&candidate.differs);
                    rsx! {
                        // relative keeps the hidden radio inside its box, so focusing it shows
                        // this box.
                        label {
                            key: "{key.data_source} {key.id}",
                            class: "relative grid grid-cols-[20px_minmax(0,1fr)] gap-x-[24px] items-center p-[11px] rounded-[8px] border bg-beet-canvas transition-colors [overflow-wrap:anywhere] has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-beet-leaf-solid",
                            class: if is_picked { "border-beet-leaf-solid" } else { "border-beet-border-default" },
                            class: if locked { "cursor-wait" } else { "cursor-pointer" },
                            input {
                                class: "sr-only",
                                r#type: "radio",
                                name: "matches-{group}",
                                checked: is_picked,
                                disabled: locked,
                                onmounted: {
                                    let key = key.clone();
                                    move |e: MountedEvent| {
                                        radios.write().insert(key.clone(), e.data());
                                        if *focused.peek() == Some(nth) {
                                            focused.set(None);
                                            focus(Some(e.data()));
                                        }
                                    }
                                },
                                onchange: move |_| on_pick.call(key.clone()),
                            }
                            span {
                                aria_hidden: "true",
                                class: "size-[20px] rounded-full border-2 grid place-items-center",
                                class: if is_picked { "border-beet-leaf-solid" } else { "border-beet-text-tertiary" },
                                if is_picked {
                                    span { class: "size-[10px] rounded-full bg-beet-leaf-solid" }
                                }
                            }
                            span { class: "min-w-0 text-[13px] leading-[19.5px] text-beet-text-secondary",
                                span { class: "flex items-baseline gap-[12px]",
                                    span { class: "min-w-0 flex-1 text-[15px] leading-[20px] font-semibold text-beet-text-primary", "{candidate.title}" }
                                    if let Some(length) = length {
                                        span { class: "shrink-0 font-mono text-[12px] font-medium", "{length}" }
                                    }
                                }
                                for line in [first, second] {
                                    if !line.is_empty() {
                                        span { class: "block", FactLine { facts: line } }
                                    }
                                }
                                if let Some(differs) = differs {
                                    span { class: "block text-beet-gold", "{differs}" }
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
    use shared::download::TrackFit;
    use soulbeet_i18n::Locale;

    fn song() -> MatchCandidate {
        MatchCandidate {
            data_source: "MusicBrainz".into(),
            id: "r1".into(),
            artist: "Marrow Choir".into(),
            title: "Vesper Bells (Live)".into(),
            album: Some("Live at Somewhere".into()),
            year: Some(2020),
            country: Some("GB".into()),
            disambig: Some("Choir version".into()),
            per_mille: 714,
            differs: vec!["length".into(), "title".into()],
            length_secs: Some(250),
            tracks: None,
        }
    }

    fn album(matched: u32, total: u32, extra_files: u32) -> MatchCandidate {
        MatchCandidate {
            title: "Night Garden".into(),
            artist: "Hollow Pines".into(),
            album: None,
            year: Some(2021),
            country: Some("US".into()),
            disambig: Some("Studio edition".into()),
            length_secs: None,
            tracks: Some(TrackFit {
                matched,
                total,
                extra_files,
            }),
            ..song()
        }
    }

    fn said(kind: MatchKind, candidate: &MatchCandidate, names_source: bool) -> [String; 2] {
        let Facts { first, second } = facts(Translator(Locale::En), kind, candidate, names_source);
        [first.join(", "), second.join(", ")]
    }

    #[test]
    fn a_song_says_its_album_first_and_an_album_its_edition_and_tracks() {
        assert_eq!(
            said(MatchKind::Track, &song(), false),
            ["Marrow Choir, Live at Somewhere", "2020, GB, Choir version"]
        );
        assert_eq!(
            said(MatchKind::Album, &album(4, 5, 0), false),
            [
                "Hollow Pines, 2021, US",
                "Studio edition, 4 of 5 tracks match"
            ]
        );
        // Also when all of them do.
        assert_eq!(
            said(MatchKind::Album, &album(5, 5, 2), false)[1],
            "Studio edition, 5 of 5 tracks match, 2 files left behind"
        );
    }

    #[test]
    fn a_source_is_named_after_the_country_where_the_list_mixes_them() {
        assert_eq!(
            said(MatchKind::Album, &album(4, 5, 0), true)[0],
            "Hollow Pines, 2021, US, MusicBrainz"
        );
        assert_eq!(
            said(MatchKind::Track, &song(), true)[1],
            "2020, GB, MusicBrainz, Choir version"
        );
    }

    #[test]
    fn what_is_not_known_is_left_out() {
        let bare = MatchCandidate {
            album: None,
            year: None,
            country: Some(" ".into()),
            disambig: None,
            ..song()
        };
        assert_eq!(said(MatchKind::Track, &bare, false), ["Marrow Choir", ""]);
    }

    #[test]
    fn a_fact_and_its_dot_stay_together_and_the_last_has_none() {
        let mut dom = VirtualDom::new(|| {
            rsx! { FactLine { facts: vec!["2021".to_string(), "US".to_string()] } }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert_eq!(
            html,
            "<span class=\"inline-block max-w-full\">2021\u{a0}·</span> <span class=\"inline-block max-w-full\">US</span>"
        );
    }
}
