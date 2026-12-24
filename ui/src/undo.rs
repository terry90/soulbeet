//! Actions that can be taken back for five seconds.
//!
//! The host keeps every open action by key with its own deadline, so leaving a page or replacing
//! the visible notice never extends, repeats or loses one.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::html::geometry::{euclid::Point2D, PixelsRect, PixelsSize};
use dioxus::prelude::*;
use futures::future::{join_all, select, FutureExt, Shared};

use crate::sleep_ms;

pub const UNDO_MS: u64 = 5_000;

/// How long closing the app or signing out waits for what is still open.
pub const LEAVE_MS: u32 = 2_000;

/// How long the place of a notice takes no press after the notice has gone, so that a press meant
/// for Undo cannot reach what lies behind it.
pub const UNDO_REST_MS: u32 = 500;

/// A clock that never jumps when the wall clock is corrected.
#[cfg(target_arch = "wasm32")]
pub fn monotonic_ms() -> u64 {
    web_sys::window()
        .and_then(|w| w.performance())
        .map_or(0, |p| p.now() as u64)
}

/// A clock that never jumps when the wall clock is corrected.
#[cfg(not(target_arch = "wasm32"))]
pub fn monotonic_ms() -> u64 {
    static START: std::sync::LazyLock<std::time::Instant> =
        std::sync::LazyLock::new(std::time::Instant::now);
    let start = *START;
    tokio::time::Instant::now()
        .into_std()
        .saturating_duration_since(start)
        .as_millis() as u64
}

/// What the listener sees of an open action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoNotice {
    pub key: String,
    pub message: String,
    /// The song the message names, if it names one.
    pub name: String,
    /// On the clock of [`monotonic_ms`].
    pub deadline_ms: u64,
}

/// A message around the name of a song, which is what gets shorter where the room ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NamedMessage<'a> {
    pub before: &'a str,
    pub open: &'a str,
    pub name: &'a str,
    pub close: &'a str,
    pub after: &'a str,
}

impl UndoNotice {
    /// The name with its quotation marks and the words on both sides. None if words can only be
    /// cut behind the name anyway.
    pub(crate) fn named(&self) -> Option<NamedMessage<'_>> {
        const MARKS: [char; 5] = ['“', '”', '„', '«', '»'];
        let (before, after) = self.message.split_once(&self.name)?;
        let open = before.rfind(MARKS).unwrap_or(before.len());
        let close = after.find(MARKS).map_or(0, |at| {
            at + after[at..].chars().next().map_or(0, char::len_utf8)
        });
        let named = NamedMessage {
            before: &before[..open],
            open: &before[open..],
            name: &self.name,
            close: &after[..close],
            after: &after[close..],
        };
        (!self.name.is_empty() && !named.after.is_empty()).then_some(named)
    }

    /// How much of the five seconds is gone, for a rail that starts in the middle.
    pub fn elapsed_ms(&self, now: u64) -> u64 {
        UNDO_MS - self.deadline_ms.saturating_sub(now).min(UNDO_MS)
    }
}

/// The open actions, oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoStack(Vec<(UndoNotice, Option<&'static str>)>);

impl UndoStack {
    /// Opens an action and returns the keys that have to be committed first: an earlier one with
    /// the same key, and for one that stands `alone` the rest of its group.
    pub fn open(
        &mut self,
        key: String,
        message: String,
        name: String,
        group: Option<&'static str>,
        alone: bool,
        now: u64,
    ) -> Vec<String> {
        let displaced =
            self.drain_where(|notice, other| notice.key == key || (alone && other == group));
        let deadline_ms = now + UNDO_MS;
        self.0.push((
            UndoNotice {
                key,
                message,
                name,
                deadline_ms,
            },
            group,
        ));
        displaced
    }

    /// Takes an action back. False once its deadline has passed, even if its timer is late.
    pub fn undo(&mut self, key: &str, now: u64) -> bool {
        let Some(at) = self
            .0
            .iter()
            .position(|(n, _)| n.key == key && now < n.deadline_ms)
        else {
            return false;
        };
        self.0.remove(at);
        true
    }

    /// Closes the action. False if it is no longer open.
    pub fn close(&mut self, key: &str) -> bool {
        !self.drain_where(|notice, _| notice.key == key).is_empty()
    }

    pub fn close_all(&mut self) -> Vec<String> {
        self.drain_where(|_, _| true)
    }

    /// The newest open action.
    pub fn latest(&self) -> Option<&UndoNotice> {
        self.0.last().map(|(notice, _)| notice)
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    pub fn find(&self, key: &str) -> Option<&UndoNotice> {
        self.0.iter().map(|(notice, _)| notice).find(|notice| notice.key == key)
    }

    fn drain_where(
        &mut self,
        mut matches: impl FnMut(&UndoNotice, Option<&'static str>) -> bool,
    ) -> Vec<String> {
        let mut closed = Vec::new();
        self.0.retain(|(notice, group)| {
            let hit = matches(notice, *group);
            if hit {
                closed.push(notice.key.clone());
            }
            !hit
        });
        closed
    }
}

/// Where the notice stands. A later one lies in front of the ones before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum UndoPlace {
    Page,
    Drawer,
    NowPlaying,
}

type Work = Pin<Box<dyn Future<Output = ()>>>;

/// What a notice with a second row says: a sentence around a song title, above a link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoWarning {
    pub before: String,
    /// The only part that may be shortened.
    pub title: String,
    pub after: String,
    pub link: String,
}

/// One action and what happens to it. Exactly one of `undo`, `commit` and `leave` runs, once.
pub struct UndoOffer {
    key: String,
    message: String,
    name: String,
    warning: Option<UndoWarning>,
    group: Option<&'static str>,
    alone: bool,
    undo: Box<dyn FnOnce()>,
    commit: Box<dyn FnOnce() -> Work>,
    leave: Option<Box<dyn FnOnce() -> Work>>,
}

impl UndoOffer {
    pub fn new(key: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            message: message.into(),
            name: String::new(),
            warning: None,
            group: None,
            alone: false,
            undo: Box::new(|| {}),
            commit: Box::new(|| Box::pin(async {})),
            leave: None,
        }
    }

    /// The song that the message names.
    pub fn naming(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// Replaces the plain message in the notice, not in what is read aloud.
    pub fn warning(mut self, warning: UndoWarning) -> Self {
        self.warning = Some(warning);
        self
    }

    /// Actions that lose their meaning together, see [`UndoHost::withdraw_group`].
    pub fn group(mut self, group: &'static str) -> Self {
        self.group = Some(group);
        self
    }

    /// Commits whatever else is open in the group at once.
    pub fn alone(mut self) -> Self {
        self.alone = true;
        self
    }

    pub fn on_undo(mut self, undo: impl FnOnce() + 'static) -> Self {
        self.undo = Box::new(undo);
        self
    }

    /// Runs when the deadline passes, and is awaited by [`UndoHost::flush`].
    pub fn on_commit<F: Future<Output = ()> + 'static>(
        mut self,
        commit: impl FnOnce() -> F + 'static,
    ) -> Self {
        self.commit = Box::new(move || Box::pin(commit()));
        self
    }

    /// Replaces `on_commit` when the app closes. The closure itself always runs, its future only
    /// where the client can still wait, see [`UndoHost::leave`].
    pub fn on_leave<F: Future<Output = ()> + 'static>(
        mut self,
        leave: impl FnOnce() -> F + 'static,
    ) -> Self {
        self.leave = Some(Box::new(move || Box::pin(leave())));
        self
    }
}

/// Holds the open actions. Put it above everything that changes with the page.
#[derive(Clone, Copy, PartialEq)]
pub struct UndoHost {
    stack: Signal<UndoStack>,
    offers: CopyValue<HashMap<String, UndoOffer>>,
    running: CopyValue<Vec<Shared<Work>>>,
    settle: Callback<Vec<String>>,
    watch: Callback<UndoNotice>,
    places: Signal<Vec<UndoPlace>>,
    kept_free: CopyValue<Option<Rc<MountedData>>>,
    /// Where a notice stands that a message has to stay below, in the window.
    stands: Signal<Option<(UndoPlace, PixelsRect)>>,
    /// The notice that went less than [`UNDO_REST_MS`] ago.
    gone: Signal<Option<UndoNotice>>,
    rest: Callback<UndoNotice>,
    height: Signal<f64>,
}

/// Room between the notice and what it must not hide.
const APART: f64 = 8.0;

/// How much of `free` a notice hides that stands at `notice` and leaves less than `APART` beside it.
fn hides(notice: PixelsRect, free: PixelsRect) -> f64 {
    notice.inflate(APART, APART).intersection(&free).map_or(0.0, |over| over.height())
}

/// Creates the host and hands it to everything below. The client calls [`UndoHost::leave`] when it
/// closes.
pub fn use_undo_host() -> UndoHost {
    let mut stack = use_signal(UndoStack::default);
    let mut offers = use_hook(|| CopyValue::new(HashMap::<String, UndoOffer>::new()));
    let mut running = use_hook(|| CopyValue::new(Vec::<Shared<Work>>::new()));

    // Callbacks run in this scope, so neither a timer nor a commit ends with the page that asked.
    let settle = use_callback(move |keys: Vec<String>| {
        for key in keys {
            let Some(offer) = offers.write().remove(&key) else {
                continue;
            };
            let work = (offer.commit)().shared();
            running.write().push(work.clone());
            spawn(async move {
                work.clone().await;
                running.write().retain(|other| !other.ptr_eq(&work));
            });
        }
    });
    let mut gone = use_signal(|| None::<UndoNotice>);
    let rest = use_callback(move |notice: UndoNotice| {
        gone.set(Some(notice.clone()));
        spawn(async move {
            sleep_ms(UNDO_REST_MS).await;
            if gone.peek().as_ref() == Some(&notice) {
                gone.set(None);
            }
        });
    });
    let watch = use_callback(move |notice: UndoNotice| {
        spawn(async move {
            // Timers may fire a little early against the monotonic clock.
            for _ in 0..3 {
                let left = notice.deadline_ms.saturating_sub(monotonic_ms());
                if left == 0 {
                    break;
                }
                sleep_ms(left.min(UNDO_MS) as u32).await;
            }
            let still_open = stack.peek().0.iter().any(|(open, _)| *open == notice);
            if still_open {
                if stack.peek().latest() == Some(&notice) {
                    rest.call(notice.clone());
                }
                stack.write().close(&notice.key);
                settle.call(vec![notice.key]);
            }
        });
    });

    let places = use_signal(Vec::new);
    let kept_free = use_hook(|| CopyValue::new(None));
    let stands = use_signal(|| None);
    let height = use_signal(|| 0.0);
    use_context_provider(|| UndoHost {
        stack,
        offers,
        running,
        settle,
        watch,
        places,
        kept_free,
        stands,
        gone,
        rest,
        height,
    })
}

pub fn use_undo() -> UndoHost {
    use_context::<UndoHost>()
}

impl UndoHost {
    pub fn offer(mut self, offer: UndoOffer) {
        let key = offer.key.clone();
        let displaced = self.stack.write().open(
            key.clone(),
            offer.message.clone(),
            offer.name.clone(),
            offer.group,
            offer.alone,
            monotonic_ms(),
        );
        self.settle.call(displaced);
        self.offers.write().insert(key, offer);
        let notice = self.stack.peek().latest().cloned();
        if let Some(notice) = notice {
            self.watch.call(notice);
        }
    }

    /// Takes the action back. After the deadline this only commits what the timer still holds.
    pub fn undo(mut self, key: &str) -> bool {
        if !self.stack.peek().is_open(key) {
            return false;
        }
        self.leave_place(key);
        let in_time = self.stack.write().undo(key, monotonic_ms());
        if !in_time {
            self.commit(key);
            return false;
        }
        let offer = self.offers.write().remove(key);
        if let Some(offer) = offer {
            (offer.undo)();
        }
        in_time
    }

    /// Takes back what the visible notice is about.
    pub fn undo_latest(self) -> bool {
        let key = self.stack.peek().latest().map(|notice| notice.key.clone());
        key.is_some_and(|key| self.undo(&key))
    }

    fn leave_place(self, key: &str) {
        let shown = self.stack.peek().latest().filter(|n| n.key == key).cloned();
        if let Some(notice) = shown {
            self.rest.call(notice);
        }
    }

    /// Ends the five seconds now.
    pub fn commit(mut self, key: &str) {
        if self.stack.peek().is_open(key) {
            self.leave_place(key);
            self.stack.write().close(key);
            self.settle.call(vec![key.to_string()]);
        }
    }

    /// Drops an action that lost its meaning: neither taken back nor committed.
    pub fn withdraw(self, key: &str) {
        self.withdraw_where(|notice, _| notice.key == key);
    }

    pub fn withdraw_group(self, group: &'static str) {
        self.withdraw_where(|_, other| other == Some(group));
    }

    /// For a change of account: what one listener pressed is never sent for the next one.
    pub fn withdraw_all(self) {
        self.withdraw_where(|_, _| true);
    }

    fn withdraw_where(mut self, matches: impl Fn(&UndoNotice, Option<&'static str>) -> bool) {
        if !self.stack.peek().0.iter().any(|(notice, group)| matches(notice, *group)) {
            return;
        }
        let shown = self.stack.peek().latest().cloned();
        let keys = self.stack.write().drain_where(matches);
        if let Some(notice) = shown.filter(|notice| keys.contains(&notice.key)) {
            self.rest.call(notice);
        }
        let mut offers = self.offers.write();
        for key in keys {
            offers.remove(&key);
        }
    }

    /// Commits everything and waits for it, also for what was already on its way, but never longer
    /// than [`LEAVE_MS`].
    pub async fn flush(mut self) {
        let keys = self.stack.write().close_all();
        self.settle.call(keys);
        let running = join_all(self.running.peek().clone());
        select(running, Box::pin(sleep_ms(LEAVE_MS))).await;
    }

    /// The app closes: hands over whatever is still open. The future is what is left to wait for.
    pub fn leave(mut self) -> impl Future<Output = ()> {
        let keys = self
            .stack
            .try_write()
            .map(|mut stack| stack.close_all())
            .unwrap_or_default();
        let mut offers = self.offers;
        let work: Vec<Work> = keys
            .iter()
            .filter_map(|key| offers.write().remove(key)?.leave)
            .map(|leave| leave())
            .collect();
        async move {
            select(join_all(work), Box::pin(sleep_ms(LEAVE_MS))).await;
        }
    }

    /// The newest open action. Reading it subscribes the component.
    pub fn latest(self) -> Option<UndoNotice> {
        self.stack.read().latest().cloned()
    }

    /// The notice whose place is still at rest. Reading it subscribes the component.
    pub fn gone(self) -> Option<UndoNotice> {
        (self.gone)()
    }

    pub fn is_open(self, key: &str) -> bool {
        self.stack.read().is_open(key)
    }

    /// An open action behind the newest one too, for another window. Does not subscribe.
    pub fn peek(self, key: &str) -> Option<UndoNotice> {
        self.stack.peek().find(key).cloned()
    }

    /// How high the tallest notice was. It never gets less, so that a list with room for it at its
    /// end stays where it is when the notice goes.
    pub fn height(self) -> f64 {
        (self.height)()
    }

    pub(crate) fn measured(mut self, height: f64) {
        if height > *self.height.peek() {
            self.height.set(height);
        }
    }

    pub(crate) fn warning(self, key: &str) -> Option<UndoWarning> {
        self.offers.peek().get(key)?.warning.clone()
    }

    /// The place in front, where the notice is shown.
    pub fn place(self) -> Option<UndoPlace> {
        self.places.read().iter().max().copied()
    }

    /// Names what the notice of the page may not cover: it stands under the title bar when it would,
    /// unless it hides as much there. `None` when that is gone.
    pub(crate) fn keep_free(mut self, place: Option<Rc<MountedData>>) {
        if let Ok(mut kept_free) = self.kept_free.try_write() {
            *kept_free = place;
        }
    }

    /// The place under the title bar, when a notice of the page belongs there: low it hides more of
    /// what has to stay free. It begins at the first mark there and ends at the second one low.
    pub(crate) async fn stands_high(self, notice: Rc<MountedData>, marks: [Rc<MountedData>; 2]) -> Option<PixelsRect> {
        let free = self.kept_free.peek().clone()?;
        let [high, low] = marks;
        // The notice still moves while it comes, so only its height counts.
        let (Ok(notice), Ok(high), Ok(low), Ok(free)) = (
            notice.get_client_rect().await,
            high.get_client_rect().await,
            low.get_client_rect().await,
            free.get_client_rect().await,
        ) else {
            return None;
        };
        let at = |mark: PixelsRect, y: f64| {
            PixelsRect::new(Point2D::new(mark.min_x(), y), PixelsSize::new(mark.width(), notice.height()))
        };
        let (high, low) = (at(high, high.min_y()), at(low, low.min_y() - notice.height()));
        (hides(high, free) < hides(low, free)).then_some(high)
    }

    /// Where the notice stands in the full player or under the title bar. A message stands below it.
    pub(crate) fn stands(self) -> Option<PixelsRect> {
        (self.stands)().map(|(_, stands)| stands)
    }

    /// Only the place that told where it stands can take that back.
    pub(crate) fn set_stands(mut self, place: UndoPlace, stands: Option<PixelsRect>) {
        let Ok(before) = self.stands.try_peek().map(|now| *now) else {
            return;
        };
        let now = match stands {
            Some(stands) => Some((place, stands)),
            None => before.filter(|(of, _)| *of != place),
        };
        if now != before {
            self.stands.set(now);
        }
    }

    pub(crate) fn enter(mut self, place: UndoPlace) {
        self.places.write().push(place);
    }

    pub(crate) fn exit(mut self, place: UndoPlace) {
        let Ok(mut places) = self.places.try_write() else {
            return;
        };
        if let Some(at) = places.iter().position(|other| *other == place) {
            places.remove(at);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    fn open(stack: &mut UndoStack, key: &str, group: Option<&'static str>, now: u64) -> Vec<String> {
        stack.open(key.into(), format!("Removed {key}"), key.into(), group, group.is_some(), now)
    }

    #[test]
    fn newest_is_shown_while_older_deadlines_run_on() {
        let mut stack = UndoStack::default();
        assert!(open(&mut stack, "a", None, 1_000).is_empty());
        assert!(open(&mut stack, "b", None, 3_000).is_empty());
        let shown = stack.latest().unwrap();
        assert_eq!((shown.key.as_str(), shown.elapsed_ms(4_000)), ("b", 1_000));

        assert!(stack.undo("b", 4_000));
        let shown = stack.latest().unwrap();
        assert_eq!((shown.key.as_str(), shown.elapsed_ms(4_000)), ("a", 3_000));
        assert!(!stack.undo("a", 6_000), "the deadline of a did not move");
        assert!(stack.is_open("a"), "a late click leaves the commit to the timer");
    }

    #[test]
    fn a_notice_leaves_eight_pixels_beside_what_stays_free() {
        let at = |y, height| PixelsRect::new(Point2D::new(16.0, y), PixelsSize::new(300.0, height));
        let notice = at(64.0, 48.0);
        assert_eq!(hides(notice, at(120.0, 36.0)), 0.0);
        assert_eq!(hides(notice, at(112.0, 36.0)), 8.0);
        assert_eq!(hides(notice, at(80.0, 36.0)), 36.0);
        let beside = PixelsRect::new(Point2D::new(330.0, 64.0), PixelsSize::new(200.0, 36.0));
        assert_eq!(hides(notice, beside), 0.0);
    }

    /// An element that stands still.
    struct Stands(PixelsRect);

    impl dioxus::html::RenderedElementBacking for Stands {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn get_client_rect(&self) -> Pin<Box<dyn Future<Output = dioxus::html::MountedResult<PixelsRect>>>> {
            let stands = self.0;
            Box::pin(async move { Ok(stands) })
        }
    }

    #[test]
    fn a_message_learns_where_undo_stands_under_the_title_bar() {
        let mut dom = VirtualDom::new(|| {
            use_undo_host();
            rsx! {}
        });
        dom.rebuild_in_place();
        dom.in_scope(ScopeId::APP, || {
            let host = consume_context::<UndoHost>();
            let at = |x, y, width, height| PixelsRect::new(Point2D::new(x, y), PixelsSize::new(width, height));
            let shown = |rect| Rc::new(MountedData::new(Stands(rect)));
            // The marks have no height. The notice still moves while it comes.
            let ask = |free: Option<PixelsRect>| {
                host.keep_free(free.map(shown));
                let marks = [shown(at(14.0, 64.0, 292.0, 0.0)), shown(at(14.0, 480.0, 292.0, 0.0))];
                futures::executor::block_on(host.stands_high(shown(at(14.0, 700.0, 292.0, 48.0)), marks))
            };
            assert_eq!(ask(None), None, "nothing to keep free");
            assert_eq!(ask(Some(at(16.0, 300.0, 288.0, 48.0))), None, "free where it stands low");
            let high = at(14.0, 64.0, 292.0, 48.0);
            assert_eq!(ask(Some(at(16.0, 440.0, 288.0, 48.0))), Some(high));

            let player = at(20.0, 90.0, 280.0, 48.0);
            host.set_stands(UndoPlace::Page, Some(high));
            assert_eq!(host.stands(), Some(high));
            host.set_stands(UndoPlace::NowPlaying, Some(player));
            host.set_stands(UndoPlace::Page, None);
            assert_eq!(host.stands(), Some(player), "the page behind the player has no say");
            host.set_stands(UndoPlace::NowPlaying, None);
            assert_eq!(host.stands(), None);
        });
    }

    #[test]
    fn a_group_and_a_repeated_key_hand_the_older_action_back() {
        let mut stack = UndoStack::default();
        open(&mut stack, "queue", None, 0);
        open(&mut stack, "drop-1", Some("drop"), 0);
        assert_eq!(open(&mut stack, "drop-2", Some("drop"), 10), ["drop-1"]);
        assert_eq!(open(&mut stack, "queue", None, 20), ["queue"]);
        assert_eq!(stack.close_all(), ["drop-2", "queue"]);
    }

    #[test]
    fn a_message_is_only_cut_in_the_name_of_the_song() {
        let parts = |message: &str, name: &str| {
            let notice = UndoNotice {
                key: String::new(),
                message: message.into(),
                name: name.into(),
                deadline_ms: 0,
            };
            let named = notice.named();
            named.map(|m| [m.before, m.open, m.name, m.close, m.after].map(str::to_string))
        };
        assert_eq!(parts("Cold Frame entfernt", "Cold Frame").unwrap(), ["", "", "Cold Frame", "", " entfernt"]);
        assert_eq!(
            parts("Suppression de « Cold Frame » de la bibliothèque", "Cold Frame").unwrap(),
            ["Suppression de ", "« ", "Cold Frame", " »", " de la bibliothèque"],
        );
        // The end of these is the name.
        assert_eq!(parts("Removed Cold Frame", "Cold Frame"), None);
        assert_eq!(parts("Dropped “Cold Frame”", "Cold Frame"), None);
        assert_eq!(parts("3 Titel entfernt", ""), None);
    }

    pub(crate) type Log = Rc<RefCell<Vec<String>>>;

    fn logged(log: &Log, key: &str) -> UndoOffer {
        let (undo, commit, leave) = (log.clone(), log.clone(), log.clone());
        let (a, b, c) = (key.to_string(), key.to_string(), key.to_string());
        UndoOffer::new(key, format!("Removed {key}"))
            .on_undo(move || undo.borrow_mut().push(format!("undo {a}")))
            .on_commit(move || async move {
                commit.borrow_mut().push(format!("send {b}"));
                sleep_ms(300).await;
                commit.borrow_mut().push(format!("sent {b}"));
            })
            .on_leave(move || {
                leave.borrow_mut().push(format!("leave {c}"));
                async move {
                    sleep_ms(300).await;
                    leave.borrow_mut().push(format!("left {c}"));
                }
            })
    }

    /// Runs `script` against a host whose pages come and go, on a clock that only the test moves.
    pub(crate) fn with_host<F: Future<Output = ()> + 'static>(
        script: impl FnOnce(UndoHost, Log, Signal<bool>) -> F + 'static,
    ) -> Vec<String> {
        #[component]
        fn Page() -> Element {
            rsx! { "page" }
        }
        type Script = Rc<RefCell<Option<Box<dyn FnOnce(UndoHost, Signal<bool>) -> Work>>>>;
        type Done = Rc<RefCell<Option<futures::channel::oneshot::Sender<()>>>>;

        let log = Log::default();
        let seen = log.clone();
        let run: Script = Rc::new(RefCell::new(Some(Box::new(move |host, page| {
            Box::pin(script(host, seen, page)) as Work
        }))));
        let (done, mut finished) = futures::channel::oneshot::channel::<()>();
        let done = Rc::new(RefCell::new(Some(done)));

        monotonic_ms();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap();
        runtime.block_on(async move {
            let mut dom = VirtualDom::new_with_props(
                |(script, done): (Script, Done)| {
                    let host = use_undo_host();
                    let page = use_signal(|| true);
                    use_hook(|| {
                        let script = script.borrow_mut().take().unwrap();
                        let done = done.borrow_mut().take().unwrap();
                        spawn(async move {
                            script(host, page).await;
                            let _ = done.send(());
                        });
                    });
                    rsx! { if page() { Page {} } }
                },
                (run, done),
            );
            dom.rebuild_in_place();
            loop {
                tokio::select! {
                    _ = &mut finished => break,
                    () = dom.wait_for_work() => {}
                }
                dom.render_immediate(&mut dioxus::core::NoOpMutations);
            }
        });
        log.take()
    }

    #[test]
    fn undo_in_time_sends_nothing_and_a_late_click_changes_nothing() {
        let log = with_host(|host, log, _| async move {
            host.offer(logged(&log, "a"));
            sleep_ms(4_900).await;
            assert!(host.undo("a"));
            assert!(!host.undo("a"));
            sleep_ms(6_000).await;

            host.offer(logged(&log, "b"));
            sleep_ms(5_400).await;
            assert!(!host.undo("b"));
        });
        assert_eq!(log, ["undo a", "send b", "sent b"]);
    }

    #[test]
    fn independent_actions_keep_their_own_deadline() {
        let log = with_host(|host, log, _| async move {
            host.offer(logged(&log, "a"));
            sleep_ms(2_000).await;
            host.offer(logged(&log, "b"));
            assert_eq!(host.latest().unwrap().key, "b");
            sleep_ms(3_100).await;
            assert!(!host.is_open("a"));
            assert!(host.undo("b"));
            sleep_ms(1_000).await;
        });
        assert_eq!(log, ["send a", "undo b", "sent a"]);
    }

    #[test]
    fn the_next_action_of_a_group_commits_the_first_at_once() {
        let log = with_host(|host, log, _| async move {
            host.offer(logged(&log, "drop-1").group("drop").alone());
            sleep_ms(100).await;
            host.offer(logged(&log, "drop-2").group("drop").alone());
            sleep_ms(400).await;
            assert!(host.undo("drop-2"));
        });
        assert_eq!(log, ["send drop-1", "sent drop-1", "undo drop-2"]);
    }

    #[test]
    fn changing_the_page_neither_loses_nor_repeats_an_action() {
        let log = with_host(|host, log, mut page| async move {
            host.offer(logged(&log, "a"));
            sleep_ms(1_000).await;
            page.set(false);
            sleep_ms(2_000).await;
            page.set(true);
            assert_eq!(host.latest().unwrap().elapsed_ms(monotonic_ms()), 3_000);
            sleep_ms(4_000).await;
        });
        assert_eq!(log, ["send a", "sent a"]);
    }

    #[test]
    fn signing_out_waits_for_open_actions_and_for_those_on_their_way() {
        let log = with_host(|host, log, _| async move {
            host.offer(logged(&log, "a"));
            sleep_ms(4_900).await;
            host.offer(logged(&log, "b"));
            sleep_ms(150).await;
            host.flush().await;
            log.borrow_mut().push("signed out".into());
            sleep_ms(6_000).await;
        });
        assert_eq!(log, ["send a", "send b", "sent a", "sent b", "signed out"]);
    }

    #[test]
    fn closing_the_window_hands_over_only_what_is_still_open() {
        let log = with_host(|host, log, _| async move {
            host.offer(logged(&log, "a"));
            host.offer(logged(&log, "b"));
            assert!(host.undo("a"));
            host.leave().await;
            host.leave().await;
            sleep_ms(6_000).await;
        });
        assert_eq!(log, ["undo a", "leave b", "left b"]);
    }

    #[test]
    fn closing_and_signing_out_never_wait_longer_than_two_seconds() {
        let silent = |log: &Log| {
            let (commit, leave) = (log.clone(), log.clone());
            UndoOffer::new("silent", "Removed")
                .on_commit(move || async move {
                    sleep_ms(60_000).await;
                    commit.borrow_mut().push("answered".into());
                })
                .on_leave(move || async move {
                    sleep_ms(60_000).await;
                    leave.borrow_mut().push("answered".into());
                })
        };
        let log = with_host(move |host, log, _| async move {
            for signing_out in [true, false] {
                host.offer(silent(&log));
                let start = monotonic_ms();
                if signing_out {
                    host.flush().await;
                } else {
                    host.leave().await;
                }
                assert_eq!(monotonic_ms() - start, u64::from(LEAVE_MS));
                assert!(host.latest().is_none());
            }
        });
        assert!(log.is_empty());
    }

    #[test]
    fn a_withdrawn_action_disappears_without_a_word() {
        let log = with_host(|host, log, _| async move {
            host.offer(logged(&log, "a").group("queue"));
            host.offer(logged(&log, "b").group("queue"));
            assert!(host.is_open("a"));
            host.withdraw_group("queue");
            assert!(host.latest().is_none());
            assert!(!host.undo("a") && !host.undo("b"));
            sleep_ms(6_000).await;
        });
        assert!(log.is_empty());
    }

    #[test]
    fn withdrawing_one_action_leaves_the_others_and_withdrawing_all_leaves_none() {
        let log = with_host(|host, log, _| async move {
            for key in ["a", "b", "c"] {
                host.offer(logged(&log, key).group("ratings"));
            }
            host.withdraw("c");
            host.withdraw("not there");
            assert_eq!(host.latest().unwrap().key, "b", "the one before it is shown again");
            assert_eq!(host.gone().unwrap().key, "c", "its place takes no press for a moment");
            host.withdraw("a");
            sleep_ms(6_000).await;
            host.offer(logged(&log, "d"));
            host.offer(logged(&log, "e").group("queue"));
            host.withdraw_all();
            assert!(host.latest().is_none());
            host.leave().await;
            sleep_ms(6_000).await;
        });
        assert_eq!(log, ["send b", "sent b"]);
    }
}
