use std::cell::RefCell;
use std::future::{poll_fn, Future};
use std::rc::{Rc, Weak};
use std::task::{Context, Poll};

use dioxus::core::Task;
use dioxus::prelude::*;

use crate::components::search::Pending;

#[derive(Default)]
struct Slot {
    work: Option<Pending<()>>,
    /// Goes up with each `run` and `stop`, also when the work itself calls them.
    round: u64,
}

/// One piece of work at a time, for as long as the component is there. Dioxus 0.7.10 never comes
/// back from cancelling a task that was about to run, so its task stays and only drops the work.
#[derive(Clone, Copy, PartialEq)]
pub struct OneTask {
    slot: CopyValue<Weak<RefCell<Slot>>>,
    task: Task,
}

pub fn use_one_task() -> OneTask {
    use_hook(|| {
        let slot = Rc::<RefCell<Slot>>::default();
        OneTask {
            slot: CopyValue::new(Rc::downgrade(&slot)),
            task: spawn(poll_fn(move |cx| step(&slot, cx))),
        }
    })
}

fn step(slot: &RefCell<Slot>, cx: &mut Context) -> Poll<()> {
    let (work, round) = {
        let mut slot = slot.borrow_mut();
        (slot.work.take(), slot.round)
    };
    if let Some(mut work) = work {
        let is_over = work.as_mut().poll(cx).is_ready();
        if !is_over && slot.borrow().round == round {
            slot.borrow_mut().work = Some(work);
        }
    }
    Poll::Pending
}

impl OneTask {
    /// Stops what ran before.
    pub fn run(self, work: impl Future<Output = ()> + 'static) {
        // What goes may call `stop`, which is not meant for this work.
        self.stop();
        self.put(Some(Box::pin(work)));
        self.task.wake();
    }

    /// Drops the work at once, with all it owns.
    pub fn stop(self) {
        self.put(None);
    }

    fn put(self, work: Option<Pending<()>>) {
        let Some(slot) = self.slot.peek().upgrade() else {
            return;
        };
        let mut now = slot.borrow_mut();
        now.round += 1;
        let before = std::mem::replace(&mut now.work, work);
        // What `before` owns may come back here when it goes.
        drop(now);
        drop(before);
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use dioxus::core::queue_effect;
    use futures::channel::oneshot;
    use futures::future::pending;

    use super::*;
    use crate::components::simple::testing;

    thread_local! {
        static PARTS: Cell<Option<Parts>> = const { Cell::new(None) };
        static TOLD: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
    }

    #[derive(Clone, Copy)]
    struct Parts {
        shown: Signal<bool>,
        one: OneTask,
        other: OneTask,
    }

    fn tell(what: &'static str) {
        TOLD.with_borrow_mut(|told| told.push(what));
    }

    fn told() -> Vec<&'static str> {
        TOLD.take()
    }

    #[component]
    fn Child(shown: Signal<bool>) -> Element {
        let one = use_one_task();
        let other = use_one_task();
        use_hook(|| PARTS.set(Some(Parts { shown, one, other })));
        rsx! {}
    }

    fn page() -> (VirtualDom, Parts) {
        let mut dom = VirtualDom::new(|| {
            let shown = use_signal(|| true);
            rsx! {
                if shown() {
                    Child { shown }
                }
            }
        });
        dom.rebuild_in_place();
        testing::settle(&mut dom);
        (dom, PARTS.get().unwrap())
    }

    struct Guard;

    impl Drop for Guard {
        fn drop(&mut self) {
            tell("dropped");
        }
    }

    /// Runs work in `one` that waits, owns `guard` and never ends by itself.
    fn begin<G: 'static>(dom: &mut VirtualDom, one: OneTask, guard: G) -> oneshot::Sender<()> {
        let (go_on, waiting) = oneshot::channel();
        dom.in_scope(ScopeId::APP, || {
            one.run(async move {
                let _guard = guard;
                tell("begins");
                let _ = waiting.await;
                tell("goes on");
                pending().await
            });
        });
        testing::settle(dom);
        go_on
    }

    #[test]
    fn work_stopped_as_it_was_about_to_go_on_does_not_hang_the_app() {
        testing::comes_back(|| {
            let (mut dom, Parts { one, other, .. }) = page();
            let stop = move || {
                one.stop();
                tell("stopped");
            };

            let go_on = begin(&mut dom, one, Guard);
            dom.in_scope(ScopeId::APP, || other.run(async move { stop() }));
            go_on.send(()).unwrap();
            testing::settle(&mut dom);
            assert_eq!(told(), ["begins", "dropped", "stopped"], "by another task");

            let go_on = begin(&mut dom, one, Guard);
            testing::before_effects(&dom, move || go_on.send(()).unwrap());
            dom.in_scope(ScopeId::APP, || queue_effect(stop));
            testing::settle(&mut dom);
            assert_eq!(told(), ["begins", "dropped", "stopped"], "by an effect");
        });
    }

    #[test]
    fn the_next_work_drops_the_one_before_at_once() {
        let (mut dom, Parts { one, .. }) = page();
        let before = begin(&mut dom, one, Guard);
        dom.in_scope(ScopeId::APP, || {
            one.run(async { tell("never begins") });
            assert_eq!(told(), ["begins", "dropped"]);
        });
        assert!(before.is_canceled());
        let now = begin(&mut dom, one, Guard);
        now.send(()).unwrap();
        testing::settle(&mut dom);
        assert_eq!(told(), ["begins", "goes on"]);
    }

    struct Stops(OneTask);

    impl Drop for Stops {
        fn drop(&mut self) {
            self.0.stop();
            tell("dropped");
        }
    }

    #[test]
    fn work_that_stops_itself_as_it_goes_does_not_stop_the_next_one() {
        let (mut dom, Parts { one, .. }) = page();
        begin(&mut dom, one, Stops(one));
        begin(&mut dom, one, ());
        assert_eq!(told(), ["begins", "dropped", "begins"]);
    }

    #[test]
    fn work_goes_with_its_component_and_may_stop_itself_as_it_goes() {
        let (mut dom, Parts { one, mut shown, .. }) = page();
        begin(&mut dom, one, Stops(one));
        dom.in_scope(ScopeId::APP, || one.stop());
        assert_eq!(told(), ["begins", "dropped"]);

        begin(&mut dom, one, Stops(one));
        dom.in_scope(ScopeId::ROOT, || shown.set(false));
        testing::settle(&mut dom);
        assert_eq!(told(), ["begins", "dropped"]);
    }

    #[test]
    fn work_that_starts_the_next_one_or_stops_itself_takes_no_other_step() {
        let (mut dom, Parts { one, .. }) = page();
        let waits = |act: fn(OneTask)| async move {
            let _guard = Guard;
            act(one);
            tell("acted");
            pending::<()>().await;
        };
        dom.in_scope(ScopeId::APP, || {
            one.run(waits(|one| one.run(async { tell("next") })));
        });
        testing::settle(&mut dom);
        assert_eq!(told(), ["acted", "dropped", "next"]);

        dom.in_scope(ScopeId::APP, || one.run(waits(OneTask::stop)));
        testing::settle(&mut dom);
        assert_eq!(told(), ["acted", "dropped"]);
    }

    /// Dioxus cancels a task here too, but puts another one in its place at once.
    #[test]
    fn asking_again_as_the_answer_comes_does_not_hang_the_app() {
        #[derive(Clone, Copy)]
        struct Asks {
            resource: Resource<()>,
            future: UseFuture,
            changed: Signal<u32>,
            other: OneTask,
        }

        thread_local! {
            static ASKS: Cell<Option<Asks>> = const { Cell::new(None) };
            static OPEN: RefCell<Vec<oneshot::Sender<()>>> = const { RefCell::new(Vec::new()) };
        }

        fn ask() -> impl Future<Output = ()> {
            let (answer, waiting) = oneshot::channel();
            OPEN.with_borrow_mut(|open| open.push(answer));
            async move { waiting.await.unwrap_or_default() }
        }

        fn app() -> Element {
            let changed = use_signal(|| 0);
            let other = use_one_task();
            let resource = use_resource(move || {
                changed();
                ask()
            });
            let future = use_future(ask);
            use_hook(|| {
                ASKS.set(Some(Asks {
                    resource,
                    future,
                    changed,
                    other,
                }))
            });
            rsx! {}
        }

        testing::comes_back(|| {
            let again: [fn(Asks); 3] = [
                |mut asks| asks.other.run(async move { asks.resource.restart() }),
                |mut asks| asks.other.run(async move { asks.future.restart() }),
                |mut asks| asks.changed += 1,
            ];
            for again in again {
                let mut dom = VirtualDom::new(app);
                dom.rebuild_in_place();
                testing::settle(&mut dom);
                let before = OPEN.take();
                assert_eq!(before.len(), 2);
                dom.in_scope(ScopeId::APP, || again(ASKS.get().unwrap()));
                for answer in before {
                    answer.send(()).unwrap();
                }
                testing::settle(&mut dom);
                assert_eq!(OPEN.take().len(), 1);
            }
        });
    }
}
