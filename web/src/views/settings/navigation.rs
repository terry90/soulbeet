use dioxus::prelude::*;
use shared::recommendation::DiscoveryProfile;

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub(crate) enum SettingsTab {
    #[default]
    General,
    Library,
    Discovery,
    Account,
    Advanced,
    Users,
    Connections,
    System,
}

impl SettingsTab {
    const ALL: [Self; 8] = [
        Self::General,
        Self::Library,
        Self::Discovery,
        Self::Account,
        Self::Advanced,
        Self::Users,
        Self::Connections,
        Self::System,
    ];

    pub(crate) fn visible(is_admin: bool) -> &'static [Self] {
        let end = Self::ALL.partition_point(|tab| is_admin || !tab.is_admin_only());
        &Self::ALL[..end]
    }

    fn is_admin_only(self) -> bool {
        matches!(self, Self::Users | Self::Connections | Self::System)
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Library => "library",
            Self::Discovery => "discovery",
            Self::Account => "account",
            Self::Advanced => "advanced",
            Self::Users => "users",
            Self::Connections => "connections",
            Self::System => "system",
        }
    }

    pub(crate) fn from_slug(slug: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|tab| tab.id().eq_ignore_ascii_case(slug.trim()))
    }

    pub(crate) fn label(self, t: ui::Translator) -> &'static str {
        match self {
            Self::General => t.settings_tab_general(),
            Self::Library => t.settings_tab_library(),
            Self::Discovery => t.settings_tab_discovery(),
            Self::Account => t.settings_tab_account(),
            Self::Advanced => t.settings_tab_advanced(),
            Self::Users => t.settings_tab_users(),
            Self::Connections => t.settings_tab_connections(),
            Self::System => t.settings_tab_system(),
        }
    }

    pub(super) fn navigate(self, key: &Key, is_admin: bool) -> Option<Self> {
        let list = Self::visible(is_admin);
        let pos = list.iter().position(|t| *t == self)?;
        match key {
            Key::ArrowRight | Key::ArrowDown => Some(list[(pos + 1) % list.len()]),
            Key::ArrowLeft | Key::ArrowUp => Some(list[(pos + list.len() - 1) % list.len()]),
            Key::Home => list.first().copied(),
            Key::End => list.last().copied(),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SettingsFocus {
    Playback,
    Status,
    History,
    Volume,
    Queue,
    Mixes(Option<DiscoveryProfile>),
    Ratings,
    OneStar,
}

impl SettingsFocus {
    pub(crate) fn parse(tab: SettingsTab, focus: &str) -> Option<Self> {
        use SettingsTab::*;
        match (tab, focus) {
            (General, "playback") => Some(Self::Playback),
            (Account | System, "status") => Some(Self::Status),
            (Advanced, "history") => Some(Self::History),
            (Advanced, "volume") => Some(Self::Volume),
            (Advanced, "queue") => Some(Self::Queue),
            (Discovery | Advanced, "mixes") => Some(Self::Mixes(None)),
            (Advanced, "ratings") => Some(Self::Ratings),
            (Library, "one-star") => Some(Self::OneStar),
            (Discovery | Advanced, name) => {
                let profile = name.strip_prefix("mix-")?.parse().ok()?;
                Some(Self::Mixes(Some(profile)))
            }
            _ => None,
        }
    }

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Playback => "playback",
            Self::Status => "status",
            Self::History => "history",
            Self::Volume => "volume",
            Self::Queue => "queue",
            Self::Mixes(_) => "mixes",
            Self::Ratings => "ratings",
            Self::OneStar => "one-star",
        }
    }
}

pub(super) fn resolve_settings_tab(tab: Option<&str>, is_admin: bool) -> SettingsTab {
    match tab.and_then(SettingsTab::from_slug).unwrap_or_default() {
        SettingsTab::System if !is_admin => SettingsTab::Account,
        restricted if restricted.is_admin_only() && !is_admin => SettingsTab::General,
        selected => selected,
    }
}

pub(super) fn destination(
    query: &crate::SettingsQuery,
    is_admin: bool,
) -> (SettingsTab, Option<SettingsFocus>) {
    let requested = query.tab.as_deref().and_then(SettingsTab::from_slug);
    let tab = resolve_settings_tab(query.tab.as_deref(), is_admin);
    let target = match requested {
        Some(SettingsTab::System) if !is_admin => Some(SettingsFocus::Status),
        Some(valid) if valid == tab => query
            .focus
            .as_deref()
            .and_then(|key| SettingsFocus::parse(tab, key)),
        _ => None,
    };
    // Older links opened the mix picker in Advanced.
    if matches!(target, Some(SettingsFocus::Mixes(_))) {
        (SettingsTab::Discovery, target)
    } else {
        (tab, target)
    }
}

pub(super) fn focus_element(id: String, align: bool) {
    #[cfg(feature = "web")]
    spawn(async move {
        use wasm_bindgen::JsCast;
        // Wait until the route commits and the palette has returned focus.
        gloo_timers::future::TimeoutFuture::new(0).await;
        if let Some(element) = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|doc| doc.get_element_by_id(&id))
            .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok())
        {
            let _ = element.focus();
            if align {
                element.scroll_into_view_with_bool(true);
            }
        }
    });
    #[cfg(not(feature = "web"))]
    let _ = (id, align);
}

/// Focuses an element in the middle of the page. What loads above it moves it away again, so the
/// middle is found anew until the page is quiet or the listener goes somewhere else.
pub(super) fn focus_in_the_middle(id: &'static str) {
    #[cfg(feature = "web")]
    spawn(async move {
        use wasm_bindgen::JsCast;
        const PASSES: [u32; 6] = [0, 50, 150, 300, 600, 900];
        let mut height = None;
        for pause in PASSES {
            gloo_timers::future::TimeoutFuture::new(pause).await;
            let Some(document) = web_sys::window().and_then(|w| w.document()) else {
                return;
            };
            let (Some(element), Some(pane)) = (
                document
                    .get_element_by_id(id)
                    .and_then(|el| el.dyn_into::<web_sys::HtmlElement>().ok()),
                document.query_selector("main").ok().flatten(),
            ) else {
                continue;
            };
            if height.is_none() {
                let _ = element.focus();
            } else if document.active_element().is_none_or(|el| el.id() != id) {
                return;
            }
            if height.replace(pane.scroll_height()) != Some(pane.scroll_height()) {
                let (row, page) = (
                    element.get_bounding_client_rect(),
                    pane.get_bounding_client_rect(),
                );
                let off = row.top() + row.height() / 2.0 - page.top() - page.height() / 2.0;
                pane.set_scroll_top(pane.scroll_top() + off as i32);
            }
        }
    });
    #[cfg(not(feature = "web"))]
    let _ = id;
}

#[component]
pub(super) fn SettingsNavigation(active: SettingsTab, is_admin: bool) -> Element {
    let t = ui::use_i18n();
    let nav = use_navigator();
    let tabs = SettingsTab::visible(is_admin);
    let groups = if is_admin {
        &[false, true][..]
    } else {
        &[false][..]
    };
    let label = move |admin: bool| {
        if admin {
            t.settings_rail_administration()
        } else {
            t.settings_rail_personal()
        }
    };
    let select_tab = move |next: SettingsTab| {
        nav.replace(crate::Route::settings(next.id(), None));
    };

    rsx! {
        div { class: "min-w-0 lg:hidden",
            label {
                r#for: "settings-section-picker",
                class: "sr-only",
                "{t.settings_sections_aria()}"
            }
            select {
                id: "settings-section-picker",
                class: "w-full min-h-[44px] bg-beet-surface border border-beet-border-default rounded-[10px] px-3 text-[15px] font-semibold",
                value: active.id(),
                onchange: move |evt| {
                    if let Some(next) = SettingsTab::from_slug(&evt.value()).filter(|tab| tabs.contains(tab)) {
                        select_tab(next);
                    }
                },
                for &admin in groups {
                    optgroup { key: "{admin}", label: label(admin),
                        for &tab in tabs.iter().filter(|tab| tab.is_admin_only() == admin) {
                            option { value: tab.id(), selected: tab == active, "{tab.label(t)}" }
                        }
                    }
                }
            }
        }
        nav {
            role: "tablist",
            aria_orientation: "vertical",
            aria_label: "{t.settings_sections_aria()}",
            class: "hidden lg:flex flex-col sticky top-0 gap-5",
            for &admin in groups {
                div { key: "{admin}", class: "flex flex-col gap-1",
                    span { class: "px-3 pb-1 text-xs font-medium text-beet-text-secondary",
                        "{label(admin)}"
                    }
                    for &tab in tabs.iter().filter(|tab| tab.is_admin_only() == admin) {
                        super::RailTabButton {
                            key: "{tab.id()}",
                            tab,
                            active: active == tab,
                            onclick: move |_| select_tab(tab),
                            onkeydown: move |evt: KeyboardEvent| {
                                if let Some(next) = tab.navigate(&evt.key(), is_admin) {
                                    evt.prevent_default();
                                    select_tab(next);
                                    focus_element(format!("settings-tab-{}", next.id()), false);
                                }
                            },
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn resolve(tab: &str, focus: &str, admin: bool) -> (SettingsTab, Option<SettingsFocus>) {
        destination(
            &crate::SettingsQuery {
                tab: Some(tab.into()),
                focus: Some(focus.into()),
            },
            admin,
        )
    }

    #[test]
    fn restricts_focus_by_role_tab_and_known_mix() {
        use SettingsTab::*;
        assert_eq!(
            resolve("system", "", false),
            (Account, Some(SettingsFocus::Status))
        );
        assert_eq!(resolve("system", "", true), (System, None));
        assert_eq!(resolve("connections", "playback", false), (General, None));
        assert_eq!(resolve("unknown", "playback", true), (General, None));
        assert_eq!(resolve("library", "history", true), (Library, None));
        assert_eq!(resolve("advanced", "mix-new", false), (Advanced, None));
        assert_eq!(
            resolve("advanced", "mix-Balanced", false),
            (
                Discovery,
                Some(SettingsFocus::Mixes(Some(DiscoveryProfile::Balanced)))
            )
        );
        for tab in ["advanced", "discovery"] {
            assert_eq!(resolve(tab, "mixes", true), (Discovery, Some(SettingsFocus::Mixes(None))));
            assert_eq!(
                resolve(tab, "mix-Adventurous", false),
                (Discovery, Some(SettingsFocus::Mixes(Some(DiscoveryProfile::Adventurous))))
            );
        }
        assert_eq!(
            resolve("advanced", "history", false),
            (Advanced, Some(SettingsFocus::History))
        );
        assert_eq!(
            resolve("library", "one-star", false),
            (Library, Some(SettingsFocus::OneStar))
        );
        assert_eq!(resolve("general", "one-star", false), (General, None));
    }

    #[test]
    fn keyboard_order_matches_visible_destinations() {
        assert_eq!(SettingsTab::visible(false).len(), 5);
        assert_eq!(SettingsTab::visible(true).len(), 8);
        for admin in [false, true] {
            for tab in SettingsTab::visible(admin) {
                assert_eq!(SettingsTab::from_slug(tab.id()), Some(*tab));
                assert_eq!(
                    tab.navigate(&Key::ArrowDown, admin)
                        .unwrap()
                        .navigate(&Key::ArrowUp, admin),
                    Some(*tab)
                );
            }
        }
    }
}
