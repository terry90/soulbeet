//! A member remote has no local queue and never takes over ordinary Connect.

use std::{rc::Rc, sync::atomic::Ordering, sync::Arc};

use client_core::{connect::ConnectState, error::CoreResult, SoulbeetCore};
use dioxus::prelude::*;
use futures::future::LocalBoxFuture;
use shared::member_remote::MemberCommand;
use ui::{MemberRemote, PlayerContext};

use super::{AccountTasks, DesktopStudio};

impl DesktopStudio {
    /// Keep a stale sheet from dispatching under a different sign-in, even on the same server.
    fn member_account(self) -> Option<String> {
        let server = self.server.read();
        if server.offline_only
            || server.base_url.is_none()
            || server.auth.is_none()
            || self.core.read().as_ref()?.is_offline_only()
        {
            return None;
        }
        let generation = *self.account_tasks.peek().generation.borrow();
        Some(generation.to_string())
    }

    fn member_request<T: 'static>(
        self,
        account: String,
        send: impl AsyncFnOnce(Arc<SoulbeetCore>) -> CoreResult<T> + 'static,
    ) -> LocalBoxFuture<'static, Result<T, ()>> {
        Box::pin(async move {
            if self.member_account().as_deref() != Some(account.as_str()) {
                return Err(());
            }
            let core = self.core.peek().clone().ok_or(())?;
            let result =
                AccountTasks::while_signed_in(self.account_tasks, send(core.clone())).await;
            if !self.is_current_core(&core) || core.is_offline_only() {
                return Err(());
            }
            result.ok_or(())?.map_err(|_| ())
        })
    }

    pub(super) fn member_remote(self) -> MemberRemote {
        MemberRemote {
            account: Rc::new(move || self.member_account()),
            access: Rc::new(move |account| {
                self.member_request(account, async |core| core.member_access().await)
            }),
            grant: Rc::new(move |account, revision, device_id, username| {
                self.member_request(account, async move |core| {
                    core.grant_member(revision, device_id, username).await
                })
            }),
            revoke: Rc::new(move |account, revision, grant_id| {
                self.member_request(account, async move |core| {
                    core.revoke_member(revision, grant_id).await
                })
            }),
            players: Rc::new(move |account| {
                self.member_request(account, async |core| core.member_players().await)
            }),
            control: Rc::new(move |account, grant_id, session, action| {
                self.member_request(account, async move |core| {
                    core.control_member(grant_id, session, action).await
                })
            }),
        }
    }

    pub(super) fn member_target(&self, state: &ConnectState) -> bool {
        let config = self.config.peek();
        state.connected
            && state.active_device_id.as_ref() == Some(&config.device_id)
            && state
                .snapshots
                .get(&config.device_id)
                .is_none_or(|snapshot| {
                    !snapshot.moved_away && snapshot.receipt.as_ref().is_none_or(|r| r.settled)
                })
    }

    /// The local player may still hold a song after it has started moving elsewhere.
    fn member_player_ready(&self, player: PlayerContext) -> bool {
        let generation = self.connect_cmd_gen.peek().load(Ordering::SeqCst);
        let state = player.state_signal();
        let state = state.peek();
        self.controlled_device_id.peek().is_none()
            && self.has_live_source()
            && self.device_moves.peek().is_none()
            && !self.connect_queue_edits.peek().is_loading(generation)
            && self
                .device_moves
                .answer(state.song_to_move(), &state.status)
                .is_none_or(|r| r.settled)
    }

    pub(super) fn offers_member_controls(&self, player: PlayerContext) -> bool {
        self.member_player_ready(player)
            && ui::can_share_playback(
                &player.state_signal().peek(),
                *player.position_signal().peek(),
                *player.duration_signal().peek(),
            )
    }

    pub(super) fn apply_member_command(&mut self, player: PlayerContext, command: MemberCommand) {
        if !self.member_player_ready(player) {
            return;
        }
        let action = ui::local_member_action(
            &player.state_signal().peek(),
            *player.position_signal().peek(),
            *player.duration_signal().peek(),
            command,
        );
        if let Some(action) = action {
            self.apply_local_player_command(player, action);
        }
    }
}
