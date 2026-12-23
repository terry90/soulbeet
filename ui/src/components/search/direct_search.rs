//! Direct search asks the services for files by a text, without the catalog. It is the same page on
//! the web and on the desktop.

use std::collections::HashSet;

use dioxus::prelude::*;
use shared::backends::{self, supports_direct_search};
use shared::download::{DirectSearchScope, DownloadQuery};
use soulbeet_i18n::use_i18n;

use super::download_options::{bring_count_into_sight, focus, is_wide, TitleFilters};
use super::{
    DownloadOptions, NoticeCard, Pending, PickHandle, PickHeld, CATALOG_HEADING_ID, NOTICE_TITLE_ID,
};
use crate::components::simple::{use_own_text, OwnText};
use crate::{
    button_classes, ButtonShape, ButtonSize, ButtonVariant, Checkbox, IconChevronLeft, IconFolder,
    IconLoader, IconMusic, IconSearch, IconX, FOCUS_RING,
};

const TITLE_ID: &str = "direct-search-title";

/// What Direct search is set to and what it found. It belongs to the shell, so it is the same when
/// its page is opened again.
#[derive(Clone, Copy, PartialEq)]
pub struct DirectSearch {
    pick: PickHandle,
    services: Callback<(), Pending<Option<Vec<String>>>>,
    /// The services that are on and can look for a text. None until the server said.
    on: Signal<Option<Vec<String>>>,
    /// Those the listener unticked.
    unticked: Signal<HashSet<String>>,
    scope: Signal<DirectSearchScope>,
    /// What the results are of.
    found_scope: Signal<DirectSearchScope>,
    /// It should search with every service unticked.
    none_ticked: Signal<bool>,
    /// Another number for each server.
    server: CopyValue<u64>,
}

/// `pick` shows the results and has to stay after a download, `beside` is the page of an album or a
/// song. `services` gives the ids of the services that are on.
pub fn use_direct_search(
    pick: PickHandle,
    beside: PickHandle,
    services: Callback<(), Pending<Option<Vec<String>>>>,
) -> DirectSearch {
    use_hook(|| share_what_was_sent(pick, beside));
    DirectSearch {
        pick,
        services,
        on: use_signal(|| None),
        unticked: use_signal(HashSet::new),
        scope: use_signal(DirectSearchScope::default),
        found_scope: use_signal(DirectSearchScope::default),
        none_ticked: use_signal(|| false),
        server: use_hook(|| CopyValue::new(0)),
    }
}

/// A song that was sent from one of the pages is not offered again on the other.
fn share_what_was_sent(direct: PickHandle, beside: PickHandle) {
    beside.stand_beside(direct);
}

impl DirectSearch {
    pub fn pick(self) -> PickHandle {
        self.pick
    }

    /// What the results are of, or what the next search is for while there are none.
    pub fn found_scope(self) -> DirectSearchScope {
        (self.found_scope)()
    }

    pub fn set_scope(mut self, scope: DirectSearchScope) {
        self.scope.set(scope);
        if !self.pick.is_open_now() {
            self.found_scope.set(scope);
        }
    }

    /// Asks which services are on. What was known counts until then, and when nobody can say.
    pub async fn look_for_services(self) {
        let (mut on, server) = (self.on, *self.server.peek());
        let answer = self.services.call(()).await;
        if let Some(ids) = answer.filter(|_| *self.server.peek() == server) {
            on.set(Some(
                ids.into_iter()
                    .filter(|id| supports_direct_search(id))
                    .collect(),
            ));
        }
    }

    /// Looks for `words`, or takes the results away when there are none. While it looks for the
    /// same already, nobody is asked twice.
    pub fn search(mut self, words: &str) {
        self.none_ticked.set(false);
        let words = words.trim();
        if words.is_empty() {
            return self.pick.close();
        }
        let on = self.on.peek().clone().unwrap_or_default();
        let unticked = self.unticked.peek();
        let ticked: Vec<String> = (on.iter())
            .filter(|service| !unticked.contains(*service))
            .cloned()
            .collect();
        if ticked.is_empty() && !on.is_empty() {
            self.none_ticked.set(true);
            return;
        }
        let scope = *self.scope.peek();
        let query = DownloadQuery::direct(words, scope);
        if !self.pick.is_looking_for(&query, &ticked) {
            self.found_scope.set(scope);
            // With none to choose from the page finds out by itself whom it can ask.
            self.pick.open(query, ticked);
        }
        bring_count_into_sight();
    }

    /// Takes the results away.
    pub fn close(mut self) {
        self.none_ticked.set(false);
        self.pick.close();
    }

    /// Another server has other services.
    pub fn forget(mut self) {
        *self.server.write() += 1;
        self.on.set(None);
        self.none_ticked.set(false);
        self.pick.forget();
    }

    fn toggle(mut self, service: &str) {
        self.none_ticked.set(false);
        let mut unticked = self.unticked.write();
        if !unticked.remove(service) {
            unticked.insert(service.to_string());
        }
    }
}

#[component]
pub fn DirectSearchPage(
    direct: DirectSearch,
    /// Shared with Search, so that both have the same words.
    words: Signal<String>,
    held: Option<PickHeld>,
    /// Where services are switched on, for a listener who can do that here.
    #[props(default)]
    on_settings: Option<Callback>,
    on_back: EventHandler,
    on_view_transfers: EventHandler,
    /// Stands below what can be chosen.
    #[props(default)]
    children: Element,
) -> Element {
    let t = use_i18n();
    let pick = direct.pick;
    let title = t.search_direct_search();
    let mut wide = use_signal(|| false);
    let mut has_asked = use_signal(|| false);
    use_future(move || async move {
        direct.look_for_services().await;
        has_asked.set(true);
    });
    // The services take their place above the rest, so nothing stands there before they are known.
    let is_settled = has_asked() || direct.on.read().is_some();
    let note = match direct.found_scope() {
        DirectSearchScope::Folders => t.search_direct_folder_hint(),
        DirectSearchScope::Files => t.search_direct_file_hint(),
    };
    rsx! {
        div {
            class: "grid gap-[12px]",
            onresize: move |e: Event<ResizeData>| {
                let now = is_wide(&e);
                if *wide.peek() != now {
                    wide.set(now);
                }
            },
            div { class: "relative flex items-center min-h-[44px]",
                button {
                    r#type: "button",
                    class: "-ml-[14px] -mr-[10px] w-[44px] h-[44px] shrink-0 rounded-full inline-flex items-center justify-center text-beet-text-primary cursor-pointer {FOCUS_RING}",
                    aria_label: t.search_back_to_search(),
                    onclick: move |_| {
                        on_back.call(());
                        focus::on_id_if_lost(&[CATALOG_HEADING_ID, NOTICE_TITLE_ID]);
                    },
                    IconChevronLeft { size: 20, class: "-translate-x-[5px]" }
                }
                h1 {
                    id: TITLE_ID,
                    tabindex: "-1",
                    class: "min-w-0 flex-1 outline-none text-[20px] font-bold font-display leading-[28px] tracking-[-0.015em] text-beet-text-primary",
                    onmounted: move |_| {
                        focus::on_id(if words.peek().trim().is_empty() { "search-query" } else { TITLE_ID });
                    },
                    "{title}"
                }
                if is_settled && !wide() {
                    TitleFilters { pick, title }
                }
            }
            Field { direct, words }
            Scopes { direct }
            Services { direct }
            {children}
        }
        if (direct.none_ticked)() {
            p {
                role: "alert",
                class: "text-[13px] leading-[20px] text-beet-crimson-text",
                "{t.search_select_one_source()}"
            }
        }
        if is_settled && pick.is_open() {
            DownloadOptions {
                pick,
                embedded: true,
                footer_note: note,
                held,
                on_settings,
                on_view_transfers,
            }
        } else if is_settled {
            NoticeCard { title: t.search_direct_empty_title(), detail: t.search_direct_empty_body() }
        }
    }
}

#[component]
fn Field(direct: DirectSearch, mut words: Signal<String>) -> Element {
    let t = use_i18n();
    let OwnText { value, typed } = use_own_text(words.into());
    let is_searching = direct.pick.is_searching();
    let mut clear = move || {
        words.set(String::new());
        direct.close();
    };
    let search_class = format!(
        "{} relative shrink-0 !px-0 w-[40px] @[372px]:w-auto @[372px]:!px-[14px] \
         before:absolute before:-inset-[4px] before:content-[''] {FOCUS_RING}",
        button_classes(ButtonVariant::Primary, ButtonSize::Md, ButtonShape::Rounded),
    );
    rsx! {
        form {
            class: "@container",
            onsubmit: move |evt| {
                evt.prevent_default();
                direct.search(&words.peek());
            },
            div { class: "flex items-center h-[48px] pl-[11px] pr-[3px] rounded-[12px] bg-beet-surface border border-beet-border-default focus-within:border-beet-leaf-solid transition-colors",
                span { class: "hidden @[372px]:inline-flex shrink-0 mr-[10px] text-beet-text-tertiary",
                    IconSearch { size: 18 }
                }
                input {
                    id: "search-query",
                    r#type: "search",
                    placeholder: t.search_placeholder_direct(),
                    aria_label: t.search_direct_input_aria(),
                    autocomplete: "off",
                    spellcheck: "false",
                    class: "beet-pill-input [&::-webkit-search-cancel-button]:hidden self-stretch flex-1 min-w-0 bg-transparent text-[15px] text-beet-text-primary placeholder:text-beet-text-tertiary outline-none",
                    oninput: move |evt| {
                        typed.call(evt.value());
                        words.set(evt.value());
                        let mut none_ticked = direct.none_ticked;
                        none_ticked.set(false);
                    },
                    onkeydown: move |evt| {
                        if evt.key() == Key::Escape && !words.peek().is_empty() {
                            evt.prevent_default();
                            clear();
                        }
                    },
                    ..value,
                }
                if !words.read().is_empty() {
                    button {
                        r#type: "button",
                        aria_label: t.search_clear_search(),
                        title: t.search_clear_search(),
                        class: "w-[44px] h-[44px] shrink-0 inline-flex items-center justify-center rounded-full text-beet-text-tertiary hover:text-beet-text-primary cursor-pointer {FOCUS_RING}",
                        onclick: move |_| {
                            clear();
                            focus::on_id("search-query");
                        },
                        IconX { size: 16 }
                    }
                }
                button {
                    r#type: "submit",
                    class: "{search_class}",
                    aria_label: t.search_sources_btn(),
                    title: t.search_sources_btn(),
                    aria_busy: is_searching,
                    // What it says keeps its size below the ring.
                    span { class: if is_searching { "invisible" },
                        span { class: "@[372px]:hidden", IconSearch { size: 18 } }
                        span { class: "hidden @[372px]:inline", "{t.search_sources_btn()}" }
                    }
                    if is_searching {
                        span { class: "absolute inset-0 grid place-items-center", IconLoader { size: 18 } }
                    }
                }
            }
        }
    }
}

#[component]
fn Scopes(direct: DirectSearch) -> Element {
    let t = use_i18n();
    let chosen = (direct.scope)();
    rsx! {
        div {
            class: "grid grid-cols-2 min-h-[48px] p-[3px] rounded-[12px] bg-beet-sunken border border-beet-border-subtle",
            role: "group",
            aria_label: t.search_direct_scope_aria(),
            for (scope, word) in [
                (DirectSearchScope::Folders, t.search_scope_folders()),
                (DirectSearchScope::Files, t.search_scope_files()),
            ] {
                button {
                    key: "{word}",
                    r#type: "button",
                    aria_pressed: scope == chosen,
                    class: "relative min-w-0 min-h-[40px] px-[8px] rounded-[8px] border inline-flex items-center justify-center gap-[8px] text-[14px] leading-[18px] font-medium transition-colors cursor-pointer before:absolute before:-inset-[4px] before:content-[''] {FOCUS_RING}",
                    class: if scope == chosen { "bg-beet-surface-highest border-beet-border-default text-beet-text-primary" } else { "border-transparent text-beet-text-secondary hover:text-beet-text-primary" },
                    onclick: move |_| direct.set_scope(scope),
                    match scope {
                        DirectSearchScope::Folders => rsx! { IconFolder { size: 16 } },
                        DirectSearchScope::Files => rsx! { IconMusic { size: 16 } },
                    }
                    span { class: "min-w-0 text-left [overflow-wrap:anywhere]", "{word}" }
                }
            }
        }
    }
}

#[component]
fn Services(direct: DirectSearch) -> Element {
    let t = use_i18n();
    let on = direct.on.read().clone().unwrap_or_default();
    let is_ticked = |id: &str| !direct.unticked.read().contains(id);
    let has_direct_connect = (on.iter()).any(|id| id == shared::airdcpp::BACKEND_ID);
    rsx! {
        if !on.is_empty() {
            div {
                class: "flex flex-wrap gap-[8px]",
                role: "group",
                aria_label: t.search_direct_sources_aria(),
                for id in on.iter().cloned() {
                    button {
                        key: "{id}",
                        r#type: "button",
                        role: "checkbox",
                        aria_checked: is_ticked(&id),
                        class: "min-h-[44px] px-[12px] rounded-[10px] border border-beet-border-subtle bg-beet-surface-low inline-flex items-center gap-[8px] text-[14px] leading-[20px] font-medium cursor-pointer {FOCUS_RING}",
                        class: if is_ticked(&id) { "text-beet-text-primary" } else { "text-beet-text-secondary" },
                        onclick: {
                            let id = id.clone();
                            move |_| direct.toggle(&id)
                        },
                        Checkbox { is_selected: is_ticked(&id) }
                        {backends::name(&id)}
                    }
                }
            }
        }
        if has_direct_connect {
            p { class: "text-[12px] leading-[18px] text-beet-text-tertiary", "{t.search_dc_rate_note()}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use futures::channel::oneshot;
    use shared::source_pick::{SendRequest, Unanswered};

    use super::*;
    use crate::{opening_tag, settle, use_pick_notice, use_source_pick, PickServer};

    const ARCHIVE: &str = shared::archive::BACKEND_ID;
    const SOULSEEK: &str = shared::slskd::BACKEND_ID;
    const DIRECT_CONNECT: &str = shared::airdcpp::BACKEND_ID;
    const YOUTUBE: &str = shared::ytdlp::BACKEND_ID;

    thread_local! {
        static DIRECT: RefCell<Option<(DirectSearch, Signal<String>)>> = const { RefCell::new(None) };
        /// The next answer about the services waits for it.
        static SERVICES_COME: RefCell<Option<oneshot::Receiver<()>>> = const { RefCell::new(None) };
        /// A search runs on and on, instead of getting no answer.
        static RUNS: Cell<bool> = const { Cell::new(false) };
        /// Each service that was asked, and what for.
        static ASKED: RefCell<Vec<(String, String, DirectSearchScope)>> = const { RefCell::new(Vec::new()) };
        static ON: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    }

    /// No service answers a search.
    fn server() -> PickServer {
        PickServer {
            services: use_callback(|()| -> Pending<Option<Vec<String>>> {
                Box::pin(async {
                    if let Some(come) = SERVICES_COME.take() {
                        come.await.unwrap();
                    }
                    ON.with(|on| on.borrow().clone())
                })
            }),
            takes_lossy: use_callback(|()| -> Pending<bool> { Box::pin(async { true }) }),
            has_folder: use_callback(|()| -> Pending<bool> { Box::pin(async { true }) }),
            start: use_callback(|query: DownloadQuery| -> Pending<Option<String>> {
                let direct = query.direct.unwrap();
                let asked = (query.backend.unwrap(), direct.query, direct.scope);
                ASKED.with(|all| all.borrow_mut().push(asked));
                Box::pin(async {
                    if RUNS.get() {
                        std::future::pending::<()>().await;
                    }
                    None
                })
            }),
            poll: use_callback(|_: String| -> Pending<_> { Box::pin(async { None }) }),
            send: use_callback(|_: SendRequest| -> Pending<_> { Box::pin(async { Err(None) }) }),
            sent: use_callback(|_: Unanswered| -> Pending<_> { Box::pin(async { None }) }),
            transfers: use_callback(|()| Vec::new()),
            transfers_change: use_callback(|()| 0),
        }
    }

    /// The page as "Choose a source" opens it.
    fn opened(on: Option<&[&str]>, words: &'static str) -> VirtualDom {
        ASKED.with(|asked| asked.borrow_mut().clear());
        ON.set(on.map(|on| on.iter().map(|id| id.to_string()).collect()));
        let mut dom = VirtualDom::new_with_props(
            |words: &'static str| {
                let server = server();
                let notice = use_pick_notice();
                let on_queued = use_callback(|_| {});
                let pick = use_source_pick(server, true, notice, on_queued);
                let beside = use_source_pick(server, false, notice, on_queued);
                let direct = use_direct_search(pick, beside, server.services);
                let words = use_signal(|| words.to_string());
                use_hook(|| DIRECT.set(Some((direct, words))));
                rsx! {
                    DirectSearchPage { direct, words, held: None, on_back: |_| {}, on_view_transfers: |_| {} }
                }
            },
            words,
        );
        dom.rebuild_in_place();
        settle(&mut dom);
        dom
    }

    fn act(dom: &mut VirtualDom, act: impl FnOnce(DirectSearch, Signal<String>)) {
        let (direct, words) = DIRECT.with_borrow(|page| page.unwrap());
        dom.in_scope(ScopeId::ROOT, || act(direct, words));
        settle(dom);
    }

    fn search(dom: &mut VirtualDom) {
        act(dom, |direct, words| direct.search(&words.peek()));
    }

    fn asked() -> Vec<(String, String, DirectSearchScope)> {
        ASKED.with(|asked| std::mem::take(&mut *asked.borrow_mut()))
    }

    fn html(dom: &VirtualDom) -> String {
        dioxus_ssr::render(dom)
    }

    #[tokio::test]
    async fn it_opens_with_the_words_and_asks_only_when_told() {
        let mut dom = opened(Some(&[SOULSEEK, YOUTUBE, ARCHIVE]), "static harbor");
        assert!(html(&dom).contains(r#"value="static harbor""#));
        assert!(html(&dom).contains("Search your sources directly"));
        assert_eq!(asked(), []);
        assert_eq!(
            html(&dom).matches(r#"role="checkbox""#).count(),
            2,
            "one cannot do it"
        );

        search(&mut dom);
        let folders = |id: &str| {
            (
                id.into(),
                "static harbor".into(),
                DirectSearchScope::Folders,
            )
        };
        assert_eq!(asked(), [folders(SOULSEEK), folders(ARCHIVE)]);
        assert!(html(&dom).contains("Couldn’t reach the sources"));
        assert!(
            !html(&dom).contains("queue as an album import"),
            "nothing to pick"
        );
        assert!(!html(&dom).contains("No results found"));
    }

    #[tokio::test]
    async fn only_ticked_services_are_asked_and_none_is_not_a_search() {
        let mut dom = opened(Some(&[SOULSEEK, DIRECT_CONNECT]), "static harbor");
        assert!(html(&dom).contains("Direct Connect searches run one at a time"));
        act(&mut dom, |direct, _| direct.toggle(DIRECT_CONNECT));
        assert!(
            html(&dom).contains("Direct Connect searches run one at a time"),
            "what is below it does not move"
        );
        search(&mut dom);
        assert_eq!(asked().len(), 1);

        act(&mut dom, |direct, _| direct.toggle(SOULSEEK));
        search(&mut dom);
        assert_eq!(asked(), []);
        assert!(html(&dom).contains("Select at least one source to search."));
        act(&mut dom, |direct, _| direct.toggle(SOULSEEK));
        assert!(!html(&dom).contains("Select at least one source to search."));
    }

    #[tokio::test]
    async fn another_choice_counts_from_the_next_search_on() {
        let mut dom = opened(Some(&[SOULSEEK]), "static harbor");
        let found_scope = |dom: &mut VirtualDom| {
            let (direct, _) = DIRECT.with_borrow(|page| page.unwrap());
            dom.in_scope(ScopeId::ROOT, || direct.found_scope())
        };
        search(&mut dom);
        act(&mut dom, |direct, _| {
            direct.set_scope(DirectSearchScope::Files)
        });
        assert_eq!(
            found_scope(&mut dom),
            DirectSearchScope::Folders,
            "what is there now"
        );
        assert_eq!(asked().len(), 1, "a choice alone asks nobody");
        search(&mut dom);
        assert_eq!(found_scope(&mut dom), DirectSearchScope::Files);
        assert_eq!(asked()[0].2, DirectSearchScope::Files);
    }

    #[tokio::test]
    async fn without_a_service_that_can_do_it_the_page_says_why() {
        let mut dom = opened(Some(&[YOUTUBE]), "static harbor");
        assert_eq!(html(&dom).matches(r#"role="checkbox""#).count(), 0);
        search(&mut dom);
        assert_eq!(asked(), []);
        assert!(html(&dom).contains("data-notice-card"));
        assert!(!html(&dom).contains("No results found"));
    }

    #[tokio::test]
    async fn no_words_and_clear_take_the_results_away() {
        let mut dom = opened(Some(&[SOULSEEK]), "static harbor");
        let empty = "Search your sources directly";
        search(&mut dom);
        assert!(!html(&dom).contains(empty));
        act(&mut dom, |direct, _| direct.close());
        assert!(html(&dom).contains(empty));

        search(&mut dom);
        asked();
        act(&mut dom, |direct, mut words| {
            words.set("  ".into());
            direct.search(&words.peek());
        });
        assert!(html(&dom).contains(empty));
        assert_eq!(asked(), []);
    }

    #[tokio::test]
    async fn nothing_stands_below_the_services_before_they_are_known() {
        let (let_them_come, come) = oneshot::channel();
        SERVICES_COME.set(Some(come));
        let mut dom = opened(Some(&[SOULSEEK]), "static harbor");
        assert!(!html(&dom).contains("data-notice-card"));
        let_them_come.send(()).unwrap();
        settle(&mut dom);
        assert!(html(&dom).contains("data-notice-card"));
        assert!(html(&dom).contains(r#"role="checkbox""#));

        // Nobody can say, so the search finds out by itself.
        let dom = opened(None, "static harbor");
        assert!(html(&dom).contains("data-notice-card"));
    }

    #[tokio::test]
    async fn the_same_search_is_asked_once_while_it_runs() {
        RUNS.set(true);
        let mut dom = opened(Some(&[SOULSEEK, ARCHIVE]), "static harbor");
        let button = |dom: &VirtualDom| {
            let html = html(dom);
            (
                opening_tag(&html, r#"type="submit""#).contains("aria-busy=true"),
                html.contains("animate-spin"),
            )
        };
        assert_eq!(button(&dom), (false, false));
        search(&mut dom);
        assert_eq!(button(&dom), (true, true));
        act(&mut dom, |direct, words| {
            direct.search(&words.peek());
            direct.search(&words.peek());
        });
        assert_eq!(asked().len(), 2, "each of the two services once");

        // Other words, another kind and other services are another search.
        act(&mut dom, |direct, _| {
            direct.set_scope(DirectSearchScope::Files)
        });
        search(&mut dom);
        assert_eq!(asked().len(), 2);
        act(&mut dom, |direct, _| direct.toggle(ARCHIVE));
        search(&mut dom);
        assert_eq!(asked().len(), 1);
        act(&mut dom, |_, mut words| words.set("low tide".into()));
        search(&mut dom);
        assert_eq!(asked().len(), 1);
        RUNS.set(false);
    }
}
