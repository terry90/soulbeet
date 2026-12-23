//! Whether there is a folder to download to: one question for every way to download.

use dioxus::prelude::*;

use super::Pending;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FolderCheck {
    #[default]
    Checking,
    /// The question failed, which says nothing about the folder.
    Unknown,
    Missing,
    Ready,
}

impl FolderCheck {
    /// Whether there is one. None when nobody can say.
    pub fn known(self) -> Option<bool> {
        match self {
            Self::Ready => Some(true),
            Self::Missing => Some(false),
            Self::Checking | Self::Unknown => None,
        }
    }
}

/// Belongs to the shell, so Search, its details, Direct search and Download options know the same.
#[derive(Clone, Copy, PartialEq)]
pub struct FolderAnswer {
    known: Signal<FolderCheck>,
    turn: Signal<u64>,
    ask: Callback<(), Pending<Option<bool>>>,
    run: Callback<Pending<()>>,
}

/// `ask` answers nothing when the server could not be asked.
pub fn use_folder_answer_provider(ask: Callback<(), Pending<Option<bool>>>) -> FolderAnswer {
    let known = use_signal(FolderCheck::default);
    let turn = use_signal(|| 0);
    let run = use_callback(|task: Pending<()>| {
        spawn(task);
    });
    use_context_provider(|| FolderAnswer {
        known,
        turn,
        ask,
        run,
    })
}

pub fn use_folder_answer() -> FolderAnswer {
    use_context()
}

impl FolderAnswer {
    pub fn get(&self) -> FolderCheck {
        (self.known)()
    }

    pub fn peek(&self) -> FolderCheck {
        *self.known.peek()
    }

    /// What is known stays until the server has answered, so nothing flickers on the way back from
    /// Settings. A question that failed says so and loses nothing that was known.
    pub async fn ask(mut self) -> FolderCheck {
        let turn = *self.turn.peek() + 1;
        self.turn.set(turn);
        if *self.known.peek() == FolderCheck::Unknown {
            self.known.set(FolderCheck::Checking);
        }
        let answer = self.ask.call(()).await;
        let known = *self.known.peek();
        let now = match answer {
            Some(true) => FolderCheck::Ready,
            Some(false) => FolderCheck::Missing,
            None if known == FolderCheck::Checking => FolderCheck::Unknown,
            None => known,
        };
        // An older answer never replaces a newer one.
        if *self.turn.peek() == turn && known != now {
            self.known.set(now);
        }
        now
    }

    /// The folder of one server says nothing about another.
    pub fn forget(mut self) {
        let turn = *self.turn.peek() + 1;
        self.turn.set(turn);
        self.known.set(FolderCheck::Checking);
        self.check();
    }

    pub fn check(self) {
        self.run.call(Box::pin(async move {
            self.ask().await;
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::channel::oneshot;
    use std::cell::RefCell;
    use std::collections::VecDeque;

    thread_local! {
        static ASKED: RefCell<VecDeque<oneshot::Sender<Option<bool>>>> = const { RefCell::new(VecDeque::new()) };
        static ANSWER: RefCell<Option<FolderAnswer>> = const { RefCell::new(None) };
    }

    fn app() -> Element {
        let ask = use_callback(|()| -> Pending<Option<bool>> {
            let (tx, rx) = oneshot::channel();
            ASKED.with_borrow_mut(|asked| asked.push_back(tx));
            Box::pin(async move { rx.await.ok().flatten() })
        });
        let answer = use_folder_answer_provider(ask);
        ANSWER.set(Some(answer));
        rsx! { "{answer.get():?}" }
    }

    #[test]
    fn nobody_can_say_is_not_the_same_as_no_folder() {
        use FolderCheck::*;
        let known = [Ready, Missing, Unknown, Checking].map(FolderCheck::known);
        assert_eq!(known, [Some(true), Some(false), None, None]);
    }

    fn check(dom: &mut VirtualDom) {
        let answer = ANSWER.with_borrow(|answer| answer.expect("mounted"));
        dom.in_scope(ScopeId::APP, || answer.check());
        settle(dom);
    }

    fn settle(dom: &mut VirtualDom) {
        crate::components::simple::settle(dom);
    }

    fn says(dom: &mut VirtualDom, at: usize, answer: Option<bool>) -> String {
        let tx = ASKED.with_borrow_mut(|asked| asked.remove(at)).expect("asked");
        let _ = tx.send(answer);
        settle(dom);
        dioxus_ssr::render(dom)
    }

    #[test]
    fn a_failed_question_is_not_a_missing_folder_and_loses_nothing_that_was_known() {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        assert_eq!(dioxus_ssr::render(&dom), "Checking");
        check(&mut dom);
        assert_eq!(says(&mut dom, 0, None), "Unknown");
        check(&mut dom);
        assert_eq!(dioxus_ssr::render(&dom), "Checking", "Try again shows that it asks");
        assert_eq!(says(&mut dom, 0, Some(false)), "Missing");
        check(&mut dom);
        assert_eq!(dioxus_ssr::render(&dom), "Missing", "nothing flickers on the way back from Settings");
        assert_eq!(says(&mut dom, 0, Some(true)), "Ready");
        check(&mut dom);
        assert_eq!(says(&mut dom, 0, None), "Ready");
    }

    #[test]
    fn an_older_answer_never_replaces_a_newer_one() {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        check(&mut dom);
        check(&mut dom);
        assert_eq!(says(&mut dom, 1, Some(true)), "Ready");
        assert_eq!(says(&mut dom, 0, Some(false)), "Ready");
        check(&mut dom);
        let answer = ANSWER.with_borrow(|answer| answer.expect("mounted"));
        dom.in_scope(ScopeId::APP, || answer.forget());
        settle(&mut dom);
        assert_eq!(says(&mut dom, 0, Some(true)), "Checking", "that was another server");
        assert_eq!(says(&mut dom, 0, Some(false)), "Missing");
    }
}
