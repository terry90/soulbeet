use dioxus::prelude::*;

/// What the text field that belongs to `text` needs.
#[derive(Clone)]
pub struct OwnText {
    /// Spread into the field in place of a `value`.
    pub value: Vec<Attribute>,
    /// Call it with what the field holds after each letter, before `text` is set.
    pub typed: Callback<String>,
}

/// Lets a field keep what is typed into it, and writes into it only when `text` was set by somebody
/// else: Clear, Back, a link or a command.
///
/// The desktop window gets a `value` back later than the next keys, so a field that is written to
/// after each letter loses the letters typed meanwhile.
pub fn use_own_text(text: ReadSignal<String>) -> OwnText {
    let mut held = use_hook(|| CopyValue::new(text.peek().clone()));
    let mut written = use_hook(|| CopyValue::new(text.peek().clone()));
    let typed = use_callback(move |now: String| held.set(now));
    let now = text.read().clone();
    if *held.peek() != now {
        // Only another value reaches the page. A field of one line drops the line end again.
        let same = *written.peek() == now;
        written.set(if same { format!("{now}\n") } else { now.clone() });
        held.set(now);
    }
    let value = vec![Attribute::new("value", written.peek().clone(), None, false)];
    OwnText { value, typed }
}
