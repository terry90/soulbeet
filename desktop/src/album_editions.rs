//! The other editions of an album in the library, and the songs of the one picked.

use dioxus::prelude::*;
use shared::metadata::{AlbumEdition, CatalogAlbumDetail};
use ui::{
    use_i18n, AlbumEditionsPickerModal, CatalogActions, CatalogAlbumPage, IconLoader, IconX,
};

use crate::desktop_state::{discard_error, use_desktop_studio};

#[derive(Clone, Copy)]
struct Editions {
    list: Signal<Option<Vec<AlbumEdition>>>,
    error: Signal<Option<String>>,
    loading: Signal<bool>,
}

/// Asked for once: a second look shows the same list, a failed one tries again.
fn use_editions(artist: String, title: String, open: bool) -> Editions {
    let t = use_i18n();
    let studio = use_desktop_studio();
    let mut list = use_signal(|| None::<Vec<AlbumEdition>>);
    let mut error = use_signal(|| None::<String>);
    let mut loading = use_signal(|| false);
    use_effect(use_reactive(&open, move |open| {
        if !open || *loading.peek() || list.peek().is_some() {
            return;
        }
        let Some(core) = studio.core.peek().clone() else {
            return;
        };
        let (artist, title) = (artist.clone(), title.clone());
        loading.set(true);
        error.set(None);
        spawn(async move {
            match core.album_editions(&artist, &title).await {
                Ok(found) => list.set(Some(found)),
                Err(err) => {
                    tracing::warn!("Editions could not be loaded: {err}");
                    error.set(Some(discard_error(t, &err)));
                }
            }
            loading.set(false);
        });
    }));
    Editions { list, error, loading }
}

/// The editions of an album that is not in the library.
#[component]
pub fn EditionsPicker(
    artist: String,
    title: String,
    active: String,
    on_select: EventHandler<AlbumEdition>,
    on_close: EventHandler<()>,
) -> Element {
    let Editions { list, error, loading } = use_editions(artist.clone(), title.clone(), true);
    rsx! {
        AlbumEditionsPickerModal {
            album_title: title,
            album_artist: artist,
            active_edition_id: active,
            editions: list.read().clone().unwrap_or_default(),
            loading: loading(),
            error: error(),
            on_select,
            on_close,
        }
    }
}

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
    // The page of an edition here has its own way to choose another one.
    use_hook(|| {
        if let Some(actions) = try_consume_context::<CatalogActions>() {
            provide_context(CatalogActions { editions: None, ..actions });
        }
    });
    let Editions { list, error, loading } = use_editions(artist.clone(), title.clone(), open);
    let mut picked = use_signal(|| None::<AlbumEdition>);
    let mut songs = use_signal(|| None::<Result<CatalogAlbumDetail, String>>);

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
                songs.set(Some(found.map(Into::into).map_err(|err| discard_error(t, &err))));
            }
        });
    };

    rsx! {
        if open {
            AlbumEditionsPickerModal {
                album_title: title,
                album_artist: artist,
                active_edition_id: picked.read().as_ref().map(|edition| edition.id.clone()),
                editions: list.read().clone().unwrap_or_default(),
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
                        CatalogAlbumPage {
                            album: detail.album,
                            tracks: detail.tracks,
                            on_artist: on_open_artist,
                        }
                    },
                }
            }
        }
    }
}
