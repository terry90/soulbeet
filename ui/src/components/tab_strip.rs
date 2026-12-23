//! The tabs over a page that shows one of a few lists.

use std::collections::HashMap;
use std::rc::Rc;

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use super::downloads::focus;

/// What a tab strip needs to know of a page's tabs.
pub trait StripTab: Copy + PartialEq + 'static {
    fn id(self) -> &'static str;
    fn label(self, t: Translator) -> &'static str;
    /// 16 px.
    fn icon(self) -> Element;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabBadgeTone {
    Attention,
    Active,
    Error,
}

/// How much waits behind a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabBadge {
    pub count: usize,
    pub tone: TabBadgeTone,
}

impl TabBadge {
    /// The first of these that is more than nothing.
    pub fn first(counts: [(usize, TabBadgeTone); 2]) -> Option<Self> {
        (counts.into_iter())
            .map(|(count, tone)| Self { count, tone })
            .find(|badge| badge.count > 0)
    }

    fn class(self) -> &'static str {
        match self.tone {
            TabBadgeTone::Attention => "bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
            TabBadgeTone::Active => {
                "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text"
            }
            TabBadgeTone::Error => {
                "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text"
            }
        }
    }

    fn label(self, t: Translator) -> &'static str {
        match self.tone {
            TabBadgeTone::Attention => t.activity_badge_attention(),
            TabBadgeTone::Active => t.activity_badge_active(),
            TabBadgeTone::Error => t.activity_badge_failed(),
        }
    }
}

/// One tab without its button. `named` shows its name, else it is there for screen readers only.
#[component]
fn TabFace<T: StripTab>(tab: T, badge: Option<TabBadge>, named: bool) -> Element {
    let t = use_i18n();
    rsx! {
        span { class: if named { "hidden sm:inline-flex items-center" } else { "inline-flex items-center" },
            {tab.icon()}
        }
        span { class: if !named { "sr-only" }, "{tab.label(t)}" }
        if let Some(badge) = badge {
            span {
                title: "{badge.label(t)}",
                class: "inline-flex items-center justify-center min-w-[18px] sm:min-w-[20px] h-[18px] sm:h-[20px] px-[4px] sm:px-[6px] rounded-full border tabular-nums-mono text-[10px] sm:text-[11px] font-semibold {badge.class()}",
                "{badge.count}"
                span { class: "sr-only", " {badge.label(t)}" }
            }
        }
    }
}

/// The buttons of a strip by their id, for the keys that go from one to the next.
pub(super) type TabButtons = Signal<HashMap<&'static str, Rc<MountedData>>>;

/// The button of one of `tabs`. It has the id `{page}-tab-{id}` and shows the panel
/// `{page}-panel-{id}`.
#[component]
pub(super) fn TabButton<T: StripTab>(
    page: &'static str,
    tabs: Vec<T>,
    nth: usize,
    current: T,
    on_select: Callback<T>,
    mut buttons: TabButtons,
    #[props(default)] title: Option<&'static str>,
    /// Size and type.
    class: String,
    children: Element,
) -> Element {
    let tab = tabs[nth];
    let is_current = current == tab;
    let look = if is_current {
        "bg-beet-surface-high border-beet-border-default text-beet-text-primary"
    } else {
        "border-transparent text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface/60"
    };
    rsx! {
        button {
            id: "{page}-tab-{tab.id()}",
            r#type: "button",
            role: "tab",
            tabindex: if is_current { "0" } else { "-1" },
            aria_selected: if is_current { "true" } else { "false" },
            aria_controls: is_current.then(|| format!("{page}-panel-{}", tab.id())),
            title,
            class: "relative before:absolute before:inset-x-0 before:-inset-y-[4px] {class} transition-colors cursor-pointer {look}",
            onmounted: move |e| {
                buttons.write().insert(tab.id(), e.data());
            },
            onclick: move |_| on_select.call(tab),
            onkeydown: move |e: Event<KeyboardData>| {
                if let Some(next) = next_tab(&e.key(), nth, tabs.len()) {
                    e.prevent_default();
                    on_select.call(tabs[next]);
                    // The next key goes on from the tab it selected.
                    focus(buttons.peek().get(tabs[next].id()).cloned());
                }
            },
            {children}
        }
    }
}

/// The tabs by name, or all but the selected one by icon where the names do not fit.
#[component]
pub fn TabStrip<T: StripTab>(
    page: &'static str,
    #[props(into)] aria_label: String,
    tabs: Vec<(T, Option<TabBadge>)>,
    current: T,
    on_select: Callback<T>,
) -> Element {
    const BAR: &str = "flex items-center p-[4px] rounded-[12px] border";
    const TAB: &str = "inline-flex items-center justify-center gap-[4px] sm:gap-[8px] h-[36px] rounded-[8px] border text-[12px] sm:text-[13px] font-medium whitespace-nowrap";
    const NAMED: &str = "shrink-0 min-w-[44px] px-[7px] sm:px-[12px]";
    // As wide as a finger needs, or less on a phone before a badge is cut.
    const ICON: &str =
        "shrink basis-[44px] min-w-min px-[4px] sm:shrink-0 sm:basis-auto sm:min-w-[44px]";
    let t = use_i18n();
    let mut room = use_signal(|| f64::INFINITY);
    let mut needed = use_signal(|| 0.0);
    let buttons: TabButtons = use_signal(HashMap::new);
    let width = crate::own_width;
    // Sizes are rounded to fractions of a pixel.
    let fits = use_memo(move || needed() <= room() + 0.5);
    let ids: Vec<T> = tabs.iter().map(|(tab, _)| *tab).collect();
    rsx! {
        div {
            class: "relative",
            onresize: move |e: Event<ResizeData>| {
                if let Ok(width) = width(&e) {
                    room.set(width);
                }
            },
            // What the bar takes with every name, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                div {
                    class: "{BAR} w-max gap-[4px] border-transparent",
                    onresize: move |e: Event<ResizeData>| {
                        if let Ok(width) = width(&e) {
                            needed.set(width);
                        }
                    },
                    for (tab, badge) in tabs.iter().copied() {
                        span { key: "{tab.id()}", class: "{TAB} {NAMED} border-transparent",
                            TabFace { tab, badge, named: true }
                        }
                    }
                }
            }
            div {
                role: "tablist",
                aria_label,
                class: "{BAR} w-full sm:w-max bg-beet-surface-low border-beet-border-subtle",
                class: if fits() { "gap-[4px]" },
                for (nth, (tab, badge)) in tabs.iter().copied().enumerate() {
                    TabButton {
                        key: "{tab.id()}",
                        page,
                        tabs: ids.clone(),
                        nth,
                        current,
                        on_select,
                        buttons,
                        title: (!fits() && current != tab).then(|| tab.label(t)),
                        class: format!(
                            "{TAB} grow sm:grow-0 {}",
                            if fits() || current == tab { NAMED } else { ICON },
                        ),
                        TabFace { tab, badge, named: fits() || current == tab }
                    }
                }
            }
        }
    }
}

/// The tab a key goes to from the one at `nth`.
fn next_tab(key: &Key, nth: usize, count: usize) -> Option<usize> {
    match key {
        Key::ArrowRight => Some((nth + 1) % count),
        Key::ArrowLeft => Some((nth + count - 1) % count),
        Key::Home => Some(0),
        Key::End => Some(count - 1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{listeners, resize, IconMusic};

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Songs;

    impl StripTab for Songs {
        fn id(self) -> &'static str {
            "songs"
        }
        fn label(self, _: Translator) -> &'static str {
            "Songs"
        }
        fn icon(self) -> Element {
            rsx! { IconMusic { size: 16 } }
        }
    }

    #[test]
    fn a_bar_without_room_for_every_name_closes_its_gaps() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                TabStrip::<Songs> {
                    page: "library",
                    aria_label: "Library",
                    tabs: vec![(Songs, None)],
                    current: Songs,
                    on_select: |_| {},
                }
            }
        });
        let [room, names] = listeners(&mut dom, "resize")[..] else {
            panic!("the bar and the names")
        };
        let closed = |dom: &VirtualDom| {
            let html = dioxus_ssr::render(dom);
            !crate::opening_tag(&html, "role=\"tablist\"").contains("gap-[4px]")
        };
        // In the order of the page. The desktop app hands each size on to the elements around.
        for (width, expected) in [(300.0, false), (280.0, true)] {
            resize(&mut dom, room, width);
            resize(&mut dom, names, 300.0);
            assert_eq!(closed(&dom), expected, "{width}");
        }
    }

    #[test]
    fn a_badge_says_what_waits_before_what_moves() {
        use TabBadgeTone::{Active, Attention};
        assert_eq!(TabBadge::first([(0, Attention), (0, Active)]), None);
        for (counts, count, tone) in [((2, 5), 2, Attention), ((0, 5), 5, Active)] {
            assert_eq!(
                TabBadge::first([(counts.0, Attention), (counts.1, Active)]),
                Some(TabBadge { count, tone })
            );
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    struct Tab(&'static str);

    impl StripTab for Tab {
        fn id(self) -> &'static str {
            self.0
        }

        fn label(self, _: Translator) -> &'static str {
            self.0
        }

        fn icon(self) -> Element {
            rsx! {}
        }
    }

    #[test]
    fn the_room_of_the_strip_is_not_mistaken_for_the_size_of_its_names() {
        let mut dom = VirtualDom::new(|| {
            let tabs = vec![(Tab("songs"), None), (Tab("albums"), None)];
            let on_select = use_callback(|_| ());
            rsx! { TabStrip { page: "music", aria_label: "Music", tabs, current: Tab("songs"), on_select } }
        });
        let [strip, names] = crate::listeners(&mut dom, "resize")[..] else {
            panic!("the strip and its names")
        };
        let is_named = |dom: &VirtualDom| !dioxus_ssr::render(dom).contains("title=\"albums\"");
        crate::resize(&mut dom, strip, 300.0);
        // The desktop app hands this size on to the strip.
        crate::resize(&mut dom, names, 600.0);
        assert!(!is_named(&dom));
        crate::resize(&mut dom, strip, 600.0);
        assert!(is_named(&dom));
    }

    #[test]
    fn keys_go_round_the_tabs() {
        for (key, from, to) in [
            (Key::ArrowRight, 0, 1),
            (Key::ArrowRight, 2, 0),
            (Key::ArrowLeft, 0, 2),
            (Key::End, 0, 2),
            (Key::Home, 2, 0),
        ] {
            assert_eq!(next_tab(&key, from, 3), Some(to), "{key} from {from}");
        }
        assert_eq!(next_tab(&Key::Enter, 0, 3), None);
    }
}
