mod activity;
mod dashboard;
mod detail_views;
mod discover;
mod discover_cards;
mod discover_vibe;
mod home;
mod library;
mod login;
mod mix_detail;
mod not_found;
mod search;
mod settings;
mod share_capture;
mod studio_shell;

pub use activity::ActivityPage;
pub use dashboard::DashboardPage;
pub use detail_views::{AlbumDetailPage, ArtistDetailPage, PlaylistDetailPage};
pub use discover::DiscoverPage;
pub use home::HomePage;
pub use library::LibraryPage;
pub(crate) use login::leave_login;
pub use login::{LoginErrorPage, LoginErrorReturnPage, LoginPage, LoginReturnPage, ReturnTo};
pub use mix_detail::MixDetailPage;
#[allow(unused_imports)] // Wired into `Route` in `web/src/main.rs`.
pub use not_found::NotFoundPage;
pub use search::{SearchPage, SearchRouteQuery};
pub use settings::SettingsPage;
pub use share_capture::{ShareCapturePage, ShareCaptureQuery};
pub(crate) use settings::{SettingsTab, SsoLinkNotice, SsoLinkResultPage};
#[cfg(test)]
pub(crate) use studio_shell::navidrome_banner;
pub(crate) use studio_shell::{set_web_oled_mode, OledMode};
pub use studio_shell::StudioShell;
