//! Drives rendered components in tests: events, and what they render.

use std::{any::Any, rc::Rc};

use dioxus::core::{ElementId, Mutation};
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

/// Clicks `target`, runs what that starts, and tells whether the browser's own action is still on.
pub(crate) fn click(dom: &mut VirtualDom, target: ElementId) -> bool {
    let data = PlatformEventData::new(Box::<SerializedMouseData>::default());
    fire(dom, "click", data, target)
}

/// Tells `target` that it is in the page, or that the keyboard focus came into it.
pub(crate) fn mount(dom: &mut VirtualDom, target: ElementId) {
    fire(dom, "mounted", PlatformEventData::new(Box::new(())), target);
}

pub(crate) fn focus_into(dom: &mut VirtualDom, target: ElementId) {
    let data = PlatformEventData::new(Box::<SerializedFocusData>::default());
    fire(dom, "focusin", data, target);
}

/// Clicks `target` like `click`, once a press on that place is over.
pub(crate) fn click_later(dom: &mut VirtualDom, target: ElementId) -> bool {
    std::thread::sleep(std::time::Duration::from_millis(500));
    click(dom, target)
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
