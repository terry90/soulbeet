//! Taking songs out of the queue with five seconds to bring them back.

use dioxus::prelude::*;

use crate::{current_translator, PlayerContext, QueueCut, UndoHost, UndoOffer};

const GROUP: &str = "queue";

#[derive(Clone, Copy)]
pub struct QueueUndo {
    player: PlayerContext,
    host: UndoHost,
    next_key: CopyValue<u64>,
    returned: Signal<Option<usize>>,
}

/// Mount next to the Undo host, above everything that changes with the page.
pub fn use_queue_undo_host(player: PlayerContext, host: UndoHost) -> QueueUndo {
    let next_key = use_hook(|| CopyValue::new(0));
    let returned = use_signal(|| None);

    let identity = use_memo(move || {
        let state = player.state_signal();
        let state = state.read();
        let (epoch, remote) = state.queue_identity();
        (epoch, remote.map(str::to_string))
    });
    use_effect(move || {
        identity();
        host.withdraw_group(GROUP);
        let mut state = player.state_signal();
        if state.peek().endless_held() {
            state.write().endless_holds.clear();
        }
    });

    use_context_provider(|| QueueUndo {
        player,
        host,
        next_key,
        returned,
    })
}

pub fn use_queue_undo() -> QueueUndo {
    use_context()
}

impl QueueUndo {
    pub fn remove(self, index: usize) {
        let state = self.player.state_signal();
        let title = state.peek().queue.get(index).map(|t| t.title.clone());
        let cut = self.player.remove_from_queue(index);
        if let (Some(title), Some(cut)) = (title, cut) {
            self.offer(current_translator().player_removed_song(&title), &title, cut);
        }
    }

    pub fn clear_up_next(self) {
        if let Some(cut) = self.player.clear_up_next() {
            let message = current_translator().player_cleared_songs(cut.len() as u64);
            self.offer(message, "", cut);
        }
    }

    fn offer(mut self, message: String, title: &str, cut: QueueCut) {
        let (player, mut returned) = (self.player, self.returned);
        let hold = cut.hold();
        self.next_key += 1;
        self.host.offer(
            UndoOffer::new(format!("{GROUP}:{}", self.next_key), message)
                .naming(title)
                .group(GROUP)
                .on_undo(move || returned.set(player.restore_to_queue(cut)))
                .on_commit(move || async move {
                    if let Some(hold) = hold {
                        player.release_endless(hold);
                    }
                })
                // The browser may bring a page back that was left, and then nothing holds Endless.
                .on_leave(move || {
                    let mut state = player.state_signal();
                    if let (Some(hold), Ok(mut state)) = (hold, state.try_write()) {
                        state.release_endless(hold);
                    }
                    async {}
                }),
        );
    }

    /// The queue row that Undo brought back last, until [`Self::settle`].
    pub fn returned(self) -> Option<usize> {
        (self.returned)()
    }

    pub fn settle(mut self) {
        self.returned.set(None);
    }
}
