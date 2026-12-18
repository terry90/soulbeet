use dioxus::prelude::*;
use shared::metadata::ArtistSummary;
use soulbeet_i18n::{use_i18n, Translator};

use crate::FOCUS_RING;

/// `artist`'s name, then its disambiguation after `between` when it has one.
fn artist_label(artist: &ArtistSummary, between: &str, after: &str) -> String {
    match &artist.disambiguation {
        Some(d) => format!("{}{between}{d}{after}", artist.name),
        None => artist.name.clone(),
    }
}

/// What the heading says of the rows left out, and where to find them: a
/// titled search finds albums and EPs only, and a single's songs are found
/// as tracks. None when nothing was left out.
fn left_out_note_localized(
    shown: usize,
    albums_complete: bool,
    singles_complete: bool,
    t: Translator,
) -> Option<String> {
    if albums_complete && singles_complete {
        return None;
    }
    let mut note = t.search_showing_releases(shown as u64);
    if !albums_complete {
        note.push_str(t.search_left_out_albums());
    }
    if !singles_complete {
        note.push_str(t.search_left_out_singles());
    }
    Some(note)
}

#[cfg(test)]
fn left_out_note(shown: usize, albums_complete: bool, singles_complete: bool) -> Option<String> {
    left_out_note_localized(
        shown,
        albums_complete,
        singles_complete,
        crate::i18n::active_translator(),
    )
}

#[derive(Props, Clone, PartialEq)]
pub struct DiscographyHeadingProps {
    /// The name the search was for.
    pub name: String,
    /// The artist whose albums are listed.
    pub artist: ArtistSummary,
    /// The other artists carrying the name, as their name or an alias.
    pub others: Vec<ArtistSummary>,
    /// Every album and EP of the artist is listed.
    pub albums_complete: bool,
    /// Every single of the artist is listed.
    pub singles_complete: bool,
    /// How many are listed.
    pub shown: usize,
    /// Runs with the MBID of the other artist picked.
    pub on_pick: EventHandler<String>,
}

/// The heading of an artist-only search: whose albums these are, the other
/// artists of that name to list instead, and whether some were left out.
#[component]
pub fn DiscographyHeading(props: DiscographyHeadingProps) -> Element {
    let t = use_i18n();
    let DiscographyHeadingProps {
        name,
        artist,
        others,
        albums_complete,
        singles_complete,
        shown,
        on_pick,
    } = props;
    // Each other artist's MBID, button text and accessible name.
    let picks: Vec<(String, String, String)> = (others.iter())
        .map(|o| {
            let aria = t.search_show_albums_by_aria(artist_label(o, ", ", ""));
            (o.mbid.clone(), artist_label(o, " (", ")"), aria)
        })
        .collect();

    rsx! {
      div { class: "mb-4 border-b border-beet-border-subtle pb-3 space-y-2",
        h5 { class: "text-[18px] font-display font-semibold text-beet-text-primary",
          "{t.search_albums_by(&artist.name)}"
          if let Some(disambiguation) = &artist.disambiguation {
            span { class: "ml-2 text-[13px] tabular-nums-mono font-normal text-beet-text-tertiary", "{disambiguation}" }
          }
        }
        if !picks.is_empty() {
          div { class: "flex flex-wrap items-center gap-2 text-[12px] text-beet-text-secondary",
            span { "{t.search_other_artists_as(&name)}" }
            for (mbid, label, aria) in picks {
              button {
                key: "{mbid}",
                class: "min-h-[44px] px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default hover:text-beet-text-primary text-beet-text-secondary cursor-pointer transition-colors {FOCUS_RING}",
                r#type: "button",
                aria_label: aria,
                onclick: move |_| on_pick.call(mbid.clone()),
                "{label}"
              }
            }
          }
        }
        if let Some(note) = left_out_note_localized(shown, albums_complete, singles_complete, t) {
          p { class: "text-[12px] tabular-nums-mono text-beet-text-tertiary", "{note}" }
        }
      }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opening_tag;

    thread_local! {
        static PICKED: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    fn nirvana(mbid: &str, disambiguation: &str) -> ArtistSummary {
        ArtistSummary {
            mbid: mbid.into(),
            name: "Nirvana".into(),
            disambiguation: Some(disambiguation.into()),
        }
    }

    #[derive(Props, Clone, PartialEq)]
    struct Setup {
        others: Vec<ArtistSummary>,
        albums_complete: bool,
        singles_complete: bool,
    }

    fn heading(
        others: Vec<ArtistSummary>,
        albums_complete: bool,
        singles_complete: bool,
    ) -> VirtualDom {
        VirtualDom::new_with_props(
            |setup: Setup| {
                rsx! {
                  DiscographyHeading {
                    name: "Nirvana",
                    artist: nirvana(
                        "5b11f4ce-a62d-471e-81fc-a69a8278c7da",
                        "1980s–1990s US grunge band",
                    ),
                    others: setup.others,
                    albums_complete: setup.albums_complete,
                    singles_complete: setup.singles_complete,
                    shown: 300,
                    on_pick: |mbid| PICKED.with(|p| p.borrow_mut().push(mbid)),
                  }
                }
            },
            Setup {
                others,
                albums_complete,
                singles_complete,
            },
        )
    }

    fn render(others: Vec<ArtistSummary>, albums_complete: bool, singles_complete: bool) -> String {
        let mut dom = heading(others, albums_complete, singles_complete);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn the_heading_names_the_artist_and_offers_the_others() {
        let uk = || {
            vec![nirvana(
                "9282c8b4-ca0b-4c6b-b7e3-4f7762dfc4d6",
                "60s band from the UK",
            )]
        };
        let html = render(uk(), true, true);
        assert!(html.contains("Albums by Nirvana"), "{html}");
        assert!(html.contains("1980s–1990s US grunge band"), "{html}");
        assert!(html.contains("Other artists known as Nirvana:"), "{html}");
        let button = opening_tag(
            &html,
            "aria-label=\"Show albums by Nirvana, 60s band from the UK\"",
        );
        assert!(button.contains("type=\"button\""), "{button}");
        assert!(
            html.contains(">Nirvana (60s band from the UK)</button>"),
            "{html}"
        );
        assert!(!html.contains("Showing"), "{html}");

        let mut dom = heading(uk(), true, true);
        let clicks = crate::listeners(&mut dom, "click");
        assert_eq!(clicks.len(), 1);
        crate::click(&mut dom, clicks[0]);
        assert_eq!(
            PICKED.with(|p| p.take()),
            ["9282c8b4-ca0b-4c6b-b7e3-4f7762dfc4d6"]
        );
    }

    #[test]
    fn the_heading_says_when_albums_were_left_out() {
        let html = render(vec![], false, true);
        assert!(
            html.contains(
                "Showing 300 releases. Add a title to search the albums and EPs left out.<"
            ),
            "{html}"
        );
        assert!(!html.contains("Other artists"), "{html}");
    }

    #[test]
    fn the_heading_says_where_to_find_the_singles_left_out() {
        let html = render(vec![], true, false);
        assert!(
            html.contains(
                "Showing 300 releases. For the singles left out, search their songs as tracks.<"
            ),
            "{html}"
        );
        assert_eq!(
            left_out_note(300, false, false).as_deref(),
            Some("Showing 300 releases. Add a title to search the albums and EPs left out. For the singles left out, search their songs as tracks.")
        );
    }
}
