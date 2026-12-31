//! Sources, the other half of Search: asks the services for files by a text, without the catalog.
//! It is the same part of the page on the web and on the desktop.

use std::collections::HashSet;

use dioxus::prelude::*;
use shared::backends::{self, supports_direct_search};
use shared::download::{DirectSearchScope, DownloadQuery};
use soulbeet_i18n::use_i18n;

use super::download_options::{bring_count_into_sight, is_wide, TitleFilters};
use super::{DownloadOptions, NoticeButton, NoticeCard, Pending, PickHandle, PickHeld};
use crate::{
    button_classes, ButtonShape, ButtonSize, ButtonVariant, Checkbox, Choice, ChoiceRow,
    IconFolder, IconLoader, IconMusic, IconSearch, FOCUS_RING,
};

/// The button that alone asks the services, beside Enter in the field.
pub(super) const SEARCH_BUTTON_ID: &str = "search-sources";

/// What Sources is set to and what it found. It belongs to the shell, so it is the same when
/// Search is opened again.
#[derive(Clone, Copy, PartialEq)]
pub struct DirectSearch {
    pick: PickHandle,
    services: Callback<(), Pending<Option<Vec<String>>>>,
    held: ReadSignal<Option<PickHeld>>,
    words: Signal<String>,
    /// What Music was asked and showed when the listener last turned here.
    came_from: CopyValue<Option<(String, Option<DirectSearchScope>)>>,
    /// The services that are on. None until the server said.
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

/// `pick` shows the results and has to stay after a download. `services` gives the ids of the
/// services that are on. Nobody is asked anything while it is `held`.
pub fn use_direct_search(
    pick: PickHandle,
    services: Callback<(), Pending<Option<Vec<String>>>>,
    held: ReadSignal<Option<PickHeld>>,
) -> DirectSearch {
    DirectSearch {
        pick,
        services,
        held,
        words: use_signal(String::new),
        came_from: use_hook(|| CopyValue::new(None)),
        on: use_signal(|| None),
        unticked: use_signal(HashSet::new),
        scope: use_signal(DirectSearchScope::default),
        found_scope: use_signal(DirectSearchScope::default),
        none_ticked: use_signal(|| false),
        server: use_hook(|| CopyValue::new(0)),
    }
}

impl DirectSearch {
    pub fn pick(self) -> PickHandle {
        self.pick
    }

    /// Its own words. Those of Music stay as they are while these change.
    pub fn words(self) -> ReadSignal<String> {
        self.words.into()
    }

    pub fn type_words(mut self, words: String) {
        self.none_ticked.set(false);
        self.words.set(words);
    }

    /// Takes `words` in place of its own and of what was found for them. Asks nobody.
    pub fn bring(mut self, words: &str) {
        let words = words.trim();
        if self.words.peek().trim() != words {
            self.words.set(words.to_string());
            self.close();
        }
    }

    /// The listener turns here from Music, which was asked for `words` and shows songs or albums.
    /// They come along once, so what was changed here is still there the next time.
    pub fn enter(mut self, words: &str, scope: Option<DirectSearchScope>) {
        let from = (words.trim().to_string(), scope);
        if self.came_from.peek().as_ref() == Some(&from) {
            return;
        }
        if !from.0.is_empty() {
            self.bring(&from.0);
        }
        if let Some(scope) = scope {
            self.set_scope(scope);
        }
        self.came_from.set(Some(from));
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
        if self.held.peek().is_some() {
            return;
        }
        let answer = self.services.call(()).await;
        if let Some(ids) = answer.filter(|_| *self.server.peek() == server) {
            on.set(Some(ids));
        }
    }

    /// The services that are on and can look for a text. None until the server said.
    fn fitting(self) -> Option<Vec<String>> {
        let mut on = self.on.read().clone()?;
        on.retain(|id| supports_direct_search(id));
        Some(on)
    }

    /// Looks for its words, or takes the results away when there are none. While it looks for the
    /// same already, nobody is asked twice.
    pub fn search(mut self) {
        self.none_ticked.set(false);
        let words = self.words.peek().trim().to_string();
        if words.is_empty() {
            return self.pick.close();
        }
        let on = self.fitting();
        if self.held.peek().is_some() || on.as_ref().is_some_and(Vec::is_empty) {
            return;
        }
        let on = on.unwrap_or_default();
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
        let query = DownloadQuery::direct(&words, scope);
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

    /// Clear in the field.
    pub fn clear(mut self) {
        self.words.set(String::new());
        self.close();
    }

    /// Search is opened anew.
    pub fn start_over(mut self) {
        self.clear();
        self.came_from.set(None);
    }

    /// Another server has other services. What was found is forgotten with the pages.
    pub fn forget(mut self) {
        *self.server.write() += 1;
        self.on.set(None);
        self.none_ticked.set(false);
    }

    fn toggle(mut self, service: &str) {
        self.none_ticked.set(false);
        let mut unticked = self.unticked.write();
        if !unticked.remove(service) {
            unticked.insert(service.to_string());
        }
    }
}

/// What stands below the field while Search looks in Sources.
#[component]
pub fn SourcesPart(
    direct: DirectSearch,
    /// Where services are switched on, for a listener who can do that here.
    #[props(default)]
    on_settings: Option<Callback>,
    on_view_transfers: EventHandler,
    /// Stands below what can be chosen.
    #[props(default)]
    children: Element,
) -> Element {
    let t = use_i18n();
    let pick = direct.pick;
    let held = (direct.held)();
    let mut wide = use_signal(|| false);
    let mut has_asked = use_signal(|| false);
    // Again when the connection is back.
    use_effect(move || {
        if (direct.held)().is_none() {
            spawn(async move {
                direct.look_for_services().await;
                has_asked.set(true);
            });
        }
    });
    let fitting = direct.fitting();
    let has_none = fitting.as_ref().is_some_and(Vec::is_empty);
    // The services take their place above the rest, so nothing stands there before they are known.
    let is_settled = has_asked() || fitting.is_some();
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
            div { class: "flex flex-wrap items-center gap-[12px]",
                Scopes { direct }
                Services { direct, on: fitting.unwrap_or_default() }
            }
            {children}
            div { class: "relative flex items-center gap-[12px]",
                SearchButton { direct, off: held.is_some() || has_none }
                if is_settled && !wide() {
                    TitleFilters { pick, title: t.search_sources_btn() }
                }
            }
        }
        if (direct.none_ticked)() {
            p {
                role: "alert",
                class: "text-[13px] leading-[20px] text-beet-crimson-text",
                "{t.search_select_one_source()}"
            }
        }
        if pick.is_open() && (held.is_some() || is_settled) {
            DownloadOptions {
                pick,
                embedded: true,
                footer_note: note,
                held,
                on_settings,
                on_view_transfers,
            }
        } else if let Some(held) = held {
            NoticeCard {
                title: t.search_sources_offline(),
                detail: match held {
                    PickHeld::OfflineOnly => t.modal_offline_refused(),
                    PickHeld::NoConnection => t.search_sources_no_server(),
                },
                away: true,
            }
        } else if has_none {
            NoSource { direct, on_settings }
        } else if is_settled {
            NoticeCard {
                title: t.search_direct_empty_title(),
                detail: match direct.words().read().trim() {
                    "" => t.search_direct_empty_body(),
                    _ => t.search_sources_ready_body(),
                },
            }
        }
    }
}

/// Says why there is nobody to ask.
#[component]
fn NoSource(direct: DirectSearch, on_settings: Option<Callback>) -> Element {
    let t = use_i18n();
    let is_one_on = (direct.on.read().as_ref()).is_some_and(|on| !on.is_empty());
    let (title, detail) = match (is_one_on, on_settings) {
        (true, _) => (t.search_no_source_fits(), t.search_no_direct_source()),
        (false, Some(_)) => (t.search_no_source_on(), t.search_no_source_on_admin()),
        (false, None) => (t.search_no_source_on(), t.search_no_source_on_detail()),
    };
    rsx! {
        NoticeCard { title, detail, button: on_settings.map(NoticeButton::OpenSettings) }
    }
}

#[component]
fn SearchButton(direct: DirectSearch, off: bool) -> Element {
    let t = use_i18n();
    let is_searching = direct.pick.is_searching();
    let class = button_classes(ButtonVariant::Primary, ButtonSize::Lg, ButtonShape::Rounded);
    rsx! {
        button {
            id: SEARCH_BUTTON_ID,
            r#type: "button",
            class: "{class} relative min-w-0 flex-1 sm:flex-none !min-h-[44px] !h-auto {FOCUS_RING}",
            class: if off { "opacity-50 !cursor-default" },
            aria_label: t.search_sources_btn(),
            aria_busy: is_searching,
            // It keeps the keyboard focus while it waits.
            aria_disabled: off,
            onclick: move |_| {
                if !off {
                    direct.search();
                }
            },
            // What it says keeps its size below the ring.
            span { class: "inline-flex items-center gap-[8px]", class: if is_searching { "invisible" },
                IconSearch { size: 18 }
                "{t.search_sources_btn()}"
            }
            if is_searching {
                span { class: "absolute inset-0 grid place-items-center", IconLoader { size: 18 } }
            }
        }
    }
}

#[component]
fn Scopes(direct: DirectSearch) -> Element {
    const SCOPES: [DirectSearchScope; 2] = [DirectSearchScope::Folders, DirectSearchScope::Files];
    let t = use_i18n();
    let chosen = (direct.scope)();
    let folders = Choice {
        word: t.search_scope_folders(),
        icon: Some(rsx! { IconFolder { size: 16 } }),
    };
    let files = Choice {
        word: t.search_scope_files(),
        icon: Some(rsx! { IconMusic { size: 16 } }),
    };
    rsx! {
        ChoiceRow {
            label: t.search_direct_scope_aria(),
            choices: vec![folders, files],
            selected: SCOPES.iter().position(|scope| *scope == chosen).unwrap_or(0),
            on_select: move |at: usize| direct.set_scope(SCOPES[at]),
            class: "w-full sm:w-auto",
        }
    }
}

#[component]
fn Services(direct: DirectSearch, on: Vec<String>) -> Element {
    let t = use_i18n();
    let is_ticked = |id: &str| !direct.unticked.read().contains(id);
    let has_direct_connect = (on.iter()).any(|id| id == shared::airdcpp::BACKEND_ID);
    rsx! {
        if !on.is_empty() {
            div {
                class: "flex flex-wrap gap-[8px]",
                role: "group",
                aria_label: t.search_direct_sources_aria(),
                for id in on {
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
            p { class: "w-full text-[12px] leading-[18px] text-beet-text-tertiary", "{t.search_dc_rate_note()}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use futures::channel::oneshot;
    use shared::source_pick::{SendRequest, Unanswered};

    use super::*;
    use crate::components::search::{SearchHead, SearchIn};
    use crate::{
        opening_tag, settle, use_pick_notice, use_pick_session, use_source_pick, PickServer,
    };

    const ARCHIVE: &str = shared::archive::BACKEND_ID;
    const SOULSEEK: &str = shared::slskd::BACKEND_ID;
    const DIRECT_CONNECT: &str = shared::airdcpp::BACKEND_ID;
    const YOUTUBE: &str = shared::ytdlp::BACKEND_ID;

    thread_local! {
        static DIRECT: Cell<Option<DirectSearch>> = const { Cell::new(None) };
        static HELD: Cell<Option<PickHeld>> = const { Cell::new(None) };
        /// How often the server was asked which services are on.
        static LOOKED: Cell<usize> = const { Cell::new(0) };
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
                LOOKED.set(LOOKED.get() + 1);
                Box::pin(async {
                    if let Some(come) = SERVICES_COME.take() {
                        come.await.unwrap();
                    }
                    ON.with(|on| on.borrow().clone())
                })
            }),
            takes_lossy: use_callback(|()| -> Pending<bool> { Box::pin(async { true }) }),
            has_folder: use_callback(|()| -> Pending<Option<bool>> {
                Box::pin(async { Some(true) })
            }),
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

    /// Sources as the listener enters it from Music.
    fn opened(on: Option<&[&str]>, words: &'static str) -> VirtualDom {
        ASKED.with(|asked| asked.borrow_mut().clear());
        ON.set(on.map(|on| on.iter().map(|id| id.to_string()).collect()));
        let mut dom = VirtualDom::new_with_props(
            |words: &'static str| {
                let server = server();
                let notice = use_pick_notice();
                let session = use_pick_session(server, notice, use_callback(|_| {}));
                let held = use_signal(|| HELD.get());
                let pick = use_source_pick(session, true);
                let direct = use_direct_search(pick, server.services, held.into());
                use_hook(|| {
                    direct.enter(words, None);
                    DIRECT.set(Some(direct));
                });
                let text = use_signal(String::new);
                rsx! {
                    SearchHead {
                        looks_in: SearchIn::Sources,
                        on_look_in: |_| {},
                        direct,
                        offline_only: false,
                        text,
                        busy: false,
                        on_input: |_| {},
                        on_submit: |()| {},
                        on_clear: |()| {},
                    }
                    SourcesPart { direct, on_view_transfers: |_| {} }
                }
            },
            words,
        );
        dom.rebuild_in_place();
        settle(&mut dom);
        dom
    }

    fn act(dom: &mut VirtualDom, act: impl FnOnce(DirectSearch)) {
        dom.in_scope(ScopeId::ROOT, || act(DIRECT.get().unwrap()));
        settle(dom);
    }

    fn search(dom: &mut VirtualDom) {
        act(dom, |direct| direct.search());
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
        assert!(html(&dom).contains("Look in your sources"));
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
        act(&mut dom, |direct| direct.toggle(DIRECT_CONNECT));
        assert!(
            html(&dom).contains("Direct Connect searches run one at a time"),
            "what is below it does not move"
        );
        search(&mut dom);
        assert_eq!(asked().len(), 1);

        act(&mut dom, |direct| direct.toggle(SOULSEEK));
        search(&mut dom);
        assert_eq!(asked(), []);
        assert!(html(&dom).contains("Select at least one source to search."));
        act(&mut dom, |direct| direct.toggle(SOULSEEK));
        assert!(!html(&dom).contains("Select at least one source to search."));
    }

    #[tokio::test]
    async fn another_choice_counts_from_the_next_search_on() {
        let mut dom = opened(Some(&[SOULSEEK]), "static harbor");
        let found_scope = |dom: &mut VirtualDom| {
            dom.in_scope(ScopeId::ROOT, || DIRECT.get().unwrap().found_scope())
        };
        search(&mut dom);
        act(&mut dom, |direct| {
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
    async fn without_a_service_that_can_do_it_the_page_says_why_and_asks_nobody() {
        for (on, why) in [(&[YOUTUBE][..], "No source can do this search"), (&[], "No source is switched on")] {
            let mut dom = opened(Some(on), "static harbor");
            assert_eq!(html(&dom).matches(r#"role="checkbox""#).count(), 0);
            assert!(html(&dom).contains(why), "before it is tried: {}", html(&dom));
            search(&mut dom);
            assert_eq!(asked(), []);
            assert!(html(&dom).contains(why));
            let button = html(&dom);
            assert!(opening_tag(&button, r#"id="search-sources""#).contains("aria-disabled=true"));
        }
    }

    #[tokio::test]
    async fn without_a_connection_it_says_so_and_asks_nobody() {
        for (held, why) in [
            (PickHeld::OfflineOnly, "Offline only is on"),
            (PickHeld::NoConnection, "can’t be reached right now"),
        ] {
            HELD.set(Some(held));
            LOOKED.set(0);
            let mut dom = opened(Some(&[SOULSEEK]), "static harbor");
            search(&mut dom);
            assert!(asked().is_empty() && LOOKED.get() == 0);
            let html = html(&dom);
            assert!(html.contains("Sources need a connection") && html.contains(why), "{html}");
            assert!(html.contains(r#"value="static harbor""#), "{html}");
        }
        HELD.set(None);
    }

    #[tokio::test]
    async fn words_and_kind_come_along_once_and_stay_as_they_were_changed() {
        let mut dom = opened(Some(&[SOULSEEK]), "static harbor");
        let state = |dom: &VirtualDom| {
            let direct = DIRECT.get().unwrap();
            dom.in_scope(ScopeId::ROOT, || (direct.words.peek().clone(), *direct.scope.peek()))
        };
        use DirectSearchScope::{Files, Folders};
        let enter = |dom: &mut VirtualDom, words: &'static str, scope| {
            act(dom, |direct| direct.enter(words, scope));
            state(dom)
        };
        assert_eq!(enter(&mut dom, "static harbor", Some(Files)), ("static harbor".into(), Files));
        search(&mut dom);
        act(&mut dom, |direct| {
            direct.type_words("low tide".into());
            direct.set_scope(Folders);
        });
        assert_eq!(enter(&mut dom, "static harbor", Some(Files)), ("low tide".into(), Folders));
        assert!(!html(&dom).contains("Look in your sources"), "what was found stays");
        assert_eq!(enter(&mut dom, "mira vale", None), ("mira vale".into(), Folders));
        assert!(html(&dom).contains("Look in your sources"));
        assert_eq!(enter(&mut dom, "", None), ("mira vale".into(), Folders));
        assert_eq!(asked().len(), 1, "only the search itself asked");
    }

    #[tokio::test]
    async fn no_words_and_clear_take_the_results_away() {
        let mut dom = opened(Some(&[SOULSEEK]), "static harbor");
        let empty = "Look in your sources";
        search(&mut dom);
        assert!(!html(&dom).contains(empty));
        act(&mut dom, |direct| direct.close());
        assert!(html(&dom).contains(empty));

        search(&mut dom);
        asked();
        act(&mut dom, |direct| {
            direct.type_words("  ".into());
            direct.search();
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
                opening_tag(&html, r#"id="search-sources""#).contains("aria-busy=true"),
                html.contains("animate-spin"),
            )
        };
        assert_eq!(button(&dom), (false, false));
        search(&mut dom);
        assert_eq!(button(&dom), (true, true));
        act(&mut dom, |direct| {
            direct.search();
            direct.search();
        });
        assert_eq!(asked().len(), 2, "each of the two services once");

        // Other words, another kind and other services are another search.
        act(&mut dom, |direct| {
            direct.set_scope(DirectSearchScope::Files)
        });
        search(&mut dom);
        assert_eq!(asked().len(), 2);
        act(&mut dom, |direct| direct.toggle(ARCHIVE));
        search(&mut dom);
        assert_eq!(asked().len(), 1);
        act(&mut dom, |direct| direct.type_words("low tide".into()));
        search(&mut dom);
        assert_eq!(asked().len(), 1);
        RUNS.set(false);
    }
}
