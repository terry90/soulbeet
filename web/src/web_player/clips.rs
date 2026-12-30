//! Clips of songs that are not in the library, on the audio engine of the page.

use std::cell::RefCell;
use std::rc::Rc;

use dioxus::prelude::*;
use shared::clips::{ClipAddress, ClipAnswer, ClipAsk};
use ui::{Auth, ClipHost, ClipPlayer, Pending, PlayerContext};

#[cfg(feature = "web")]
use super::player_host::WebAudioEngine;
use super::studio_context::WebStudioContext;

/// Where the engine reports to. It is there before the host.
pub(super) type ClipSlot = Rc<RefCell<Option<ClipHost>>>;

pub(super) fn use_clips(
    auth: Auth,
    studio: WebStudioContext,
    player: PlayerContext,
    slot: ClipSlot,
    #[cfg(feature = "web")] audio: &Rc<Option<WebAudioEngine>>,
) {
    #[cfg(feature = "web")]
    let bridge = audio.as_ref().as_ref().map(|engine| Rc::clone(&engine.bridge));
    #[cfg(feature = "web")]
    let can_play = bridge.as_ref().is_some_and(|bridge| bridge.plays_clips());
    #[cfg(not(feature = "web"))]
    let can_play = false;

    #[cfg(feature = "web")]
    let (starts, sounds, stops) = (bridge.clone(), bridge.clone(), bridge);
    let backend = ClipPlayer {
        start: use_callback(move |(_attempt, _address): (u64, ClipAddress)| {
            #[cfg(feature = "web")]
            if let Some(bridge) = &starts {
                bridge.start_clip(_attempt, _address.reveal(), shared::clips::CLIP_DEADLINE_MS);
            }
        }),
        sound: use_callback(move |_attempt| {
            #[cfg(feature = "web")]
            if let Some(bridge) = &sounds {
                bridge.sound_clip(_attempt);
            }
        }),
        stop: use_callback(move |_attempt| {
            #[cfg(feature = "web")]
            if let Some(bridge) = &stops {
                bridge.stop_clip(_attempt);
            }
        }),
    };
    let find = use_callback(move |ask: ClipAsk| {
        Box::pin(async move { auth.call(api::find_clips(ask)).await.ok() })
            as Pending<Option<ClipAnswer>>
    });
    let is_offered =
        move || can_play && studio.bootstrap.read().as_ref().is_some_and(|server| server.clips);
    let host = ui::use_clip_host(player, backend, is_offered, region(), find);
    use_hook(|| *slot.borrow_mut() = Some(host));
}

/// The country of the browser.
fn region() -> Option<String> {
    #[cfg(feature = "web")]
    {
        let languages = web_sys::window()?.navigator().languages();
        let languages: Vec<String> = languages.iter().filter_map(|tag| tag.as_string()).collect();
        shared::clips::region_of_languages(languages.iter().map(String::as_str))
    }
    #[cfg(not(feature = "web"))]
    None
}
