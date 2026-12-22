//! The sections of a page by name: tabs where all of them fit, one button that opens a list where
//! they do not.

use std::collections::HashMap;
use std::rc::Rc;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::downloads::focus;
use super::tab_strip::next_tab;
use crate::{SelectOption, StripTab, StudioSelect};

/// Between the tabs and what stands beside them.
const GAP: f64 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Widths {
    names: f64,
    counts: f64,
    beside: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Tabs { counts: bool },
    List,
}

impl Widths {
    /// The names alone decide between tabs and list, so nothing changes when counts arrive.
    fn look(self, room: f64) -> Look {
        // Sizes are rounded to fractions of a pixel.
        let room = room + 0.5;
        let beside = if self.beside > 0.0 {
            self.beside + GAP
        } else {
            0.0
        };
        if self.names <= room {
            Look::Tabs {
                counts: self.counts + beside <= room,
            }
        } else {
            Look::List
        }
    }
}

/// Chooses a section. A tab has the id `{page}-tab-{id}` and shows the panel `{page}-panel-{id}`.
#[component]
pub fn SectionPicker<T: StripTab>(
    page: &'static str,
    /// Name of the page, shown at the end of the button.
    #[props(into)]
    page_name: String,
    #[props(into)] aria_label: String,
    /// With what is in each of them, once that is known.
    sections: Vec<(T, Option<String>)>,
    current: T,
    on_select: Callback<T>,
    /// Buttons of the section `beside_for`. They take the line below where there is no room.
    #[props(default)]
    beside: Option<Element>,
    #[props(default)] beside_for: Option<T>,
) -> Element {
    const BAR: &str = "flex items-center gap-[4px] p-[4px] rounded-[12px] border";
    const TAB: &str = "inline-flex items-center justify-center gap-[6px] shrink-0 h-[36px] px-[11px] rounded-[8px] border text-[13px] font-medium whitespace-nowrap";
    let t = use_i18n();
    let mut room = use_signal(|| None::<f64>);
    let mut widths = use_signal(Widths::default);
    let mut buttons = use_signal(HashMap::<&'static str, Rc<MountedData>>::new);
    let width = |e: &Event<ResizeData>| e.get_border_box_size().map(|size| size.width);
    let look = use_memo(move || widths().look(room().unwrap_or(f64::INFINITY)));
    let ids: Vec<T> = sections.iter().map(|(section, _)| *section).collect();
    let icons = ids.clone();

    rsx! {
        div {
            class: "relative flex flex-wrap items-center justify-between gap-x-[12px] gap-y-[16px]",
            // Not known yet whether tabs or the list fit.
            class: if room().is_none() { "invisible" },
            onresize: move |e: Event<ResizeData>| {
                if let Ok(width) = width(&e) {
                    room.set(Some(width));
                }
            },
            // What the tabs take without and with their counts, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                for with_counts in [false, true] {
                    div {
                        key: "{with_counts}",
                        class: "{BAR} w-max border-transparent",
                        onresize: move |e: Event<ResizeData>| {
                            if let Ok(width) = width(&e) {
                                let mut widths = widths.write();
                                if with_counts {
                                    widths.counts = width;
                                } else {
                                    widths.names = width;
                                }
                            }
                        },
                        for (section, count) in sections.iter() {
                            span { key: "{section.id()}", class: "{TAB} border-transparent",
                                "{section.label(t)}"
                                if let Some(count) = count.as_ref().filter(|_| with_counts) {
                                    span { class: "tabular-nums-mono text-[11px]", "{count}" }
                                }
                            }
                        }
                    }
                }
                if let Some(beside) = &beside {
                    div {
                        class: "w-max",
                        onresize: move |e: Event<ResizeData>| {
                            if let Ok(width) = width(&e) {
                                widths.write().beside = width;
                            }
                        },
                        {beside.clone()}
                    }
                }
            }
            match look() {
                Look::List => rsx! {
                    StudioSelect {
                        value: current.id(),
                        options: sections
                            .iter()
                            .map(|(section, _)| SelectOption::new(section.id(), section.label(t)))
                            .collect::<Vec<_>>(),
                        aria_label,
                        sections_of: page_name,
                        icon: move |id: String| {
                            icons.iter().find(|section| section.id() == id).map(|section| section.icon())
                                .unwrap_or_else(VNode::empty)
                        },
                        on_change: move |id: String| {
                            if let Some(section) = ids.iter().find(|section| section.id() == id) {
                                on_select.call(*section);
                            }
                        },
                    }
                },
                Look::Tabs { counts } => rsx! {
                    div {
                        role: "tablist",
                        aria_label,
                        class: "{BAR} w-max bg-beet-surface-low border-beet-border-subtle",
                        for (nth, (section, count)) in sections.iter().cloned().enumerate() {
                            button {
                                key: "{section.id()}",
                                id: "{page}-tab-{section.id()}",
                                r#type: "button",
                                role: "tab",
                                tabindex: if current == section { "0" } else { "-1" },
                                aria_selected: if current == section { "true" } else { "false" },
                                aria_controls: (current == section).then(|| format!("{page}-panel-{}", section.id())),
                                class: "{TAB} relative before:absolute before:inset-x-0 before:-inset-y-[4px] transition-colors cursor-pointer",
                                class: if current == section {
                                    "bg-beet-surface-high border-beet-border-default text-beet-text-primary"
                                } else {
                                    "border-transparent text-beet-text-secondary hover:text-beet-text-primary"
                                },
                                onmounted: move |e| {
                                    buttons.write().insert(section.id(), e.data());
                                },
                                onclick: move |_| on_select.call(section),
                                onkeydown: {
                                    let ids = ids.clone();
                                    move |e: Event<KeyboardData>| {
                                        if let Some(next) = next_tab(&e.key(), nth, ids.len()) {
                                            e.prevent_default();
                                            on_select.call(ids[next]);
                                            focus(buttons.peek().get(ids[next].id()).cloned());
                                        }
                                    }
                                },
                                "{section.label(t)}"
                                if let Some(count) = count.filter(|_| counts) {
                                    span { class: "tabular-nums-mono text-[11px] opacity-75", "{count}" }
                                }
                            }
                        }
                    }
                },
            }
            if beside_for == Some(current) {
                {beside}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click_and_find, listeners, resize, IconHeart, IconMusic};
    use soulbeet_i18n::Translator;
    use std::cell::RefCell;

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Section {
        Songs,
        Favorites,
    }

    impl StripTab for Section {
        fn id(self) -> &'static str {
            match self {
                Self::Songs => "songs",
                Self::Favorites => "favorites",
            }
        }
        fn label(self, _: Translator) -> &'static str {
            match self {
                Self::Songs => "Songs",
                Self::Favorites => "Favorites",
            }
        }
        fn icon(self) -> Element {
            match self {
                Self::Songs => rsx! { IconMusic { size: 16 } },
                Self::Favorites => rsx! { IconHeart { size: 16 } },
            }
        }
    }

    thread_local! {
        static CHOSEN: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    fn page() -> Element {
        rsx! {
            SectionPicker::<Section> {
                page: "library",
                page_name: "Library",
                aria_label: "Library sections",
                sections: vec![(Section::Songs, Some("1,444".into())), (Section::Favorites, None)],
                current: Section::Songs,
                on_select: |section: Section| CHOSEN.with_borrow_mut(|all| all.push(section.id())),
                beside: rsx! { button { "New Playlist" } },
                beside_for: Section::Songs,
            }
        }
    }

    #[test]
    fn counts_need_room_for_everything_and_never_turn_tabs_into_a_list() {
        let widths = Widths {
            names: 600.0,
            counts: 750.0,
            beside: 300.0,
        };
        assert_eq!(widths.look(1062.0), Look::Tabs { counts: true });
        assert_eq!(widths.look(1061.0), Look::Tabs { counts: false });
        assert_eq!(widths.look(600.0), Look::Tabs { counts: false });
        assert_eq!(widths.look(599.0), Look::List);
        assert_eq!(
            Widths {
                beside: 0.0,
                ..widths
            }
            .look(750.0),
            Look::Tabs { counts: true }
        );
    }

    #[test]
    fn a_narrow_page_has_one_button_with_the_section_that_opens_all_of_them() {
        let mut dom = VirtualDom::new(page);
        let sizes = listeners(&mut dom, "resize");
        let [room, names, counts, beside] = sizes[..] else {
            panic!("the row, both copies and what stands beside them")
        };
        assert!(dioxus_ssr::render(&dom).starts_with("<div class=\"relative flex flex-wrap items-center justify-between gap-x-[12px] gap-y-[16px] invisible"));
        for (part, width) in [
            (names, 200.0),
            (counts, 250.0),
            (beside, 100.0),
            (room, 390.0),
        ] {
            resize(&mut dom, part, width);
        }
        let wide = dioxus_ssr::render(&dom);
        assert!(
            wide.contains(r#"role="tablist""#) && wide.contains(r#"id="library-tab-songs""#),
            "{wide}"
        );
        assert!(wide.contains("opacity-75\">1,444<"), "{wide}");
        assert!(!wide.contains("combobox"), "{wide}");

        resize(&mut dom, room, 190.0);
        let narrow = dioxus_ssr::render(&dom);
        assert!(
            narrow.contains(r#"role="combobox""#) && !narrow.contains("tablist"),
            "{narrow}"
        );
        assert!(narrow.contains(">Library</span>"), "{narrow}");
        assert_eq!(
            narrow.matches("New Playlist").count(),
            2,
            "measured and shown: {narrow}"
        );
    }

    #[test]
    fn choosing_in_the_open_list_names_the_section() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StudioSelect {
                    value: "songs",
                    options: vec![SelectOption::new("songs", "Songs"), SelectOption::new("favorites", "Favorites")],
                    aria_label: "Library sections",
                    sections_of: "Library",
                    icon: |id: String| if id == "songs" { Section::Songs.icon() } else { Section::Favorites.icon() },
                    on_change: |id: String| CHOSEN.with_borrow_mut(|all| all.push(if id == "songs" { "songs" } else { "favorites" })),
                }
            }
        });
        let trigger = listeners(&mut dom, "click")[0];
        let opened = click_and_find(&mut dom, trigger, "click");
        let html = dioxus_ssr::render(&dom);
        assert_eq!(
            html.matches("<svg").count(),
            5,
            "an icon in the button, one for each section, tick and chevron: {html}"
        );
        crate::click(&mut dom, *opened.last().unwrap());
        assert_eq!(CHOSEN.with_borrow_mut(std::mem::take), ["favorites"]);
    }
}
