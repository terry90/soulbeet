//! Asks the catalog for the words of a search page, the same on the web and on the desktop.

use std::future::Future;
use std::pin::pin;

use dioxus::prelude::*;
use futures::future::{select, Either};
use shared::catalog_search::{
    in_stages, CatalogAsk, CatalogMiss, CatalogRows, CatalogSearch, CatalogTrouble, ResultsPage,
    Staged, CATALOG_PAGE_WAIT_SECS, CATALOG_WAIT_SECS,
};
use shared::metadata::CatalogProvider;

use super::Pending;
use crate::{sleep_ms, use_one_task, OneTask};

/// Call it before rows come above others that are in view. Those keep their place, so that no finger
/// lands on another row. When the first of them goes away the next one is held, and with all of them
/// gone their list. After a scroll or a touch the place is the listener's.
pub async fn hold_rows() {
    let _ = document::eval(include_str!("hold.js")).await;
}

type AskCatalog<A> = Callback<(CatalogAsk, u32), Pending<Result<A, CatalogMiss>>>;

async fn within<A>(
    secs: u64,
    ask: impl Future<Output = Result<A, CatalogMiss>>,
) -> Result<A, CatalogMiss> {
    match select(pin!(ask), pin!(sleep_ms(secs as u32 * 1000))).await {
        Either::Left((answer, _)) => answer,
        Either::Right(_) => Err(CatalogMiss::new(CatalogTrouble::TimedOut)),
    }
}

/// An album or artist of the catalog, unless that takes too long.
pub async fn catalog_page<A>(
    ask: impl Future<Output = Result<A, CatalogMiss>>,
) -> Result<A, CatalogTrouble> {
    within(CATALOG_PAGE_WAIT_SECS, ask)
        .await
        .map_err(|miss| miss.trouble)
}

/// One question at a time: a new one, or `clear`, drops the one on its way.
#[derive(PartialEq)]
pub struct CatalogSearcher<A: 'static> {
    state: Signal<CatalogSearch<A>>,
    ask: AskCatalog<A>,
    question: OneTask,
    /// Kept while the page of an album or artist stands in the place of the results.
    page: CopyValue<ResultsPage>,
}

impl<A> Clone for CatalogSearcher<A> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<A> Copy for CatalogSearcher<A> {}

/// `ask` puts one question to the server, with the stage of the answer that is shown already.
pub fn use_catalog_search<A: Staged + Clone + 'static>(ask: AskCatalog<A>) -> CatalogSearcher<A> {
    CatalogSearcher {
        state: use_signal(CatalogSearch::default),
        ask,
        question: use_one_task(),
        page: use_hook(|| CopyValue::new(ResultsPage::default())),
    }
}

impl<A: Staged + Clone + 'static> CatalogSearcher<A> {
    /// What was asked and what came of it. Redraws whoever reads it.
    pub fn state(self) -> ReadSignal<CatalogSearch<A>> {
        self.state.into()
    }

    /// The page that shows what is `found` by now of the answer to `question`.
    pub(super) fn page(mut self, question: u64, found: &CatalogRows) -> ResultsPage {
        let mut page = self.page.write();
        page.take(question, found);
        page.clone()
    }

    /// Asks once `wait_ms` are over without another question. Blank words clear instead.
    pub fn search(mut self, words: &str, provider: Option<CatalogProvider>, wait_ms: u32) {
        let query = words.trim().to_string();
        if query.is_empty() {
            return self.clear();
        }
        let ask = CatalogAsk { query, provider };
        let round = self.state.write().begin(ask.clone());
        self.send(round, ask, wait_ms);
    }

    /// The same words to the same catalog, once for each press.
    pub fn try_again(mut self) {
        let again = self.state.write().again();
        if let Some((round, ask)) = again {
            self.send(round, ask, 0);
        }
    }

    pub fn ask_musicbrainz(mut self) {
        let asked = self.state.write().ask_musicbrainz();
        if let Some((round, ask)) = asked {
            self.send(round, ask, 0);
        }
    }

    pub fn clear(mut self) {
        self.state.write().clear();
        self.question.stop();
    }

    fn send(self, round: u64, ask: CatalogAsk, wait_ms: u32) {
        let mut state = self.state;
        self.question.run(async move {
            if wait_ms > 0 {
                sleep_ms(wait_ms).await;
            }
            let shown = state.peek().answer_to(&ask).cloned();
            let with_shown = |mut answer: A| {
                if let Some(shown) = &shown {
                    answer.keep_rows(shown);
                }
                answer
            };
            let result = in_stages(
                |seen| within(CATALOG_WAIT_SECS, self.ask.call((ask.clone(), seen))),
                |part: &A| {
                    state.write().show(round, with_shown(part.clone()));
                },
            )
            .await
            .map(with_shown);
            if state.peek().waits_for(round) {
                state.write().settle(round, result);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::Duration;

    use dioxus::core::queue_effect;
    use futures::channel::oneshot;

    use super::*;
    use crate::components::simple::testing;
    use crate::settle;

    /// The first part of an answer ends in "…".
    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Rows(&'static str);

    impl Staged for Rows {
        fn stage(&self) -> u32 {
            1
        }

        fn is_complete(&self) -> bool {
            !self.0.ends_with('…')
        }

        fn give_up(&mut self) {}

        fn keep_rows(&mut self, shown: &Self) {
            if !self.is_complete() {
                *self = *shown;
            }
        }
    }

    type Answer = Result<Rows, CatalogMiss>;

    thread_local! {
        static SEARCH: RefCell<Option<CatalogSearcher<Rows>>> = const { RefCell::new(None) };
        static ASKED: RefCell<Vec<CatalogAsk>> = const { RefCell::new(Vec::new()) };
        /// Where the answer to each question goes. None once it was dropped by the page.
        static WAITING: RefCell<Vec<Option<oneshot::Sender<Answer>>>> = const { RefCell::new(Vec::new()) };
    }

    #[component]
    fn Page(shown: ReadSignal<bool>) -> Element {
        rsx! {
            if shown() {
                Search {}
            }
        }
    }

    #[component]
    fn Search() -> Element {
        let search = use_catalog_search(use_callback(|(ask, _): (CatalogAsk, u32)| {
            let (sender, answer) = oneshot::channel();
            ASKED.with(|asked| asked.borrow_mut().push(ask));
            WAITING.with(|waiting| waiting.borrow_mut().push(Some(sender)));
            let gone = CatalogMiss::new(CatalogTrouble::Failed);
            Box::pin(async move { answer.await.unwrap_or(Err(gone)) }) as Pending<Answer>
        }));
        SEARCH.with(|shared| *shared.borrow_mut() = Some(search));
        rsx! {}
    }

    struct Driven {
        dom: VirtualDom,
        shown: Signal<bool>,
    }

    impl Driven {
        fn new() -> Self {
            thread_local! {
                static SHOWN: RefCell<Option<Signal<bool>>> = const { RefCell::new(None) };
            }
            ASKED.with(|asked| asked.borrow_mut().clear());
            WAITING.with(|waiting| waiting.borrow_mut().clear());
            let mut dom = VirtualDom::new(|| {
                let shown = use_signal(|| true);
                SHOWN.with(|shared| *shared.borrow_mut() = Some(shown));
                rsx! { Page { shown } }
            });
            dom.rebuild_in_place();
            let shown = SHOWN.with(|shared| shared.borrow().unwrap());
            Self { dom, shown }
        }

        fn act<T>(&mut self, act: impl FnOnce(CatalogSearcher<Rows>) -> T) -> T {
            let search = SEARCH.with(|shared| shared.borrow().unwrap());
            let done = self.dom.in_scope(ScopeId::APP, || act(search));
            settle(&mut self.dom);
            done
        }

        /// False when nobody waits for it any more.
        fn answer(&mut self, question: usize, answer: Answer) -> bool {
            let sender = WAITING.with(|waiting| waiting.borrow_mut()[question].take());
            let heard = sender.unwrap().send(answer).is_ok();
            settle(&mut self.dom);
            heard
        }

        async fn after(&mut self, ms: u64) {
            tokio::time::advance(Duration::from_millis(ms)).await;
            settle(&mut self.dom);
        }

        fn shows(&mut self) -> (Option<&'static str>, Option<CatalogTrouble>, bool) {
            self.act(|search| {
                let state = search.state.peek();
                let trouble = state.miss().map(|miss| miss.trouble);
                (state.answer().map(|rows| rows.0), trouble, state.is_running())
            })
        }
    }

    fn asked() -> Vec<(String, Option<CatalogProvider>)> {
        ASKED.with(|asked| {
            let asked = asked.borrow();
            asked
                .iter()
                .map(|ask| (ask.query.clone(), ask.provider))
                .collect()
        })
    }

    fn down() -> Answer {
        Err(CatalogMiss::new(CatalogTrouble::Failed))
    }

    #[tokio::test(start_paused = true)]
    async fn one_question_goes_out_when_the_typing_stops() {
        let mut page = Driven::new();
        for words in ["d", "dr", " drift "] {
            page.act(|search| search.search(words, None, 250));
            page.after(100).await;
        }
        assert_eq!(asked(), []);
        page.after(200).await;
        assert_eq!(asked(), [("drift".to_string(), None)]);
        assert!(page.answer(0, Ok(Rows("found"))));
        assert_eq!(page.shows(), (Some("found"), None, false));
    }

    #[tokio::test(start_paused = true)]
    async fn the_first_part_is_there_while_the_rest_is_asked_for() {
        let mut page = Driven::new();
        page.act(|search| search.search("drift", None, 0));
        page.answer(0, Ok(Rows("some…")));
        assert_eq!(page.shows(), (Some("some…"), None, true));
        assert_eq!(asked().len(), 2);
        page.answer(1, Ok(Rows("all")));
        assert_eq!(page.shows(), (Some("all"), None, false));

        page.act(|search| search.search("wood", None, 0));
        page.answer(2, Ok(Rows("some…")));
        page.after(CATALOG_WAIT_SECS * 1000 + 1).await;
        assert_eq!(page.shows(), (Some("some…"), None, false), "it keeps what it has");
    }

    #[tokio::test(start_paused = true)]
    async fn the_same_words_take_no_row_away_while_the_rest_is_asked_for() {
        let mut page = Driven::new();
        page.act(|search| search.search("drift", None, 0));
        page.answer(0, Ok(Rows("all")));
        page.act(|search| search.search("drift", None, 0));
        page.answer(1, Ok(Rows("some…")));
        assert_eq!(page.shows(), (Some("all"), None, true));
        page.answer(2, Ok(Rows("all of it")));
        assert_eq!(page.shows(), (Some("all of it"), None, false));

        page.act(|search| search.search("wood", None, 0));
        page.answer(3, Ok(Rows("some…")));
        assert_eq!(page.shows(), (Some("some…"), None, true), "other words start anew");
    }

    #[tokio::test(start_paused = true)]
    async fn an_old_answer_never_lands_on_what_came_after_it() {
        let mut page = Driven::new();
        page.act(|search| search.search("one", None, 0));
        page.act(|search| search.search("two", None, 0));
        assert!(!page.answer(0, Ok(Rows("one"))), "it is dropped");
        assert_eq!(page.shows(), (None, None, true));

        page.act(|search| search.clear());
        assert!(!page.answer(1, Ok(Rows("two"))));
        assert_eq!(page.shows(), (None, None, false));

        page.act(|search| search.search("three", None, 250));
        page.act(|search| search.search("  ", None, 0));
        page.after(1_000).await;
        assert_eq!(asked().len(), 2, "blank words ask nothing");

        page.act(|search| search.search("four", None, 0));
        let mut shown = page.shown;
        page.dom.in_scope(ScopeId::ROOT, || shown.set(false));
        settle(&mut page.dom);
        assert!(!page.answer(2, Ok(Rows("four"))), "the page is gone");
    }

    #[test]
    fn an_answer_in_the_moment_of_a_clear_does_not_hang_the_app() {
        testing::comes_back(|| {
            let mut page = Driven::new();
            page.act(|search| search.search("one", None, 0));
            let answer = WAITING.with(|waiting| waiting.borrow_mut()[0].take());
            testing::before_effects(&page.dom, move || {
                answer.unwrap().send(Ok(Rows("one"))).unwrap();
            });
            page.act(|search| queue_effect(move || search.clear()));
            assert_eq!(page.shows(), (None, None, false));
        });
    }

    #[tokio::test(start_paused = true)]
    async fn a_catalog_that_does_not_answer_took_too_long() {
        let mut page = Driven::new();
        page.act(|search| search.search("driftwood", None, 0));
        page.after(CATALOG_WAIT_SECS * 1000 - 1).await;
        assert_eq!(page.shows(), (None, None, true));
        page.after(2).await;
        assert_eq!(page.shows(), (None, Some(CatalogTrouble::TimedOut), false));
        assert!(!page.answer(0, Ok(Rows("late"))));
    }

    #[tokio::test(start_paused = true)]
    async fn the_page_of_an_artist_waits_longer_but_not_for_ever() {
        let slow = |secs| async move {
            tokio::time::sleep(Duration::from_secs(secs)).await;
            Ok::<_, CatalogMiss>("found")
        };
        assert_eq!(catalog_page(slow(20)).await, Ok("found"));
        assert_eq!(catalog_page(slow(60)).await, Err(CatalogTrouble::TimedOut));
    }

    #[tokio::test(start_paused = true)]
    async fn try_again_sends_the_same_once_for_each_press() {
        let mut page = Driven::new();
        page.act(|search| search.search("driftwood", None, 0));
        page.answer(0, down());
        page.act(|search| {
            search.try_again();
            search.try_again();
        });
        page.act(|search| search.try_again());
        assert_eq!(asked(), vec![("driftwood".to_string(), None); 2]);
        assert_eq!(page.shows(), (None, Some(CatalogTrouble::Failed), true));

        page.answer(1, down());
        page.act(|search| search.ask_musicbrainz());
        page.answer(2, down());
        page.act(|search| search.try_again());
        let musicbrainz = Some(CatalogProvider::Musicbrainz);
        assert_eq!(
            asked()[2..],
            [
                ("driftwood".to_string(), musicbrainz),
                ("driftwood".to_string(), None)
            ]
        );
        page.answer(3, Ok(Rows("found")));
        assert_eq!(page.shows(), (Some("found"), None, false));
    }
}
