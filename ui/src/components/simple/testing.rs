//! Drives rendered components in tests: events, and what they render.

use std::{any::Any, rc::Rc};

use dioxus::core::{AttributeValue, ElementId, Mutation};
use dioxus::html::{
    geometry::PixelsSize, Code, Location, PlatformEventData, SerializedFocusData,
    SerializedFormData, SerializedFormObject, SerializedKeyboardData, SerializedMouseData,
    SerializedResizeData,
};
use dioxus::prelude::*;
use futures::FutureExt;

/// The elements of a freshly built `dom` that listen for `name`, in
/// document order.
pub(crate) fn listeners(dom: &mut VirtualDom, name: &str) -> Vec<ElementId> {
    listening_to(&dom.rebuild_to_vec().edits, name)
}

/// The elements in what was rendered that listen for `name`.
pub(crate) fn listening_to(edits: &[Mutation], name: &str) -> Vec<ElementId> {
    (edits.iter())
        .filter_map(|edit| match edit {
            Mutation::NewEventListener { name: n, id } if n == name => Some(*id),
            _ => None,
        })
        .collect()
}

/// Runs what is pending until nothing is left to do.
pub(crate) fn settle(dom: &mut VirtualDom) {
    loop {
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        if dom.wait_for_work().now_or_never().is_none() {
            break;
        }
    }
}

/// Fires `name` with `data` at `target`, runs what that starts, and tells
/// whether the browser's own action is still on.
fn fire(dom: &mut VirtualDom, name: &str, data: PlatformEventData, target: ElementId) -> bool {
    dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
    let event = Event::new(Rc::new(data) as Rc<dyn Any>, true);
    dom.runtime().handle_event(name, event.clone(), target);
    settle(dom);
    event.default_action_enabled()
}

/// Clicks `target` and runs what that starts.
pub(crate) fn click(dom: &mut VirtualDom, target: ElementId) {
    let data = PlatformEventData::new(Box::<SerializedMouseData>::default());
    fire(dom, "click", data, target);
}

/// Gives `target` the keyboard focus and runs what that starts.
pub(crate) fn give_focus(dom: &mut VirtualDom, target: ElementId) {
    let data = PlatformEventData::new(Box::<SerializedFocusData>::default());
    fire(dom, "focus", data, target);
}

/// Presses Escape at `target` and runs what that starts.
pub(crate) fn press_escape(dom: &mut VirtualDom, target: ElementId) {
    let key = SerializedKeyboardData::new(
        Key::Escape,
        Code::Escape,
        Location::Standard,
        false,
        Modifiers::empty(),
        false,
    );
    fire(
        dom,
        "keydown",
        PlatformEventData::new(Box::new(key)),
        target,
    );
}

/// Clicks `target`, runs what that starts, and returns the elements it rendered that listen for
/// `name`, in document order.
pub(crate) fn click_and_find(
    dom: &mut VirtualDom,
    target: ElementId,
    name: &str,
) -> Vec<ElementId> {
    dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
    let data = PlatformEventData::new(Box::<SerializedMouseData>::default());
    let event = Event::new(Rc::new(data) as Rc<dyn Any>, true);
    dom.runtime().handle_event("click", event, target);
    settle_and_find(dom, name)
}

/// Runs what is pending and returns the elements it rendered that listen for `name`, in document
/// order.
pub(crate) fn settle_and_find(dom: &mut VirtualDom, name: &str) -> Vec<ElementId> {
    listening_to(&settle_to_vec(dom), name)
}

/// Runs what is pending and returns what it changed on the page.
pub(crate) fn settle_to_vec(dom: &mut VirtualDom) -> Vec<Mutation> {
    let mut edits = Vec::new();
    loop {
        edits.extend(dom.render_immediate_to_vec().edits);
        if dom.wait_for_work().now_or_never().is_none() {
            break;
        }
    }
    edits
}

/// Reports `text` as what the field `target` holds now, as typing does, and returns what that
/// changed on the page.
pub(crate) fn type_text(dom: &mut VirtualDom, target: ElementId, text: &str) -> Vec<Mutation> {
    dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
    let data = PlatformEventData::new(Box::new(SerializedFormData::new(text.to_string(), vec![])));
    let event = Event::new(Rc::new(data) as Rc<dyn Any>, true);
    dom.runtime().handle_event("input", event, target);
    settle_to_vec(dom)
}

/// The buttons of a freshly built `dom`, found by the name they are read out by.
pub(crate) struct Buttons(Vec<(ElementId, String)>);

impl Buttons {
    pub(crate) fn of(dom: &mut VirtualDom) -> Self {
        let mut found = Self(Vec::new());
        found.add(dom.rebuild_to_vec().edits);
        loop {
            found.add(dom.render_immediate_to_vec().edits);
            if dom.wait_for_work().now_or_never().is_none() {
                return found;
            }
        }
    }

    fn add(&mut self, edits: Vec<Mutation>) {
        for edit in &edits {
            if let Mutation::NewEventListener { name, id } = edit {
                if name == "click" && self.0.iter().all(|(known, _)| known != id) {
                    self.0.push((*id, String::new()));
                }
            }
        }
        for edit in edits {
            let Mutation::SetAttribute { name: "aria-label", value: AttributeValue::Text(label), id, .. } = edit else {
                continue;
            };
            if let Some((_, name)) = self.0.iter_mut().find(|(known, _)| *known == id) {
                *name = label;
            }
        }
    }

    pub(crate) fn every(&self) -> Vec<ElementId> {
        self.0.iter().map(|(id, _)| *id).collect()
    }

    pub(crate) fn all(&self, name: &str) -> Vec<ElementId> {
        self.0.iter().filter(|(_, known)| known == name).map(|(id, _)| *id).collect()
    }

    pub(crate) fn named(&self, name: &str) -> ElementId {
        let found = self.all(name);
        assert_eq!(found.len(), 1, "{name}: {:?}", self.0);
        found[0]
    }

    /// Those that are read out by the words inside them.
    pub(crate) fn unnamed(&self) -> Vec<ElementId> {
        self.all("")
    }
}

/// Fires a change at `target`, as a radio sends when it is chosen, and
/// runs what that starts.
pub(crate) fn change(dom: &mut VirtualDom, target: ElementId) {
    let data = PlatformEventData::new(Box::new(SerializedFormData::new(String::new(), vec![])));
    fire(dom, "change", data, target);
}

/// Submits `form` with `fields` as `(name, text)` pairs, runs what that
/// starts, and tells whether the browser's own submit is still on.
pub(crate) fn submit_form(dom: &mut VirtualDom, form: ElementId, fields: &[(&str, &str)]) -> bool {
    let fields = fields
        .iter()
        .map(|(key, text)| SerializedFormObject {
            key: key.to_string(),
            text: Some(text.to_string()),
            file: None,
        })
        .collect();
    let data = PlatformEventData::new(Box::new(SerializedFormData::new(String::new(), fields)));
    fire(dom, "submit", data, form)
}

/// Rendered HTML without the hidden parts that only keep room.
pub(crate) fn seen(html: &str) -> String {
    let mut parts = html.split("<div class=\"invisible");
    let mut seen = parts.next().unwrap_or_default().to_string();
    for part in parts {
        seen += part.split_once("</div>").expect("a closed part").1;
    }
    seen
}

/// The opening tag of the first element whose attributes include `marker`.
pub(crate) fn opening_tag<'a>(html: &'a str, marker: &str) -> &'a str {
    let at = html
        .find(marker)
        .unwrap_or_else(|| panic!("{marker} in {html}"));
    let start = html[..at].rfind('<').unwrap();
    &html[start..at + html[at..].find('>').unwrap()]
}

/// Gives `target` the size `width` by 100 and runs what that starts.
pub(crate) fn resize(dom: &mut VirtualDom, target: ElementId, width: f64) {
    let size = PixelsSize::new(width, 100.0);
    let data = PlatformEventData::new(Box::new(SerializedResizeData::new(size, size)));
    fire(dom, "resize", data, target);
}

/// Builds `dom`, runs what its mounting starts, and returns the element whose computed attribute
/// `name` has `value` in it.
pub(crate) fn element_with(dom: &mut VirtualDom, name: &str, value: &str) -> ElementId {
    let built = dom.rebuild_to_vec();
    settle(dom);
    built
        .edits
        .into_iter()
        .find_map(|edit| match edit {
            Mutation::SetAttribute {
                name: n,
                value: AttributeValue::Text(text),
                id,
                ..
            } if n == name && text.contains(value) => Some(id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{value} in {}", dioxus_ssr::render(dom)))
}
