//! The sections of a page by name: tabs where all of them fit, one button that opens a list where
//! they do not.

use std::collections::HashMap;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::tab_strip::{TabButton, TabButtons};
use crate::{SelectOption, StripTab, StudioSelect};

/// Chooses a section. How much is in it stands in the section itself, so no tab ever moves.
#[component]
pub fn SectionPicker<T: StripTab>(
    page: &'static str,
    /// Name of the page, shown at the end of the button.
    #[props(into)]
    page_name: String,
    #[props(into)] aria_label: String,
    sections: Vec<T>,
    current: T,
    on_select: Callback<T>,
    /// Buttons of the section `beside_for`. They take the line below where there is no room.
    #[props(default)]
    beside: Option<Element>,
    #[props(default)] beside_for: Option<T>,
) -> Element {
    const BAR: &str = "flex items-center gap-[4px] p-[4px] rounded-[12px] border";
    const TAB: &str = "inline-flex items-center justify-center shrink-0 h-[36px] px-[11px] rounded-[8px] border text-[13px] font-medium whitespace-nowrap";
    let t = use_i18n();
    let mut room = use_signal(|| None::<f64>);
    let mut needed = use_signal(|| 0.0);
    let buttons: TabButtons = use_signal(HashMap::new);
    let width = crate::own_width;
    // Sizes are rounded to fractions of a pixel.
    let fits = use_memo(move || room().is_none_or(|room| needed() <= room + 0.5));
    let (icons, ids) = (sections.clone(), sections.clone());

    rsx! {
        div {
            class: "relative flex flex-wrap items-center justify-between gap-x-[12px] gap-y-[16px]",
            // Not known yet whether tabs or the list fit. A phone gets the list, 2 px higher than tabs.
            class: if room().is_none() { "invisible max-md:min-h-[48px]" },
            onresize: move |e: Event<ResizeData>| {
                if let Ok(width) = width(&e) {
                    room.set(Some(width));
                }
            },
            // What the tabs take, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                div {
                    class: "{BAR} w-max border-transparent",
                    onresize: move |e: Event<ResizeData>| {
                        if let Ok(width) = width(&e) {
                            needed.set(width);
                        }
                    },
                    for section in sections.iter() {
                        span { key: "{section.id()}", class: "{TAB} border-transparent",
                            "{section.label(t)}"
                        }
                    }
                }
            }
            match fits() {
                false => rsx! {
                    StudioSelect {
                        value: current.id(),
                        options: sections
                            .iter()
                            .map(|section| SelectOption::new(section.id(), section.label(t)))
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
                true => rsx! {
                    div {
                        role: "tablist",
                        aria_label,
                        class: "{BAR} w-max bg-beet-surface-low border-beet-border-subtle",
                        for (nth, section) in sections.iter().enumerate() {
                            TabButton {
                                key: "{section.id()}",
                                page,
                                tabs: sections.clone(),
                                nth,
                                current,
                                on_select,
                                buttons,
                                class: TAB,
                                "{section.label(t)}"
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

/// How much is in the open section, in the line above its grid or list.
#[component]
pub fn SectionCount(#[props(into)] text: String) -> Element {
    rsx! {
        p { class: "mb-[12px] text-[13px] leading-[18px] text-beet-text-secondary", "{text}" }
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
                sections: vec![Section::Songs, Section::Favorites],
                current: Section::Songs,
                on_select: |section: Section| CHOSEN.with_borrow_mut(|all| all.push(section.id())),
                beside: rsx! { button { "New Playlist" } },
                beside_for: Section::Songs,
            }
        }
    }

    #[test]
    fn a_narrow_page_has_one_button_with_the_section_that_opens_all_of_them() {
        let mut dom = VirtualDom::new(page);
        let sizes = listeners(&mut dom, "resize");
        let [room, names] = sizes[..] else {
            panic!("the row and the names")
        };
        assert!(dioxus_ssr::render(&dom).starts_with("<div class=\"relative flex flex-wrap items-center justify-between gap-x-[12px] gap-y-[16px] invisible"));
        resize(&mut dom, names, 200.0);
        resize(&mut dom, room, 199.6);
        let wide = dioxus_ssr::render(&dom);
        assert!(
            wide.contains(r#"role="tablist""#) && wide.contains(r#"id="library-tab-songs""#),
            "{wide}"
        );
        assert!(!wide.contains("combobox"), "{wide}");

        // In the order of the page. The desktop app hands each size on to the elements around.
        resize(&mut dom, room, 190.0);
        resize(&mut dom, names, 200.0);
        let narrow = dioxus_ssr::render(&dom);
        assert!(
            narrow.contains(r#"role="combobox""#) && !narrow.contains("tablist"),
            "{narrow}"
        );
        assert!(narrow.contains(">Library</span>"), "{narrow}");
        assert_eq!(narrow.matches("New Playlist").count(), 1, "{narrow}");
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
