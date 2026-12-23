use dioxus::prelude::*;

/// What a text field needs to keep its own text.
#[derive(Clone)]
pub struct OwnText {
    /// Spread into the field in place of a `value`.
    pub value: Vec<Attribute>,
    /// Call it with what the field holds after each letter, before its text is set.
    pub typed: Callback<String>,
}

/// Lets a field keep what is typed into it, and writes into it only when its text became `now`
/// through somebody else: Clear, Back, a link or a command.
///
/// The desktop window gets a `value` back later than the next keys, so a field that is written to
/// after each letter loses the letters typed meanwhile.
///
/// None is for a field that its form reads: a `value` of any kind would empty it.
pub fn use_own_text(now: Option<String>) -> OwnText {
    let mut held = use_hook(|| CopyValue::new(now.clone().unwrap_or_default()));
    let mut written = use_hook(|| CopyValue::new(held.peek().clone()));
    let typed = use_callback(move |text: String| held.set(text));
    let Some(now) = now else {
        return OwnText {
            value: Vec::new(),
            typed,
        };
    };
    let mut again = false;
    if *held.peek() != now {
        // The same value reaches the page once more only if it was volatile the last time.
        again = *written.peek() == now;
        if again {
            dioxus::core::needs_update();
        }
        written.set(now.clone());
        held.set(now);
    }
    let value = vec![Attribute::new("value", written.peek().clone(), None, again)];
    OwnText { value, typed }
}

/// An `input` for text that keeps what is typed into it, see [`use_own_text`].
#[component]
pub fn KeptInput(
    #[props(default, into)] value: Option<String>,
    oninput: EventHandler<FormEvent>,
    // Every element has these and `input` once more, so they need a name here.
    #[props(default)] autofocus: bool,
    #[props(default)] spellcheck: Option<&'static str>,
    #[props(default)] onchange: Option<EventHandler<FormEvent>>,
    #[props(default)] onkeydown: Option<EventHandler<KeyboardEvent>>,
    #[props(default)] onmounted: Option<EventHandler<MountedEvent>>,
    #[props(extends = GlobalAttributes, extends = input)] attributes: Vec<Attribute>,
) -> Element {
    let OwnText { value, typed } = use_own_text(value);
    rsx! {
        input {
            oninput: move |event| {
                typed.call(event.value());
                oninput.call(event);
            },
            onchange: move |event| if let Some(then) = onchange { then.call(event) },
            onkeydown: move |event| if let Some(then) = onkeydown { then.call(event) },
            onmounted: move |event| if let Some(then) = onmounted { then.call(event) },
            autofocus,
            spellcheck,
            ..attributes,
            ..value,
        }
    }
}

/// As [`KeptInput`], for more than one line.
#[component]
pub fn KeptTextarea(
    #[props(default, into)] value: Option<String>,
    oninput: EventHandler<FormEvent>,
    #[props(extends = GlobalAttributes, extends = textarea)] attributes: Vec<Attribute>,
) -> Element {
    let OwnText { value, typed } = use_own_text(value);
    rsx! {
        textarea {
            oninput: move |event| {
                typed.call(event.value());
                oninput.call(event);
            },
            ..attributes,
            ..value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::{listening_to, settle_to_vec, type_text, TextInput};
    use dioxus::core::{AttributeValue, Mutation};
    use std::path::Path;

    fn writes(edits: &[Mutation]) -> Vec<&str> {
        (edits.iter())
            .filter_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: "value",
                    value,
                    ..
                } => Some(match value {
                    AttributeValue::Text(text) => text.as_str(),
                    _ => "",
                }),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_field_keeps_its_letters_and_takes_the_same_text_from_others_each_time() {
        #[component]
        fn Fields(text: Signal<String>, kind: u8) -> Element {
            match kind {
                0 => {
                    rsx! { KeptInput { id: "a", value: text(), oninput: move |e: FormEvent| text.set(e.value()) } }
                }
                1 => {
                    rsx! { KeptTextarea { id: "a", value: text(), oninput: move |e: FormEvent| text.set(e.value()) } }
                }
                _ => {
                    rsx! { TextInput { id: "a", value: text(), placeholder: "", oninput: move |now| text.set(now) } }
                }
            }
        }
        for kind in 0..3 {
            let mut dom = VirtualDom::new_with_props(
                |kind: u8| {
                    let text = use_context_provider(|| Signal::new("5".to_string()));
                    rsx! { Fields { text, kind } }
                },
                kind,
            );
            let edits = dom.rebuild_to_vec().edits;
            assert_eq!(writes(&edits), ["5"]);
            let field = listening_to(&edits, "input")[0];
            let text: Signal<String> = dom.in_scope(ScopeId::APP, consume_context);
            for _ in 0..3 {
                for typed in ["55", "555", "", "7"] {
                    let edits = type_text(&mut dom, field, typed);
                    assert!(writes(&edits).is_empty(), "{kind}: {edits:?}");
                    assert_eq!(*text.peek(), typed);
                }
                dom.in_scope(ScopeId::APP, || text.clone().set("5".into()));
                assert_eq!(writes(&settle_to_vec(&mut dom)), ["5"], "{kind}");
            }
        }
    }

    /// The names of the text fields in `source` that are written to after each letter.
    fn written_by_hand(source: &str) -> Vec<usize> {
        let lines: Vec<&str> = source.lines().collect();
        let depth = |line: &str| line.len() - line.trim_start().len();
        (lines.iter().enumerate())
            .filter(|(_, line)| matches!(line.trim(), "input {" | "textarea {"))
            .filter(|(at, line)| {
                let own = (lines[at + 1..].iter())
                    .take_while(|other| other.trim().is_empty() || depth(other) > depth(line));
                let own = own.copied().collect::<Vec<_>>().join("\n");
                let has = |name: &str| own.split([' ', '\n', ',']).any(|word| word == name);
                has("oninput:") && has("value:") && !own.contains("\"range\"")
            })
            .map(|(at, _)| at + 1)
            .collect()
    }

    #[test]
    fn no_field_is_written_to_after_each_letter() {
        fn look(at: &Path, found: &mut Vec<String>) {
            for entry in std::fs::read_dir(at).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    look(&path, found);
                } else if path.extension().is_some_and(|kind| kind == "rs") {
                    let source = std::fs::read_to_string(&path).unwrap();
                    let fields = written_by_hand(&source).into_iter();
                    found.extend(fields.map(|line| format!("{}:{line}", path.display())));
                }
            }
        }
        let mut found = Vec::new();
        for app in ["ui", "desktop", "web"] {
            look(
                &Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("..")
                    .join(app)
                    .join("src"),
                &mut found,
            );
        }
        assert!(found.is_empty(), "use KeptInput or TextInput: {found:#?}");
    }
}
