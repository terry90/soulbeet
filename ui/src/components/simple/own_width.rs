use dioxus::html::ResizeResult;
use dioxus::prelude::*;

/// How wide the element that was measured is. The desktop app hands every event on to the elements
/// around, whose own size would be lost, so it ends here.
pub(crate) fn own_width(e: &Event<ResizeData>) -> ResizeResult<f64> {
    e.stop_propagation();
    e.get_border_box_size().map(|size| size.width)
}
