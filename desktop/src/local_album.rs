//! Library album card shared by the Home, Library and Search views.

use client_core::models::LocalAlbum;
use dioxus::prelude::*;
use ui::{use_i18n, ArtFallbackKind, CoverImage, IconPlay, PlayerContext};

use crate::desktop_state::{desktop_cover_art_url, load_tracks_for_album, DesktopStudio};

pub fn play_local_album(
    mut studio: DesktopStudio,
    player: PlayerContext,
    album_id: String,
    album_name: String,
) {
    if let Some(core) = studio.core.peek().clone() {
        spawn(async move {
            let tracks = load_tracks_for_album(&core, &album_id).await;
            studio.play_collection(player, tracks, 0, &album_name);
        });
    }
}

/// Album grid card: the title opens the album, the cover button plays it, and `action`
/// renders beside the title.
#[component]
pub fn LocalAlbumCard(
    album: LocalAlbum,
    on_open: EventHandler<()>,
    on_play: EventHandler<()>,
    #[props(default)] action: Option<Element>,
) -> Element {
    let t = use_i18n();
    let art = desktop_cover_art_url(album.cover_art_id.as_deref());
    let year_text = album.year.filter(|y| *y > 0).map(|y| y.to_string());
    let play_aria = t.player_play_track_aria(&album.name);

    rsx! {
        article {
            class: "group relative isolate min-w-0 rounded-[12px] bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default p-2.5 flex flex-col gap-2 transition-colors",
            div { class: "relative aspect-square w-full rounded-[8px] overflow-hidden bg-beet-surface-high flex items-center justify-center",
                CoverImage {
                    src: art,
                    alt: album.name.clone(),
                    kind: ArtFallbackKind::Album,
                    icon_size: 26,
                }
                button {
                    r#type: "button",
                    title: play_aria.clone(),
                    aria_label: play_aria,
                    // z-10 lifts the play action above the title button's card-wide ::after hit layer.
                    class: "absolute bottom-2 right-2 z-10 w-8 h-8 rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center opacity-0 group-hover:opacity-100 focus-visible:opacity-100 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-beet-leaf transition-opacity shadow-lg cursor-pointer hover:brightness-105",
                    onclick: move |evt: MouseEvent| {
                        evt.stop_propagation();
                        on_play.call(());
                    },
                    IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                }
            }
            div { class: "min-w-0 flex items-start justify-between gap-1",
                div { class: "min-w-0",
                    button {
                        r#type: "button",
                        class: "block w-full text-left text-[13px] font-semibold text-beet-text-primary truncate rounded-[4px] cursor-pointer after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                        onclick: move |_| on_open.call(()),
                        "{album.name}"
                    }
                    p { class: "text-[12px] text-beet-text-secondary truncate",
                        if let Some(yr) = year_text {
                            "{album.artist_name} · {yr}"
                        } else {
                            "{album.artist_name}"
                        }
                    }
                }
                if let Some(action) = action {
                    // Lifted above the same ::after hit layer as the play button.
                    div { class: "relative z-10 shrink-0", {action} }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn sample_local_album(year: Option<i64>, cover_art_id: Option<&str>) -> LocalAlbum {
        LocalAlbum {
            id: "alb-1".into(),
            name: "Geogaddi".into(),
            artist_id: Some("ar-1".into()),
            artist_name: "Boards of Canada".into(),
            year,
            genre: Some("Electronic".into()),
            song_count: 23,
            duration_secs: 3965,
            cover_art_id: cover_art_id.map(str::to_string),
            starred: false,
            created_at: None,
            updated_at: 0,
        }
    }

    fn fire_click(dom: &mut VirtualDom, target: dioxus::core::ElementId) {
        use std::any::Any;
        use std::rc::Rc;

        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
        let data = dioxus::html::PlatformEventData::new(
            Box::<dioxus::html::SerializedMouseData>::default(),
        );
        let event = Event::new(Rc::new(data) as Rc<dyn Any>, true);
        dom.runtime().handle_event("click", event, target);
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
    }

    #[test]
    fn local_album_card_uses_accessible_sibling_buttons_and_routes_clicks_separately() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let open_count = Arc::new(AtomicUsize::new(0));
        let play_count = Arc::new(AtomicUsize::new(0));
        let outer_count = Arc::new(AtomicUsize::new(0));

        #[derive(Props, Clone)]
        struct HarnessProps {
            album: LocalAlbum,
            open_count: Arc<AtomicUsize>,
            play_count: Arc<AtomicUsize>,
            outer_count: Arc<AtomicUsize>,
        }
        impl PartialEq for HarnessProps {
            fn eq(&self, other: &Self) -> bool {
                self.album == other.album
            }
        }

        let mut dom = VirtualDom::new_with_props(
            |props: HarnessProps| {
                let open = props.open_count.clone();
                let play = props.play_count.clone();
                let outer = props.outer_count.clone();
                rsx! {
                    div {
                        onclick: move |_| {
                            outer.fetch_add(1, Ordering::SeqCst);
                        },
                        LocalAlbumCard {
                            album: props.album,
                            on_open: move |_| {
                                open.fetch_add(1, Ordering::SeqCst);
                            },
                            on_play: move |_| {
                                play.fetch_add(1, Ordering::SeqCst);
                            },
                        }
                    }
                }
            },
            HarnessProps {
                album: sample_local_album(Some(2002), Some("cov-42")),
                open_count: open_count.clone(),
                play_count: play_count.clone(),
                outer_count: outer_count.clone(),
            },
        );

        let click_targets: Vec<dioxus::core::ElementId> = dom
            .rebuild_to_vec()
            .edits
            .into_iter()
            .filter_map(|edit| match edit {
                dioxus::core::Mutation::NewEventListener { name, id } if name == "click" => {
                    Some(id)
                }
                _ => None,
            })
            .collect();

        // Outer wrapper + play button + open-album button.
        assert_eq!(click_targets.len(), 3, "expected 3 click listeners");
        let play_btn_id = click_targets[1];
        let open_btn_id = click_targets[2];

        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("<article"), "{html}");
        assert!(html.contains("isolate"), "{html}");
        assert!(html.contains("rounded-[12px]"), "{html}");
        assert!(!html.contains("<span"), "unexpected span in card: {html}");
        assert!(html.contains("aria-label=\"Play Geogaddi\""), "{html}");
        assert!(html.contains("title=\"Play Geogaddi\""), "{html}");
        assert!(html.contains("focus-visible:opacity-100"), "{html}");
        assert!(
            html.contains("focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-beet-leaf"),
            "{html}"
        );
        assert!(html.contains("after:absolute after:inset-0"), "{html}");
        assert!(html.contains("after:rounded-[12px]"), "{html}");
        assert!(html.contains("z-10"), "{html}");
        assert!(html.contains("/cover-art/cov-42"), "{html}");
        assert!(html.contains("Geogaddi"), "{html}");
        assert!(html.contains("Boards of Canada · 2002"), "{html}");

        // Verify exactly two non-nested <button> elements (first closes before second opens).
        let first_open = html.find("<button").expect("first button open");
        let first_close = html[first_open..]
            .find("</button>")
            .map(|i| first_open + i)
            .expect("first button close");
        let second_open = html[first_close..]
            .find("<button")
            .map(|i| first_close + i)
            .expect("second button open");
        assert!(
            !html[first_open + 7..first_close].contains("<button"),
            "buttons must not be nested: {html}"
        );
        assert!(
            !html[second_open + 7..].contains("<button"),
            "expected exactly two buttons: {html}"
        );

        // Clicking open-album button triggers open only.
        fire_click(&mut dom, open_btn_id);
        assert_eq!(open_count.load(Ordering::SeqCst), 1);
        assert_eq!(play_count.load(Ordering::SeqCst), 0);

        // Clicking play button triggers play only and stops propagation to outer div.
        let outer_before_play = outer_count.load(Ordering::SeqCst);
        fire_click(&mut dom, play_btn_id);
        assert_eq!(open_count.load(Ordering::SeqCst), 1);
        assert_eq!(play_count.load(Ordering::SeqCst), 1);
        assert_eq!(outer_count.load(Ordering::SeqCst), outer_before_play);
    }

    #[test]
    fn local_album_card_omits_non_positive_year_and_falls_back_without_cover() {
        let mut dom = VirtualDom::new_with_props(
            |album: LocalAlbum| {
                rsx! {
                    LocalAlbumCard {
                        album,
                        on_open: |_| {},
                        on_play: |_| {},
                    }
                }
            },
            sample_local_album(Some(0), None),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        assert!(html.contains("Boards of Canada"), "{html}");
        assert!(!html.contains("Boards of Canada ·"), "{html}");
        assert!(!html.contains("<img"), "{html}");
    }

    #[test]
    fn local_album_card_lifts_action_above_the_open_target() {
        let mut dom = VirtualDom::new_with_props(
            |album: LocalAlbum| {
                rsx! {
                    LocalAlbumCard {
                        album,
                        on_open: |_| {},
                        on_play: |_| {},
                        action: Some(rsx! {
                            button { r#type: "button", "Pin" }
                        }),
                    }
                }
            },
            sample_local_album(Some(2002), None),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        let wrapper = html
            .find("relative z-10 shrink-0")
            .unwrap_or_else(|| panic!("missing action wrapper: {html}"));
        assert!(html[wrapper..].contains(">Pin</button>"), "{html}");
    }
}
