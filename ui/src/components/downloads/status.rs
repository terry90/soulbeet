//! How a list of transfers says that its connection is gone, and what it holds back until it is
//! back.

use std::cell::Cell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use futures::future::join;
use shared::freshness::Freshness;
use soulbeet_i18n::use_i18n;

use super::focus;
use crate::{sleep_ms, IconRadio, IconRefreshCw, ListMessage, FOCUS_RING};

/// How long a press on Retry now shows at least.
const RETRY_SHOWS_MS: u32 = 1_000;

pub type Attempt = Pin<Box<dyn Future<Output = ()>>>;

/// The connection the lists below it come over. A list without one counts as fresh.
#[derive(Clone, Copy, PartialEq)]
struct TransfersLink {
    freshness: ReadSignal<Freshness>,
    attempt: Callback<(), Attempt>,
    retrying: Signal<bool>,
}

impl TransfersLink {
    fn retry(mut self) {
        if *self.retrying.peek() || !self.freshness.peek().is_reconnecting() {
            return;
        }
        self.retrying.set(true);
        let attempt = self.attempt.call(());
        // The page that asked can go before the answer comes.
        spawn_forever(async move {
            join(attempt, sleep_ms(RETRY_SHOWS_MS)).await;
            if let Ok(mut retrying) = self.retrying.try_write() {
                *retrying = false;
            }
        });
    }
}

/// Tells every list below how fresh it is. `attempt` asks for the list now, in place of the pause
/// before the next attempt, and resolves once that one is over.
pub fn use_transfers_link_provider(
    freshness: ReadSignal<Freshness>,
    attempt: Callback<(), Attempt>,
) {
    let retrying = use_signal(|| false);
    use_context_provider(|| TransfersLink {
        freshness,
        attempt,
        retrying,
    });
}

/// Whether the server is newer than this page. Its connection then brings no list any more, and
/// only loading the page again helps.
#[derive(Clone, Copy, PartialEq)]
struct OutdatedPage(ReadSignal<bool>);

pub fn use_outdated_page_provider(is_outdated: ReadSignal<bool>) {
    use_context_provider(|| OutdatedPage(is_outdated));
}

fn use_is_outdated() -> bool {
    try_use_context::<OutdatedPage>().is_some_and(|page| (page.0)())
}

pub fn use_freshness() -> Freshness {
    let link = try_use_context::<TransfersLink>();
    match use_is_outdated() {
        true => Freshness::Off,
        false => link.map_or(Freshness::Live, |link| (link.freshness)()),
    }
}

/// Why nothing on the list can be changed now. Read as the description of what is held back, which
/// keeps its place, its size and the keyboard focus.
pub fn use_held() -> Option<&'static str> {
    let t = use_i18n();
    let is_outdated = use_is_outdated();
    match use_freshness() {
        Freshness::Live => None,
        Freshness::Off if is_outdated => Some(t.library_banner_update_msg()),
        Freshness::Asking | Freshness::Off => Some(t.downloads_checking()),
        Freshness::Unanswered | Freshness::Stale => Some(t.downloads_reconnecting()),
    }
}

/// Where the title of a list is, for what stands in place of the list.
#[derive(Clone, Copy, PartialEq)]
struct ListTitle(Signal<Option<Rc<MountedData>>>);

/// The title of the list below it. It takes the keyboard focus when the button that had it goes.
pub fn use_list_title() -> Signal<Option<Rc<MountedData>>> {
    let title = use_signal(|| None);
    use_context_provider(|| ListTitle(title));
    title
}

/// Around a list that is asked for apart from the transfers, as the imports are. It waits once the
/// connection of a list that came is gone, and while it is loaded again after that.
#[component]
pub fn ListByItself(#[props(default)] loads_again: bool, children: Element) -> Element {
    let link = try_use_context::<TransfersLink>();
    let freshness = use_memo(use_reactive!(|(loads_again,)| {
        match link.map(|link| (link.freshness)()) {
            Some(Freshness::Stale) => Freshness::Stale,
            _ if loads_again => Freshness::Asking,
            _ => Freshness::Live,
        }
    }));
    use_hook(|| {
        if let Some(link) = link {
            provide_context(TransfersLink {
                freshness: freshness.into(),
                ..link
            });
        }
    });
    children
}

/// How a button looks while it is held back, beside `aria-disabled` and the reason as its title.
pub const HELD_LOOK: &str = "opacity-50 aria-disabled:cursor-default";

/// What the room beside the title has space for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Form {
    Full,
    /// The button without its words.
    Words,
    Icon,
    Button,
}

impl Form {
    /// The icon, 8 px and the round button.
    const ICON_PX: f64 = 56.0;

    fn that_fits(room: f64, full: f64, words: f64) -> Self {
        // Sizes are rounded to fractions of a pixel.
        let fits = |needed: f64| needed <= room + 0.5;
        match () {
            () if fits(full) => Self::Full,
            () if fits(words) => Self::Words,
            () if fits(Self::ICON_PX) => Self::Icon,
            () => Self::Button,
        }
    }
}

const WORDS: &str = "text-[13px] font-medium whitespace-nowrap";
const PILL: &str =
    "h-[32px] px-[11px] text-[13px] font-semibold whitespace-nowrap border inline-flex items-center";
const CIRCLE: &str = "size-[32px] grid place-items-center";

/// Says at the end of a title's row that the list below is not up to date. It takes the room that
/// is left there and no height, so nothing moves when it comes or goes.
#[component]
pub fn TransfersStatus(
    /// Takes the keyboard focus when the button goes.
    title: ReadSignal<Option<Rc<MountedData>>>,
    /// Whether rows are in sight before any list came, as those of requests made here.
    #[props(default)]
    has_rows: bool,
    /// Leaves the words for screen readers to the list over this one.
    #[props(default)]
    is_covered: bool,
    #[props(default)] class: &'static str,
) -> Element {
    let t = use_i18n();
    let link = try_use_context::<TransfersLink>();
    let freshness = use_freshness();
    // Without any row, the message in place of the list says all this.
    let is_shown =
        freshness == Freshness::Stale || (freshness == Freshness::Unanswered && has_rows);
    let is_retrying = link.is_some_and(|link| (link.retrying)());

    let mut room = use_signal(|| f64::INFINITY);
    let mut full = use_signal(|| 0.0);
    let mut words = use_signal(|| 0.0);
    let form = use_memo(move || Form::that_fits(room(), full(), words()));
    let width = |e: &Event<ResizeData>| {
        // On the desktop it would rise, and the room take the size of the words for its own.
        e.stop_propagation();
        e.get_border_box_size().map(|size| size.width)
    };

    let was_gone = use_hook(|| Rc::new(Cell::new(false)));
    let said = match freshness {
        _ if is_shown => t.downloads_reconnecting(),
        Freshness::Live if was_gone.get() => t.settings_status_connected(),
        _ => "",
    };
    match freshness {
        Freshness::Stale | Freshness::Unanswered => was_gone.set(true),
        Freshness::Asking | Freshness::Off => was_gone.set(false),
        Freshness::Live => {}
    }

    // Focus on a button that goes would fall back to the top of the page.
    let on_button = use_hook(|| Rc::new(Cell::new(false)));
    let lost_focus = !is_shown && on_button.take();
    use_effect(use_reactive!(|(lost_focus,)| {
        if lost_focus {
            focus(title.peek().clone());
        }
    }));

    let (reconnecting, retry) = (t.downloads_reconnecting(), t.downloads_retry_now());
    let form = form();
    let has_words = matches!(form, Form::Full | Form::Words);
    let shape = match form {
        Form::Full => format!("ml-[12px] text-beet-text-primary {PILL}"),
        Form::Words => format!("ml-[12px] text-beet-text-primary {CIRCLE}"),
        Form::Icon => format!("ml-[8px] text-beet-text-primary {CIRCLE}"),
        Form::Button => CIRCLE.to_string(),
    };
    let name = match form {
        Form::Full => None,
        Form::Words | Form::Icon => Some(retry.to_string()),
        Form::Button => Some(format!("{reconnecting} {retry}")),
    };
    rsx! {
        div {
            class: "relative grow min-w-[44px] h-[32px] -my-[8px] {class}",
            "data-testid": "transfers-status",
            onresize: move |e: Event<ResizeData>| {
                if let Ok(width) = width(&e) {
                    room.set(width);
                }
            },
            span {
                class: "sr-only",
                role: "status",
                aria_live: if is_covered { "off" } else { "polite" },
                "{said}"
            }
            // What the first two forms take, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                div {
                    class: "w-max flex items-center",
                    onresize: move |e: Event<ResizeData>| {
                        if let Ok(width) = width(&e) {
                            full.set(width);
                        }
                    },
                    span { class: "ml-[22px] {WORDS}", "{reconnecting}" }
                    span { class: "ml-[12px] {PILL}", "{retry}" }
                }
                div {
                    class: "w-max",
                    onresize: move |e: Event<ResizeData>| {
                        if let Ok(width) = width(&e) {
                            words.set(width);
                        }
                    },
                    span { class: "ml-[22px] mr-[44px] {WORDS}", "{reconnecting}" }
                }
            }
            div {
                class: "absolute inset-y-0 right-0 flex items-center text-beet-gold transition-[opacity,visibility] duration-150 motion-reduce:transition-none",
                class: if is_shown { "visible opacity-100" } else { "invisible opacity-0" },
                "inert": (!is_shown).then_some(true),
                if form != Form::Button {
                    span {
                        class: "inline-flex shrink-0",
                        role: (!has_words).then_some("img"),
                        aria_label: (!has_words).then_some(reconnecting),
                        title: (!has_words).then_some(reconnecting),
                        IconRadio { size: 16 }
                    }
                }
                if has_words {
                    span { class: "ml-[6px] {WORDS}", "{reconnecting}" }
                }
                button {
                    r#type: "button",
                    // The target is 44 px high, in a row that is lower.
                    class: "relative before:absolute before:-inset-[7px] before:rounded-full shrink-0 rounded-full border bg-beet-surface-high border-beet-border-default cursor-pointer transition-colors not-aria-disabled:hover:bg-beet-surface-highest aria-disabled:opacity-50 aria-disabled:cursor-wait {shape} {FOCUS_RING}",
                    title: name.clone(),
                    aria_label: name,
                    aria_disabled: is_retrying.then_some("true"),
                    onfocus: {
                        let on_button = on_button.clone();
                        move |_| on_button.set(true)
                    },
                    onblur: move |_| on_button.set(false),
                    onclick: move |_| {
                        if let Some(link) = link {
                            link.retry();
                        }
                    },
                    if form == Form::Full {
                        "{retry}"
                    } else {
                        IconRefreshCw { size: 16 }
                    }
                }
            }
        }
    }
}

/// In place of the first list, until it came.
#[component]
pub(super) fn FirstList(is_covered: bool) -> Element {
    let t = use_i18n();
    let link = try_use_context::<TransfersLink>();
    let is_outdated = use_is_outdated();
    let is_late = use_freshness().is_reconnecting();
    let is_retrying = link.is_some_and(|link| (link.retrying)());

    // Focus on a button that goes with the message would fall back to the top of the page.
    let title = try_use_context::<ListTitle>();
    let has_focus = use_hook(|| Rc::new(Cell::new(false)));
    use_drop({
        let has_focus = has_focus.clone();
        move || {
            let title = title.and_then(|title| title.0.try_peek().ok()?.clone());
            if let Some(title) = title.filter(|_| has_focus.get()) {
                spawn_forever(async move {
                    let _ = title.set_focus(true).await;
                });
            }
        }
    });
    rsx! {
        div {
            onfocusin: {
                let has_focus = has_focus.clone();
                move |_| has_focus.set(true)
            },
            onfocusout: move |_| has_focus.set(false),
            ListMessage {
                icon: rsx! { IconRadio { size: 28 } },
                title: match is_late {
                    _ if is_outdated => t.library_banner_update_msg(),
                    true => t.downloads_reconnecting(),
                    false => t.downloads_checking(),
                },
                line: is_late.then(|| t.downloads_waiting_for_list().to_string()),
                action: is_late.then(|| t.downloads_retry_now().to_string()),
                on_action: move |()| {
                    if let Some(link) = link {
                        link.retry();
                    }
                },
                busy: !(is_late || is_outdated) || is_retrying,
                failed: is_late,
                is_covered,
            }
        }
    }
}

/// How long what takes the place of something else lets no press through.
const SETTLES_MS: u32 = 500;

/// Whether what is `there` has just taken the place of something else. A press that was meant for
/// that must not reach it. The keyboard goes where its focus is, so it need not wait.
pub(super) fn use_is_settling(there: bool) -> bool {
    let was_there = use_hook(|| Rc::new(Cell::new(there)));
    let begun = use_hook(|| Rc::new(Cell::new(0u32)));
    let mut over = use_signal(|| 0u32);
    if there && !was_there.replace(there) {
        let turn = begun.get() + 1;
        begun.set(turn);
        spawn(async move {
            sleep_ms(SETTLES_MS).await;
            over.set(turn);
        });
    }
    was_there.set(there);
    begun.get() != over()
}

/// A list whose freshness a test decides.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    thread_local! {
        static SHOWN: Cell<Option<Signal<Freshness>>> = const { Cell::new(None) };
        static ATTEMPTS: Cell<u32> = const { Cell::new(0) };
    }

    /// For the component around the list. Its attempts end at once.
    pub fn use_list_that_is(freshness: Freshness) {
        let shown = use_signal(|| freshness);
        use_hook(|| {
            SHOWN.set(Some(shown));
            ATTEMPTS.set(0);
        });
        let attempt = use_callback(|()| -> Attempt {
            ATTEMPTS.set(ATTEMPTS.get() + 1);
            Box::pin(async {})
        });
        use_transfers_link_provider(shown.into(), attempt);
    }

    pub fn becomes(dom: &mut VirtualDom, freshness: Freshness) {
        dom.in_scope(ScopeId::ROOT, || SHOWN.get().unwrap().set(freshness));
        crate::settle_and_find(dom, "click");
    }

    pub fn attempts() -> u32 {
        ATTEMPTS.get()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{attempts, becomes, use_list_that_is};
    use super::*;

    #[test]
    fn the_words_give_way_before_the_icons_and_the_button_never_does() {
        // As measured in English and in Russian.
        for (room, full, words, form) in [
            (300.0, 213.0, 159.0, Form::Full),
            (212.6, 213.0, 159.0, Form::Full),
            (212.0, 213.0, 159.0, Form::Words),
            (158.0, 213.0, 159.0, Form::Icon),
            (200.0, 340.0, 210.0, Form::Icon),
            (55.0, 213.0, 159.0, Form::Button),
            (44.0, 213.0, 159.0, Form::Button),
        ] {
            assert_eq!(Form::that_fits(room, full, words), form, "{room}");
        }
    }

    #[test]
    fn the_room_is_not_mistaken_for_the_size_of_the_words_in_it() {
        let mut dom = page(Freshness::Stale);
        let [room, full, words] = crate::listeners(&mut dom, "resize")[..] else {
            panic!("three sizes are measured");
        };
        // Events rise to the elements above here, as they do on the desktop.
        crate::resize(&mut dom, room, 700.0);
        crate::resize(&mut dom, full, 220.5);
        crate::resize(&mut dom, words, 164.8);
        let html = dioxus_ssr::render(&dom);
        let button = crate::opening_tag(&html, "cursor-pointer");
        assert!(!button.contains("aria-label"), "{button}");
    }

    fn page(freshness: Freshness) -> VirtualDom {
        page_with(freshness, false)
    }

    fn page_with(freshness: Freshness, has_rows: bool) -> VirtualDom {
        let mut dom = VirtualDom::new_with_props(
            |(freshness, has_rows): (Freshness, bool)| {
                use_list_that_is(freshness);
                let title = use_signal(|| None);
                rsx! { TransfersStatus { title, has_rows } }
            },
            (freshness, has_rows),
        );
        dom.rebuild_in_place();
        dom
    }

    /// What screen readers hear, and whether the words are seen.
    fn told(dom: &VirtualDom) -> (String, bool) {
        let html = dioxus_ssr::render(dom);
        let (_, after) = html.split_once("aria-live=\"polite\">").unwrap();
        let said = after[..after.find('<').unwrap()].to_string();
        (said, html.contains("visible opacity-100"))
    }

    #[test]
    fn a_gone_connection_is_said_once_and_so_is_its_return() {
        let mut dom = page(Freshness::Asking);
        let nothing = (String::new(), false);
        assert_eq!(told(&dom), nothing);
        becomes(&mut dom, Freshness::Live);
        assert_eq!(told(&dom), nothing, "nothing was gone before");
        becomes(&mut dom, Freshness::Stale);
        assert_eq!(told(&dom), ("Reconnecting…".into(), true));
        becomes(&mut dom, Freshness::Live);
        assert_eq!(told(&dom), ("Connected".into(), false));

        // Signed out, and another account after it.
        becomes(&mut dom, Freshness::Stale);
        becomes(&mut dom, Freshness::Off);
        assert_eq!(told(&dom), nothing);
        becomes(&mut dom, Freshness::Live);
        assert_eq!(told(&dom), nothing);

        // Without a list, the message in its place says it.
        becomes(&mut dom, Freshness::Unanswered);
        assert_eq!(told(&dom), nothing);
    }

    #[component]
    fn Held() -> Element {
        let why = use_held().unwrap_or("not held");
        rsx! { "[{why}]" }
    }

    #[test]
    fn rows_that_are_there_before_any_list_say_that_none_came() {
        let mut dom = page_with(Freshness::Asking, true);
        assert_eq!(told(&dom), (String::new(), false));
        becomes(&mut dom, Freshness::Unanswered);
        assert_eq!(told(&dom), ("Reconnecting…".into(), true));
        becomes(&mut dom, Freshness::Live);
        assert_eq!(told(&dom), ("Connected".into(), false));
    }

    #[test]
    fn what_waits_says_whether_a_list_is_only_asked_for() {
        let mut dom = VirtualDom::new(|| {
            use_list_that_is(Freshness::Asking);
            rsx! { Held {} }
        });
        dom.rebuild_in_place();
        for (freshness, why) in [
            (Freshness::Asking, "[Checking transfers…]"),
            (Freshness::Unanswered, "[Reconnecting…]"),
            (Freshness::Live, "[not held]"),
            (Freshness::Stale, "[Reconnecting…]"),
        ] {
            becomes(&mut dom, freshness);
            assert_eq!(dioxus_ssr::render(&dom), why, "{freshness:?}");
        }
    }

    #[test]
    fn a_page_older_than_the_server_asks_to_be_loaded_again_and_never_reconnects() {
        const LOAD: &str = "Soulbeet was updated. Reload this page.";
        thread_local! {
            static OUTDATED: Cell<Option<Signal<bool>>> = const { Cell::new(None) };
        }
        for freshness in [Freshness::Live, Freshness::Stale, Freshness::Unanswered] {
            let mut dom = VirtualDom::new_with_props(
                |freshness: Freshness| {
                    use_list_that_is(freshness);
                    let is_outdated = use_signal(|| false);
                    use_hook(|| OUTDATED.set(Some(is_outdated)));
                    use_outdated_page_provider(is_outdated.into());
                    let title = use_signal(|| None);
                    rsx! {
                        TransfersStatus { title, has_rows: true }
                        Held {}
                        FirstList { is_covered: false }
                    }
                },
                freshness,
            );
            dom.rebuild_in_place();
            dom.in_scope(ScopeId::ROOT, || OUTDATED.get().unwrap().set(true));
            crate::settle_and_find(&mut dom, "click");
            let html = dioxus_ssr::render(&dom);
            assert_eq!(told(&dom), (String::new(), false), "{freshness:?}");
            assert_eq!(html.matches(LOAD).count(), 2, "{html}");
            let message = &html[html.rfind(LOAD).unwrap()..];
            assert!(!message.contains("Retry now"), "{message}");
        }
    }

    #[test]
    fn a_list_under_another_one_leaves_the_words_to_that() {
        for is_covered in [false, true] {
            let mut dom = VirtualDom::new_with_props(
                |is_covered: bool| {
                    use_list_that_is(Freshness::Unanswered);
                    let title = use_signal(|| None);
                    rsx! {
                        TransfersStatus { title, is_covered }
                        FirstList { is_covered }
                    }
                },
                is_covered,
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            assert_eq!(html.contains("aria-live=\"polite\""), !is_covered, "{html}");
            let silent = html.matches("aria-live=\"off\"").count();
            assert_eq!(silent, if is_covered { 2 } else { 0 }, "{html}");
        }
    }

    #[tokio::test]
    async fn what_takes_a_place_lets_no_press_through_for_half_a_second() {
        #[component]
        fn Place(there: bool) -> Element {
            let is_settling = use_is_settling(there);
            rsx! { "{is_settling}" }
        }
        thread_local! {
            static THERE: Cell<Option<Signal<bool>>> = const { Cell::new(None) };
        }
        for starts_with in [true, false] {
            let mut dom = VirtualDom::new_with_props(
                |starts_with: bool| {
                    let there = use_signal(|| starts_with);
                    use_hook(|| THERE.set(Some(there)));
                    rsx! { Place { there: there() } }
                },
                starts_with,
            );
            dom.rebuild_in_place();
            let set = |dom: &mut VirtualDom, there| {
                dom.in_scope(ScopeId::ROOT, || THERE.get().unwrap().set(there));
                crate::settle_and_find(dom, "click");
            };
            assert_eq!(dioxus_ssr::render(&dom), "false", "{starts_with}");
            set(&mut dom, false);
            assert_eq!(dioxus_ssr::render(&dom), "false");
            set(&mut dom, true);
            let came = std::time::Instant::now();
            assert_eq!(dioxus_ssr::render(&dom), "true");
            while dioxus_ssr::render(&dom) == "true" {
                dom.wait_for_work().await;
                dom.render_immediate_to_vec();
            }
            assert!(came.elapsed().as_millis() >= u128::from(SETTLES_MS) - 1);
        }
    }

    #[test]
    fn a_list_by_itself_waits_for_a_gone_connection_and_until_it_is_loaded_again() {
        #[component]
        fn Row() -> Element {
            let held = use_held();
            rsx! { "{held.is_some()}" }
        }
        let mut dom = VirtualDom::new(|| {
            use_list_that_is(Freshness::Asking);
            rsx! {
                Row {}
                ListByItself { Row {} }
            }
        });
        dom.rebuild_in_place();
        for (freshness, held) in [
            (Freshness::Unanswered, "truefalse"),
            (Freshness::Live, "falsefalse"),
            (Freshness::Stale, "truetrue"),
        ] {
            becomes(&mut dom, freshness);
            assert_eq!(dioxus_ssr::render(&dom), held, "{freshness:?}");
        }

        let mut dom = VirtualDom::new(|| {
            use_list_that_is(Freshness::Live);
            rsx! {
                Held {}
                ListByItself { loads_again: true, Held {} }
            }
        });
        dom.rebuild_in_place();
        let html = |dom: &VirtualDom| dioxus_ssr::render(dom);
        assert_eq!(html(&dom), "[not held][Checking transfers…]");
        becomes(&mut dom, Freshness::Stale);
        assert_eq!(html(&dom), "[Reconnecting…][Reconnecting…]");
    }

    #[tokio::test]
    async fn a_press_asks_once_and_is_seen_for_a_second() {
        let mut dom = page(Freshness::Live);
        let button = crate::listeners(&mut dom, "click")[0];
        crate::click(&mut dom, button);
        assert_eq!(attempts(), 0, "a list that is up to date asks for nothing");

        becomes(&mut dom, Freshness::Stale);
        let is_held = |dom: &VirtualDom| {
            let html = dioxus_ssr::render(dom);
            crate::opening_tag(&html, "cursor-pointer").contains("aria-disabled=")
        };
        assert!(!is_held(&dom));
        for _ in 0..3 {
            crate::click(&mut dom, button);
        }
        assert_eq!(attempts(), 1);
        assert!(is_held(&dom));
        let pressed = std::time::Instant::now();
        while is_held(&dom) {
            dom.wait_for_work().await;
            dom.render_immediate_to_vec();
        }
        assert!(pressed.elapsed().as_millis() >= u128::from(RETRY_SHOWS_MS));
        crate::click(&mut dom, button);
        assert_eq!(attempts(), 2);
    }
}
