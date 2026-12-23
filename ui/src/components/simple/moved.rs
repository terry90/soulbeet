//! Rows go and come while a finger is on its way to them. What it hits then is not what it was
//! meant for.

use std::collections::HashSet;
use std::hash::Hash;
use std::rc::Rc;

use dioxus::core::schedule_update;
use dioxus::prelude::*;

use crate::sleep_ms;

/// How long what moved cannot be pressed.
const HOLD_MS: u32 = 500;

/// Pointer and finger pass over everything in it but an open menu. Keys do not.
pub(crate) const HELD: &str = "[&>*]:pointer-events-none";

/// What cannot be pressed for now, with what `moved` since the list was drawn last.
pub(crate) fn use_moved<T: Clone + Eq + Hash + 'static>(moved: HashSet<T>) -> Rc<HashSet<T>> {
    let mut holds = use_hook(|| CopyValue::new(Vec::<Rc<HashSet<T>>>::new()));
    let draw_again = use_hook(schedule_update);
    if !moved.is_empty() {
        let moved = Rc::new(moved);
        holds.write().push(moved.clone());
        spawn(async move {
            sleep_ms(HOLD_MS).await;
            holds.write().retain(|held| !Rc::ptr_eq(held, &moved));
            draw_again();
        });
    }
    let holds = holds.peek();
    Rc::new(holds.iter().flat_map(|held| held.iter().cloned()).collect())
}
