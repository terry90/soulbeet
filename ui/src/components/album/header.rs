use dioxus::prelude::*;
use shared::metadata::Album;
use soulbeet_i18n::use_i18n;

use crate::{ArtFallbackKind, CoverImage};

#[derive(Props, PartialEq, Clone)]
pub struct Props {
    album: Album,
}

#[component]
pub fn AlbumHeader(props: Props) -> Element {
    let t = use_i18n();
    let cover_url = props.album.cover_url.clone().or_else(|| {
        props
            .album
            .mbid
            .as_ref()
            .map(|mbid| format!("https://coverartarchive.org/release/{mbid}/front-250"))
    });
    rsx! {
      div { class: "flex items-start gap-4 p-4 border-b border-beet-border-subtle",
        div { class: "w-20 h-20 flex-shrink-0 rounded-md overflow-hidden border border-white/5",
          CoverImage {
            src: cover_url,
            alt: t.modal_cover_for(&props.album.title),
            kind: ArtFallbackKind::Album,
            icon_size: 28,
          }
        }
        div { class: "flex-grow min-w-0",
          h3 { class: "text-[20px] font-bold text-beet-text-primary font-display truncate",
            "{props.album.title}"
          }
          p { class: "text-[14px] text-beet-text-secondary truncate mt-0.5", "{props.album.artist}" }
          if let Some(date) = &props.album.release_date {
            p { class: "text-[12px] text-beet-text-tertiary tabular-nums-mono mt-1", "{date}" }
          }
        }
      }
    }
}
