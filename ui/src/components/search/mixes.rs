//! The mixes Search offers before anything is written.

use dioxus::prelude::*;
use shared::recommendation::ContextualMixSummary;
use soulbeet_i18n::use_i18n;

use super::SearchHeading;
use crate::studio::i18n::format_mix_title_localized;
use crate::IconPlay;

const MOST: usize = 6;

/// The first mixes that have something to play.
pub fn mixes_for_search(mixes: &[ContextualMixSummary]) -> Vec<ContextualMixSummary> {
    let ready = mixes.iter().filter(|mix| mix.track_count > 0);
    ready.take(MOST).cloned().collect()
}

/// The name of a mix opens it, whatever the app uses for that. It fills the card with this.
pub const MIX_NAME: &str = "block w-full text-left text-[14px] font-semibold text-beet-text-primary truncate rounded-[4px] cursor-pointer after:absolute after:inset-0 after:content-[''] after:rounded-[12px]";

#[component]
pub fn SearchMixes(
    mixes: Vec<ContextualMixSummary>,
    /// Draws the name, given the mix and its title, with [`MIX_NAME`].
    name: Callback<(ContextualMixSummary, String), Element>,
    on_play: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    rsx! {
        section {
            SearchHeading { title: t.search_quick_stations() }
            div { class: "mt-[12px] grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-[12px]",
                for (mix, title) in mixes.into_iter().map(|mix| (mix.clone(), format_mix_title_localized(&mix, t))) {
                    article {
                        key: "{mix.slug}",
                        class: "group relative flex items-center justify-between gap-3 p-3.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors",
                        div { class: "min-w-0",
                            {name.call((mix.clone(), title.clone()))}
                            p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary mt-0.5",
                                "{t.library_track_count_upper(u64::from(mix.track_count))}"
                            }
                        }
                        button {
                            r#type: "button",
                            aria_label: t.player_play_track_aria(&title),
                            class: "relative z-10 min-w-[40px] min-h-[40px] w-[40px] h-[40px] sm:min-w-[36px] sm:min-h-[36px] sm:w-[36px] sm:h-[36px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center shrink-0 hover:scale-105 transition-transform cursor-pointer",
                            onclick: move |_| on_play.call(mix.slug.clone()),
                            IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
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
    use crate::components::simple::{click, Buttons};
    use std::cell::RefCell;

    fn mix(slug: &str, track_count: u32) -> ContextualMixSummary {
        serde_json::from_value(serde_json::json!({
            "slug": slug, "kind": "moment", "i18n_key": "", "custom_name": slug, "owned_pct": 100,
            "exclude_from_core_taste": false, "track_count": track_count, "target_tracks": 50,
        }))
        .unwrap()
    }

    #[test]
    fn only_mixes_with_songs_are_offered_and_each_opens_and_plays() {
        thread_local! {
            static DONE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        }
        let mut all: Vec<_> = (0..8).map(|n| mix(&format!("mix-{n}"), 20)).collect();
        all.insert(0, mix("empty", 0));
        let offered = mixes_for_search(&all);
        let slugs: Vec<&str> = offered.iter().map(|mix| mix.slug.as_str()).collect();
        assert_eq!(slugs, ["mix-0", "mix-1", "mix-2", "mix-3", "mix-4", "mix-5"]);

        let mut dom = VirtualDom::new_with_props(
            |mixes: Vec<ContextualMixSummary>| {
                let name = use_callback(|(mix, title): (ContextualMixSummary, String)| {
                    rsx! {
                        button {
                            aria_label: "Open {title}",
                            onclick: move |_| DONE.with_borrow_mut(|done| done.push(format!("open {}", mix.slug))),
                            "{title}"
                        }
                    }
                });
                rsx! {
                    SearchMixes { mixes, name, on_play: |slug| DONE.with_borrow_mut(|done| done.push(slug)) }
                }
            },
            offered[..1].to_vec(),
        );
        let buttons = Buttons::of(&mut dom);
        assert!(dioxus_ssr::render(&dom).contains("Your mixes"));
        click(&mut dom, buttons.named("Open mix-0"));
        click(&mut dom, buttons.named("Play mix-0"));
        assert_eq!(DONE.take(), ["open mix-0", "mix-0"]);
    }
}
