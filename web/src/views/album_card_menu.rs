use dioxus::prelude::*;
use ui::{
    use_auth, use_i18n, IconPlay, IconTrash2, MenuTone, StudioMenuButton, StudioMenuDivider,
    StudioMenuItem,
};

use crate::web_player::use_studio;

/// The dots under an album's cover.
#[component]
pub fn AlbumCardMenu(
    id: String,
    name: String,
    artist: String,
    offline: bool,
    on_play: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut studio = use_studio();
    rsx! {
        StudioMenuButton {
            label: t.track_row_actions_for(&name),
            class: "relative z-10 min-w-[32px] min-h-[32px] w-[32px] h-[32px] rounded-[8px] text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest",
            size: 16,
            title: name.clone(),
            subtitle: artist.clone(),
            StudioMenuItem {
                icon: rsx! { IconPlay { size: 16, filled: true } },
                label: t.library_play_album(),
                on_pick: on_play,
            }
            StudioMenuDivider {}
            StudioMenuItem {
                icon: rsx! { IconTrash2 { size: 16 } },
                label: t.guard_delete_album_btn(),
                hint: offline.then(|| t.discover_offline_only_active().to_string()),
                tone: MenuTone::Danger,
                disabled: offline,
                on_pick: move |()| studio.drop_album(auth, id.clone(), name.clone(), artist.clone()),
            }
        }
    }
}
