//! Rows go, come and change while a finger is on its way to them. What it hits then is not what it
//! was meant for.

use std::collections::HashSet;
use std::rc::Rc;

use dioxus::core::schedule_update;
use dioxus::prelude::*;
use shared::transfers::{SongStatus, TransferAction, TransferSection};

use super::picker::Shape;
use super::rows::{ListRow, RowEnd, SongRow};
use crate::sleep_ms;

/// How long what moved cannot be pressed.
const HOLD_MS: u32 = 500;

/// Pointer and finger pass over everything in it but an open menu. Keys do not.
pub(super) const HELD: &str = "[&>*]:pointer-events-none";

/// What a press can hit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Spot {
    /// With the button beside it.
    Heading(TransferSection),
    /// By key.
    Row(String),
    /// By item.
    Song(String),
}

/// The spots that cannot be pressed for now.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Held(Rc<HashSet<Spot>>);

impl Held {
    pub(super) fn has(&self, spot: Spot) -> bool {
        self.0.contains(&spot)
    }
}

/// How a spot stands in the list.
#[derive(Debug, Clone, PartialEq)]
struct Stand {
    spot: Spot,
    /// The key of the album it is a song of. It is there while that is open.
    album: Option<String>,
    main: Option<TransferAction>,
    can_stop: bool,
    has_menu: bool,
    /// How many lines under it say how the last requests went.
    lines: usize,
    /// What decides about the height of its open matches.
    picker: Option<Shape>,
}

/// The list from the top down. `lines` is asked of each card and of each of its songs.
fn stands(
    rows: &[ListRow],
    lines: impl Fn(&ListRow, Option<&SongRow>) -> usize,
    picker: impl Fn(&ListRow) -> Option<Shape>,
) -> Vec<Stand> {
    let mut stands = Vec::new();
    for rows in rows.chunk_by(|a, b| a.section == b.section) {
        stands.push(Stand {
            spot: Spot::Heading(rows[0].section),
            album: None,
            main: None,
            can_stop: false,
            has_menu: false,
            lines: 0,
            picker: None,
        });
        for row in rows {
            stands.push(Stand {
                spot: Spot::Row(row.key.clone()),
                album: None,
                main: row.main,
                can_stop: matches!(row.end, RowEnd::Stop(_)),
                has_menu: !row.menu.is_empty(),
                lines: lines(row, None),
                picker: picker(row),
            });
            stands.extend(row.songs.iter().map(|song| Stand {
                spot: Spot::Song(song.item.clone()),
                album: Some(row.key.clone()),
                main: None,
                can_stop: matches!(song.status, SongStatus::Queued | SongStatus::Downloading(_)),
                has_menu: !song.menu.is_empty(),
                lines: lines(row, Some(song)),
                picker: None,
            }));
        }
    }
    stands
}

/// What stands elsewhere than before, or does something else where it is.
fn moved(before: &[Stand], now: &[Stand], open: &HashSet<String>) -> HashSet<Spot> {
    let is_shown = |stand: &&Stand| (stand.album.as_ref()).is_none_or(|album| open.contains(album));
    let mut before = before.iter().filter(is_shown);
    let mut moved = HashSet::new();
    let mut is_below = false;
    for stand in now.iter().filter(is_shown) {
        let had = before.next().filter(|had| had.spot == stand.spot);
        // A button can stand on a line of its own.
        is_below |= had.is_none_or(|had| had.main.is_some() != stand.main.is_some());
        let does = |stand: &Stand| (stand.main, stand.can_stop, stand.has_menu);
        if is_below || had.is_some_and(|had| does(had) != does(stand)) {
            moved.insert(stand.spot.clone());
        }
        is_below |=
            had.is_some_and(|had| (had.lines, &had.picker) != (stand.lines, &stand.picker));
    }
    moved
}

/// Holds what moved since the list was drawn last. Progress and the words of a row move nothing.
pub(super) fn use_held(
    rows: &[ListRow],
    open: &HashSet<String>,
    lines: impl Fn(&ListRow, Option<&SongRow>) -> usize,
    picker: impl Fn(&ListRow) -> Option<Shape>,
) -> Held {
    let mut before = use_hook(|| CopyValue::new(None::<Vec<Stand>>));
    let mut holds = use_hook(|| CopyValue::new(Vec::<Rc<HashSet<Spot>>>::new()));
    let draw_again = use_hook(schedule_update);
    let now = stands(rows, lines, picker);
    let moved = (before.peek().as_ref()).map(|before| moved(before, &now, open));
    before.set(Some(now));
    if let Some(moved) = moved.filter(|moved| !moved.is_empty()).map(Rc::new) {
        holds.write().push(moved.clone());
        spawn(async move {
            sleep_ms(HOLD_MS).await;
            holds.write().retain(|held| !Rc::ptr_eq(held, &moved));
            draw_again();
        });
    }
    let held = holds
        .peek()
        .iter()
        .flat_map(|held| held.iter().cloned())
        .collect();
    Held(Rc::new(held))
}

#[cfg(test)]
mod tests {
    use super::*;
    use TransferAction as Action;
    use TransferSection as Section;

    fn heading(section: Section) -> Stand {
        Stand {
            spot: Spot::Heading(section),
            album: None,
            main: None,
            can_stop: false,
            has_menu: false,
            lines: 0,
            picker: None,
        }
    }

    fn row(key: &str, main: Option<Action>) -> Stand {
        Stand {
            spot: Spot::Row(key.into()),
            main,
            has_menu: true,
            ..heading(Section::Failed)
        }
    }

    fn loading(key: &str) -> Stand {
        Stand {
            can_stop: true,
            ..row(key, None)
        }
    }

    fn song_of(album: &str, item: &str, lines: usize) -> Stand {
        Stand {
            spot: Spot::Song(item.into()),
            album: Some(album.into()),
            lines,
            ..loading(item)
        }
    }

    /// The names of what cannot be pressed once `before` became `now`, with album A open.
    fn held(before: &[Stand], now: &[Stand]) -> Vec<String> {
        let mut held: Vec<String> = (moved(before, now, &HashSet::from(["A".to_string()])))
            .into_iter()
            .map(|spot| match spot {
                Spot::Heading(section) => format!("{section:?}"),
                Spot::Row(name) | Spot::Song(name) => name,
            })
            .collect();
        held.sort();
        held
    }

    const CHECK: Option<Action> = Some(Action::CheckLibrary);
    const REMOVE: Option<Action> = Some(Action::RemoveFromList);

    #[test]
    fn what_stands_under_a_row_that_went_or_came_is_held() {
        let missed = [
            heading(Section::NeedsAttention),
            row("one", CHECK),
            row("two", CHECK),
        ];
        let loads = [
            heading(Section::InProgress),
            loading("three"),
            loading("four"),
        ];
        let over = [heading(Section::Completed), row("one", None)];
        // The song is found, and another misses still.
        let before = [&missed[..], &loads].concat();
        let now = [&[missed[0].clone(), missed[2].clone()], &loads[..], &over].concat();
        let below = ["Completed", "InProgress", "four", "one", "three", "two"];
        assert_eq!(held(&before, &now), below);
        assert_eq!(
            held(&now, &before),
            ["InProgress", "four", "one", "three", "two"]
        );
        // Nothing above them went or came.
        let ended = [
            &loads[..2],
            &[heading(Section::Completed), row("four", None)],
        ]
        .concat();
        assert_eq!(held(&loads, &ended), ["Completed", "four"]);
        assert!(held(&loads, &loads[..2]).is_empty());
    }

    #[test]
    fn what_stands_under_a_line_that_came_is_held() {
        let of = |line, song_line| {
            [
                heading(Section::NeedsAttention),
                Stand {
                    lines: line,
                    ..row("A", CHECK)
                },
                song_of("A", "a1", song_line),
                song_of("A", "a2", 0),
                row("two", CHECK),
            ]
        };
        assert_eq!(
            held(&of(0, 0), &of(1, 0)),
            ["a1", "a2", "two"]
        );
        assert_eq!(held(&of(1, 0), &of(2, 0)), ["a1", "a2", "two"]);
        assert_eq!(held(&of(0, 0), &of(0, 1)), ["a2", "two"]);
    }

    #[test]
    fn a_button_that_does_something_else_is_held_by_itself() {
        let of = |main| {
            [
                heading(Section::Failed),
                row("one", main),
                row("two", REMOVE),
            ]
        };
        assert_eq!(held(&of(CHECK), &of(REMOVE)), ["one"]);
        // Without a button the row is lower.
        assert_eq!(held(&of(CHECK), &of(None)), ["one", "two"]);
        // The dots come where the stop ring was.
        let before = [loading("one"), loading("two")];
        assert_eq!(held(&before, &[row("one", None), loading("two")]), ["one"]);
    }

    #[test]
    fn the_songs_of_a_closed_album_hold_nothing() {
        let of = |line| [song_of("B", "b1", line), loading("two")];
        assert!(held(&of(0), &of(1)).is_empty());
        assert!(held(&of(0), &of(0)[1..]).is_empty());
    }
}
