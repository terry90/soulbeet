//! Drives rendered components in tests: events, and what they render.

use std::{any::Any, rc::Rc};

use dioxus::core::{
    AttributeValue, DynamicNode, ElementId, Mutation, TemplateAttribute, TemplateNode, VNode,
};
use dioxus::html::{
    geometry::PixelsSize, Code, Location, PlatformEventData, SerializedFocusData,
    SerializedFormData, SerializedFormObject, SerializedKeyboardData, SerializedMouseData,
    SerializedPointerData, SerializedResizeData,
};
use dioxus::prelude::*;
use futures::FutureExt;

/// The elements of a freshly built `dom` that listen for `name`, in
/// document order.
pub(crate) fn listeners(dom: &mut VirtualDom, name: &str) -> Vec<ElementId> {
    dom.rebuild_to_vec()
        .edits
        .into_iter()
        .filter_map(|edit| match edit {
            Mutation::NewEventListener { name: n, id } if n == name => Some(id),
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
    let mut found = Vec::new();
    loop {
        let rendered = dom.render_immediate_to_vec();
        found.extend(rendered.edits.into_iter().filter_map(|edit| match edit {
            Mutation::NewEventListener { name: n, id } if n == name => Some(id),
            _ => None,
        }));
        if dom.wait_for_work().now_or_never().is_none() {
            break;
        }
    }
    found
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
