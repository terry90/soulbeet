mod album_asks;
pub use album_asks::{
    search_for_album, use_album_asks, use_album_asks_provider, AlbumAsks, LibraryAlbum,
};

mod catalog;
pub use catalog::{focus_if, CatalogSlot, CatalogSubheading, SearchBack, SearchHeading};
use catalog::{CatalogDetailHead, CatalogKind, CatalogLegend, CatalogRow, SearchMusicBrainz};

mod catalog_view;
pub use catalog_view::{
    bare_album, song_state, ArtistAvatar, CatalogActions, CatalogAlbumPage,
    CatalogArtistPage, CatalogResults, CatalogSongPage, CatalogState, ReleaseKind, SearchFilter,
    SearchTabs,
};

pub mod context;
pub use context::{AutoDownloadSignal, SearchPrefill, SearchReset};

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
