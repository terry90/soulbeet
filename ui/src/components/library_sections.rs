//! The sections of Library, with one order, name and picture on every page that lists them.

use dioxus::prelude::*;
use soulbeet_i18n::Translator;

use crate::{
    IconDisc3, IconHeart, IconListMusic, IconMusic, IconShieldCheck, IconSparkles, IconTrendingUp,
    IconUser, StripTab,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibrarySection {
    #[default]
    Playlists,
    Tracks,
    Albums,
    Artists,
    /// The favorites. Links and saved pages know them by this name.
    Starred,
    Discovery,
    Care,
    Stats,
}

impl LibrarySection {
    pub const ALL: [Self; 8] = [
        Self::Playlists,
        Self::Tracks,
        Self::Albums,
        Self::Artists,
        Self::Starred,
        Self::Discovery,
        Self::Care,
        Self::Stats,
    ];

    pub fn from_slug(slug: &str) -> Option<Self> {
        let slug = slug.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|section| section.id() == slug)
    }
}

impl StripTab for LibrarySection {
    fn id(self) -> &'static str {
        match self {
            Self::Playlists => "playlists",
            Self::Tracks => "tracks",
            Self::Albums => "albums",
            Self::Artists => "artists",
            Self::Starred => "starred",
            Self::Discovery => "discovery",
            Self::Care => "care",
            Self::Stats => "stats",
        }
    }

    fn label(self, t: Translator) -> &'static str {
        match self {
            Self::Playlists => t.library_playlists(),
            Self::Tracks => t.library_tracks(),
            Self::Albums => t.library_albums(),
            Self::Artists => t.library_artists(),
            Self::Starred => t.library_favorites(),
            Self::Discovery => t.library_tab_discovery(),
            Self::Care => t.care_tab_short(),
            Self::Stats => t.library_tab_stats(),
        }
    }

    fn icon(self) -> Element {
        match self {
            Self::Playlists => rsx! { IconListMusic { size: 20 } },
            Self::Tracks => rsx! { IconMusic { size: 20 } },
            Self::Albums => rsx! { IconDisc3 { size: 20 } },
            Self::Artists => rsx! { IconUser { size: 20 } },
            Self::Starred => {
                rsx! { IconHeart { size: 20, filled: true, class: "text-beet-accent-text" } }
            }
            Self::Discovery => rsx! { IconSparkles { size: 20 } },
            Self::Care => rsx! { IconShieldCheck { size: 20 } },
            Self::Stats => rsx! { IconTrendingUp { size: 20 } },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soulbeet_i18n::Locale;

    #[test]
    fn saved_links_open_the_favorites_under_their_old_name() {
        assert_eq!(
            LibrarySection::from_slug("Starred "),
            Some(LibrarySection::Starred)
        );
        assert_eq!(
            LibrarySection::Starred.label(Translator(Locale::En)),
            "Favorites"
        );
        for section in LibrarySection::ALL {
            assert_eq!(LibrarySection::from_slug(section.id()), Some(section));
        }
        assert_eq!(LibrarySection::from_slug("favorites"), None);
    }
}
