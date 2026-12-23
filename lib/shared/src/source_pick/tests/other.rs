//! The choice of another source ends with its answer.

use super::*;

/// The second song was refused, sent from another source, and that one is busy.
fn refused_there_too() -> Page {
    let mut pick = page();
    pick.toggle_song(&peer_song("2"));
    let requests = pick.send_ticked(0, []);
    pick.answered(&requests[0], Ok(lines(&requests[0], vec![not_shared()])), 0);
    pick.choose_other_source();
    let requests = pick.send_ticked(0, []);
    let choice = pick.view(0).other_source.unwrap();
    assert_eq!(choice.title.as_deref(), Some("Song 2"), "until the answer");
    pick.answered(&requests[0], Ok(lines(&requests[0], vec![busy()])), 0);
    assert_eq!(pick.view(0).other_source, None);
    assert_eq!(result(&pick, 0).retry, 1);
    pick
}

#[test]
fn retry_does_not_go_back_to_the_choice() {
    let mut pick = refused_there_too();
    let requests = pick.retry(0, []);
    assert_eq!(requests.len(), 1);
    let view = pick.view(0);
    assert!(view.sending && view.other_source.is_none());
    assert_eq!(view.cards.len(), 2, "the page stays as it is");
    pick.answered(&requests[0], Ok(lines(&requests[0], vec![busy()])), 0);
    assert_eq!(pick.view(0).other_source, None);
}

#[test]
fn a_press_on_another_song_does_not_go_back_to_the_choice() {
    let mut pick = refused_there_too();
    pick.toggle_song(&peer_song("1"));
    let requests = pick.send_ticked(0, []);
    assert_eq!(requests[0].items, [song("peer", "1")]);
    let view = pick.view(0);
    assert!(view.sending && view.other_source.is_none());
    assert_eq!(view.cards.len(), 2);
}

#[test]
fn a_new_choice_starts_after_an_answered_one() {
    let mut pick = refused_there_too();
    let third = source(0.5, vec![song("third", "2")]);
    pick.search_found(SearchFor::Page, SOULSEEK, "in-soulseek", vec![third], true);
    let requests = pick.retry(0, []);
    pick.answered(&requests[0], Ok(lines(&requests[0], vec![not_shared()])), 0);
    pick.choose_other_source();
    assert!(pick.view(0).other_source.is_some());
    let requests = pick.send_ticked(0, []);
    assert_eq!(requests[0].items, [song("third", "2")]);
}

/// A file of a direct search, which names no artist and no album.
fn found(owner: &str) -> DownloadableItem {
    DownloadableItem {
        title: "03 - Rust and Salt".into(),
        artist: String::new(),
        album: String::new(),
        ..song(owner, "Codes/03 - Rust and Salt.flac")
    }
}

#[test]
fn a_ticked_file_another_page_sent_meanwhile_is_not_sent_again() {
    let files = [found("peer"), found("other")];
    let sources = |files: &[DownloadableItem]| -> Vec<DownloadableGroup> {
        (files.iter())
            .map(|file| source(0.9, vec![file.clone()]))
            .collect()
    };
    let mut direct = Page::with_found("direct", sources(&files));
    direct.toggle_song(&song_key(&files[0]));
    let requests = direct.send_ticked(0, []);
    direct.answered(&requests[0], Ok(lines(&requests[0], vec![not_shared()])), 0);
    direct.choose_other_source();
    assert_eq!(download(&direct).0, 1);

    let mut other = direct.beside(Page::with_found("own", sources(&files[1..])));
    other.toggle_song(&song_key(&files[1]));
    let requests = other.send_ticked(1_000, []);
    assert_eq!(requests.len(), 1);
    for answer in [None, Some(EnqueueStatus::Enqueued)] {
        if let Some(status) = answer {
            other.answered(&requests[0], Ok(lines(&requests[0], vec![status])), 1_100);
        }
        assert_eq!(download(&direct).0, 0, "the file has no box any more");
        assert_eq!(direct.send_ticked(2_000, []), []);
    }
}
