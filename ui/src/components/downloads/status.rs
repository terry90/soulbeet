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

pub fn use_freshness() -> Freshness {
    try_use_context::<TransfersLink>().map_or(Freshness::Live, |link| (link.freshness)())
}

/// Why nothing on the list can be changed now. Read as the description of what is held back, which
/// keeps its place, its size and the keyboard focus.
pub fn use_held() -> Option<&'static str> {
    let t = use_i18n();
    (!use_freshness().allows_changes()).then(|| t.downloads_reconnecting())
}

/// Around a list that is asked for apart from the transfers, as the imports are. It waits only once
/// the connection of a list that came is gone.
#[component]
pub fn ListByItself(children: Element) -> Element {
    let link = try_use_context::<TransfersLink>();
    let freshness = use_memo(move || match link.map(|link| (link.freshness)()) {
        Some(Freshness::Stale) => Freshness::Stale,
        _ => Freshness::Live,
    });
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
    /// Leaves the words for screen readers to the list over this one.
    #[props(default)]
    is_covered: bool,
    #[props(default)] class: &'static str,
) -> Element {
    let t = use_i18n();
    let link = try_use_context::<TransfersLink>();
    let freshness = use_freshness();
    // Without a list, the message in its place says all this.
    let is_shown = freshness == Freshness::Stale;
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
        Freshness::Stale => t.downloads_reconnecting(),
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
pub(super) fn FirstList() -> Element {
    let t = use_i18n();
    let link = try_use_context::<TransfersLink>();
    let is_late = use_freshness().is_reconnecting();
    let is_retrying = link.is_some_and(|link| (link.retrying)());
    rsx! {
        ListMessage {
            icon: rsx! { IconRadio { size: 28 } },
            title: if is_late { t.downloads_reconnecting() } else { t.downloads_checking() },
            line: is_late.then(|| t.downloads_waiting_for_list().to_string()),
            action: is_late.then(|| t.downloads_retry_now().to_string()),
            on_action: move |()| {
                if let Some(link) = link {
                    link.retry();
                }
            },
            busy: !is_late || is_retrying,
            failed: is_late,
        }
    }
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
        let mut dom = VirtualDom::new_with_props(
            |freshness: Freshness| {
                use_list_that_is(freshness);
                let title = use_signal(|| None);
                rsx! { TransfersStatus { title } }
            },
            freshness,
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

    #[test]
    fn a_list_by_itself_waits_only_for_a_connection_that_is_gone() {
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
