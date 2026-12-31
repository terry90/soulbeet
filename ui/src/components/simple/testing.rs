//! Drives rendered components in tests: events, and what they render.

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::{any::Any, rc::Rc, time::Duration};

use dioxus::core::{
    AttributeValue, DynamicNode, ElementId, Mutation, TemplateAttribute, TemplateNode, VNode,
};
use dioxus::html::{
    geometry::PixelsSize, Code, Location, PlatformEventData, SerializedFocusData,
    SerializedFormData, SerializedFormObject, SerializedImageData, SerializedKeyboardData,
    SerializedMouseData, SerializedPointerData, SerializedResizeData, SerializedVisibleData,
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

/// The elements that listen for `name` now, in the order of the page. A page is built from back to
/// front, so `listeners` only has this order for a list of equal parts.
pub(crate) fn listening_now(dom: &VirtualDom, name: &str) -> Vec<ElementId> {
    fn node(dom: &VirtualDom, vnode: &VNode, part: &TemplateNode, name: &str, found: &mut Vec<ElementId>) {
        match part {
            TemplateNode::Element { attrs, children, .. } => {
                for attr in attrs.iter() {
                    let TemplateAttribute::Dynamic { id } = attr else {
                        continue;
                    };
                    let listens = |attr: &Attribute| {
                        attr.name == name && matches!(attr.value, AttributeValue::Listener(_))
                    };
                    if vnode.dynamic_attrs[*id].iter().any(listens) {
                        found.extend(vnode.mounted_dynamic_attribute(*id, dom));
                    }
                }
                children.iter().for_each(|child| node(dom, vnode, child, name, found));
            }
            TemplateNode::Dynamic { id } => match &vnode.dynamic_nodes[*id] {
                DynamicNode::Component(component) => {
                    if let Some(scope) = component.mounted_scope(*id, vnode, dom) {
                        page(dom, scope.root_node(), name, found);
                    }
                }
                DynamicNode::Fragment(parts) => {
                    parts.iter().for_each(|part| page(dom, part, name, found));
                }
                DynamicNode::Text(_) | DynamicNode::Placeholder(_) => {}
            },
            TemplateNode::Text { .. } => {}
        }
    }
    fn page(dom: &VirtualDom, vnode: &VNode, name: &str, found: &mut Vec<ElementId>) {
        (vnode.template.roots.iter()).for_each(|root| node(dom, vnode, root, name, found));
    }
    let mut found = Vec::new();
    page(dom, dom.base_scope().root_node(), &format!("on{name}"), &mut found);
    found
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

/// Fails when `run` never comes back. It has a thread of its own, where timers go on while it is busy.
pub(crate) fn comes_back(run: impl FnOnce() + Send + 'static) {
    let (tell, over) = channel();
    let app = std::thread::spawn(move || {
        let mut timers = tokio::runtime::Builder::new_multi_thread();
        let timers = timers.worker_threads(1).enable_time().build().unwrap();
        let _entered = timers.enter();
        run();
        let _ = tell.send(());
    });
    let waited = over.recv_timeout(Duration::from_secs(20));
    assert_ne!(waited, Err(RecvTimeoutError::Timeout), "the app hangs");
    if let Err(panic) = app.join() {
        std::panic::resume_unwind(panic);
    }
}

/// Runs `act` before the effects of every component that has some to run.
pub(crate) fn before_effects(dom: &VirtualDom, act: impl FnOnce() + 'static) {
    dom.in_scope(ScopeId::ROOT, || dioxus::core::queue_effect(act));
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

/// Tells the picture `target` that it has loaded.
pub(crate) fn load(dom: &mut VirtualDom, target: ElementId) {
    fire(dom, "load", image(false), target);
}

pub(crate) fn fail_to_load(dom: &mut VirtualDom, target: ElementId) {
    fire(dom, "error", image(true), target);
}

fn image(load_error: bool) -> PlatformEventData {
    let data = serde_json::json!({ "load_error": load_error });
    let data: SerializedImageData = serde_json::from_value(data).unwrap();
    PlatformEventData::new(Box::new(data))
}

/// Tells `target` that it was scrolled into view.
pub(crate) fn come_into_view(dom: &mut VirtualDom, target: ElementId) {
    fire(dom, "visible", visible(true), target);
}

pub(crate) fn leave_view(dom: &mut VirtualDom, target: ElementId) {
    fire(dom, "visible", visible(false), target);
}

fn visible(is_intersecting: bool) -> PlatformEventData {
    let place = || serde_json::json!({
        "x": 0.0, "y": 0.0, "width": 44.0, "height": 44.0,
        "top": 0.0, "right": 44.0, "bottom": 44.0, "left": 0.0,
    });
    let data: SerializedVisibleData = serde_json::from_value(serde_json::json!({
        "bounding_client_rect": place(), "intersection_ratio": 1.0, "intersection_rect": place(),
        "is_intersecting": is_intersecting, "root_bounds": place(), "time_ms": 0,
    }))
    .unwrap();
    PlatformEventData::new(Box::new(data))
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

/// Gives `target` the keyboard focus and runs what that starts.
pub(crate) fn give_focus(dom: &mut VirtualDom, target: ElementId) {
    let data = PlatformEventData::new(Box::<SerializedFocusData>::default());
    fire(dom, "focus", data, target);
}

/// Presses the button of the mouse down on `target`, and tells whether the browser's own action,
/// which moves the keyboard focus, is still on.
pub(crate) fn press(dom: &mut VirtualDom, target: ElementId) -> bool {
    let data = PlatformEventData::new(Box::<SerializedMouseData>::default());
    fire(dom, "mousedown", data, target)
}

/// Gives `target`, or something in it, the keyboard focus and runs what that starts.
pub(crate) fn focus_in(dom: &mut VirtualDom, target: ElementId) {
    let data = PlatformEventData::new(Box::<SerializedFocusData>::default());
    fire(dom, "focusin", data, target);
}

/// Presses Escape at `target` and runs what that starts.
pub(crate) fn press_escape(dom: &mut VirtualDom, target: ElementId) {
    key_down(dom, target, Key::Escape, Code::Escape, false);
}

/// Sends a key to `target` and tells whether the browser's own action is still on. A key that is
/// held down repeats.
pub(crate) fn key_down(
    dom: &mut VirtualDom,
    target: ElementId,
    key: Key,
    code: Code,
    repeats: bool,
) -> bool {
    let key = SerializedKeyboardData::new(
        key,
        code,
        Location::Standard,
        repeats,
        Modifiers::empty(),
        false,
    );
    fire(
        dom,
        "keydown",
        PlatformEventData::new(Box::new(key)),
        target,
    )
}

/// Puts a finger on `target` and runs what that starts.
pub(crate) fn finger_down(dom: &mut VirtualDom, target: ElementId) {
    let data: SerializedPointerData = serde_json::from_value(serde_json::json!({
        "alt_key": false, "ctrl_key": false, "meta_key": false, "shift_key": false,
        "button": 0, "buttons": 1, "client_x": 0.0, "client_y": 0.0, "offset_x": 0.0,
        "offset_y": 0.0, "page_x": 0.0, "page_y": 0.0, "screen_x": 0.0, "screen_y": 0.0,
        "pointer_id": 1, "width": 1.0, "height": 1.0, "pressure": 0.5,
        "tangential_pressure": 0.0, "tilt_x": 0, "tilt_y": 0, "twist": 0,
        "pointer_type": "touch", "is_primary": true,
    }))
    .unwrap();
    fire(
        dom,
        "pointerdown",
        PlatformEventData::new(Box::new(data)),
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

/// Puts `words` into the field `target`, in place of what stood there.
pub(crate) fn type_words(dom: &mut VirtualDom, target: ElementId, words: &str) {
    let data = PlatformEventData::new(Box::new(SerializedFormData::new(words.into(), vec![])));
    fire(dom, "input", data, target);
}

/// Takes the keyboard focus out of `target` and runs what that starts.
pub(crate) fn focus_out(dom: &mut VirtualDom, target: ElementId) {
    let data = PlatformEventData::new(Box::<SerializedFocusData>::default());
    fire(dom, "focusout", data, target);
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
    elements_with(dom, name, [value])[0]
}

/// The same for several values.
pub(crate) fn elements_with<const N: usize>(
    dom: &mut VirtualDom,
    name: &str,
    values: [&str; N],
) -> [ElementId; N] {
    let built = dom.rebuild_to_vec();
    settle(dom);
    values.map(|value| {
        let found = built.edits.iter().find_map(|edit| match edit {
            Mutation::SetAttribute {
                name: n,
                value: AttributeValue::Text(text),
                id,
                ..
            } if *n == name && text.contains(value) => Some(*id),
            _ => None,
        });
        found.unwrap_or_else(|| panic!("{value} in {}", dioxus_ssr::render(dom)))
    })
}
