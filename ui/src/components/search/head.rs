//! The head of Search: one field, and on a phone one menu for everything that leads away from it.

use std::rc::Rc;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::components::simple::{use_own_text, OwnText};
use crate::{
    IconActivity, IconBell, IconCloudOff, IconCommand, IconLoader, IconSearch, IconSettings,
    IconSlidersHorizontal, IconX, OfflineShown, StudioMenuButton, StudioMenuDivider, StudioMenuItem,
};

/// What the page of Search does for the menu in the header, which belongs to the shell.
#[derive(Clone, Copy, PartialEq)]
pub struct SearchCommandSet {
    pub direct: Callback<()>,
    /// None while nothing is written.
    pub musicbrainz: Option<Callback<()>>,
}

/// The commands of the page while it is shown.
#[derive(Clone, Copy, PartialEq)]
pub struct SearchCommands(Signal<Option<SearchCommandSet>>);

/// Belongs to the shell.
pub fn use_search_commands_provider() -> SearchCommands {
    let commands = use_signal(|| None);
    use_context_provider(|| SearchCommands(commands))
}

/// Lends the commands of the page to the header as long as the page is there. None while something
/// else is shown in the place of the results.
pub fn use_search_commands(commands: Option<SearchCommandSet>) {
    let shell = use_hook(try_consume_context::<SearchCommands>);
    use_effect(use_reactive(&commands, move |commands| {
        if let Some(SearchCommands(mut lent)) = shell {
            lent.set(commands);
        }
    }));
    use_drop(move || {
        if let Some(SearchCommands(mut lent)) = shell {
            lent.set(None);
        }
    });
}

/// Puts the focus on the field once Search is there, for the shortcut that opens it from another
/// page. Without it the letters typed next are shortcuts themselves.
pub fn focus_search_field() {
    document::eval(
        "let tries = 60; \
        const go = () => { \
            const field = document.getElementById('search-query'); \
            if (field) field.focus(); else if (tries-- > 0) requestAnimationFrame(go); \
        }; \
        requestAnimationFrame(go)",
    );
}

/// The only field of the page. On a phone it lies in the header between the logo and the dots, and
/// it is the same field after the phone was turned.
#[component]
pub fn SearchField(
    text: ReadSignal<String>,
    #[props(into)] label: String,
    #[props(into)] placeholder: String,
    /// The loupe turns into a spinner.
    #[props(default)]
    busy: bool,
    on_input: EventHandler<String>,
    on_submit: EventHandler<()>,
    on_clear: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let mut input = use_signal(|| None::<Rc<MountedData>>);
    let empty = text.read().is_empty();
    let OwnText { value, typed } = use_own_text(text);
    let clear = move || {
        on_clear.call(());
        let input = input.peek().clone();
        if let Some(input) = input {
            spawn(async move {
                let _ = input.set_focus(true).await;
            });
        }
    };

    rsx! {
        form {
            role: "search",
            class: "fixed z-20 top-[calc(8px+env(safe-area-inset-top,0px))] left-[calc(54px+env(safe-area-inset-left,0px))] right-[calc(48px+env(safe-area-inset-right,0px))] sm:static sm:z-auto sm:flex-1 sm:min-w-0",
            onsubmit: move |evt| {
                evt.prevent_default();
                on_submit.call(());
            },
            div { class: "flex items-center h-[44px] sm:h-[48px] pl-[11px] rounded-[12px] bg-beet-surface border border-beet-border-default focus-within:border-beet-leaf-solid focus-within:bg-beet-surface-high transition-colors",
                span { class: "w-[18px] h-[18px] shrink-0 inline-flex text-beet-text-tertiary",
                    if busy {
                        IconLoader { size: 18, class: "text-beet-leaf-text".to_string() }
                    } else {
                        IconSearch { size: 18 }
                    }
                }
                input {
                    id: "search-query",
                    r#type: "search",
                    enterkeyhint: "search",
                    placeholder: "{placeholder}",
                    aria_label: "{label}",
                    autocomplete: "off",
                    spellcheck: "false",
                    class: "beet-pill-input flex-1 min-w-0 h-full pl-[10px] bg-transparent text-[15px] text-beet-text-primary placeholder:text-beet-text-tertiary truncate",
                    onmounted: move |evt| input.set(Some(evt.data())),
                    oninput: move |evt| {
                        typed.call(evt.value());
                        on_input.call(evt.value());
                    },
                    onkeydown: move |evt| {
                        // Escape leaves the suggestions of an input method first.
                        if evt.key() == Key::Escape && !evt.is_composing() && !text.peek().is_empty() {
                            evt.prevent_default();
                            evt.stop_propagation();
                            clear();
                        }
                    },
                    ..value,
                }
                // Its place is kept, so the text never gets shorter when it comes.
                button {
                    r#type: "button",
                    aria_label: t.search_clear_search(),
                    title: t.search_clear_search(),
                    class: "w-[44px] h-[44px] shrink-0 inline-flex items-center justify-center rounded-[8px] text-beet-text-tertiary hover:text-beet-text-primary transition-colors cursor-pointer",
                    class: if empty { "invisible" },
                    onclick: move |_| clear(),
                    IconX { size: 16 }
                }
            }
        }
    }
}

/// Field and, where there is room for it, Direct search.
#[component]
pub fn SearchHead(
    /// Direct search needs the server, so it waits while only what is on this device counts.
    offline_only: bool,
    on_direct: EventHandler<()>,
    children: Element,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "sm:flex sm:items-center sm:gap-[24px]",
            {children}
            button {
                r#type: "button",
                disabled: offline_only,
                title: offline_only.then_some(t.modal_offline_refused()),
                class: "hidden sm:inline-flex shrink-0 items-center gap-[8px] h-[44px] text-[14px] font-semibold text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                onclick: move |_| on_direct.call(()),
                IconSlidersHorizontal { size: 18 }
                "{t.search_direct_search()}"
            }
        }
    }
}

/// The dots at the end of the header on a phone.
#[component]
pub(crate) fn SearchMore(
    #[props(default)] offline: OfflineShown,
    #[props(default)] on_go_online: Option<EventHandler<()>>,
    active_transfers_count: usize,
    needs_attention_count: usize,
    unread_notifications: u64,
    /// Gets the dots before a drawer opens, so that the focus comes back to them.
    on_transfers_from: EventHandler<Rc<MountedData>>,
    on_open_downloads: EventHandler<()>,
    on_notifications_from: EventHandler<Rc<MountedData>>,
    #[props(default)] on_toggle_notifications: Option<EventHandler<()>>,
    on_open_palette: EventHandler<()>,
    #[props(default)] on_open_settings: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let commands = use_hook(try_consume_context::<SearchCommands>).and_then(|c| (c.0)());
    let mut dots = use_signal(|| None::<Rc<MountedData>>);
    let offline_only = offline != OfflineShown::Online;
    let waiting = needs_attention_count as u64 + unread_notifications;
    let attention = t.nav_transfers_attention_title(needs_attention_count as u64);
    let unread = t.nav_notifications_unread_aria(unread_notifications);
    let label = match (needs_attention_count > 0, unread_notifications > 0) {
        (true, true) => t.nav_more_waiting_both(attention, unread),
        (true, false) => t.nav_more_waiting(attention),
        (false, true) => t.nav_more_waiting(unread),
        (false, false) => t.nav_more().to_string(),
    };
    let transfers = needs_attention_count + active_transfers_count;

    rsx! {
        div { class: "relative shrink-0 -mr-[14px] sm:hidden",
            StudioMenuButton {
                label,
                title: t.nav_more().to_string(),
                class: "w-[44px] h-[44px] pl-[2px] text-beet-text-secondary hover:text-beet-text-primary",
                on_mounted: move |mounted| dots.set(Some(mounted)),
                if let Some(commands) = commands {
                    StudioMenuItem {
                        icon: rsx! { IconSlidersHorizontal { size: 18 } },
                        label: t.search_direct_search(),
                        disabled: offline_only,
                        on_pick: move |()| commands.direct.call(()),
                    }
                    StudioMenuItem {
                        icon: rsx! { IconSearch { size: 18 } },
                        label: t.search_musicbrainz(),
                        disabled: offline_only || commands.musicbrainz.is_none(),
                        on_pick: move |()| {
                            if let Some(search) = commands.musicbrainz {
                                search.call(());
                            }
                        },
                    }
                    StudioMenuDivider {}
                }
                StudioMenuItem {
                    icon: rsx! { IconActivity { size: 18 } },
                    label: t.nav_transfers_pill(),
                    count: (transfers > 0).then(|| transfers.to_string()),
                    on_pick: move |()| {
                        if let Some(dots) = dots() {
                            on_transfers_from.call(dots);
                        }
                        on_open_downloads.call(());
                    },
                }
                if let Some(open) = on_toggle_notifications {
                    StudioMenuItem {
                        icon: rsx! { IconBell { size: 18 } },
                        label: t.nav_notifications_aria(),
                        count: (unread_notifications > 0).then(|| unread_notifications.to_string()),
                        on_pick: move |()| {
                            if let Some(dots) = dots() {
                                on_notifications_from.call(dots);
                            }
                            open.call(());
                        },
                    }
                }
                if let (true, Some(go_online)) = (offline_only, on_go_online) {
                    StudioMenuItem {
                        icon: rsx! { IconCloudOff { size: 18 } },
                        label: t.player_go_online(),
                        disabled: offline == OfflineShown::GoingOnline,
                        on_pick: move |()| go_online.call(()),
                    }
                }
                StudioMenuItem {
                    icon: rsx! { IconCommand { size: 18 } },
                    label: t.nav_command_palette(),
                    on_pick: move |()| on_open_palette.call(()),
                }
                if let Some(open) = on_open_settings {
                    StudioMenuItem {
                        icon: rsx! { IconSettings { size: 18 } },
                        label: t.nav_settings(),
                        on_pick: move |()| open.call(()),
                    }
                }
            }
            if waiting > 0 {
                span {
                    aria_hidden: "true",
                    // Gold waits for the listener, magenta is only news.
                    class: if needs_attention_count > 0 { "bg-beet-gold text-beet-sunken" } else { "bg-beet-accent-solid text-beet-text-primary" },
                    class: "absolute top-[1px] right-[5px] min-w-[16px] h-[16px] px-[4px] rounded-full tabular-nums-mono text-[10px] leading-none font-bold inline-flex items-center justify-center pointer-events-none",
                    if waiting > 9 { "9+" } else { "{waiting}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::{
        click, click_and_find, listeners, listening_to, press_escape, settle_to_vec, submit_form,
        type_text,
    };
    use dioxus::core::{AttributeValue, Mutation};
    use std::cell::{Cell, RefCell};

    thread_local! {
        static DONE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
        static OFFLINE: Cell<OfflineShown> = const { Cell::new(OfflineShown::Online) };
    }

    fn done(what: &'static str) {
        DONE.with_borrow_mut(|done| done.push(what));
    }

    fn field(text: &'static str, busy: bool) -> Element {
        rsx! {
            SearchField {
                text: Signal::new(text.to_string()),
                label: "Search music",
                placeholder: "Search tracks",
                busy,
                on_input: |_| done("input"),
                on_submit: |()| done("submit"),
                on_clear: |()| done("clear"),
            }
        }
    }

    #[test]
    fn the_keyboard_submits_and_escape_clears_what_is_written() {
        let mut dom = VirtualDom::new(|| field("Driftwood", false));
        let form = listeners(&mut dom, "submit")[0];
        submit_form(&mut dom, form, &[]);
        assert_eq!(DONE.take(), ["submit"]);
        let mut dom = VirtualDom::new(|| field("Driftwood", false));
        let input = listeners(&mut dom, "keydown")[0];
        press_escape(&mut dom, input);
        assert_eq!(DONE.take(), ["clear"]);
        let mut dom = VirtualDom::new(|| field("", false));
        let input = listeners(&mut dom, "keydown")[0];
        press_escape(&mut dom, input);
        assert_eq!(DONE.take(), [""; 0], "Escape goes on to whoever else wants it");
    }

    #[test]
    fn the_field_keeps_what_is_typed_and_takes_what_others_set() {
        #[component]
        fn Page(text: Signal<String>) -> Element {
            rsx! {
                SearchField {
                    text,
                    label: "Search music",
                    placeholder: "Search tracks",
                    on_input: move |typed| text.set(typed),
                    on_submit: |()| {},
                    on_clear: move |()| text.set(String::new()),
                }
            }
        }
        let text = Rc::new(std::cell::OnceCell::<Signal<String>>::new());
        let mut dom = VirtualDom::new_with_props(
            |text: Rc<std::cell::OnceCell<Signal<String>>>| {
                let own = use_signal(|| "Rust".to_string());
                text.get_or_init(|| own);
                rsx! { Page { text: own } }
            },
            text.clone(),
        );
        // What a browser makes of a value in a field of one line.
        let writes = |edits: Vec<Mutation>| -> Vec<String> {
            (edits.into_iter())
                .filter_map(|edit| match edit {
                    Mutation::SetAttribute { name: "value", value, .. } => Some(match value {
                        AttributeValue::Text(text) => text.replace('\n', ""),
                        _ => String::new(),
                    }),
                    _ => None,
                })
                .collect()
        };
        let edits = dom.rebuild_to_vec().edits;
        let input = listening_to(&edits, "input")[0];
        assert_eq!(writes(edits), ["Rust"], "a link fills the field");
        let text = *text.get().unwrap();
        let set = |dom: &mut VirtualDom, to: &str| {
            dom.in_scope(ScopeId::ROOT, || text.clone().set(to.to_string()));
            writes(settle_to_vec(dom))
        };
        for _ in 0..3 {
            for typed in ["D", "Dr", "Dri", ""] {
                assert_eq!(writes(type_text(&mut dom, input, typed)), [""; 0], "{typed}");
                assert_eq!(*text.peek(), typed);
            }
            type_text(&mut dom, input, "Driftwood");
            assert_eq!(set(&mut dom, "Rust"), ["Rust"], "Back and links are seen each time");
            type_text(&mut dom, input, "Rusty");
            press_escape(&mut dom, input);
            assert_eq!(*text.peek(), "");
            type_text(&mut dom, input, "Rust");
            assert_eq!(set(&mut dom, "Rust"), [""; 0], "it stands there already");
            assert_eq!(set(&mut dom, ""), [""], "Clear is seen each time");
        }
    }

    #[test]
    fn clear_and_the_spinner_have_their_place_before_they_come() {
        let html = |text, busy| {
            let mut dom = VirtualDom::new_with_props(
                |(text, busy): (&'static str, bool)| field(text, busy),
                (text, busy),
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let hidden = |html: &str| {
            crate::opening_tag(html, "aria-label=\"Clear search\"").contains("invisible")
        };
        assert!(hidden(&html("", false)));
        assert!(!hidden(&html("Driftwood", false)));
        for busy in [false, true] {
            let html = html("Driftwood", busy);
            assert!(html.contains("w-[18px] h-[18px] shrink-0"), "{html}");
            assert_eq!(html.contains("animate-spin"), busy, "{html}");
        }
    }

    #[component]
    fn Page() -> Element {
        let direct = use_callback(|()| done("direct"));
        let musicbrainz = use_callback(|()| done("musicbrainz"));
        use_search_commands(Some(SearchCommandSet {
            direct,
            musicbrainz: Some(musicbrainz),
        }));
        rsx! {}
    }

    fn dots() -> Element {
        use_search_commands_provider();
        rsx! {
            SearchMore {
                offline: OFFLINE.get(),
                on_go_online: |()| done("online"),
                active_transfers_count: 1,
                needs_attention_count: 2,
                unread_notifications: 3,
                on_transfers_from: |_| {},
                on_open_downloads: |()| done("transfers"),
                on_notifications_from: |_| {},
                on_toggle_notifications: |()| done("notifications"),
                on_open_palette: |()| done("palette"),
                on_open_settings: |()| done("settings"),
            }
            Page {}
        }
    }

    #[test]
    fn the_dots_lead_to_what_the_page_lends_and_to_what_the_header_had() {
        let wanted = ["direct", "musicbrainz", "transfers", "notifications", "palette", "settings"];
        for (at, what) in wanted.into_iter().enumerate() {
            let mut dom = VirtualDom::new(dots);
            let dots = listeners(&mut dom, "click")[0];
            crate::components::simple::settle(&mut dom);
            let html = dioxus_ssr::render(&dom);
            assert!(html.contains(">5<") && html.contains("3 unread"), "{html}");
            let dots_say = "aria-label=\"More: 2 transfers need attention, Notifications (3 unread)\"";
            assert!(html.contains(dots_say) && html.contains("bg-beet-gold"), "{html}");
            // The layer and its box come before the entries.
            let clicks = click_and_find(&mut dom, dots, "click");
            click(&mut dom, clicks[clicks.len() - wanted.len() + at]);
            assert_eq!(DONE.take(), [what]);
        }
    }

    #[test]
    fn in_offline_only_the_dots_lead_back_online_and_to_no_search_on_the_internet() {
        for (shown, online) in [(OfflineShown::On, true), (OfflineShown::GoingOnline, false)] {
            OFFLINE.set(shown);
            let mut entries = 1;
            let mut at = 0;
            while at < entries {
                let mut dom = VirtualDom::new(dots);
                let button = listeners(&mut dom, "click")[0];
                crate::components::simple::settle(&mut dom);
                let clicks = click_and_find(&mut dom, button, "click");
                let html = dioxus_ssr::render(&dom);
                let buttons = html.split("role=\"menuitem\"").skip(1);
                let off: Vec<bool> =
                    buttons.map(|tag| tag.split('>').next().unwrap().contains(" disabled=true")).collect();
                entries = off.len();
                // A browser hands no press to a button that is disabled.
                if !off[at] {
                    click(&mut dom, clicks[clicks.len() - entries + at]);
                }
                at += 1;
            }
            let done = DONE.take();
            assert_eq!(done.contains(&"online"), online, "{done:?}");
            assert!(!done.contains(&"direct") && !done.contains(&"musicbrainz"), "{done:?}");
        }
    }
}
