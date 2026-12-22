pub mod activity;
pub mod discover;
pub mod home;
pub mod library;
mod library_favorites;
mod library_more;
mod library_songs;
pub mod search;
mod server_probe;
pub mod settings;
pub mod setup;

pub use activity::{ActivityTab, ActivityView, DesktopTransfersDrawer};
pub use discover::DiscoverView;
pub use home::HomeView;
pub use library::LibraryView;
pub use search::SearchView;
pub use settings::SettingsView;
pub use setup::SetupView;
