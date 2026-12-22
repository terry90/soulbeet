//! The other editions of an album in the library, and the songs of the one picked.

use client_core::models::RemoteAlbumDetail;
use dioxus::prelude::*;
use shared::metadata::AlbumEdition;
use ui::{use_i18n, AlbumEditionsPickerModal, IconLoader, IconX};

use crate::desktop_state::{discard_error, use_desktop_studio};
use crate::views::search::RemoteAlbumDetailPanel;

#[component]
pub fn AlbumEditions(
    artist: String,
    title: String,
    /// The picker is shown.
    open: bool,
    on_close: EventHandler<()>,
    on_open_artist: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let studio = use_desktop_studio();
    let mut editions = use_signal(|| None::<Vec<AlbumEdition>>);
    let mut error = use_signal(|| None::<String>);
    let mut loading = use_signal(|| false);
    let mut picked = use_signal(|| None::<AlbumEdition>);
    let mut songs = use_signal(|| None::<Result<RemoteAlbumDetail, String>>);

    let asked_for = (artist.clone(), title.clone());
    use_effect(use_reactive(&open, move |open| {
        // Asked for once: a second look shows the same list, a failed one tries again.
        if !open || *loading.peek() || editions.peek().is_some() {
            return;
        }
        let Some(core) = studio.core.peek().clone() else {
            return;
        };
        let (artist, title) = asked_for.clone();
        loading.set(true);
        error.set(None);
        spawn(async move {
            match core.album_editions(&artist, &title).await {
                Ok(list) => editions.set(Some(list)),
                Err(err) => {
                    tracing::warn!("Editions could not be loaded: {err}");
                    error.set(Some(discard_error(t, &err)));
                }
            }
            loading.set(false);
        });
    }));

    let pick = move |edition: AlbumEdition| {
        on_close.call(());
        let Some(core) = studio.core.peek().clone() else {
            return;
        };
        let id = edition.id.clone();
        picked.set(Some(edition));
        songs.set(None);
        spawn(async move {
            let found = core.get_remote_album(&id).await;
            // Another edition was picked by now.
            if picked.peek().as_ref().is_some_and(|edition| edition.id == id) {
                songs.set(Some(found.map_err(|err| discard_error(t, &err))));
            }
        });
    };

    rsx! {
        if open {
            AlbumEditionsPickerModal {
                album_title: title,
                album_artist: artist,
                active_edition_id: picked.read().as_ref().map(|edition| edition.id.clone()),
                editions: editions.read().clone().unwrap_or_default(),
                loading: loading(),
                error: error(),
                on_select: pick,
                on_close,
            }
        }
        if let Some(edition) = picked.read().clone() {
            section { class: "space-y-3",
                div { class: "flex items-center justify-between gap-3",
                    h3 { class: "min-w-0 truncate text-[14px] font-semibold text-beet-text-primary",
                        "{t.library_selected_edition_upper()} · {edition.disambiguation.as_ref().unwrap_or(&edition.title)}"
                    }
                    button {
                        r#type: "button",
                        title: t.modal_close(),
                        aria_label: t.modal_close(),
                        class: "w-[40px] h-[40px] shrink-0 inline-flex items-center justify-center rounded-full text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                        onclick: move |_| {
                            picked.set(None);
                            songs.set(None);
                        },
                        IconX { size: 18 }
                    }
                }
                match songs.read().clone() {
                    None => rsx! {
                        div {
                            role: "status",
                            class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-8 flex items-center justify-center gap-3 text-[14px] text-beet-text-secondary",
                            IconLoader { size: 18, class: "text-beet-leaf-text".to_string() }
                            "{t.library_loading_edition_tracks()}"
                        }
                    },
                    Some(Err(err)) => rsx! {
                        p { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[13px] text-beet-crimson-text",
                            "{err}"
                        }
                    },
                    Some(Ok(detail)) => rsx! {
                        RemoteAlbumDetailPanel {
                            detail,
                            acquiring_map: studio.acquiring_tracks.read().clone(),
                            downloading_albums: studio.downloading_albums.read().clone(),
                            on_open_artist: move |_| on_open_artist.call(()),
                        }
                    },
                }
            }
        }
    }
}
