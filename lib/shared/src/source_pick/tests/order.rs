//! Once the listener works with the page, nothing they have seen moves.

use super::*;

fn cards(pick: &SourcePick) -> Vec<String> {
    (pick.view(0).cards.iter())
        .map(|card| card.key.clone())
        .collect()
}

fn finds(pick: &mut SourcePick, whose: SearchFor, owner: &str, score: f64) {
    let files = ["1", "2", "3"].map(|id| song(owner, id)).to_vec();
    let search = format!("of-{owner}");
    pick.search_found(whose, SOULSEEK, &search, vec![source(score, files)], true);
}

const GOOD: &str = "slskd::good::Driftwood Codes";
const BETTER: &str = "slskd::better::Driftwood Codes";

#[test]
fn better_sources_that_come_later_stand_below_what_was_seen() {
    let ticks = |pick: &mut SourcePick| pick.toggle_song(&item_song("1"));
    let opens = |pick: &mut SourcePick| pick.toggle_card(ITEM);
    for works in [&ticks as &dyn Fn(&mut SourcePick), &opens] {
        let mut pick = page();
        works(&mut pick);
        finds(&mut pick, SearchFor::Page, "good", 0.95);
        assert_eq!(cards(&pick), [PEER, ITEM, GOOD]);
        finds(&mut pick, SearchFor::Page, "better", 0.99);
        assert_eq!(cards(&pick), [PEER, ITEM, GOOD, BETTER]);
        let view = pick.view(0);
        let best: Vec<bool> = view.cards.iter().map(|card| card.best).collect();
        assert_eq!(best, [false, false, false, true], "the mark goes with it");
    }
}

#[test]
fn before_that_the_best_source_is_on_top() {
    let mut pick = page();
    finds(&mut pick, SearchFor::Page, "better", 0.99);
    assert_eq!(cards(&pick), [BETTER, PEER, ITEM]);
}

#[test]
fn a_new_order_or_a_new_search_sorts_anew() {
    let mut pick = page();
    pick.toggle_song(&item_song("1"));
    finds(&mut pick, SearchFor::Page, "better", 0.99);
    let mut sorted = pick.clone();
    sorted.set_sort(SourceSort::Fastest);
    sorted.set_sort(SourceSort::BestMatch);
    assert_eq!(cards(&sorted), [BETTER, PEER, ITEM]);
    finds(&mut sorted, SearchFor::Page, "good", 1.0);
    assert_eq!(cards(&sorted), [BETTER, PEER, ITEM, GOOD]);

    pick.search_anew();
    finds(&mut pick, SearchFor::Page, "good", 0.95);
    finds(&mut pick, SearchFor::Page, "better", 0.99);
    assert_eq!(cards(&pick), [BETTER, GOOD]);
}

#[test]
fn the_filter_of_one_service_keeps_the_order_too() {
    let mut pick = page();
    pick.toggle_song(&item_song("1"));
    finds(&mut pick, SearchFor::Page, "better", 0.99);
    pick.set_service(Some(SOULSEEK.into()));
    assert_eq!(cards(&pick), [PEER, BETTER]);
    pick.set_service(None);
    assert_eq!(cards(&pick), [PEER, ITEM, BETTER]);
}

#[test]
fn another_source_with_more_of_the_missing_songs_comes_below_too() {
    let mut pick = answered(vec![EnqueueStatus::Enqueued, not_shared(), not_shared()]);
    let one = source(0.5, vec![song("third", "2")]);
    pick.search_found(SearchFor::Page, SOULSEEK, "in-soulseek", vec![one], true);
    pick.choose_other_source();
    let third = "slskd::third::Driftwood Codes";
    assert_eq!(cards(&pick), [ITEM, third]);
    pick.toggle_card(third);
    finds(&mut pick, SearchFor::OtherSource, "better", 0.99);
    assert_eq!(cards(&pick), [ITEM, third, BETTER]);
}
