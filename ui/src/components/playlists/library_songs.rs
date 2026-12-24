use soulbeet_i18n::Translator;

use crate::PlayerTrack;

/// The ids of the songs of a list that can go into a playlist, and what the menu says if some
/// cannot. A song that is not in the library would leave the playlist again.
pub fn songs_for_playlist(
    t: Translator,
    tracks: &[PlayerTrack],
) -> (Vec<String>, Option<&'static str>) {
    let ids: Vec<String> = tracks
        .iter()
        .filter(|track| !track.is_discovery && !track.id.trim().is_empty())
        .map(|track| track.id.clone())
        .collect();
    let hint = tracks.iter().any(|track| track.is_discovery).then(|| {
        if ids.is_empty() {
            t.playlists_no_library_songs()
        } else {
            t.playlists_only_library_songs()
        }
    });
    (ids, hint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_songs_of_the_library_go_into_a_playlist_and_the_menu_says_so() {
        let song = |id: &str, is_discovery, is_seasonal| PlayerTrack {
            id: id.into(),
            is_discovery,
            is_seasonal,
            ..Default::default()
        };
        let t = Translator::default();
        let of = |tracks: &[PlayerTrack]| songs_for_playlist(t, tracks);
        let [owned, carol, pick] =
            [song("a", false, false), song("b", true, true), song("c", true, false)];

        assert_eq!(of(std::slice::from_ref(&owned)), (vec!["a".into()], None));
        let some = Some("Only songs in your library");
        assert_eq!(of(&[carol.clone(), owned, pick.clone()]), (vec!["a".into()], some));
        let none = Some("None of these songs are in your library yet");
        assert_eq!(of(&[carol, pick]), (vec![], none));
        assert_eq!(of(&[]), (vec![], None));
        assert_eq!(of(&[song(" ", false, false)]), (vec![], None));
    }
}
