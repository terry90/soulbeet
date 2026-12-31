//! This crate contains all shared UI for the workspace.

mod alarm;
use alarm::use_alarm;
mod auth;
pub use auth::*;

mod health_context;
pub use health_context::*;

mod locale_context;
pub use locale_context::*;
pub use soulbeet_i18n::{self, use_i18n, Locale, PlainKey, TextDir, Translator};

mod settings_context;
pub use settings_context::*;

mod connect_edits;
pub use connect_edits::*;
mod back_here;
mod device_moves;
pub use device_moves::*;
mod remote_break;
pub use remote_break::*;

mod playback_recovery;
pub use playback_recovery::*;
mod player_context;
pub use player_context::*;
pub mod resume;

mod decisions;
pub use decisions::*;

mod one_task;
pub use one_task::*;

mod queue_undo;
pub use queue_undo::*;
mod undo;
pub use undo::*;
mod ratings;
pub use ratings::*;

mod components;
pub use components::*;

/// Cross-target async sleep usable from both WASM (`gloo_timers`) and native (`tokio`).
#[cfg(target_arch = "wasm32")]
pub async fn sleep_ms(duration_ms: u32) {
    gloo_timers::future::TimeoutFuture::new(duration_ms).await;
}

/// Cross-target async sleep usable from both WASM (`gloo_timers`) and native (`tokio`).
#[cfg(not(target_arch = "wasm32"))]
pub async fn sleep_ms(duration_ms: u32) {
    if tokio::runtime::Handle::try_current().is_ok() {
        tokio::time::sleep(std::time::Duration::from_millis(u64::from(duration_ms))).await;
    }
}
