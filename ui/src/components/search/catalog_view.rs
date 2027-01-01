//! The catalog as Search shows it: rows, results, and the pages of an artist, an album and a song.
//! The apps lend what the rows do through [`CatalogActions`], so a song has one state wherever it is
//! shown, and nothing but `get` and a press on the slot asks for a download.

use dioxus::prelude::*;
use shared::catalog_cover::catalog_cover_path;
use shared::catalog_search::{ArtistPage, CatalogAnswer, CatalogPart, CatalogSection, PartShows};
use shared::download::{DirectSearchScope, DownloadQuery};
use shared::metadata::{
    AlbumEdition, CatalogAlbum, CatalogArtist, CatalogProvider, CatalogTrack, UnifiedCatalogSearch,
};
use shared::search_norm::fold_search_text;
use shared::standing::{Asked, Left, OnItsWay, Standing};
use soulbeet_i18n::{use_i18n, Translator};

use super::catalog::focus_if;
use super::download_options::focus;
use super::{
    catalog_spoken, use_clip_notice, use_clips, use_focus_after_press, use_folder_answer, use_said_once,
    CatalogDetailHead, CatalogKind, CatalogLegend, CatalogNotice, CatalogPageNotice, CatalogRow,
    CatalogSearcher, CatalogSlot, CatalogSubheading, ClipPlace, FolderCheck, MissedLine, PageMiss, SearchBack,
    SearchHeading, SearchMusicBrainz, SpokenEnd, CATALOG_HEADING_ID, CATALOG_PAGE_TITLE_ID,
    NOTICE_TITLE_ID,
};
use crate::components::track_row::format_duration;
use crate::i18n::active_translator;
use crate::{
    problem_text, AcquireStageBadge, IconActivity, IconCloudPlay, IconDisc3, IconDownload, IconMusic,
    IconSlidersHorizontal, InPlayer, SongRowsLoading, StudioMenuItem, TextTabs, FOCUS_RING, SONG_ROWS,
};

/// What stands in the slot, and what belongs to it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CatalogState {
    pub slot: CatalogSlot,
    /// Why it went wrong.
    pub reason: Option<String>,
    /// Transfers has something to show for it.
    pub listed: bool,
    /// What the library has of it, in the player.
    pub now: InPlayer,
}

/// What the rows and pages of the catalog can do. The app fills it in once.
#[derive(Clone, Copy, PartialEq)]
pub struct CatalogActions {
    pub song_state: Callback<CatalogTrack, CatalogState>,
    pub album_state: Callback<CatalogAlbum, CatalogState>,
    /// Whatever stands in the slot: download, choose, retry or play.
    pub press_song: Callback<CatalogTrack>,
    pub press_album: Callback<CatalogAlbum>,
    /// Downloads a song, and plays it when `true`.
    pub get_song: Callback<(CatalogTrack, bool)>,
    pub get_album: Callback<CatalogAlbum>,
    pub open_song: Callback<CatalogTrack>,
    pub open_album: Callback<CatalogAlbum>,
    /// Id, which may be empty, and name.
    pub open_artist: Callback<(String, String)>,
    pub editions: Option<Callback<CatalogAlbum>>,
    pub sources: Callback<DownloadQuery>,
    /// Finds out what the library has of an album, or without a title of an artist.
    pub look_up: Callback<(String, Option<String>)>,
    pub view_transfers: Callback<()>,
    pub open_settings: Callback<()>,
    /// The row that is pressed, for the page it opens. The app takes it.
    pub pressed: CopyValue<Option<String>>,
    /// The row whose page was left last.
    pub returned: Signal<Option<String>>,
}

/// The row that stands for the artist in the head of a page.
const ARTIST_LINE: &str = "artist-line";

impl CatalogActions {
    /// A row can open the page of its album or artist too, and the focus comes back to the row.
    fn pressed_in(self, row: &str) -> Self {
        let mut pressed = self.pressed;
        pressed.set(Some(row.to_string()));
        self
    }

    /// Whether the listener comes back from the page that `row` had opened.
    fn is_back_at(self, row: &str) -> bool {
        self.returned.peek().as_deref() == Some(row)
    }

    /// Whether one of these rows takes the focus, so that the way back does not.
    fn is_back_at_one<'a>(self, rows: impl IntoIterator<Item = &'a String>) -> bool {
        rows.into_iter().any(|row| self.is_back_at(row))
    }
}

/// What the rows of a page say when something becomes of a download. There is one region for all of
/// them, and it is always there: one that comes together with its words is not read.
#[derive(Clone, Copy)]
struct Said(Signal<(String, Option<String>)>);

#[component]
fn SaidRegion(said: ReadSignal<(String, Option<String>)>) -> Element {
    let said = said.read();
    rsx! {
        p { role: "status", class: "sr-only", "data-says": "downloads",
            span { "{said.0}" }
            if let Some(why) = &said.1 {
                span { " {why}" }
            }
        }
    }
}

fn use_said_region() -> Element {
    let Said(said) = use_context_provider(|| Said(Signal::new(Default::default())));
    rsx! { SaidRegion { said } }
}

/// Says it when a download begins, waits for a choice or goes wrong, but not what was so before.
fn use_say(title: &str, state: &CatalogState) {
    let t = use_i18n();
    let region = use_hook(try_consume_context::<Said>);
    let mut before = use_hook(|| CopyValue::new(None));
    let news = match state.slot {
        CatalogSlot::Get | CatalogSlot::Ready => None,
        CatalogSlot::Getting { .. } => Some((t.search_downloading_named(title), None)),
        CatalogSlot::Choose => Some((t.search_choose_source_named(title), None)),
        CatalogSlot::Failed => Some((t.search_not_downloaded_named(title), state.reason.clone())),
        CatalogSlot::InTransfers { needs_attention: false } => None,
        CatalogSlot::InTransfers { .. } => {
            Some((title.to_string(), Some(t.activity_badge_attention().to_string())))
        }
    };
    use_effect(use_reactive(&news, move |news| {
        let known = before.replace(Some(news.clone()));
        if let (Some(Said(mut said)), Some(known), Some(news)) = (region, known, news) {
            if known.as_ref() != Some(&news) {
                said.set(news);
            }
        }
    }));
}

/// Whether the server keeps catalog covers. The website's own server does, so only an app of an
/// older one has to say otherwise.
#[derive(Clone, Copy)]
pub struct ServerKeepsCovers(pub ReadSignal<bool>);

/// Where the cover of a release is: the server's own copy, else the address the row came with.
fn use_cover(
    release: Option<&str>,
    group: Option<&str>,
    elsewhere: &Option<String>,
) -> Option<String> {
    let kept = try_use_context::<ServerKeepsCovers>().is_none_or(|server| (server.0)());
    (release.filter(|_| kept))
        .and_then(|release| catalog_cover_path(release, group))
        .or_else(|| elsewhere.clone())
}

fn use_song_cover(track: &CatalogTrack) -> Option<String> {
    let (release, group) = (&track.release_mbid, &track.release_group_mbid);
    use_cover(release.as_deref(), group.as_deref(), &track.cover_url)
}

fn use_album_cover(album: &CatalogAlbum) -> Option<String> {
    // The id of a MusicBrainz album is its release, also when nothing else is known of it.
    let id = (album.provider == CatalogProvider::Musicbrainz).then_some(album.id.as_str());
    let release = album.mbid.as_deref().or(id);
    use_cover(release, album.release_group_mbid.as_deref(), &album.cover_url)
}

/// An album of which only this much is known.
pub fn bare_album(
    id: String,
    title: String,
    artist: String,
    provider: CatalogProvider,
) -> CatalogAlbum {
    CatalogAlbum {
        id,
        title,
        artist,
        artist_id: None,
        release_date: None,
        first_release_date: None,
        cover_url: None,
        mbid: None,
        release_types: None,
        track_count: None,
        provider,
        release_group_mbid: None,
        country: None,
        format: None,
        edition: None,
    }
}

/// The album that was picked among its editions.
pub fn edition_album(edition: AlbumEdition, artist: String) -> CatalogAlbum {
    CatalogAlbum {
        mbid: Some(edition.id.clone()),
        release_date: edition.date.or(edition.year),
        track_count: Some(edition.track_count),
        release_group_mbid: edition.release_group_id,
        country: edition.country,
        format: edition.format,
        edition: edition.disambiguation,
        ..bare_album(edition.id, edition.title, artist, CatalogProvider::Musicbrainz)
    }
}

/// The album of a song, as far as the song knows it.
fn album_of(track: &CatalogTrack) -> Option<CatalogAlbum> {
    let id = track.album_id.clone().filter(|id| !id.trim().is_empty())?;
    let title = track.album_title.clone().unwrap_or_default();
    Some(CatalogAlbum {
        artist_id: track.artist_id.clone(),
        cover_url: track.cover_url.clone(),
        release_group_mbid: track.release_group_mbid.clone(),
        ..bare_album(id, title, track.artist.clone(), track.provider)
    })
}

/// `own` is why the own request went wrong.
pub(super) fn catalog_state(
    kind: CatalogKind,
    standing: Standing,
    own: Option<String>,
    listed: bool,
) -> CatalogState {
    let (slot, reason) = match standing {
        Standing::Free => (CatalogSlot::Get, None),
        Standing::Getting { percent } => (CatalogSlot::Getting { percent }, None),
        Standing::Choose => (CatalogSlot::Choose, None),
        Standing::Ready => (CatalogSlot::Ready, None),
        Standing::Failed(why) => {
            let t = active_translator();
            let why = why.map(|problem| problem_text(t, problem).to_string());
            (CatalogSlot::Failed, why.or(own))
        }
        Standing::InTransfers(left) => {
            let slot = CatalogSlot::InTransfers {
                needs_attention: left != Left::Imported,
            };
            let t = active_translator();
            // The words of Transfers.
            let why = match (left, kind) {
                (Left::NeedsMatch, _) => Some(t.downloads_state_needs_match()),
                (Left::NotShown, CatalogKind::Song) => Some(t.downloads_song_not_listed_hint()),
                (Left::NotShown, CatalogKind::Album) => Some(t.downloads_songs_not_listed_hint()),
                (Left::Imported, _) => None,
            };
            (slot, why.map(str::to_string))
        }
    };
    CatalogState { slot, reason, listed, ..Default::default() }
}

/// The own request of a song.
#[derive(Debug, Clone, Copy)]
pub struct AskedSong<'a> {
    pub badge: &'a AcquireStageBadge,
    /// The job that works on it.
    pub job: Option<&'a str>,
    /// Nobody could say how it ended, so it may still come. Another download would bring it twice.
    pub is_unconfirmed: bool,
}

/// What the slot of a song shows.
pub fn song_state(
    on_its_way: &OnItsWay,
    asked: Option<AskedSong>,
    in_library: bool,
    track: &CatalogTrack,
) -> CatalogState {
    let left = asked.and_then(|asked| match asked.badge {
        _ if asked.is_unconfirmed => Some(Left::NotShown),
        AcquireStageBadge::NeedsAttention => Some(Left::NotShown),
        AcquireStageBadge::Imported => Some(Left::Imported),
        _ => None,
    });
    let job = asked.and_then(|asked| asked.job);
    let (asked, why) = match asked.map(|asked| asked.badge) {
        None => (Asked::No, None),
        Some(AcquireStageBadge::Failed { message }) => (Asked::Failed(job), message.clone()),
        Some(_) if left.is_some() => (Asked::Failed(job), None),
        Some(AcquireStageBadge::NeedsManualChoice { .. }) => (Asked::Choose(job), None),
        Some(_) => (Asked::Running(job), None),
    };
    let names = (track.artist.as_str(), track.title.as_str());
    let album = track.album_title.as_deref();
    let standing = on_its_way.song(asked, in_library, names, album);
    // Its request is over, and its files are on the list for longer than this page knows.
    let listed = on_its_way.lists_song(asked, &track.artist, &track.title);
    let state = |standing, why| catalog_state(CatalogKind::Song, standing, why, listed);
    match (standing, left) {
        (Standing::Failed(_), Some(left)) => {
            let known = state(Standing::InTransfers(left), None);
            CatalogState { reason: why.or(known.reason), ..known }
        }
        (standing, _) => state(standing, why),
    }
}

fn year_of(date: Option<&str>) -> Option<String> {
    let year: String = date?.trim().chars().take(4).collect();
    (year.len() == 4 && year.chars().all(|c| c.is_ascii_digit())).then_some(year)
}

fn album_year(album: &CatalogAlbum) -> Option<String> {
    year_of(album.first_release_date.as_deref().or(album.release_date.as_deref()))
}

/// Where an edition came out. The common ones that are no country have a word.
pub(crate) fn country_name(code: &str, t: Translator) -> String {
    match code {
        "XW" => t.search_released_worldwide().to_string(),
        "XE" => t.search_released_in_europe().to_string(),
        _ => code.to_string(),
    }
}

/// What tells this edition from the others: its year if the album is older, country, format, name.
fn edition_facts(album: &CatalogAlbum, t: Translator) -> Option<String> {
    let said = |fact: &Option<String>| {
        fact.as_deref().map(str::trim).filter(|fact| !fact.is_empty()).map(str::to_string)
    };
    let year = year_of(album.release_date.as_deref()).filter(|year| album_year(album).as_ref() != Some(year));
    let country = said(&album.country).map(|code| country_name(&code, t));
    let facts: Vec<String> =
        [year, country, said(&album.format), said(&album.edition)].into_iter().flatten().collect();
    (!facts.is_empty()).then(|| facts.join(" · "))
}

fn release_kinds(album: &CatalogAlbum) -> impl Iterator<Item = &str> {
    let kinds = album.release_types.iter().flatten().map(|kind| kind.trim());
    kinds.filter(|kind| !kind.is_empty())
}

/// The common kinds are in the language of the listener.
fn release_word(kind: &str, t: Translator) -> String {
    let known = match kind.to_ascii_lowercase().as_str() {
        "album" => t.search_release_album(),
        "ep" => t.search_release_ep(),
        "single" => t.search_release_single(),
        "compilation" => t.search_release_compilation(),
        "live" => t.search_release_live(),
        "remix" => t.search_release_remix(),
        "soundtrack" => t.search_release_soundtrack(),
        _ => kind,
    };
    known.to_string()
}

/// Year and kind of a release.
fn release_facts(album: &CatalogAlbum, t: Translator) -> Vec<String> {
    let mut facts: Vec<String> = album_year(album).into_iter().collect();
    for kind in release_kinds(album).map(|kind| release_word(kind, t)) {
        if !facts.contains(&kind) {
            facts.push(kind);
        }
    }
    facts
}

/// Year, kind of release and number of songs.
fn album_facts(album: &CatalogAlbum, t: Translator) -> Option<String> {
    let mut facts = release_facts(album, t);
    let count = album.track_count.filter(|&count| count > 0);
    facts.extend(count.map(|count| t.player_track_count(u64::from(count))));
    (!facts.is_empty()).then(|| facts.join(" · "))
}

fn song_length(track: &CatalogTrack) -> Option<String> {
    let written = track.duration.as_deref().map(str::trim).filter(|length| !length.is_empty());
    let counted = track.duration_secs.or_else(|| track.to_track().duration_secs());
    counted.filter(|&secs| secs > 0).map(format_duration).or(written.map(str::to_string))
}

/// What tells this recording apart, unless its title says it already.
fn recording_detail(track: &CatalogTrack) -> Option<String> {
    let variant = track.variant_label.as_deref()?.trim();
    let said = fold_search_text(&track.title).contains(&fold_search_text(variant));
    (!variant.is_empty() && !said).then(|| variant.to_string())
}

fn fan_count(fans: u64, t: Translator) -> String {
    if fans >= 1_000_000 {
        t.search_fans_m(format!("{:.1}", fans as f64 / 1_000_000.0))
    } else if fans >= 1_000 {
        t.search_fans_k(format!("{:.1}", fans as f64 / 1_000.0))
    } else {
        t.search_fans_count(fans)
    }
}

/// What tells an artist from others of that name, else how many follow it.
fn artist_about(artist: &CatalogArtist, t: Translator) -> Option<String> {
    let about = artist.disambiguation.as_deref().map(str::trim).filter(|about| !about.is_empty());
    let fans = artist.fan_count.filter(|&fans| fans > 0);
    about.map(str::to_string).or_else(|| fans.map(|fans| fan_count(fans, t)))
}

fn initials(name: &str) -> String {
    let letters = name.split_whitespace().filter_map(|word| word.chars().find(|c| c.is_alphanumeric()));
    let letters: String = letters.take(2).flat_map(char::to_uppercase).collect();
    if letters.is_empty() {
        "?".to_string()
    } else {
        letters
    }
}

#[component]
pub fn ArtistAvatar(
    #[props(into)] name: String,
    #[props(default)] picture_url: Option<String>,
    /// Width, height and the size of the letters.
    #[props(into)]
    class: String,
) -> Element {
    let mut failed = use_signal(|| None::<String>);
    let picture = picture_url
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty() && failed.read().as_ref() != Some(url));

    rsx! {
        div {
            aria_hidden: "true",
            class: "rounded-full overflow-hidden bg-beet-surface-highest border border-beet-border-subtle flex items-center justify-center shrink-0 font-semibold text-beet-text-secondary {class}",
            if let Some(url) = picture {
                img {
                    key: "{url}",
                    src: "{url}",
                    alt: "",
                    loading: "lazy",
                    class: "w-full h-full object-cover",
                    onerror: move |_| failed.set(Some(url.clone())),
                }
            } else {
                {initials(&name)}
            }
        }
    }
}

/// The folder in the place of `Download & play`.
#[component]
pub fn FolderLegend(#[props(default = true)] songs: bool) -> Element {
    let folder = use_folder_answer();
    let actions = use_context::<CatalogActions>();
    rsx! {
        CatalogLegend {
            folder: folder.get(),
            songs,
            on_check: move |()| folder.check(),
            on_open_settings: move |()| actions.open_settings.call(()),
        }
    }
}

fn use_can_download() -> bool {
    use_folder_answer().get() == FolderCheck::Ready
}

fn use_song_state(track: &CatalogTrack) -> CatalogState {
    let actions = use_context::<CatalogActions>();
    use_memo(use_reactive(track, move |track| actions.song_state.call(track)))()
}

fn use_album_state(album: &CatalogAlbum) -> CatalogState {
    let actions = use_context::<CatalogActions>();
    use_memo(use_reactive(album, move |album| actions.album_state.call(album)))()
}

#[component]
pub fn CatalogSong(
    track: CatalogTrack,
    /// On the page of its album, where cover and album are known.
    #[props(default)]
    number: Option<u32>,
    /// Its whole album is on its way.
    #[props(default)]
    with_album: bool,
) -> Element {
    let actions = use_context::<CatalogActions>();
    let state = use_song_state(&track);
    use_say(&track.title, &state);
    let CatalogState { mut slot, reason, listed: in_transfers, now } = state;
    if with_album && slot == CatalogSlot::Get {
        slot = CatalogSlot::Getting { percent: None };
    }
    let cover_url = use_song_cover(&track);
    let listed = number.is_some();
    let album = album_of(&track).filter(|_| !listed);
    let artist = (track.artist_id.clone().unwrap_or_default(), track.artist.clone());
    let (opened, pressed) = (track.clone(), track.clone());
    let row = track.id.clone();
    let here = use_callback(move |()| actions.pressed_in(&row));
    let open = {
        let album = album.clone();
        move |()| match album.clone() {
            Some(album) => here.call(()).open_album.call(album),
            None => here.call(()).open_song.call(opened.clone()),
        }
    };

    rsx! {
        CatalogRow {
            kind: CatalogKind::Song,
            title: track.title.clone(),
            artist: track.artist.clone(),
            cover_url,
            number,
            detail: recording_detail(&track),
            album: (track.album_title.clone()).filter(|title| !listed && !title.trim().is_empty()),
            length: song_length(&track),
            slot: slot.clone(),
            now,
            reason,
            can_download: use_can_download(),
            notice: use_clip_notice(&track.key),
            clip: rsx! {
                ClipPlace { clip_key: track.key.clone(), title: track.title.clone(), owned: slot == CatalogSlot::Ready }
            },
            returned: actions.is_back_at(&track.id),
            on_open: (!listed).then(|| EventHandler::new(open)),
            on_slot: move |()| actions.press_song.call(pressed.clone()),
            on_artist: move |()| here.call(()).open_artist.call(artist.clone()),
            on_album: (album.clone()).map(|album| EventHandler::new(move |()| here.call(()).open_album.call(album.clone()))),
            SongEntries { track, slot, in_transfers, album }
        }
    }
}

/// What the dots of a song offer, beside its row and on its page.
#[component]
fn SongEntries(
    track: CatalogTrack,
    slot: CatalogSlot,
    in_transfers: bool,
    #[props(default)] album: Option<CatalogAlbum>,
) -> Element {
    let t = use_i18n();
    let actions = use_context::<CatalogActions>();
    let folder = use_folder_answer().get();
    let busy = matches!(slot, CatalogSlot::Getting { .. });
    let held = busy || folder != FolderCheck::Ready;
    let is_there = matches!(slot, CatalogSlot::InTransfers { .. });
    let tracked = is_there || in_transfers && (busy || slot == CatalogSlot::Failed);
    let (play, only, row) = (track.clone(), track.clone(), track.id.clone());

    rsx! {
        if tracked {
            StudioMenuItem {
                icon: rsx! { IconActivity { size: 16 } },
                label: t.search_view_transfer(),
                on_pick: move |()| actions.view_transfers.call(()),
            }
        }
        if slot != CatalogSlot::Ready && !is_there {
            StudioMenuItem {
                icon: rsx! { IconCloudPlay { size: 16 } },
                label: t.search_download_play(),
                hint: folder_hint(folder, t),
                disabled: held,
                on_pick: move |()| actions.get_song.call((play.clone(), true)),
            }
            StudioMenuItem {
                icon: rsx! { IconDownload { size: 16 } },
                label: t.search_download_only(),
                disabled: held,
                on_pick: move |()| actions.get_song.call((only.clone(), false)),
            }
        }
        if !is_there {
            StudioMenuItem {
                icon: rsx! { IconSlidersHorizontal { size: 16 } },
                label: t.search_pick_a_source(),
                on_pick: move |()| actions.sources.call(DownloadQuery::from(track.to_track())),
            }
        }
        if let Some(album) = album {
            StudioMenuItem {
                icon: rsx! { IconDisc3 { size: 16 } },
                label: t.search_see_album(),
                on_pick: move |()| actions.pressed_in(&row).open_album.call(album.clone()),
            }
        }
    }
}

fn folder_hint(folder: FolderCheck, t: Translator) -> Option<String> {
    (folder == FolderCheck::Missing).then(|| t.search_no_folder_download().to_string())
}

#[component]
pub fn CatalogAlbumRow(
    album: CatalogAlbum,
    /// On the page of its artist, where the year and the kind tell more than the name.
    #[props(default)]
    of_artist: bool,
) -> Element {
    let t = use_i18n();
    let actions = use_context::<CatalogActions>();
    let state = use_album_state(&album);
    use_say(&album.title, &state);
    let cover_url = use_album_cover(&album);
    let CatalogState { slot, reason, listed, now } = state;
    let artist = (album.artist_id.clone().unwrap_or_default(), album.artist.clone());
    let (opened, pressed) = (album.clone(), album.clone());
    let row = album.id.clone();

    rsx! {
        CatalogRow {
            kind: CatalogKind::Album,
            title: album.title.clone(),
            artist: album.artist.clone(),
            cover_url,
            detail: album_year(&album),
            facts: of_artist.then(|| release_facts(&album, t).join(" · ")),
            slot: slot.clone(),
            now,
            reason,
            can_download: use_can_download(),
            returned: actions.is_back_at(&album.id),
            on_open: move |()| actions.open_album.call(opened.clone()),
            on_slot: move |()| actions.press_album.call(pressed.clone()),
            on_artist: move |()| actions.pressed_in(&row).open_artist.call(artist.clone()),
            AlbumEntries { album, slot, in_transfers: listed, on_page: false }
        }
    }
}

/// What the dots of an album offer, beside its row and on its page.
#[component]
fn AlbumEntries(
    album: CatalogAlbum,
    slot: CatalogSlot,
    in_transfers: bool,
    on_page: bool,
) -> Element {
    let t = use_i18n();
    let actions = use_context::<CatalogActions>();
    let folder = use_folder_answer().get();
    let busy = matches!(slot, CatalogSlot::Getting { .. });
    let is_there = matches!(slot, CatalogSlot::InTransfers { .. });
    let tracked = is_there || in_transfers && (busy || slot == CatalogSlot::Failed);
    let editions = actions.editions.filter(|_| on_page || album.mbid.is_some());
    let (get, source, opened) = (album.clone(), album.clone(), album.clone());

    rsx! {
        if tracked {
            StudioMenuItem {
                icon: rsx! { IconActivity { size: 16 } },
                label: t.search_view_transfer(),
                on_pick: move |()| actions.view_transfers.call(()),
            }
        }
        if slot != CatalogSlot::Ready && !is_there {
            StudioMenuItem {
                icon: rsx! { IconDownload { size: 16 } },
                label: t.search_download_only(),
                hint: folder_hint(folder, t),
                disabled: busy || folder != FolderCheck::Ready,
                on_pick: move |()| actions.get_album.call(get.clone()),
            }
        }
        if !is_there {
            StudioMenuItem {
                icon: rsx! { IconSlidersHorizontal { size: 16 } },
                label: t.search_pick_a_source(),
                on_pick: move |()| actions.sources.call(DownloadQuery::new(vec![]).album(source.to_album())),
            }
        }
        if let Some(editions) = editions {
            StudioMenuItem {
                icon: rsx! { IconMusic { size: 16 } },
                label: t.search_choose_edition_aria(),
                on_pick: move |()| editions.call(opened.clone()),
            }
        }
        if !on_page {
            StudioMenuItem {
                icon: rsx! { IconDisc3 { size: 16 } },
                label: t.search_see_album(),
                on_pick: move |()| actions.open_album.call(album.clone()),
            }
        }
    }
}

/// What a tab of Search leaves of the results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchFilter {
    #[default]
    All,
    Tracks,
    Albums,
    Artists,
}

impl SearchFilter {
    pub const TABS: [Self; 4] = [Self::All, Self::Tracks, Self::Albums, Self::Artists];

    pub fn as_slug(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Tracks => "tracks",
            Self::Albums => "albums",
            Self::Artists => "artists",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        let slug = slug.trim().to_ascii_lowercase();
        Self::TABS.into_iter().find(|tab| tab.as_slug() == slug)
    }

    fn label(self, t: Translator) -> &'static str {
        match self {
            Self::All => t.search_filter_all(),
            Self::Tracks => t.library_tracks(),
            Self::Albums => t.library_albums(),
            Self::Artists => t.library_artists(),
        }
    }

    fn catalog_section(self) -> Option<CatalogSection> {
        match self {
            Self::All => None,
            Self::Tracks => Some(CatalogSection::Tracks),
            Self::Albums => Some(CatalogSection::Albums),
            Self::Artists => Some(CatalogSection::Artists),
        }
    }

    /// What Sources looks for when the listener turns there from this tab. None leaves the choice.
    pub fn scope(self) -> Option<DirectSearchScope> {
        match self {
            Self::All | Self::Artists => None,
            Self::Tracks => Some(DirectSearchScope::Files),
            Self::Albums => Some(DirectSearchScope::Folders),
        }
    }

    pub fn shows_tracks(self) -> bool {
        matches!(self, Self::All | Self::Tracks)
    }

    pub fn shows_albums(self) -> bool {
        matches!(self, Self::All | Self::Albums)
    }

    pub fn shows_artists(self) -> bool {
        matches!(self, Self::All | Self::Artists)
    }

    /// Whether there is something that only another tab shows.
    pub fn hides(self, tracks: bool, albums: bool, artists: bool) -> bool {
        (tracks && !self.shows_tracks())
            || (albums && !self.shows_albums())
            || (artists && !self.shows_artists())
    }
}

/// The tabs under the field. What they filter is `search-{slug}-panel`.
#[component]
pub fn SearchTabs(selected: SearchFilter, on_select: EventHandler<SearchFilter>) -> Element {
    let t = use_i18n();
    let tabs = SearchFilter::TABS.map(|tab| (format!("search-{}", tab.as_slug()), tab.label(t).to_string()));
    rsx! {
        TextTabs {
            label: t.search_filters(),
            tabs: tabs.to_vec(),
            selected: SearchFilter::TABS.iter().position(|tab| *tab == selected).unwrap_or(0),
            on_select: move |at: usize| on_select.call(SearchFilter::TABS[at]),
            spread: true,
            class: "sm:mt-[12px]",
        }
    }
}

/// What the catalog has beside the library, or why it has nothing. Only what stands beside its name
/// changes while it searches or when another provider answers.
#[component]
pub fn CatalogResults(
    filter: SearchFilter,
    search: CatalogSearcher<CatalogAnswer>,
    /// The library stands above it and has not answered yet.
    waiting: bool,
    /// The library could not be searched, which is said together with the end of the search.
    #[props(default)]
    library_missed: bool,
    /// The library has something that only another tab shows.
    #[props(default)]
    library_has_more: bool,
    /// Without what the library has already.
    songs: Vec<CatalogTrack>,
    albums: Vec<CatalogAlbum>,
    /// Turns to Sources with the same words, without searching.
    on_try_sources: Callback,
    on_settings: Callback,
    /// Turns to another tab with the same words.
    on_tab: Callback<SearchFilter>,
) -> Element {
    let t = use_i18n();
    let state = search.state();
    let state = state.read();
    let tab = filter.catalog_section();
    let answer = state.answer().filter(|_| !waiting);
    let rows = answer.map(|answer| answer.rows(songs.len(), albums.len()));
    let mut card = state.end(rows.as_ref(), tab).filter(|_| !waiting);
    if let Some(card) = &mut card {
        let has_more = library_has_more || rows.as_ref().is_some_and(|rows| rows.of(None) > 0);
        card.end.offers_all |= tab.is_some() && has_more;
    }
    let gap = state.gap(rows.as_ref()).filter(|_| tab.is_none());
    let searching = waiting || state.is_running();
    let query = state.ask().map(|ask| ask.query.clone()).unwrap_or_default();
    use_clips(answer.is_some(), Some(query.clone()));
    let has_rows = rows.as_ref().is_some_and(|rows| rows.of(tab) > 0);
    let provider = answer.map(|answer| answer.found.provider);
    let offers_musicbrainz = has_rows
        && card.is_none()
        && (!searching || gap.is_some())
        && provider != Some(CatalogProvider::Musicbrainz);
    let is_shown = has_rows || rows.as_ref().is_some_and(|rows| rows.is_pending(tab));
    let is_bare = searching && card.is_none() && !is_shown;
    let parts = answer.zip(rows.as_ref()).map(|(answer, rows)| {
        let found = &answer.found;
        let page = search.page(state.question(), &answer.rows(found.tracks.len(), found.albums.len()));
        page.parts(tab, rows, |kind, at| match kind {
            CatalogSection::Tracks => songs.contains(&found.tracks[at]),
            CatalogSection::Albums => albums.contains(&found.albums[at]),
            CatalogSection::Artists => true,
        })
    });
    let said = use_said_region();
    let note = if searching {
        Some(t.search_searching().to_string())
    } else {
        provider.map(|provider| provider.display_name().to_string())
    };
    let end = card.map(|card| card.end);
    let spoken = catalog_spoken(
        searching,
        library_missed,
        end,
        rows.as_ref(),
        tab,
        &query,
        t,
    );
    let spoken = use_said_once((state.round(), tab), spoken);
    let buttons = (end.map(|end| end.why), gap, offers_musicbrainz);
    // The place that was asked for again stays in sight, and its heading there.
    let mut tried = use_hook(|| CopyValue::new(None::<(u64, &'static str)>));
    let question = state.question();
    let place = tried.peek().filter(|(of, _)| *of == question);
    let title = match place {
        _ if card.is_some() => NOTICE_TITLE_ID,
        Some((_, heading)) => heading,
        None => CATALOG_HEADING_ID,
    };
    let pressed = use_focus_after_press(query.clone(), buttons, title);

    let all_artists = use_callback(move |()| {
        on_tab.call(SearchFilter::Artists);
        focus::on_id_if_lost(&[CATALOG_HEADING_ID]);
    });

    let words = query.clone();
    let ask = move |provider| search.search(&words, provider, 0);
    let (ask_musicbrainz, ask_default) = (ask.clone(), ask);

    rsx! {
        section { onclick: move |_| pressed.call(()),
            {said}
            SpokenEnd { words: spoken }
            if has_rows || (searching && card.is_none()) {
                SearchHeading { title: t.search_catalog_heading(), id: CATALOG_HEADING_ID, note }
            }
            if let Some((answer, parts)) = answer.zip(parts).filter(|_| has_rows || card.is_none()) {
                CatalogMatches {
                    found: answer.found.clone(),
                    parts,
                    asking: state.is_waiting(),
                    on_try_again: move |heading| {
                        tried.set(Some((question, heading)));
                        search.try_again();
                    },
                    on_all_artists: tab.is_none().then_some(all_artists),
                }
                if offers_musicbrainz {
                    SearchMusicBrainz {
                        on_search: move |()| ask_musicbrainz(Some(CatalogProvider::Musicbrainz)),
                    }
                }
            }
            if is_bare {
                SongRowsLoading { count: 3 }
            }
            if let Some(card) = card {
                div { class: if has_rows { "mt-[24px] sm:mt-[32px]" },
                    CatalogNotice {
                        card,
                        tab,
                        query,
                        on_try_again: move |()| search.try_again(),
                        on_musicbrainz: move |()| search.ask_musicbrainz(),
                        on_default: move |()| ask_default(None),
                        on_try_sources,
                        on_settings,
                        on_show_all: move |()| on_tab.call(SearchFilter::All),
                    }
                }
            }
        }
    }
}

/// Stands in the place of rows.
#[component]
fn NoRowsLine(
    section: CatalogSection,
    why: PartShows,
    asking: bool,
    /// Gets the id of the heading above, which is the first of its kind.
    on_try_again: Callback<&'static str>,
) -> Element {
    let t = use_i18n();
    let (id, heading, missed, none) = match section {
        CatalogSection::Tracks => (
            "catalog-missed-tracks",
            "catalog-tracks-0",
            t.search_gap_tracks(),
            t.search_catalog_none_tracks(),
        ),
        CatalogSection::Albums => (
            "catalog-missed-albums",
            "catalog-albums-0",
            t.search_gap_albums(),
            t.search_catalog_none_albums(),
        ),
        CatalogSection::Artists => (
            "catalog-missed-artists",
            "catalog-artists-0",
            t.search_gap_artists(),
            t.search_catalog_none_artists(),
        ),
    };
    let on_try_again = use_callback(move |()| on_try_again.call(heading));
    rsx! {
        match why {
            PartShows::Pending => rsx! { SongRowsLoading { count: 1 } },
            // As high as the row that kept the place.
            _ => rsx! {
                div { class: "min-h-[62px] flex items-center",
                    if why == PartShows::Missed {
                        MissedLine { id, words: missed, working: asking, on_try_again }
                    } else {
                        p { class: "text-[13px] leading-[18px] text-beet-text-tertiary", "{none}" }
                    }
                }
            },
        }
    }
}

/// How many artists stand beside the other kinds, so that songs are in view on a phone. They fill
/// their lines: of two or three on a narrow page, and of four on a wide one (`lg`).
const SOME_ARTISTS: [usize; 2] = [6, 8];

/// The class of what is there on a narrow page, on a wide one or on both. None when on neither.
fn only_on([narrow, wide]: [bool; 2]) -> Option<&'static str> {
    match (narrow, wide) {
        (true, true) => Some(""),
        (true, false) => Some("lg:hidden"),
        (false, true) => Some("max-lg:hidden"),
        (false, false) => None,
    }
}

/// The parts of the answer that are there, from the top.
#[component]
fn CatalogMatches(
    found: UnifiedCatalogSearch,
    parts: Vec<CatalogPart>,
    asking: bool,
    on_try_again: Callback<&'static str>,
    /// Leads to all artists. None where they are shown.
    on_all_artists: Option<Callback>,
) -> Element {
    use CatalogSection::{Albums, Artists, Tracks};
    let t = use_i18n();
    let first = |kinds: &[CatalogSection]| {
        let mut parts = parts.iter();
        parts.position(|part| matches!(part.shows, PartShows::Rows(_)) && kinds.contains(&part.kind))
    };
    // Songs that come below albums have their own, and that of the albums stays.
    let legends = [first(&[Tracks]), first(&[Tracks, Albums])];
    let shown = parts.iter().enumerate().filter_map(|(at, part)| {
        let kind = part.kind;
        let nth = parts[..at].iter().filter(|part| part.kind == kind).count();
        let id = format!("catalog-{kind:?}-{nth}").to_lowercase();
        let (place, leads_to_all) = match &part.shows {
            PartShows::Rows(rows) if kind == Artists && on_all_artists.is_some() => {
                let (from, last) = (rows[0], rows[rows.len() - 1]);
                let is_there = SOME_ARTISTS.map(|most| from <= most);
                let has_more = SOME_ARTISTS.map(|most| from <= most && most <= last);
                (only_on(is_there)?, only_on(has_more))
            }
            _ => ("", None),
        };
        Some((id, part.clone(), legends.contains(&Some(at)), place, leads_to_all.zip(on_all_artists)))
    });

    rsx! {
        for (id, CatalogPart { kind, shows, is_named }, has_legend, place, show_all) in shown {
            div { key: "{id}", class: place,
                if is_named {
                    CatalogSubheading {
                        id: id.clone(),
                        title: match kind {
                            Tracks => t.library_tracks(),
                            Albums => t.library_albums(),
                            Artists => t.library_artists(),
                        },
                        if has_legend {
                            FolderLegend { songs: kind == Tracks }
                        }
                        if let Some((class, on_press)) = show_all {
                            ShowAll { class, of: id.clone(), on_press }
                        }
                    }
                }
                match (shows, kind) {
                    (PartShows::Rows(rows), Tracks) => rsx! {
                        div { class: SONG_ROWS, role: "list", aria_label: t.library_tracks(),
                            for track in rows.into_iter().map(|at| found.tracks[at].clone()) {
                                CatalogSong { key: "{track.id}", track }
                            }
                        }
                    },
                    (PartShows::Rows(rows), Albums) => rsx! {
                        div { class: SONG_ROWS, role: "list", aria_label: t.library_albums(),
                            for album in rows.into_iter().map(|at| found.albums[at].clone()) {
                                CatalogAlbumRow { key: "{album.id}", album }
                            }
                        }
                    },
                    (PartShows::Rows(rows), Artists) => rsx! {
                        CatalogArtists {
                            artists: rows.into_iter().filter_map(|at| {
                                let is_there = SOME_ARTISTS.map(|most| on_all_artists.is_none() || at < most);
                                Some((found.artists[at].clone(), only_on(is_there)?))
                            }).collect::<Vec<_>>(),
                        }
                    },
                    (why, section) => rsx! {
                        NoRowsLine { section, why, asking, on_try_again }
                    },
                }
            }
        }
    }
}

/// Leads to the tab with the rows that are left out here.
#[component]
fn ShowAll(
    #[props(default)] class: &'static str,
    /// The id of the heading that says what it shows.
    #[props(default)]
    of: Option<String>,
    on_press: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    rsx! {
        button {
            r#type: "button",
            class: "inline-flex items-center min-h-[44px] rounded-[4px] text-[14px] leading-[20px] font-semibold text-beet-leaf-text hover:underline cursor-pointer {FOCUS_RING}",
            class: "{class}",
            aria_describedby: of,
            onclick: move |_| on_press.call(()),
            "{t.search_catalog_show_all()}"
        }
    }
}

/// Offline, when the library has nothing under this tab.
#[component]
pub fn NoLibraryRows(
    /// Another tab shows something.
    has_more: bool,
    on_show_all: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    rsx! {
        p { class: "mt-[8px] text-[13px] leading-[18px] text-beet-text-tertiary",
            "{t.search_no_cached_matches()}"
        }
        if has_more {
            ShowAll { on_press: on_show_all }
        }
    }
}

#[component]
fn CatalogArtists(
    /// Each with its class of [`only_on`].
    artists: Vec<(CatalogArtist, &'static str)>,
) -> Element {
    let t = use_i18n();
    let actions = use_context::<CatalogActions>();
    rsx! {
        // Rows bring the same 9 px of air under them.
        div { class: "grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-[12px] sm:gap-[16px] mb-[9px]",
            for (artist, place) in artists {
                button {
                    key: "{artist.id}",
                    r#type: "button",
                    onmounted: {
                        let returned = actions.is_back_at(&artist.id);
                        move |evt: MountedEvent| focus_if(returned, evt)
                    },
                    class: "flex items-center gap-3 p-2.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors cursor-pointer min-w-0 group",
                    class: "{place}",
                    onclick: {
                        let link = (artist.id.clone(), artist.name.clone());
                        move |_| actions.open_artist.call(link.clone())
                    },
                    ArtistAvatar {
                        name: artist.name.clone(),
                        picture_url: artist.picture_url.clone(),
                        class: "w-[44px] h-[44px] text-[13px]",
                    }
                    div { class: "min-w-0",
                        p { class: "text-[13px] font-semibold text-beet-text-primary line-clamp-2 [overflow-wrap:anywhere] group-hover:text-beet-leaf-text transition-colors",
                            "{artist.name}"
                        }
                        if let Some(about) = artist_about(&artist, t) {
                            p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary line-clamp-2",
                                "{about}"
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A page shows what the library has of it, whatever was found in Search.
fn use_look_up(artist: String, title: Option<String>) {
    let actions = use_context::<CatalogActions>();
    use_effect(use_reactive(&(artist, title), move |names| actions.look_up.call(names)));
}

/// An artist of the catalog. `page` is empty while it loads.
#[component]
pub fn CatalogArtistPage(
    name: String,
    page: ArtistPage,
    miss: Option<PageMiss>,
    /// Where Back leads to.
    back: String,
    on_back: EventHandler<()>,
    on_retry: EventHandler<()>,
    on_settings: EventHandler<()>,
    /// The tab of the releases. The page holds it, so it is still chosen after Back.
    releases: Option<ReleaseKind>,
    on_releases: EventHandler<Option<ReleaseKind>>,
    on_albums_seen: EventHandler<()>,
    /// Shows the albums that came late.
    on_late: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let catalog = page.catalog();
    let late = page.late().len();
    let artist = catalog.map(|catalog| catalog.artist.clone());
    let said = use_said_region();
    let actions = use_context::<CatalogActions>();
    let returning = catalog.is_some_and(|catalog| {
        let songs = catalog.top_tracks.iter().map(|track| &track.id);
        let albums = catalog.albums.iter().map(|album| &album.id);
        let others = catalog.others.iter().map(|other| &other.id);
        actions.is_back_at_one(songs.chain(albums).chain(others))
    });
    use_look_up(name.clone(), None);
    use_clips(catalog.is_some(), None);
    let first_late = page.late().first().map(|album| album.id.clone());
    let show_late = move |()| {
        let mut returned = actions.returned;
        returned.set(first_late.clone());
        on_releases.call(None);
        on_late.call(());
    };

    rsx! {
        section { class: "space-y-[20px] sm:space-y-[24px]",
            {said}
            SearchBack { label: back, returning, on_back }
            header { class: "flex items-center gap-[12px] sm:gap-[16px]",
                ArtistAvatar {
                    name: name.clone(),
                    picture_url: artist.as_ref().and_then(|artist| artist.picture_url.clone()),
                    class: "w-[64px] h-[64px] sm:w-[96px] sm:h-[96px] text-[18px]",
                }
                div { class: "flex-1 min-w-0",
                    h2 {
                        id: CATALOG_PAGE_TITLE_ID,
                        tabindex: "-1",
                        class: "outline-none text-[18px] leading-[24px] sm:text-[20px] sm:leading-[28px] font-semibold text-beet-text-primary [overflow-wrap:anywhere]",
                        "{name}"
                    }
                    p { class: "min-h-[18px] text-[13px] leading-[18px] text-beet-text-secondary",
                        {artist.as_ref().and_then(|artist| artist_about(artist, t))}
                    }
                }
            }
            CatalogPageNotice { miss, name: name.clone(), on_try_again: on_retry, on_settings }
            if let Some(catalog) = catalog {
                if !catalog.others.is_empty() {
                    OtherArtists { name: catalog.artist.name.clone(), others: catalog.others.clone() }
                }
                if catalog.top_tracks.is_empty() && catalog.albums.is_empty() && !catalog.pending.is_empty() {
                    SongRowsLoading { label: t.search_loading_discography(&name) }
                } else if catalog.top_tracks.is_empty() && catalog.albums.is_empty() {
                    p { class: "text-[13px] text-beet-text-tertiary", "{t.search_no_releases_artist()}" }
                } else {
                    div {
                        if !catalog.top_tracks.is_empty() {
                            CatalogSubheading { title: t.search_top_tracks(), FolderLegend {} }
                            div { class: SONG_ROWS, role: "list", aria_label: t.search_top_tracks(),
                                for track in catalog.top_tracks.clone() {
                                    CatalogSong { key: "{track.id}", track }
                                }
                            }
                        }
                        if !catalog.albums.is_empty() {
                            Discography {
                                albums: catalog.albums.clone(),
                                complete: catalog.albums_complete && catalog.singles_complete,
                                folder: catalog.top_tracks.is_empty(),
                                picked: releases,
                                on_pick: on_releases,
                                late,
                                on_seen: on_albums_seen,
                                on_late: show_late,
                            }
                        }
                    }
                }
            } else if miss.is_none() {
                SongRowsLoading { label: t.search_loading_discography(&name) }
            }
        }
    }
}

#[component]
fn OtherArtists(name: String, others: Vec<CatalogArtist>) -> Element {
    let t = use_i18n();
    let actions = use_context::<CatalogActions>();
    rsx! {
        div { class: "space-y-[8px]",
            p { class: "text-[13px] leading-[18px] text-beet-text-tertiary",
                "{t.search_other_artists_named(&name)}"
            }
            div { class: "flex flex-wrap gap-[8px]",
                for other in others {
                    button {
                        key: "{other.id}",
                        r#type: "button",
                        onmounted: {
                            let returned = actions.is_back_at(&other.id);
                            move |evt: MountedEvent| focus_if(returned, evt)
                        },
                        class: "inline-flex items-center min-h-[44px] sm:min-h-[36px] py-[6px] px-[12px] rounded-[8px] border border-beet-border-default text-left text-[13px] text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-strong transition-colors cursor-pointer",
                        onclick: {
                            let link = (other.id.clone(), other.name.clone());
                            move |_| actions.open_artist.call(link.clone())
                        },
                        match other.disambiguation.as_deref().map(str::trim) {
                            Some(about) if !about.is_empty() => format!("{} ({about})", other.name),
                            _ => other.name.clone(),
                        }
                    }
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseKind {
    Album,
    Ep,
    Single,
}

impl ReleaseKind {
    fn of(album: &CatalogAlbum) -> Self {
        let known = release_kinds(album).find_map(|kind| match kind.to_ascii_lowercase().as_str() {
            "single" => Some(Self::Single),
            "ep" => Some(Self::Ep),
            "album" => Some(Self::Album),
            _ => None,
        });
        known.unwrap_or(Self::Album)
    }

    fn label(self, t: Translator) -> &'static str {
        match self {
            Self::Album => t.library_albums(),
            Self::Ep => t.search_desktop_eps(),
            Self::Single => t.search_desktop_singles(),
        }
    }
}

/// Everything an artist released, with a tab for each kind there is.
#[component]
fn Discography(
    albums: Vec<CatalogAlbum>,
    complete: bool,
    /// Nothing above says where downloads go.
    folder: bool,
    picked: Option<ReleaseKind>,
    on_pick: EventHandler<Option<ReleaseKind>>,
    /// How many more were found meanwhile.
    late: usize,
    on_seen: EventHandler<()>,
    on_late: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let folder = folder && !use_can_download();
    let kinds: Vec<ReleaseKind> = [ReleaseKind::Album, ReleaseKind::Ep, ReleaseKind::Single]
        .into_iter()
        .filter(|kind| albums.iter().any(|album| ReleaseKind::of(album) == *kind))
        .collect();
    let shown = picked.filter(|kind| kinds.contains(kind));
    let tabs: Vec<Option<ReleaseKind>> =
        std::iter::once(None).chain(kinds.iter().copied().map(Some)).collect();
    let words = tabs.iter().enumerate().map(|(at, kind)| {
        let word = kind.map_or(t.search_filter_all(), |kind| kind.label(t));
        (format!("releases-{at}"), word.to_string())
    });
    let selected = tabs.iter().position(|tab| *tab == shown).unwrap_or(0);
    let mut is_seen = use_signal(|| false);

    rsx! {
        div {
            onvisible: move |evt| {
                if !*is_seen.peek() && evt.is_intersecting().unwrap_or(false) {
                    is_seen.set(true);
                    on_seen.call(());
                }
            },
            CatalogSubheading { title: t.search_albums_eps_singles(),
                span { role: "status", class: if late == 0 { "sr-only" },
                    if late > 0 {
                        button {
                            r#type: "button",
                            class: "min-h-[44px] text-[13px] leading-[18px] text-right font-semibold text-beet-leaf-text hover:underline cursor-pointer {FOCUS_RING}",
                            onclick: move |_| on_late.call(()),
                            "{t.search_releases_more(late as u64)}"
                        }
                    }
                }
                if late > 0 {
                } else if folder {
                    FolderLegend { songs: false }
                } else if !complete {
                    span { class: "text-[13px] leading-[18px] text-right text-beet-text-tertiary",
                        "{t.search_releases_incomplete()}"
                    }
                }
            }
            if kinds.len() > 1 {
                TextTabs {
                    label: t.search_filters(),
                    tabs: words.collect::<Vec<_>>(),
                    selected,
                    on_select: {
                        let tabs = tabs.clone();
                        move |at: usize| on_pick.call(tabs[at])
                    },
                    class: "mb-[8px]",
                }
            }
            div {
                id: "releases-{selected}-panel",
                role: (kinds.len() > 1).then_some("tabpanel"),
                aria_labelledby: (kinds.len() > 1).then(|| format!("releases-{selected}-tab")),
                div { class: SONG_ROWS, role: "list", aria_label: t.search_albums_eps_singles(),
                    for album in albums.into_iter().filter(|album| shown.is_none_or(|kind| ReleaseKind::of(album) == kind)) {
                        CatalogAlbumRow { key: "{album.id}", album, of_artist: true }
                    }
                }
            }
        }
    }
}

/// The songs with the numbers they have on their disc, and a heading per disc when there are more.
#[component]
fn AlbumTracks(tracks: Vec<CatalogTrack>, with_album: bool) -> Element {
    let t = use_i18n();
    let discs: Vec<&[CatalogTrack]> = tracks.chunk_by(|a, b| a.disc == b.disc).collect();
    let has_more = discs.len() > 1;
    rsx! {
        for (at, songs) in discs.into_iter().enumerate() {
            {
                let title = match songs[0].disc.filter(|_| has_more) {
                    Some(disc) => t.search_disc_number(disc),
                    None => t.library_tracks().to_string(),
                };
                rsx! {
                    div { key: "{at}",
                        CatalogSubheading { title: title.clone(),
                            if at == 0 {
                                FolderLegend {}
                            }
                        }
                        div { class: SONG_ROWS, role: "list", aria_label: title,
                            for (place, track) in songs.iter().cloned().enumerate() {
                                CatalogSong {
                                    key: "{place}-{track.id}",
                                    number: track.position.unwrap_or(place as u32 + 1),
                                    track,
                                    with_album,
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// An album of the catalog. `tracks` is none while they load.
#[component]
pub fn CatalogAlbumPage(
    album: CatalogAlbum,
    tracks: Option<Vec<CatalogTrack>>,
    #[props(default)] miss: Option<PageMiss>,
    /// Where Back leads to. Without it the page stands inside another one.
    #[props(default)]
    back: Option<String>,
    #[props(default)] on_back: EventHandler<()>,
    #[props(default)] on_retry: EventHandler<()>,
    #[props(default)] on_settings: EventHandler<()>,
    /// Leads somewhere else than to the artist in the catalog.
    #[props(default)]
    on_artist: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let actions = use_context::<CatalogActions>();
    let listed = tracks.as_ref().map(Vec::len).filter(|&count| count > 0);
    let album = CatalogAlbum {
        track_count: album.track_count.or(listed.map(|count| count as u32)),
        ..album
    };
    use_look_up(album.artist.clone(), Some(album.title.clone()));
    use_clips(tracks.is_some(), None);
    let said = use_said_region();
    let returning = actions.is_back_at(ARTIST_LINE)
        || actions.is_back_at_one(tracks.iter().flatten().map(|track| &track.id));
    let state = use_album_state(&album);
    use_say(&album.title, &state);
    let CatalogState { slot, reason, listed: in_transfers, .. } = state;
    let with_album = matches!(slot, CatalogSlot::Getting { .. });
    let facts = album_facts(&album, t);
    let cover_url = use_album_cover(&album);
    let artist = (album.artist_id.clone().unwrap_or_default(), album.artist.clone());
    let pressed = album.clone();
    // This edition may be gone, so they are looked for by the album or its names.
    let sought = CatalogAlbum { mbid: album.release_group_mbid.clone(), ..album.clone() };
    let other_editions = use_callback(move |()| {
        if let Some(editions) = actions.editions {
            editions.call(sought.clone());
        }
    });

    rsx! {
        section { class: "space-y-[20px] sm:space-y-[24px]",
            {said}
            if let Some(label) = back {
                SearchBack { label, returning, on_back }
            }
            CatalogDetailHead {
                kind: CatalogKind::Album,
                title: album.title.clone(),
                artist: album.artist.clone(),
                cover_url,
                facts,
                edition: edition_facts(&album, t),
                slot: slot.clone(),
                reason,
                can_download: use_can_download(),
                returned: actions.is_back_at(ARTIST_LINE),
                on_slot: move |()| actions.press_album.call(pressed.clone()),
                on_artist: move |()| match on_artist {
                    Some(open) => open.call(()),
                    None => actions.pressed_in(ARTIST_LINE).open_artist.call(artist.clone()),
                },
                AlbumEntries { album: album.clone(), slot, in_transfers, on_page: true }
            }
            CatalogPageNotice {
                miss,
                name: album.title.clone(),
                on_try_again: on_retry,
                on_settings,
                on_editions: actions.editions.map(|_| other_editions),
            }
            if miss.is_none() {
                match tracks {
                    Some(tracks) if !tracks.is_empty() => rsx! { AlbumTracks { tracks, with_album } },
                    tracks => rsx! {
                        div {
                            CatalogSubheading { title: t.library_tracks(), FolderLegend {} }
                            if tracks.is_none() {
                                SongRowsLoading { label: t.search_loading_title(&album.title), numbered: true }
                            } else {
                                p { class: "text-[13px] text-beet-text-tertiary", "{t.search_no_tracklist()}" }
                            }
                        }
                    },
                }
            }
        }
    }
}

/// Everything the catalog knows about a song that belongs to no album.
#[component]
pub fn CatalogSongPage(track: CatalogTrack, back: String, on_back: EventHandler<()>) -> Element {
    let actions = use_context::<CatalogActions>();
    let said = use_said_region();
    let state = use_song_state(&track);
    use_say(&track.title, &state);
    let CatalogState { slot, reason, listed: in_transfers, .. } = state;
    let artist = (track.artist_id.clone().unwrap_or_default(), track.artist.clone());
    let facts: Vec<String> = [
        recording_detail(&track),
        track.album_title.clone().filter(|title| !title.trim().is_empty()),
        song_length(&track),
    ]
    .into_iter()
    .flatten()
    .collect();
    let pressed = track.clone();
    let cover_url = use_song_cover(&track);

    rsx! {
        section { class: "space-y-[20px] sm:space-y-[24px]",
            {said}
            SearchBack { label: back, returning: actions.is_back_at(ARTIST_LINE), on_back }
            div {
                CatalogDetailHead {
                    kind: CatalogKind::Song,
                    title: track.title.clone(),
                    artist: track.artist.clone(),
                    cover_url,
                    facts: Some(facts.join(" · ")).filter(|facts| !facts.is_empty()),
                    slot: slot.clone(),
                    reason,
                    can_download: use_can_download(),
                    returned: actions.is_back_at(ARTIST_LINE),
                    on_slot: move |()| actions.press_song.call(pressed.clone()),
                    on_artist: move |()| actions.pressed_in(ARTIST_LINE).open_artist.call(artist.clone()),
                    SongEntries { track, slot, in_transfers }
                }
                // As high as the folder needs when it has something to say.
                div { class: "flex justify-end items-start min-h-[44px] mt-[8px]", FolderLegend {} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    mod clips;
    mod results;

    use super::*;
    use crate::components::search::{use_folder_answer_provider, Pending};
    use shared::catalog_search::CatalogTrouble;
    use shared::download::DownloadProgress;
    use crate::components::simple::testing::listening_now;
    use crate::components::simple::{
        click, click_and_find, come_into_view, load, settle, settle_and_find, Buttons,
    };
    use shared::metadata::ArtistCatalog;
    use dioxus::core::ElementId;
    use std::cell::{Cell, RefCell};

    thread_local! {
        static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static FOLDER: Cell<Option<bool>> = const { Cell::new(Some(true)) };
        static LOOKED_UP: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn asked(what: impl Into<String>) {
        ASKED.with_borrow_mut(|asked| asked.push(what.into()));
    }

    fn track(title: &str, album: Option<&str>) -> CatalogTrack {
        CatalogTrack {
            id: format!("deezer:track:{title}"),
            title: title.into(),
            artist: "Static Harbor".into(),
            artist_id: Some("deezer:artist:1".into()),
            album_id: album.map(|title| format!("deezer:album:{title}")),
            album_title: album.map(str::to_string),
            release_date: None,
            duration: None,
            duration_secs: Some(225),
            mbid: None,
            release_mbid: None,
            cover_url: None,
            variant_label: None,
            provider: CatalogProvider::Deezer,
            key: None,
            disc: None,
            position: None,
            release_group_mbid: None,
        }
    }

    fn album(title: &str) -> CatalogAlbum {
        CatalogAlbum {
            release_date: Some("2001-03-12".into()),
            release_types: Some(vec!["Album".into()]),
            track_count: Some(14),
            ..bare_album(
                format!("deezer:album:{title}"),
                title.into(),
                "Static Harbor".into(),
                CatalogProvider::Deezer,
            )
        }
    }

    /// An app that writes down what it is asked for, and marks what is on its way.
    fn use_app() {
        let running = use_signal(Vec::<String>::new);
        let ask = use_callback(|()| -> Pending<Option<bool>> {
            let answer = FOLDER.get();
            Box::pin(async move { answer })
        });
        let folder = use_folder_answer_provider(ask);
        use_hook(|| folder.check());
        let state = move |id: String| {
            let slot = match running.read().contains(&id) {
                true => CatalogSlot::Getting { percent: None },
                false => CatalogSlot::Get,
            };
            let listed = slot != CatalogSlot::Get;
            CatalogState { slot, listed, ..Default::default() }
        };
        let get = move |id: String, title: String, play: bool| {
            if running.peek().contains(&id) {
                return;
            }
            let mut running = running;
            running.write().push(id);
            asked(if play { format!("play {title}") } else { format!("get {title}") });
        };
        let row = use_hook(|| CopyValue::new(None::<String>));
        let opened = move |page: String| {
            let mut row = row;
            match row.take() {
                Some(row) => asked(format!("{page} from {row}")),
                None => asked(page),
            }
        };
        let actions = CatalogActions {
            song_state: use_callback(move |track: CatalogTrack| state(track.id)),
            album_state: use_callback(move |album: CatalogAlbum| state(album.id)),
            press_song: use_callback(move |track: CatalogTrack| get(track.id, track.title, true)),
            press_album: use_callback(move |album: CatalogAlbum| get(album.id, album.title, false)),
            get_song: use_callback(move |(track, play): (CatalogTrack, bool)| {
                get(track.id, track.title, play)
            }),
            get_album: use_callback(move |album: CatalogAlbum| get(album.id, album.title, false)),
            open_song: use_callback(move |track: CatalogTrack| opened(format!("song {}", track.title))),
            open_album: use_callback(move |album: CatalogAlbum| opened(format!("album {}", album.title))),
            open_artist: use_callback(move |(_, name)| opened(format!("artist {name}"))),
            editions: Some(use_callback(|_| asked("editions"))),
            sources: use_callback(|_| asked("sources")),
            look_up: use_callback(|(artist, title): (String, Option<String>)| {
                LOOKED_UP.with_borrow_mut(|names| names.push(title.unwrap_or(artist)));
            }),
            view_transfers: use_callback(|()| asked("transfers")),
            open_settings: use_callback(|()| asked("settings")),
            pressed: row,
            returned: use_signal(|| None),
        };
        use_context_provider(|| actions);
    }

    const GET: &str = "Download and play Tidal Memory";
    const DOTS: &str = "More options for Tidal Memory";

    /// What was asked for, in the order of the alphabet, which the buttons of a row have not.
    fn looked() -> Vec<String> {
        let mut asked = ASKED.take();
        asked.sort_unstable();
        asked
    }

    /// Opens the menu behind `dots` and picks its entry `at` of `entries`.
    fn pick(dom: &mut VirtualDom, dots: ElementId, entries: usize, at: usize) {
        let clicks = click_and_find(dom, dots, "click");
        click(dom, clicks[clicks.len() - entries + at]);
    }

    #[test]
    fn a_song_shows_its_own_request_before_what_only_has_its_name() {
        let row = |item: &str, job: &str, percent: f64| {
            serde_json::from_value::<DownloadProgress>(serde_json::json!({
                "id": item, "source": "peer", "item": item, "size": 200, "transferred": 0,
                "state": "InProgress", "percent": percent, "error": null, "job_id": job,
            }))
        };
        let live = "Static Harbor/Live/01 Tidal Memory (Live).flac";
        let rows = [
            row("Static Harbor/Codes/01 Tidal Memory.flac", "j1", 42.0).unwrap(),
            row(live, "j2", 75.0).unwrap(),
        ];
        let state = |rows: &[DownloadProgress], asked: Option<AskedSong>| {
            song_state(&OnItsWay::of(rows), asked, false, &track("Tidal Memory", None)).slot
        };
        let getting = |percent| CatalogSlot::Getting { percent };
        fn by<'a>(badge: &'a AcquireStageBadge, job: Option<&'a str>) -> Option<AskedSong<'a>> {
            Some(AskedSong { badge, job, is_unconfirmed: false })
        }
        let asked = AcquireStageBadge::Acquiring { label: None };
        assert_eq!(state(&rows, by(&asked, Some("j2"))), getting(Some(75)));
        assert_eq!(state(&rows, None), getting(Some(42)), "it came along with its album");
        assert_eq!(state(&rows[1..], None), CatalogSlot::Get, "the live version is another song");
        assert_eq!(state(&rows[1..], by(&asked, None)), getting(None));
        let choose = AcquireStageBadge::NeedsManualChoice { message: None };
        assert_eq!(state(&[], by(&choose, Some("j1"))), CatalogSlot::Choose);
        let failed = AcquireStageBadge::Failed { message: Some("Why".into()) };
        let shown = song_state(&OnItsWay::default(), by(&failed, None), false, &track("X", None));
        let reason = Some("Why".into());
        let not_downloaded = CatalogState { slot: CatalogSlot::Failed, reason, ..Default::default() };
        assert_eq!(shown, not_downloaded, "Transfers has no row to lead to");
        // It is imported, and its file can have any name.
        let missed = by(&AcquireStageBadge::NeedsAttention, Some("j1"));
        let waits = |needs_attention| CatalogSlot::InTransfers { needs_attention };
        assert_eq!(state(&[], missed), waits(true));
        assert_eq!(state(&[], by(&AcquireStageBadge::Imported, None)), waits(false));
        assert_eq!(state(&rows, missed), getting(Some(42)), "it was asked for once more");
        let owned = song_state(&OnItsWay::default(), missed, true, &track("X", None)).slot;
        assert_eq!(owned, CatalogSlot::Ready);
        // It leads to Transfers either way, and says what is known of it.
        let doubt = Some(AskedSong { is_unconfirmed: true, ..by(&failed, Some("j1")).unwrap() });
        let says = |asked| {
            let state = song_state(&OnItsWay::default(), asked, false, &track("X", None));
            assert_eq!(state.slot, waits(true));
            state.reason.unwrap()
        };
        assert_eq!(says(doubt), "Why");
        assert_eq!(says(missed), active_translator().downloads_song_not_listed_hint());
    }

    #[test]
    fn looking_at_a_song_asks_for_no_download_and_the_ways_to_get_it_ask_once_together() {
        fn app() -> Element {
            use_app();
            rsx! { CatalogSong { track: track("Tidal Memory", Some("Driftwood Codes")) } }
        }
        let mut dom = VirtualDom::new(app);
        let row = Buttons::of(&mut dom);
        let (cloud, dots) = (row.named(GET), row.named(DOTS));
        // Cover, title, artist and album.
        for look in row.unnamed() {
            click(&mut dom, look);
        }
        // Whatever it opens, the row says that it was this one.
        let album = "album Driftwood Codes from deezer:track:Tidal Memory";
        let artist = "artist Static Harbor from deezer:track:Tidal Memory";
        assert_eq!(looked(), [album, album, album, artist]);
        // Download & play, Download only, Choose a source, See album.
        for entry in [2, 3] {
            pick(&mut dom, dots, 4, entry);
        }
        assert_eq!(ASKED.take(), ["sources", album]);

        click(&mut dom, cloud);
        click(&mut dom, cloud);
        assert_eq!(ASKED.take(), ["play Tidal Memory"]);
        // View transfer, then the two ways to get it, which are held now.
        for entry in [1, 2] {
            pick(&mut dom, dots, 5, entry);
        }
        assert_eq!(ASKED.take(), [""; 0]);
        click(&mut dom, dots);
        let menu = dioxus_ssr::render(&dom);
        assert!(menu.contains("View transfer") && menu.matches(" disabled").count() >= 2, "{menu}");
    }

    #[test]
    fn download_only_says_that_nothing_plays() {
        fn app() -> Element {
            use_app();
            rsx! { CatalogSong { track: track("Tidal Memory", None) } }
        }
        let mut dom = VirtualDom::new(app);
        let row = Buttons::of(&mut dom);
        for look in row.unnamed() {
            click(&mut dom, look);
        }
        let song = "song Tidal Memory from deezer:track:Tidal Memory";
        assert_eq!(looked(), ["artist Static Harbor from deezer:track:Tidal Memory", song, song]);
        // Without an album: Download & play, Download only, Choose a source.
        pick(&mut dom, row.named(DOTS), 3, 1);
        assert_eq!(ASKED.take(), ["get Tidal Memory"]);
    }

    #[test]
    fn an_album_is_the_same_download_from_its_row_and_from_its_page() {
        fn app() -> Element {
            use_app();
            rsx! {
                CatalogAlbumRow { album: album("Driftwood Codes") }
                CatalogAlbumPage {
                    album: album("Driftwood Codes"),
                    tracks: vec![track("Tidal Memory", None)],
                }
            }
        }
        let mut dom = VirtualDom::new(app);
        let all = Buttons::of(&mut dom);
        settle(&mut dom);
        assert_eq!(LOOKED_UP.take(), ["Driftwood Codes"], "only the page looks in the library");
        for look in all.unnamed() {
            click(&mut dom, look);
        }
        // The row leads to the album and its artist, the page to its artist, and so does its song.
        let looked = looked();
        assert_eq!(looked[..3], ["album Driftwood Codes", "album Driftwood Codes", "artist Static Harbor from artist-line"]);
        assert_eq!(
            looked[3..],
            [
                "artist Static Harbor from deezer:album:Driftwood Codes",
                "artist Static Harbor from deezer:track:Tidal Memory",
            ],
        );
        for arrow in all.all("Download Driftwood Codes") {
            click(&mut dom, arrow);
        }
        assert_eq!(ASKED.take(), ["get Driftwood Codes"]);
        let html = dioxus_ssr::render(&dom);
        assert_eq!(html.matches("aria-busy=true").count(), 3, "its song is on its way too: {html}");
    }

    #[test]
    fn songs_stand_under_their_disc_with_the_numbers_they_have_on_it() {
        thread_local! {
            static PLACES: RefCell<Vec<(Option<u32>, Option<u32>)>> = const { RefCell::new(Vec::new()) };
        }
        fn app() -> Element {
            use_app();
            let tracks: Vec<_> = PLACES
                .take()
                .into_iter()
                .map(|(disc, position)| CatalogTrack { disc, position, ..track("Tidal Memory", None) })
                .collect();
            rsx! { CatalogAlbumPage { album: album("Driftwood Codes"), tracks } }
        }
        let page = |places: &[(Option<u32>, Option<u32>)]| {
            PLACES.set(places.to_vec());
            let mut dom = VirtualDom::new(app);
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            let inside = |part: &str| part.split_once('>').unwrap().1.split('<').next().unwrap().to_string();
            let headings: Vec<_> = html.split("<h3").skip(1).map(inside).collect();
            let numbers: Vec<_> = html.split("min-w-[max(24px").skip(1).map(inside).collect();
            (headings, numbers)
        };
        let (headings, numbers) = page(&[(Some(1), Some(1)), (Some(1), Some(3)), (Some(2), Some(1))]);
        assert_eq!(headings, ["Disc 1", "Disc 2"]);
        assert_eq!(numbers, ["1", "3", "1"]);
        assert_eq!(page(&[(Some(1), Some(4))]), (vec!["Tracks".into()], vec!["4".into()]));
        assert_eq!(page(&[(None, None), (None, None)]).1, ["1", "2"]);
    }

    #[test]
    fn an_edition_says_quietly_what_it_is() {
        let en = Translator(soulbeet_i18n::Locale::En);
        let edition = AlbumEdition {
            id: RELEASE.into(),
            title: "Salt Lines".into(),
            year: Some("2009".into()),
            country: Some("XW".into()),
            disambiguation: Some("Remaster".into()),
            track_count: 12,
            format: Some("2xCD".into()),
            release_group_id: Some(GROUP.into()),
            date: Some("2009-09-09".into()),
            barcode: None,
        };
        let picked = edition_album(edition, "Static Harbor".into());
        assert_eq!(album_facts(&picked, en).as_deref(), Some("2009 · 12 tracks"));
        assert_eq!(edition_facts(&picked, en).as_deref(), Some("Worldwide · 2xCD · Remaster"));
        let older = CatalogAlbum { first_release_date: Some("1997".into()), ..picked };
        assert_eq!(edition_facts(&older, en).as_deref(), Some("2009 · Worldwide · 2xCD · Remaster"));
        assert_eq!(edition_facts(&album("Discovery"), en), None);
    }

    #[test]
    fn an_edition_that_is_gone_keeps_its_name_and_leads_to_the_others() {
        fn app() -> Element {
            use_app();
            let actions = use_context::<CatalogActions>();
            let editions = use_callback(|album: CatalogAlbum| {
                asked(format!("editions of {} by {:?}", album.title, album.mbid));
            });
            use_context_provider(|| CatalogActions { editions: Some(editions), ..actions });
            rsx! {
                CatalogAlbumPage {
                    album: CatalogAlbum {
                        mbid: Some(RELEASE.into()),
                        release_group_mbid: Some(GROUP.into()),
                        ..album("Driftwood Codes")
                    },
                    miss: PageMiss { trouble: CatalogTrouble::NotThere, asking: false },
                }
            }
        }
        let mut dom = VirtualDom::new(app);
        let buttons = Buttons::of(&mut dom);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Driftwood Codes") && html.contains("Static Harbor"));
        assert!(html.contains("Other editions"), "{html}");
        ASKED.take();
        for button in buttons.every() {
            click(&mut dom, button);
        }
        let sought = format!("editions of Driftwood Codes by {:?}", Some(GROUP));
        assert!(ASKED.take().contains(&sought));
    }

    #[test]
    fn without_a_folder_nothing_downloads_and_one_link_leads_to_the_settings() {
        fn app() -> Element {
            use_app();
            rsx! {
                CatalogSubheading { title: "Tracks", FolderLegend {} }
                CatalogSong { track: track("Tidal Memory", None) }
            }
        }
        FOLDER.set(Some(false));
        let mut dom = VirtualDom::new(app);
        let all = Buttons::of(&mut dom).every();
        let html = dioxus_ssr::render(&dom);
        assert_eq!(html.matches("Open Settings").count(), 1, "{html}");
        for button in all {
            click(&mut dom, button);
        }
        let done = ASKED.take();
        assert!(done.contains(&"settings".to_string()), "{done:?}");
        assert!(!done.iter().any(|what| what.starts_with("play") || what.starts_with("get")), "{done:?}");
        FOLDER.set(Some(true));
    }

    #[test]
    fn a_failed_question_offers_to_ask_again() {
        fn app() -> Element {
            use_app();
            rsx! { FolderLegend {} }
        }
        FOLDER.set(None);
        let mut dom = VirtualDom::new(app);
        let again = *Buttons::of(&mut dom).every().last().expect("a button");
        assert!(dioxus_ssr::render(&dom).contains("Try Again"));
        FOLDER.set(Some(true));
        click(&mut dom, again);
        settle(&mut dom);
        assert!(dioxus_ssr::render(&dom).contains("Download &#38; play"));
    }

    #[test]
    fn facts_of_an_album_and_an_artist_read_as_one_line() {
        let en = Translator(soulbeet_i18n::Locale::En);
        assert_eq!(album_facts(&album("Discovery"), en).as_deref(), Some("2001 · Album · 14 tracks"));
        let bare = |track_count| CatalogAlbum {
            track_count,
            ..bare_album("1".into(), "Discovery".into(), String::new(), CatalogProvider::Deezer)
        };
        assert_eq!(album_facts(&bare(Some(1)), en).as_deref(), Some("1 track"));
        assert_eq!(album_facts(&bare(None), en), None);
        for (fans, words) in
            [(1_250_000, "1.2M fans"), (42_500, "42.5K fans"), (320, "320 fans"), (1, "1 fan")]
        {
            assert_eq!(fan_count(fans, en), words);
        }
        assert_eq!(initials("Daft Punk"), "DP");
        assert_eq!(initials("Édith"), "É");
        assert_eq!(initials("..."), "?");
    }

    #[test]
    fn the_kind_of_a_release_is_said_in_the_language_of_the_listener() {
        let de = Translator(soulbeet_i18n::Locale::De);
        let single = CatalogAlbum {
            release_types: Some(vec!["single".into(), "Remix".into()]),
            track_count: None,
            ..album("Discovery")
        };
        let words = [de.search_release_single(), de.search_release_remix()];
        let line = format!("2001 · {}", words.join(" · "));
        assert_eq!(album_facts(&single, de), Some(line));
    }

    #[test]
    fn an_artist_page_says_year_and_kind_and_that_something_is_missing() {
        fn page(complete: bool) -> Element {
            use_app();
            let single = CatalogAlbum { release_types: Some(vec!["Single".into()]), ..album("Salt") };
            rsx! {
                Discography {
                    albums: vec![album("Discovery"), single],
                    complete,
                    folder: false,
                    picked: None,
                    on_pick: |_| {},
                    late: 0,
                    on_seen: |()| {},
                    on_late: |()| {},
                }
            }
        }
        let html = |complete: bool| {
            let mut dom = VirtualDom::new_with_props(page, complete);
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let (all, some) = (html(true), html(false));
        assert!(all.contains("2001 · Album") && all.contains("2001 · Single"), "{all}");
        assert!(!all.contains("Static Harbor"), "it is their page: {all}");
        assert!(all.contains("role=\"tabpanel\""), "{all}");
        assert!(!all.contains("Not all are listed") && some.contains("Not all are listed"));
    }

    #[test]
    fn late_albums_wait_for_a_press_once_the_listener_is_among_the_others() {
        thread_local! {
            static PAGE: RefCell<Option<Signal<ArtistPage>>> = const { RefCell::new(None) };
        }
        fn app() -> Element {
            use_app();
            let mut page = use_signal(ArtistPage::default);
            let mut picked = use_signal(|| Some(ReleaseKind::Single));
            use_hook(|| PAGE.set(Some(page)));
            rsx! {
                CatalogArtistPage {
                    name: "Static Harbor",
                    page: page(),
                    miss: None,
                    back: "Results",
                    on_back: |()| {},
                    on_retry: |()| {},
                    on_settings: |()| {},
                    releases: picked(),
                    on_releases: move |kind| picked.set(kind),
                    on_albums_seen: move |()| page.write().see_albums(),
                    on_late: move |()| page.write().show_late(),
                }
            }
        }
        fn stage(stage: u32, pending: &[CatalogSection], titles: &[&str]) -> ArtistCatalog {
            let single = CatalogAlbum { release_types: Some(vec!["Single".into()]), ..album("Salt") };
            ArtistCatalog {
                artist: serde_json::from_value(serde_json::json!({
                    "id": "1", "name": "Static Harbor", "provider": "musicbrainz",
                }))
                .unwrap(),
                provider: CatalogProvider::Musicbrainz,
                others: vec![],
                top_tracks: vec![],
                albums: titles.iter().map(|title| album(title)).chain([single]).collect(),
                albums_complete: true,
                singles_complete: true,
                stage,
                pending: pending.to_vec(),
            }
        }
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        let take = |dom: &mut VirtualDom, stage| {
            let mut page = PAGE.with_borrow(|page| page.unwrap());
            dom.in_scope(ScopeId::APP, || page.write().take(stage));
        };
        let places = |dom: &VirtualDom, titles: &[&str]| -> Vec<Option<usize>> {
            let html = dioxus_ssr::render(dom);
            titles.iter().map(|title| html.find(&format!(">{title}<"))).collect()
        };

        take(&mut dom, stage(1, &[CatalogSection::Albums], &["Codes"]));
        for row in settle_and_find(&mut dom, "visible") {
            come_into_view(&mut dom, row);
        }
        take(&mut dom, stage(2, &[], &["Undertow", "Codes", "Low Water"]));
        let button = settle_and_find(&mut dom, "click");
        assert!(dioxus_ssr::render(&dom).contains("Show 2 more"));
        assert_eq!(places(&dom, &["Undertow", "Codes", "Low Water"]), [None; 3], "Singles stay chosen");

        assert_eq!(button.len(), 1);
        click(&mut dom, button[0]);
        assert!(!dioxus_ssr::render(&dom).contains("Show 2 more"));
        let shown = places(&dom, &["Undertow", "Low Water", "Codes", "Salt"]);
        assert!(shown.iter().all(Option::is_some) && shown.is_sorted(), "{shown:?}");
    }

    #[test]
    fn a_length_reads_as_in_the_library_whoever_wrote_it() {
        let song = |secs, written: Option<&str>| CatalogTrack {
            duration_secs: secs,
            duration: written.map(str::to_string),
            ..track("Tidal Memory", None)
        };
        assert_eq!(song_length(&song(Some(245), None)).as_deref(), Some("04:05"));
        assert_eq!(song_length(&song(None, Some("4:05"))).as_deref(), Some("04:05"));
        assert_eq!(song_length(&song(None, None)), None);
        assert_eq!(song_length(&song(Some(0), None)), None);
    }

    #[test]
    fn the_page_of_a_song_does_not_name_the_catalog_it_came_from() {
        fn app() -> Element {
            use_app();
            rsx! {
                CatalogSongPage { track: track("Tidal Memory", None), back: "Search", on_back: |()| {} }
            }
        }
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("03:45") && !html.contains("Deezer"), "{html}");
    }

    #[tokio::test]
    async fn one_line_says_what_becomes_of_a_download_and_not_what_was_so_before() {
        #[component]
        fn Row(state: CatalogState) -> Element {
            use_say("Tidal Memory", &state);
            rsx! {}
        }
        thread_local! {
            static STATE: RefCell<CatalogState> = RefCell::new(catalog_state(
                CatalogKind::Song, Standing::Failed(None), Some("Old".into()), false,
            ));
        }
        fn app() -> Element {
            let said = use_said_region();
            rsx! {
                {said}
                Row { state: STATE.with_borrow(Clone::clone) }
            }
        }
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        settle(&mut dom);
        let mut say = |standing, why: Option<&str>| {
            STATE.set(catalog_state(CatalogKind::Song, standing, why.map(str::to_string), false));
            dom.mark_dirty(ScopeId::APP);
            settle(&mut dom);
            dioxus_ssr::render(&dom)
        };
        let old = say(Standing::Failed(None), Some("Old"));
        assert!(old.contains("role=\"status\"") && !old.contains("Tidal Memory"), "{old}");
        let getting = say(Standing::Getting { percent: None }, None);
        assert!(getting.contains("Downloading Tidal Memory"), "{getting}");
        let failed = say(Standing::Failed(None), Some("The source went offline"));
        assert!(failed.contains("Couldn’t download Tidal Memory"), "{failed}");
        assert!(failed.contains("The source went offline"), "{failed}");
    }

    const RELEASE: &str = "49cb7f86-ab04-4108-a527-3b73e2961584";
    const GROUP: &str = "1b022e01-4da6-387b-8658-8678046e4cef";
    const ELSEWHERE: &str = "https://covers.example/front.jpg";

    fn released() -> CatalogTrack {
        CatalogTrack {
            album_id: Some(RELEASE.into()),
            release_mbid: Some(RELEASE.into()),
            release_group_mbid: Some(GROUP.into()),
            cover_url: Some(ELSEWHERE.into()),
            provider: CatalogProvider::Musicbrainz,
            ..track("Tidal Memory", Some("Salt Lines"))
        }
    }

    /// A row of a song, its page, and the row and page of an edition known by little.
    fn use_covers() -> Element {
        use_app();
        let edition = bare_album(
            RELEASE.into(),
            "Salt Lines".into(),
            "Static Harbor".into(),
            CatalogProvider::Musicbrainz,
        );
        rsx! {
            CatalogSong { track: released() }
            CatalogSongPage { track: released(), back: "Search", on_back: |()| {} }
            CatalogAlbumRow { album: edition.clone() }
            CatalogAlbumPage {
                album: album_of(&released()).unwrap(),
                on_back: |()| {},
                on_retry: |()| {},
                on_settings: |()| {},
            }
        }
    }

    /// What is shown once every row was in view and every picture came.
    fn pictures(app: fn() -> Element) -> Vec<String> {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        for art in listening_now(&dom, "visible") {
            come_into_view(&mut dom, art);
        }
        settle(&mut dom);
        let mut came = 0;
        while let Some(img) = listening_now(&dom, "load").get(came).copied() {
            load(&mut dom, img);
            settle(&mut dom);
            came += 1;
        }
        let html = dioxus_ssr::render(&dom);
        let sources = html.split("<img").skip(1);
        let source = |img: &str| img.split("src=\"").nth(1)?.split('"').next().map(str::to_string);
        sources.filter_map(source).collect()
    }

    #[test]
    fn a_cover_of_a_known_release_comes_from_the_server() {
        let own = format!("/api/catalog/cover/{RELEASE}");
        let grouped = format!("{own}?group={GROUP}");
        let expected = [grouped.clone(), grouped.clone(), own, grouped];
        assert_eq!(pictures(use_covers), expected);
    }

    #[test]
    fn an_app_of_a_server_that_keeps_no_covers_shows_them_as_before() {
        fn app() -> Element {
            let kept = use_signal(|| false);
            use_context_provider(|| ServerKeepsCovers(kept.into()));
            rsx! { {use_covers()} }
        }
        assert_eq!(pictures(app), [ELSEWHERE; 3], "the bare edition came with no address");
    }

    #[test]
    fn a_row_without_a_release_keeps_the_picture_it_came_with() {
        fn app() -> Element {
            use_app();
            let track = CatalogTrack {
                cover_url: Some(ELSEWHERE.into()),
                ..track("Tidal Memory", None)
            };
            let album = CatalogAlbum {
                cover_url: Some(ELSEWHERE.into()),
                ..album("Salt Lines")
            };
            rsx! {
                CatalogSong { track }
                CatalogAlbumRow { album }
            }
        }
        assert_eq!(pictures(app), [ELSEWHERE; 2]);
    }

    #[test]
    fn a_recording_is_named_once() {
        let mut live = track("Tidal Memory (Live)", None);
        live.variant_label = Some("Live".into());
        assert_eq!(recording_detail(&live), None);
        live.title = "Tidal Memory".into();
        assert_eq!(recording_detail(&live).as_deref(), Some("Live"));
    }
}
