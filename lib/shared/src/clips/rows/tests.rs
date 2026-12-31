use super::*;

const START: u64 = 10_000;

fn keys(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

fn ready(name: &str) -> ClipState {
    ClipState::Ready {
        address: ClipAddress::new(format!("https://example.invalid/{name}.m4a")),
        seconds: 30,
        other_edition: None,
    }
}

fn answer(states: &[(&str, ClipState)]) -> Option<ClipAnswer> {
    let clips = states.iter().map(|(key, state)| ClipOf {
        key: key.to_string(),
        state: state.clone(),
    });
    Some(ClipAnswer {
        clips: clips.collect(),
    })
}

fn settled(words: Option<&str>, seen: &[&str]) -> ClipRows {
    let mut rows = ClipRows::new(Some("FR".into()));
    rows.settle(words, START);
    rows.see(keys(seen), START);
    rows
}

fn asked(rows: &mut ClipRows, now_ms: u64) -> (u64, ClipAsk) {
    match rows.next(now_ms) {
        ClipNext::Ask { number, ask } => (number, ask),
        other => panic!("asks nothing: {other:?}"),
    }
}

fn states(rows: &ClipRows, names: &[&str]) -> Vec<RowClip> {
    names.iter().map(|name| rows.state(Some(name))).collect()
}

const QUIET: u64 = START + CLIP_QUIET_MS;

#[test]
fn nothing_is_asked_before_the_search_settles() {
    let mut rows = ClipRows::new(None);
    rows.see(keys(&["a"]), START);
    assert_eq!(rows.next(START + 60_000), ClipNext::Rest);
    assert_eq!(rows.state(Some("a")), RowClip::Waiting);

    rows.settle(Some(" phuket sunrise "), START);
    assert_eq!(rows.next(START), ClipNext::Wait { ms: CLIP_QUIET_MS });
    assert_eq!(rows.next(QUIET - 1), ClipNext::Wait { ms: 1 });
    let (_, ask) = asked(&mut rows, QUIET);
    assert_eq!(ask.keys, ["a"]);
    assert_eq!(ask.words.as_deref(), Some("phuket sunrise"));
    assert_eq!(ask.region, None);
}

#[test]
fn a_keystroke_puts_the_question_off() {
    let mut rows = settled(Some("phu"), &["a"]);
    rows.unsettle();
    assert_eq!(rows.next(QUIET), ClipNext::Rest);
    let later = START + 5_000;
    rows.settle(Some("phuket"), later);
    assert_eq!(rows.next(later), ClipNext::Wait { ms: CLIP_QUIET_MS });
    let (_, ask) = asked(&mut rows, later + CLIP_QUIET_MS);
    assert_eq!(ask.words.as_deref(), Some("phuket"));
}

#[test]
fn rows_that_come_into_sight_one_by_one_are_one_question() {
    let mut rows = settled(None, &["a"]);
    rows.see(keys(&["a", "b"]), START + 100);
    rows.see(keys(&["a", "b", "c", "b"]), START + 200);
    // The same rows again change nothing.
    rows.see(keys(&["a", "b", "c"]), START + 300);
    let due = START + 200 + CLIP_QUIET_MS;
    assert_eq!(
        rows.next(START + 300),
        ClipNext::Wait {
            ms: due - START - 300
        }
    );
    let (_, ask) = asked(&mut rows, due);
    assert_eq!(ask.keys, ["a", "b", "c"]);
    assert_eq!(ask.region.as_deref(), Some("FR"));
    assert_eq!(ask.words, None);
}

#[test]
fn one_question_runs_at_a_time_and_names_25_rows_at_most() {
    let names: Vec<String> = (0..30).map(|n| format!("k{n}")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut rows = settled(None, &names);
    let (first, ask) = asked(&mut rows, QUIET);
    assert_eq!(ask.keys, names[..25]);
    assert_eq!(rows.next(QUIET + 60_000), ClipNext::Rest);

    rows.answered(first, answer(&[]), QUIET + 100);
    let (second, ask) = asked(&mut rows, QUIET + 100);
    assert_ne!(first, second);
    assert_eq!(ask.keys, names[25..]);
    rows.answered(second, answer(&[]), QUIET + 200);
    assert_eq!(rows.next(QUIET + 200), ClipNext::Rest);
}

#[test]
fn a_row_is_ready_or_has_none_once_the_server_said_so() {
    let mut rows = settled(None, &["a", "b", "c"]);
    let (number, _) = asked(&mut rows, QUIET);
    let said = answer(&[("a", ready("a")), ("b", ClipState::None), ("x", ready("x"))]);
    rows.answered(number, said, QUIET);
    assert_eq!(
        states(&rows, &["a", "b", "c", "x"]),
        [
            RowClip::Ready,
            RowClip::None,
            RowClip::None,
            RowClip::Waiting
        ]
    );
    assert_eq!(rows.state(None), RowClip::None, "it cannot be named");
    let clip = rows.clip("a").unwrap();
    assert_eq!(clip.address.reveal(), "https://example.invalid/a.m4a");
    assert_eq!(clip.seconds, 30);
    assert!(rows.clip("b").is_none() && rows.clip("x").is_none());
    assert!(!format!("{rows:?} {clip:?}").contains("example"));
}

#[test]
fn a_ready_row_names_the_other_edition_that_it_plays() {
    let mut rows = settled(None, &["a", "b"]);
    let (number, _) = asked(&mut rows, QUIET);
    let other = ClipState::Ready {
        address: ClipAddress::new("https://example.invalid/b.m4a".into()),
        seconds: 30,
        other_edition: Some("Nevermind (Deluxe Edition)".into()),
    };
    rows.answered(number, answer(&[("a", ready("a")), ("b", other)]), QUIET);
    let named = |key| rows.clip(key).unwrap().other_edition.as_deref();
    assert_eq!(named("a"), None);
    assert_eq!(named("b"), Some("Nevermind (Deluxe Edition)"));
}

#[test]
fn the_name_of_another_edition_is_one_line() {
    let named = |name: &str| ClipState::Ready {
        address: ClipAddress::new("https://example.invalid/a.m4a".into()),
        seconds: 30,
        other_edition: Some(name.into()),
    };
    for (name, shown) in [
        ("Phuket\r\n(Deluxe)\u{2028}  Live ", "Phuket (Deluxe) Live"),
        ("潮の記憶　デラックス", "潮の記憶 デラックス"),
        ("ذاكرة المد", "ذاكرة المد"),
    ] {
        let mut rows = settled(None, &["a"]);
        let (number, _) = asked(&mut rows, QUIET);
        rows.answered(number, answer(&[("a", named(name))]), QUIET);
        let edition = rows.clip("a").unwrap().other_edition.as_deref();
        assert_eq!(edition, Some(shown));
    }
}

#[test]
fn a_row_that_has_to_wait_is_asked_again_while_it_is_seen() {
    let mut rows = settled(None, &["a", "b"]);
    let (number, _) = asked(&mut rows, QUIET);
    let later = ClipState::Later { retry_secs: 20 };
    rows.answered(number, answer(&[("a", later.clone()), ("b", later)]), QUIET);
    assert_eq!(states(&rows, &["a", "b"]), [RowClip::Waiting; 2]);
    assert_eq!(rows.next(QUIET), ClipNext::Wait { ms: 20_000 });

    rows.see(keys(&["b"]), QUIET + 1_000);
    assert_eq!(rows.next(QUIET + 1_000), ClipNext::Wait { ms: 19_000 });
    let (number, ask) = asked(&mut rows, QUIET + 20_000);
    assert_eq!(ask.keys, ["b"]);
    let hurried = ClipState::Later { retry_secs: 0 };
    rows.answered(number, answer(&[("b", hurried)]), QUIET + 20_000);
    assert_eq!(rows.next(QUIET + 20_000), ClipNext::Wait { ms: 1_000 });

    rows.see(Vec::new(), QUIET + 20_100);
    assert_eq!(rows.next(QUIET + 90_000), ClipNext::Rest);
}

#[test]
fn an_answer_for_rows_that_are_gone_is_dropped() {
    let mut rows = settled(None, &["a", "b"]);
    let (number, _) = asked(&mut rows, QUIET);
    rows.see(keys(&["b"]), QUIET + 10);
    rows.answered(
        number,
        answer(&[("a", ready("a")), ("b", ready("b"))]),
        QUIET + 20,
    );
    assert_eq!(
        states(&rows, &["a", "b"]),
        [RowClip::Waiting, RowClip::Ready]
    );

    rows.see(keys(&["a", "b"]), QUIET + 5_000);
    let (_, ask) = asked(&mut rows, QUIET + 5_000 + CLIP_QUIET_MS);
    assert_eq!(ask.keys, ["a"], "what is known is not asked again");
}

#[test]
fn an_answer_to_other_words_is_dropped_and_makes_room_for_the_next_question() {
    let mut rows = settled(Some("phuket"), &["a"]);
    let (old, _) = asked(&mut rows, QUIET);
    rows.settle(Some("phuket sunrise"), QUIET + 10);
    assert_eq!(rows.next(QUIET + 5_000), ClipNext::Rest, "one at a time");
    rows.answered(old, answer(&[("a", ClipState::None)]), QUIET + 5_000);
    assert_eq!(rows.state(Some("a")), RowClip::Waiting);
    let (new, ask) = asked(&mut rows, QUIET + 5_000);
    assert_eq!(ask.words.as_deref(), Some("phuket sunrise"));
    // Heard twice, it counts for nothing.
    rows.answered(old, answer(&[("a", ClipState::None)]), QUIET + 5_100);
    assert_eq!(rows.state(Some("a")), RowClip::Waiting);
    rows.answered(new, answer(&[("a", ready("a"))]), QUIET + 5_200);
    assert_eq!(rows.state(Some("a")), RowClip::Ready);

    rows.unsettle();
    rows.settle(Some("phuket sunrise"), QUIET + 6_000);
    assert_eq!(
        rows.state(Some("a")),
        RowClip::Ready,
        "the same words again"
    );
    rows.settle(Some("sunrise"), QUIET + 7_000);
    assert_eq!(rows.state(Some("a")), RowClip::Waiting);
}

#[test]
fn a_page_that_was_covered_asks_only_for_what_it_does_not_know() {
    let mut rows = settled(Some("phuket"), &["a", "b"]);
    let (number, _) = asked(&mut rows, QUIET);
    rows.answered(number, answer(&[("a", ready("a"))]), QUIET);
    rows.see(keys(&["a", "b", "c"]), QUIET + 10);
    let (running, _) = asked(&mut rows, QUIET + 5_000);

    rows.cover();
    rows.see(keys(&["a", "b", "c"]), QUIET + 6_000);
    assert_eq!(rows.next(QUIET + 9_000), ClipNext::Rest);
    rows.settle(Some("phuket"), QUIET + 9_000);
    assert_eq!(
        states(&rows, &["a", "b", "c"]),
        [RowClip::Ready, RowClip::None, RowClip::Waiting]
    );
    rows.answered(running, answer(&[("c", ClipState::None)]), QUIET + 9_100);
    assert_eq!(rows.state(Some("c")), RowClip::Waiting);
    let (number, ask) = asked(&mut rows, QUIET + 9_000 + CLIP_QUIET_MS);
    assert_ne!(number, running);
    assert_eq!(ask.keys, ["c"]);
}

#[test]
fn a_server_that_does_not_answer_is_left_alone_for_a_while() {
    let mut rows = settled(None, &["a"]);
    let (number, _) = asked(&mut rows, QUIET);
    rows.answered(number, None, QUIET);
    assert_eq!(rows.state(Some("a")), RowClip::Waiting);
    rows.see(keys(&["a", "b"]), QUIET + 10);
    assert_eq!(
        rows.next(QUIET + 1_000),
        ClipNext::Wait {
            ms: CLIP_FAILED_MS - 1_000
        }
    );
    let (_, ask) = asked(&mut rows, QUIET + CLIP_FAILED_MS);
    assert_eq!(ask.keys, ["a", "b"]);
}

#[test]
fn offline_nothing_is_asked_and_nothing_is_ready() {
    let mut rows = settled(None, &["a", "b", "c"]);
    let (number, _) = asked(&mut rows, QUIET);
    let said = answer(&[("a", ready("a")), ("c", ClipState::Later { retry_secs: 1 })]);
    rows.answered(number, said, QUIET);
    rows.set_offline(true);
    assert_eq!(
        states(&rows, &["a", "b", "c"]),
        [RowClip::Waiting, RowClip::None, RowClip::Waiting]
    );
    assert!(rows.clip("a").is_none());
    assert_eq!(rows.next(QUIET + 60_000), ClipNext::Rest);
    rows.set_offline(false);
    assert_eq!(rows.state(Some("a")), RowClip::Ready);
    let (number, ask) = asked(&mut rows, QUIET + 60_000);
    assert_eq!(ask.keys, ["c"]);

    // The connection was why nobody answered.
    rows.answered(number, None, QUIET + 60_000);
    rows.set_offline(true);
    rows.set_offline(false);
    asked(&mut rows, QUIET + 60_001);
}
