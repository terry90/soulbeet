use dioxus::html::geometry::PixelsRect;
use dioxus::prelude::*;

use crate::{sleep_ms, use_i18n, IconCheck, PlayerCommand, Translator, UndoHost};

#[derive(Clone, Debug, PartialEq)]
enum Message {
    Status(String),
    Disconnected,
    Confirmation(String),
    Queue { next: bool, count: u64 },
}

impl Message {
    fn queue(command: &PlayerCommand) -> Option<Self> {
        use PlayerCommand::*;
        let tracks = match command {
            EnqueueNext(track) | EnqueueLast(track) => std::slice::from_ref(track),
            EnqueueNextBatch(tracks) | EnqueueLastBatch(tracks) => tracks.as_slice(),
            _ => return None,
        };
        let count = tracks
            .iter()
            .filter(|track| !track.id.trim().is_empty())
            .count() as u64;
        (count > 0).then_some(Self::Queue {
            next: matches!(command, EnqueueNext(_) | EnqueueNextBatch(_)),
            count,
        })
    }

    fn label(&self, t: Translator) -> String {
        match self {
            Self::Queue {
                next: true,
                count: 1,
            } => t.share_playing_next_single().into(),
            Self::Queue {
                next: false,
                count: 1,
            } => t.share_added_queue_single().into(),
            Self::Queue { next: true, count } => t.share_added_n_up_next(*count),
            Self::Queue { next: false, count } => t.share_added_n_queue(*count),
            Self::Disconnected => t.android_connect_disconnected_msg().into(),
            Self::Status(text) | Self::Confirmation(text) => text.clone(),
        }
    }

    fn is_confirmation(&self) -> bool {
        matches!(self, Self::Confirmation(_) | Self::Queue { .. })
    }

    fn millis(&self) -> u32 {
        match self {
            Self::Confirmation(_) | Self::Queue { .. } => 1800,
            Self::Disconnected => 3000,
            // Long enough to read a reason, too.
            Self::Status(text) => (text.chars().count() as u32 * 55).clamp(3000, 8000),
        }
    }
}

/// One slot per player. A new action replaces the previous message, even if its label is identical.
#[derive(Clone, Copy, PartialEq)]
pub struct Notices {
    slot: Signal<(u64, Option<Message>)>,
    dialogs: Signal<Vec<String>>,
}

pub fn use_notices() -> Notices {
    let slot = use_signal(|| (0, None));
    let dialogs = use_signal(Vec::new);
    let notices = use_context_provider(|| Notices { slot, dialogs });
    // The timer belongs to the player, so transferring a notice to another dialog
    // neither starts a second timer nor extends its lifetime.
    use_resource(move || async move {
        let (id, message) = slot();
        if let Some(message) = message {
            sleep_ms(message.millis()).await;
            notices.expire(id);
        }
    });
    notices
}

impl Notices {
    /// The player can be gone, as when an answer comes after signing out.
    fn post(mut self, message: Message) {
        let Ok(mut slot) = self.slot.try_write() else {
            return;
        };
        slot.0 = slot.0.wrapping_add(1);
        slot.1 = Some(message);
    }

    pub fn show(self, text: String) {
        self.post(Message::Status(text));
    }

    /// News nobody waits for. It never takes the place of a message that is still read.
    pub fn mention(self, text: String) {
        if self.slot.peek().1.as_ref().is_none_or(Message::is_confirmation) {
            self.show(text);
        }
    }
    pub fn confirm(self, text: String) {
        self.post(Message::Confirmation(text));
    }

    pub(crate) fn queue_action(self, command: &PlayerCommand) {
        if let Some(message) = Message::queue(command) {
            self.post(message);
        }
    }

    /// Keep a late Connect reply from replacing newer feedback or crossing a sign-out.
    pub fn pending_queue(self, next: bool, count: usize) -> impl FnOnce(bool) {
        self.clear();
        let id = self.slot.peek().0;
        move |sent| {
            if self.slot.peek().0 == id {
                self.post(if sent {
                    Message::Queue {
                        next,
                        count: count as u64,
                    }
                } else {
                    Message::Disconnected
                });
            }
        }
    }

    pub fn clear(mut self) {
        let mut slot = self.slot.write();
        slot.0 = slot.0.wrapping_add(1);
        slot.1 = None;
    }

    pub fn clear_confirmation(self) {
        let clear = self
            .slot
            .peek()
            .1
            .as_ref()
            .is_none_or(Message::is_confirmation);
        if clear {
            self.clear();
        }
    }

    pub(super) fn open_dialog(mut self, id: String) {
        self.dialogs.write().push(id);
    }

    pub(super) fn close_dialog(mut self, id: &str) {
        self.dialogs.write().retain(|open| open != id);
    }

    /// A dialog is open, so nothing outside it can be pressed.
    pub(crate) fn behind_dialog(self) -> bool {
        !self.dialogs.read().is_empty()
    }

    fn expire(mut self, id: u64) {
        if self.slot.peek().0 == id {
            self.slot.write().1 = None;
        }
    }
}

#[component]
pub fn FloatingNotice(notices: Notices, dialog: Option<String>) -> Element {
    let t = use_i18n();
    let undo = use_hook(try_consume_context::<UndoHost>);
    let mut stands = use_hook(|| CopyValue::new((0u64, None::<PixelsRect>)));
    // A native modal makes everything outside it inert, including live regions.
    if notices.dialogs.read().last() != dialog.as_ref() {
        return rsx! {};
    }
    let (id, Some(message)) = (notices.slot)() else {
        return rsx! {};
    };
    let label = message.label(t);
    let confirmation = message.is_confirmation();
    // Below Undo of the full player with the same edges, and it stays there also when that has gone.
    let below = undo.filter(|_| dialog.is_none()).and_then(UndoHost::stands);
    let place = {
        let mut stands = stands.write();
        if stands.0 != id {
            *stands = (id, None);
        }
        if below.map(|undo| undo.max_y()) > stands.1.map(|undo| undo.max_y()) {
            stands.1 = below;
        }
        stands.1.map(|undo| {
            let (top, left, width) = (undo.max_y() + 8.0, undo.min_x(), undo.width());
            format!("inset: {top}px auto auto {left}px; width: {width}px; max-width: none; margin: 0;")
        })
    };
    rsx! {
        div {
            key: "{id}",
            id: "soulbeet-notice",
            class: "beet-notice",
            style: place,
            role: "status",
            aria_live: "polite",
            aria_atomic: "true",
            if confirmation {
                span { class: "beet-notice-check", aria_hidden: "true", IconCheck { size: 16 } }
            }
            span { class: "beet-notice-label", "{label}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Locale, PlayerTrack};

    fn track(id: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            ..Default::default()
        }
    }

    /// What is shown after `act`, which runs outside of a component: Dioxus catches a failed
    /// assertion while one is drawn, and the test would pass. Without tokio a notice ends at once.
    fn shown_after(act: impl FnOnce(Notices)) -> String {
        let mut dom = VirtualDom::new(|| rsx! { FloatingNotice { notices: use_notices() } });
        dom.rebuild_in_place();
        dom.in_scope(ScopeId::APP, || act(consume_context()));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn one_queue_confirmation_per_command_including_batches() {
        let t = Translator(Locale::En);
        let label = |cmd| Message::queue(&cmd).map(|message| message.label(t));
        use PlayerCommand::*;
        assert_eq!(
            label(EnqueueNext(track("one"))).as_deref(),
            Some("Playing next")
        );
        assert_eq!(
            label(EnqueueLast(track("one"))).as_deref(),
            Some("Added to queue")
        );
        assert_eq!(
            label(EnqueueNextBatch(vec![track("one"), track("two")])).as_deref(),
            Some("Added 2 tracks up next")
        );
        assert_eq!(
            label(EnqueueLastBatch(vec![track("one"), track(" ")])).as_deref(),
            Some("Added to queue")
        );
        assert_eq!(label(EnqueueLastBatch(vec![])), None);
        assert_eq!(label(EnqueueNext(track(""))), None);
        assert_eq!(label(PlayTrack(track("one"))), None);
    }

    #[test]
    fn a_reason_stays_long_enough_to_be_read() {
        let millis = |text: &str| Message::Status(text.into()).millis();
        assert_eq!(millis("Saved"), 3000);
        assert!(
            millis(
                "Couldn’t remove “Night Drive” from favorites. It is no longer in your library."
            ) > 4000
        );
        assert_eq!(millis(&"a".repeat(900)), 8000);
        assert_eq!(Message::Confirmation("a".repeat(900)).millis(), 1800);
    }

    #[test]
    fn replacement_survives_previous_timer_and_only_one_status_renders() {
        let mut dom = VirtualDom::new(|| {
            let notices = use_notices();
            use_hook(move || {
                notices.confirm("First".into());
                let first = notices.slot.peek().0;
                notices.confirm("Second".into());
                notices.expire(first);
            });
            rsx! { FloatingNotice { notices } }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert_eq!(html.matches("role=\"status\"").count(), 1);
        assert_eq!(html.matches("beet-notice-check").count(), 1);
        assert!(html.contains("Second"));
        assert!(!html.contains("First"));
    }

    #[test]
    fn news_of_its_own_accord_waits_behind_a_message_that_is_read() {
        let shown = |says: fn(Notices)| {
            let mut dom = VirtualDom::new_with_props(
                |says: fn(Notices)| {
                    let notices = use_notices();
                    use_hook(move || says(notices));
                    rsx! { FloatingNotice { notices } }
                },
                says,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let html = shown(|notices| {
            notices.show("Not kept".into());
            notices.mention("Synced".into());
        });
        assert!(html.contains("Not kept") && !html.contains("Synced"), "{html}");
        let html = shown(|notices| {
            notices.confirm("Saved".into());
            notices.mention("Synced".into());
        });
        assert!(html.contains("Synced") && !html.contains("Saved"), "{html}");
    }

    #[test]
    fn an_answer_after_signing_out_is_said_nowhere() {
        thread_local!(static KEPT: std::cell::Cell<Option<Notices>> = const { std::cell::Cell::new(None) });
        #[component]
        fn Player() -> Element {
            KEPT.set(Some(use_notices()));
            rsx! {}
        }
        let mut dom = VirtualDom::new(|| {
            let is_signed_in = use_context_provider(|| Signal::new(true));
            rsx! {
                if is_signed_in() {
                    Player {}
                }
            }
        });
        dom.rebuild_in_place();
        dom.in_scope(ScopeId::APP, || consume_context::<Signal<bool>>().set(false));
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        let notices = KEPT.take().unwrap();
        dom.in_scope(ScopeId::ROOT, || {
            assert!(notices.slot.try_peek().is_err());
            notices.show("Too late".into());
        });
    }

    #[tokio::test]
    async fn opening_the_picker_clears_confirmations_but_preserves_other_messages() {
        let html = shown_after(|notices| {
            notices.queue_action(&PlayerCommand::EnqueueNext(track("one")));
            notices.clear_confirmation();
            assert!(notices.slot.peek().1.is_none());
            notices.show("Connection lost".into());
            notices.clear_confirmation();
        });
        assert!(html.contains("Connection lost"));
        assert!(!html.contains("beet-notice-check"));
    }

    #[tokio::test]
    async fn only_a_current_successful_remote_send_shows_a_check() {
        let html = shown_after(|notices| {
            let sent = notices.pending_queue(false, 1);
            assert!(notices.slot.peek().1.is_none());
            sent(false);
            assert_eq!(notices.slot.peek().1, Some(Message::Disconnected));
            let stale = notices.pending_queue(true, 1);
            notices.clear();
            stale(true);
            assert!(notices.slot.peek().1.is_none());
            let stale = notices.pending_queue(false, 1);
            notices.clear_confirmation();
            stale(true);
            assert!(notices.slot.peek().1.is_none());
            notices.pending_queue(false, 1)(true);
        });
        assert!(html.contains("Added to queue"));
        assert_eq!(html.matches("beet-notice-check").count(), 1);
    }

    #[tokio::test]
    async fn news_nobody_waits_for_never_replaces_a_message() {
        let html = shown_after(|notices| {
            notices.mention("Synced".into());
            assert_eq!(notices.slot.peek().1, Some(Message::Status("Synced".into())));
            notices.show("Not deleted".into());
            notices.mention("Synced".into());
        });
        assert!(html.contains("Not deleted"));
    }

    #[test]
    fn only_the_front_dialog_owns_the_live_region() {
        let mut dom = VirtualDom::new(|| {
            let notices = use_notices();
            use_hook(move || {
                notices.open_dialog("share".into());
                notices.open_dialog("picker".into());
                notices.confirm("Saved".into());
            });
            rsx! {
                FloatingNotice { notices }
                FloatingNotice { notices, dialog: "share".to_string() }
                dialog { FloatingNotice { notices, dialog: "picker".to_string() } }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert_eq!(html.matches("Saved").count(), 1);
        assert!(html.split_once("<dialog").unwrap().1.contains("Saved"));
    }

    #[test]
    fn replaying_a_deferred_enqueue_cannot_announce_it_twice() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let notices = Notices {
                slot: Signal::new((0, None)),
                dialogs: Signal::new(Vec::new()),
            };
            let mut controlled = Signal::new(None);
            let player = crate::PlayerContext::new(
                Signal::new(crate::PlayerState::default()),
                Signal::new(0.0),
                Signal::new(0.0),
                Memo::new(|| false),
                Callback::new(|_| ()),
            )
            .with_queue_notices(notices, controlled);
            player.enqueue_last(track("one"));
            let first = notices.slot.peek().clone();
            assert!(first.1.is_some());
            player.dispatch(PlayerCommand::EnqueueLast(track("one")));
            assert_eq!(first, *notices.slot.peek());
            notices.clear_confirmation();
            player.dispatch(PlayerCommand::EnqueueNext(track("two")));
            assert!(notices.slot.peek().1.is_none());
            controlled.set(Some("desk".into()));
            player.enqueue_next(track("three"));
            assert!(notices.slot.peek().1.is_none(), "Wait for the remote send");
        });
    }
}
