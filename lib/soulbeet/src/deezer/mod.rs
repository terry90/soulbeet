pub mod client;
pub mod models;

pub use client::DeezerClient;
pub use models::{
    DeezerAlbumDetail, DeezerAlbumTrack, DeezerArtistAlbum, DeezerArtistDetail, DeezerPlaylist,
    DeezerPlaylistTrack, DeezerRelatedArtist, DeezerSearchAlbum, DeezerSearchArtist,
    DeezerSearchTrack, DeezerTrack, DeezerTrackAlbum, DeezerTrackArtist,
};
