mod album_asks;
pub use album_asks::{
    search_for_album, use_album_asks, use_album_asks_provider, AlbumAsks, LibraryAlbum,
};

mod catalog;
pub use catalog::{focus_if, CatalogSlot, CatalogSubheading, SearchBack, SearchHeading};
use catalog::{CatalogDetailHead, CatalogKind, CatalogLegend, CatalogRow, SearchMusicBrainz};

mod catalog_notice;
pub use catalog_notice::{use_focus_after_press, MissedLine, NoticeCard, PageMiss};
use catalog_notice::{
    catalog_spoken, gap_words, use_said_once, CatalogNotice, CatalogPageNotice, NoticeButton,
    SpokenEnd, CATALOG_HEADING_ID, CATALOG_PAGE_TITLE_ID, NOTICE_TITLE_ID,
};

mod catalog_search;
pub use catalog_search::{catalog_page, use_catalog_search, CatalogSearcher};

mod catalog_view;
pub use catalog_view::{
    bare_album, song_state, ArtistAvatar, AskedSong, CatalogActions, CatalogAlbumPage,
    CatalogArtistPage, CatalogResults, CatalogSongPage, CatalogState, ReleaseKind, SearchFilter,
    SearchTabs, ServerKeepsCovers,
};

pub mod context;
pub use context::{AutoDownloadSignal, SearchPrefill, SearchReset};

mod direct_search;
pub use direct_search::{use_direct_search, DirectSearch, DirectSearchPage};

mod download_options;
pub use download_options::*;

mod folder;
pub use folder::{use_folder_answer, use_folder_answer_provider, FolderAnswer, FolderCheck};

mod head;
mod mixes;
pub use mixes::{mixes_for_search, SearchMixes, MIX_NAME};
pub(crate) use head::SearchMore;
pub use head::{
    focus_search_field, use_search_commands, use_search_commands_provider, SearchCommandSet,
    SearchCommands, SearchField, SearchHead,
};
