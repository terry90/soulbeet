//! The library imports of the account, for every page: one list that follows the live connection.

use std::future::Future;
use std::pin::Pin;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use shared::download::ImportChoice;
use shared::import_card::{ImportControl, ImportRefusal, OpenKind};
use shared::import_list::{
    ImportAnswer, ImportCall, ImportList, ImportRequest, ImportsView, Press, MOST_AT_ONCE,
};
#[cfg(feature = "web")]
use shared::library_import::LibraryImportEvent;
use shared::library_import::{LibraryImportBatch, LibraryImportItemStatus};
use ui::{
    friendly_error, import_refusal_text, library_import_refusal, use_held_ms, Auth, ImportHandlers,
    Translator,
};

type Asked = Pin<Box<dyn Future<Output = Result<(), String>>>>;

#[derive(Clone, Copy)]
pub struct LibraryImportList {
    auth: Auth,
    list: Signal<ImportList>,
    view: Signal<ImportsView>,
    // Whoever shows only these is not drawn again with every file.
    open_songs: Memo<usize>,
    unfinished: Memo<usize>,
    is_offline: Memo<bool>,
    /// Tells the timer of an earlier change that it is not needed any more.
    turn: Signal<u64>,
}

pub fn use_library_import_list(auth: Auth) -> LibraryImportList {
    let view = use_signal(ImportsView::default);
    LibraryImportList {
        auth,
        list: use_signal(ImportList::default),
        view,
        open_songs: use_memo(move || view.read().open_songs as usize),
        unfinished: use_memo(move || view.read().unfinished()),
        is_offline: use_memo(move || view.read().is_offline),
        turn: use_signal(|| 0),
    }
}

impl LibraryImportList {
    pub fn view(self) -> ReadSignal<ImportsView> {
        self.view.into()
    }

    /// How many songs of all imports need their listener.
    pub fn open_songs(self) -> usize {
        (self.open_songs)()
    }

    /// How many imports are not over.
    pub fn unfinished(self) -> usize {
        (self.unfinished)()
    }

    /// Whether the server cannot be asked for anything.
    pub fn is_offline(self) -> bool {
        (self.is_offline)()
    }

    /// The import the server works on now.
    pub fn running(self) -> Option<String> {
        let list = self.list.read();
        list.running().map(|batch| batch.id.clone())
    }

    /// Follows who is signed in, and whether the live connection is open.
    #[cfg(feature = "web")]
    pub(super) fn follow(self, is_connected: ReadSignal<bool>) {
        let account = use_memo(move || self.auth.user_id());
        let mut known = use_hook(|| CopyValue::new((None::<String>, false)));
        use_effect(move || {
            let now = (account(), is_connected());
            let (was, was_open) = known.replace(now.clone());
            let (account, is_open) = now;
            let is_new = was != account;
            self.change(|list| match (&account, is_open) {
                (None, _) if is_new => list.stop(),
                (Some(_), _) if is_new => {
                    list.start(now_ms());
                    if is_open {
                        list.connected();
                    }
                }
                // Before the first connection there is none to lose.
                (Some(_), false) if was_open => list.disconnected(now_ms()),
                _ => {}
            });
        });
    }

    /// The server greets when a connection opens, and again when events were lost on the way.
    #[cfg(feature = "web")]
    pub(super) fn greeted(self) {
        if self.auth.peek_user_id().is_some() {
            self.change(ImportList::connected);
        }
    }

    /// Takes a live event. True when an import that was on its way is done.
    #[cfg(feature = "web")]
    pub(super) fn event(self, event: LibraryImportEvent) -> bool {
        self.change(|list| {
            let is_finished = list.is_finished_by(&event);
            list.event(event, now_ms());
            is_finished
        })
    }

    /// Whether the cards are in sight. Only then their songs are read.
    pub fn show(self, is_shown: bool) {
        self.change(|list| list.show(is_shown));
    }

    pub fn started(self, batch: LibraryImportBatch) {
        self.change(|list| list.started(batch, now_ms()));
    }

    pub fn refresh(self) {
        self.change(ImportList::refresh);
    }

    fn change<T>(mut self, change: impl FnOnce(&mut ImportList) -> T) -> T {
        let (result, requests) = self.list.with_mut(|list| {
            let result = change(list);
            (result, list.requests(now_ms()))
        });
        for request in requests {
            // The page that asked can go before the answer comes.
            spawn_forever(async move {
                let _ = self.answered(request).await;
            });
        }
        self.settle();
        result
    }

    fn settle(mut self) {
        let now = now_ms();
        let view = self.list.peek().view(now);
        if *self.view.peek() != view {
            self.view.set(view);
        }
        let turn = self.turn.peek().wrapping_add(1);
        self.turn.set(turn);
        if let Some(left) = self.list.peek().changes_in(now) {
            spawn_forever(async move {
                ui::sleep_ms(u32::try_from(left).unwrap_or(u32::MAX)).await;
                if self.turn.try_peek().is_ok_and(|now| *now == turn) {
                    self.change(|_| ());
                }
            });
        }
    }

    async fn answered(self, request: ImportRequest) -> Result<(), ImportRefusal> {
        let answer = (self.send(request.call.clone()).await).map_err(|error| {
            // It logs what the server said.
            friendly_error(&error);
            library_import_refusal(&error)
        });
        if self.list.try_peek().is_err() {
            return Ok(());
        }
        self.change(|list| list.answer(&request, answer, now_ms()))
    }

    async fn send(self, call: ImportCall) -> Result<ImportAnswer, ServerFnError> {
        let auth = self.auth;
        let detail = |detail| ImportAnswer::Detail(Box::new(detail));
        match call {
            ImportCall::List => {
                (auth.call(api::list_library_import_batches()).await).map(ImportAnswer::List)
            }
            ImportCall::Songs {
                batch,
                kind,
                offset,
                limit,
            } => {
                let status = Some(kind.status());
                let page = api::get_library_import_batch(batch, status, Some(limit), Some(offset));
                auth.call(page).await.map(detail)
            }
            ImportCall::Working { batch } => {
                let status = Some(LibraryImportItemStatus::Importing);
                let page = api::get_library_import_batch(batch, status, Some(MOST_AT_ONCE), None);
                auth.call(page).await.map(detail)
            }
            ImportCall::Control { batch, control } => match control {
                ImportControl::Pause => auth.call(api::pause_library_import(batch)).await,
                ImportControl::Resume => auth.call(api::resume_library_import(batch)).await,
                ImportControl::Cancel => auth.call(api::cancel_library_import(batch)).await,
            }
            .map(|batch| ImportAnswer::Batch(Box::new(batch))),
            ImportCall::Resolve { item, action } => (auth
                .call(api::resolve_library_import_item(item, action))
                .await)
                .map(detail),
        }
    }

    /// Sends what the listener asked for. Nothing where the list does not allow it.
    fn ask(
        self,
        t: Translator,
        request: Option<ImportRequest>,
        why: impl FnOnce(ImportRefusal) -> ImportRefusal + 'static,
    ) -> Asked {
        self.settle();
        Box::pin(async move {
            let Some(request) = request else {
                return Ok(());
            };
            (self.answered(request).await)
                .map_err(|refusal| import_refusal_text(t, why(refusal)).to_string())
        })
    }

    pub fn use_handlers(mut self, t: Translator) -> ImportHandlers {
        let held_ms = use_held_ms();
        let press = move || Press::new(now_ms(), held_ms());
        ImportHandlers {
            refresh: use_callback(move |()| self.refresh()),
            control: use_callback(move |(batch, control): (String, ImportControl)| {
                let request = (self.list).with_mut(|list| list.control(&batch, control, press()));
                self.ask(t, request, |refusal| refusal)
            }),
            import: use_callback(
                move |(batch, item, choice): (String, String, ImportChoice)| {
                    let request = (self.list)
                        .with_mut(|list| list.import(&batch, &item, choice.clone(), press()));
                    self.ask(t, request, move |refusal| refusal.of_choice(&choice))
                },
            ),
            remove: use_callback(move |(batch, item): (String, String)| {
                let request = (self.list).with_mut(|list| list.remove(&batch, &item, press()));
                self.ask(t, request, |refusal| refusal)
            }),
            show_kind: use_callback(move |(batch, kind): (String, OpenKind)| {
                self.change(|list| list.show_kind(&batch, kind));
            }),
            turn: use_callback(move |(batch, forward): (String, bool)| {
                self.change(|list| list.turn(&batch, forward));
            }),
            read_again: use_callback(move |batch: String| {
                self.change(|list| list.read_again(&batch));
            }),
            clock: use_callback(|()| now_ms()),
        }
    }
}

/// Milliseconds since the page started, whatever happens to the clock of the computer.
fn now_ms() -> u64 {
    #[cfg(feature = "web")]
    let now = web_sys::window()
        .and_then(|window| window.performance())
        .map_or(0, |performance| performance.now() as u64);
    #[cfg(not(feature = "web"))]
    let now = 0;
    now
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::import_list::ImportsLoad;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static DRAWN: Cell<u32> = const { Cell::new(0) };
        static LIST: RefCell<Option<LibraryImportList>> = const { RefCell::new(None) };
    }

    #[component]
    fn Badge() -> Element {
        let list = use_context::<LibraryImportList>();
        DRAWN.set(DRAWN.get() + 1);
        rsx! { "{list.open_songs()} {list.unfinished()} {list.is_offline()}" }
    }

    #[component]
    fn Page() -> Element {
        let state = use_signal(|| None);
        let auth = use_hook(|| Auth::new(state));
        let list = use_library_import_list(auth);
        LIST.set(Some(use_context_provider(|| list)));
        rsx! { Badge {} }
    }

    #[test]
    fn what_only_counts_the_imports_is_not_drawn_with_every_file() {
        let mut dom = VirtualDom::new(Page);
        dom.rebuild_in_place();
        let mut view = LIST.take().expect("a page").view;
        let mut change = |change: &mut dyn FnMut(&mut ImportsView)| {
            DRAWN.set(0);
            dom.in_scope(ScopeId::APP, || view.with_mut(|view| change(view)));
            dom.process_events();
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            DRAWN.get()
        };
        assert_eq!(change(&mut |view| view.load = ImportsLoad::Known), 0);
        assert_eq!(change(&mut |view| view.is_refreshing = true), 0);
        assert!(change(&mut |view| view.open_songs = 3) > 0);
        assert!(change(&mut |view| view.is_offline = true) > 0);
    }
}
