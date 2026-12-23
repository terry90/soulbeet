//! The messages about shared music: the bell's list, the card for a new one and the window with the
//! shared songs. Each client brings its own requests.

mod browser_alerts;
mod drawer;
mod inbox;
mod live;
mod shared_songs;
mod status;
#[cfg(test)]
mod testing;
mod words;

pub use browser_alerts::{AlertState, AlertsWork, BrowserAlertsCard};
pub use drawer::NotificationsDrawer;
pub use inbox::{use_share_inbox, InboxAnswer, InboxFailure, InboxRequests, ShareInbox};
pub use live::LiveShareCard;
pub use shared_songs::{
    SharedSongs, SharedSongsAnswer, SharedSongsFailure, SharedSongsRequest, SharedSongsRequests,
    SharedTracks,
};
pub use words::share_age;
