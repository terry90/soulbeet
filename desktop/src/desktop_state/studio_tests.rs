//! The studio against a server: what it asks, what it says and which songs it keeps.

use super::*;
use dioxus::core::{ElementId, Mutation, NoOpMutations};
use serde_json::{json, Value};
use shared::client::DeleteGuardPreview;
use shared::metadata::{CatalogAlbum, CatalogTrack};
use std::cell::Cell;
use std::rc::Rc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use ui::{AlbumDeletion, DeletionStep};

#[derive(Default)]
struct Library {
    /// Id, name, comment and songs.
    playlists: Vec<(String, String, String, Vec<String>)>,
    /// Playlists of another listener.
    of_another: HashSet<&'static str>,
    /// The mix the server lists, by the id of its playlist.
    mixes: Vec<(&'static str, &'static str)>,
    album: Vec<&'static str>,
    /// Songs that can not be downloaded.
    broken: HashSet<&'static str>,
    /// What every download gets while the server is away.
    away: Option<u16>,
    /// Songs whose download never gets an answer.
    hangs: HashSet<&'static str>,
    /// What a path answers instead.
    replies: HashMap<&'static str, (u16, Value)>,
    asked: Vec<String>,
}

impl Library {
    fn songs(&mut self, playlist: &str) -> &mut Vec<String> {
        &mut self.playlists.iter_mut().find(|p| p.0 == playlist).unwrap().3
    }

    fn answer(&mut self, path: &str, id: &str, body: &Value) -> (u16, Value) {
        if let Some(reply) = self.replies.get(path) {
            return reply.clone();
        }
        let ids = || body["song_ids"].as_array().into_iter().flatten().map(|id| id.as_str().unwrap().to_string());
        let target = body["playlist_id"].as_str().unwrap_or_default().to_string();
        let name = body["name"].as_str().unwrap_or("Mine").to_string();
        let changed = |id: &str| {
            json!({ "id": id, "name": name, "comment": "", "public": false, "song_count": 1, "duration": 60 })
        };
        let song = |id: &String| json!({ "id": id, "title": id, "artist": "Band", "duration": 60 });
        let lp = json!({ "id": "lp", "name": "LP", "artist": "Band", "songCount": self.album.len(), "duration": 60 });
        let album: Vec<Value> = self.album.iter()
            .map(|id| {
                json!({ "id": id, "title": id, "artist": "Band", "album": "LP", "albumId": "lp", "duration": 60 })
            })
            .collect();
        let answer = match path {
            "/api/playlists/create" => {
                self.playlists.push(("new".into(), name.clone(), String::new(), ids().collect()));
                changed("new")
            }
            "/api/playlists/update" => {
                self.playlists.iter_mut().find(|p| p.0 == target).unwrap().1 = name.clone();
                changed(&target)
            }
            "/api/playlists/delete" => {
                self.playlists.retain(|p| p.0 != target);
                json!(null)
            }
            "/api/playlists/add-tracks" => {
                self.songs(&target).extend(ids());
                changed(&target)
            }
            "/api/playlists/remove-tracks" => {
                self.songs(&target).retain(|song| !ids().any(|id| id == *song));
                changed(&target)
            }
            "/api/discovery/contextual/refresh" => {
                self.songs("mix").push("fresh".into());
                json!({})
            }
            "/api/discovery/contextual-mixes" => self.mixes.iter()
                .map(|(slug, playlist)| json!({
                    "slug": slug, "kind": "moment", "i18n_key": "", "owned_pct": 100,
                    "exclude_from_core_taste": false, "navidrome_playlist_id": playlist,
                    "track_count": 1, "target_tracks": 1
                }))
                .collect(),
            "/rest/getPlaylists" => {
                let playlists: Vec<Value> = self.playlists.iter()
                    .map(|(id, name, comment, songs)| json!({
                        "id": id, "name": name, "comment": comment, "songCount": songs.len(), "duration": 60,
                        "owner": if self.of_another.contains(id.as_str()) { "bob" } else { "test" }
                    }))
                    .collect();
                json!({ "playlists": { "playlist": playlists } })
            }
            "/rest/getPlaylist" => {
                let entry: Vec<Value> = self.songs(id).iter().map(song).collect();
                json!({ "playlist": { "id": id, "name": id, "songCount": entry.len(), "duration": 60, "entry": entry } })
            }
            "/rest/search3" => {
                let mut songs: Vec<Value> = self.playlists.iter().flat_map(|p| &p.3).map(song).collect();
                songs.extend(album);
                json!({ "searchResult3": { "song": songs } })
            }
            "/rest/getAlbumList2" if !album.is_empty() => json!({ "albumList2": { "album": [lp] } }),
            "/rest/getAlbum" if !album.is_empty() => {
                let mut lp = lp;
                lp["song"] = json!(album);
                json!({ "album": lp })
            }
            _ if path.starts_with("/rest/") => json!({}),
            _ => return (404, json!(null)),
        };
        if !path.starts_with("/rest/") {
            return (200, answer);
        }
        let mut answer = answer;
        answer["status"] = json!("ok");
        (200, json!({ "subsonic-response": answer }))
    }
}

struct Server {
    base: String,
    library: Arc<Mutex<Library>>,
    /// The path whose answers wait.
    held: watch::Sender<Option<&'static str>>,
}

impl Server {
    async fn start(library: Library) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = Self {
            base: format!("http://{}", listener.local_addr().unwrap()),
            library: Arc::new(Mutex::new(library)),
            held: watch::channel(None).0,
        };
        let (library, held) = (server.library.clone(), server.held.clone());
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(reply(stream, library.clone(), held.subscribe()));
            }
        });
        server
    }

    fn library(&self) -> std::sync::MutexGuard<'_, Library> {
        self.library.lock().unwrap()
    }

    fn was_asked(&self, path: &str) -> usize {
        self.library().asked.iter().filter(|asked| *asked == path).count()
    }
}

async fn reply(
    stream: tokio::net::TcpStream,
    library: Arc<Mutex<Library>>,
    mut held: watch::Receiver<Option<&'static str>>,
) {
    let mut stream = BufReader::new(stream);
    let (mut head, mut length) = (String::new(), 0);
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        if line.trim().is_empty() {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap();
        }
        head.push_str(&line);
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).await.unwrap();
    let target = head.split(' ').nth(1).unwrap().to_string();
    let url = url::Url::parse(&format!("http://server{target}")).unwrap();
    let id = url.query_pairs().find(|(key, _)| key == "id").map(|(_, id)| id.to_string()).unwrap_or_default();
    library.lock().unwrap().asked.push(match url.path() {
        "/rest/download" => format!("download {id}"),
        path => path.to_string(),
    });
    if held.wait_for(|held| *held != Some(url.path())).await.is_err() {
        return;
    }
    let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let (status, kind, answer) = {
        let mut library = library.lock().unwrap();
        if url.path() != "/rest/download" {
            let (status, answer) = library.answer(url.path(), &id, &body);
            (status, "application/json", answer.to_string())
        } else if let Some(status) = library.away {
            (status, "text/plain", String::new())
        } else if library.hangs.contains(id.as_str()) {
            (504, "text/plain", String::new())
        } else if library.broken.contains(id.as_str()) {
            (404, "text/plain", String::new())
        } else {
            (200, "audio/flac", "fLaC".to_string())
        }
    };
    let answer = format!(
        "HTTP/1.1 {status} Answer\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
        answer.len()
    );
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.shutdown().await;
}

/// What the root component shares with the test.
struct Shared {
    config: DesktopConfig,
    page: fn() -> Element,
    studio: Cell<Option<(DesktopStudio, PlayerContext, Signal<bool>)>>,
    page_scope: Cell<Option<ScopeId>>,
}

#[component]
fn Studio() -> Element {
    let shared = use_context::<Rc<Shared>>();
    let media_controls = use_signal(|| Arc::new(Mutex::new(MediaControlsBridge::default())));
    let mini_actions = use_signal(|| mpsc::unbounded_channel().0);
    let mut state = use_signal(PlayerState::default);
    let studio = use_studio(shared.config.clone(), media_controls, mini_actions, state);
    let (position, duration) = (use_signal(|| 0.0), use_signal(|| 0.0));
    let offline_only = ui::use_offline_only_memo(state);
    let mut shown = use_hook(|| CopyValue::new(None::<PlayerContext>));
    let command = use_callback(move |command| {
        let mut studio = studio;
        match *shown.peek() {
            Some(player) if studio.controlled_device_id.peek().is_some() => {
                studio.handle_player_command(player, command);
            }
            _ => state.write().apply_local_command(&command, &mut 0.0, &mut 0.0),
        }
    });
    let player = PlayerContext::new(state, position, duration, offline_only, command);
    use_hook(|| shown.set(Some(player)));
    use_context_provider(|| studio);
    use_context_provider(|| player);
    crate::library_imports::use_library_imports_provider();
    let showing = use_signal(|| true);
    use_hook(|| shared.studio.set(Some((studio, player, showing))));
    rsx! {
        ui::FloatingNotice { notices: studio.notices, dialog: None }
        if showing() {
            Page {}
        }
    }
}

#[component]
fn Page() -> Element {
    let shared = use_context::<Rc<Shared>>();
    shared.page_scope.set(Some(dioxus::core::current_scope_id()));
    (shared.page)()
}

struct App {
    dom: VirtualDom,
    studio: DesktopStudio,
    player: PlayerContext,
    showing: Signal<bool>,
    page: ScopeId,
    core: Arc<SoulbeetCore>,
    server: Server,
    /// The buttons drawn since the last look, by their label.
    buttons: Vec<(ElementId, String)>,
    _dir: tempfile::TempDir,
}

impl App {
    async fn new(library: Library) -> Self {
        Self::with_page(library, || rsx! {}).await
    }

    async fn with_page(library: Library, page: fn() -> Element) -> Self {
        Self::open(Server::start(library).await, tempfile::tempdir().unwrap(), page).await
    }

    /// Closes the app and starts it again with a copy of its files: a run of the app opens each
    /// store only once.
    async fn start_again(self) -> Self {
        let Self { dom, core, server, _dir: before, .. } = self;
        drop(dom);
        core.pool().close().await;
        let dir = tempfile::tempdir().unwrap();
        for file in std::fs::read_dir(before.path()).unwrap().map(Result::unwrap) {
            if file.file_type().unwrap().is_file() {
                std::fs::copy(file.path(), dir.path().join(file.file_name())).unwrap();
            }
        }
        Self::open(server, dir, || rsx! {}).await
    }

    async fn open(server: Server, dir: tempfile::TempDir, page: fn() -> Element) -> Self {
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("studio.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(server.base.clone()),
            soulbeet_auth: None,
            navidrome: Some(NavidromeCredentials {
                base_url: server.base.clone(),
                username: "test".into(),
                subsonic_salt: "test".into(),
                subsonic_token: "test".into(),
                api_version: "1.16.1".into(),
                client_name: "Soulbeet".into(),
            }),
            device_id: "test-dev".into(),
            device_name: "Test".into(),
            platform: CoreDevicePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        })
        .await
        .unwrap();
        core.sync_now(true).await.unwrap();
        let core = Arc::new(core);
        let config = DesktopConfig { soulbeet_base_url: Some(server.base.clone()), ..Default::default() };
        let shared = Rc::new(Shared { config, page, studio: Cell::new(None), page_scope: Cell::new(None) });
        let mut dom = VirtualDom::new(Studio);
        dom.provide_root_context(shared.clone());
        dom.rebuild_in_place();
        let (studio, player, showing) = shared.studio.get().unwrap();
        let page = shared.page_scope.get().unwrap();
        let mut app = Self { dom, studio, player, showing, page, core, server, buttons: Vec::new(), _dir: dir };
        let core = app.core.clone();
        let notes = RemovalFile::beside(&app._dir.path().join("config.json"));
        app.on_page(|mut studio| {
            studio.removal_file.set(notes);
            studio.core.set(Some(core));
            spawn_studio_task(studio.playlists, async move { studio.refresh_cache_and_playlists().await });
            studio.spawn_refresh_contextual_mixes();
        });
        let count = app.server.library().playlists.len();
        app.until("the playlists are read", |app| app.studio.playlists.peek().len() == count).await;
        app
    }

    fn on_page<T>(&mut self, act: impl FnOnce(DesktopStudio) -> T) -> T {
        let studio = self.studio;
        self.dom.in_scope(self.page, || act(studio))
    }

    fn leave_page(&mut self) {
        let mut showing = self.showing;
        self.dom.in_scope(ScopeId::ROOT, || showing.set(false));
        self.dom.render_immediate(&mut NoOpMutations);
        assert!(self.dom.get_scope(self.page).is_none());
    }

    async fn turn(&mut self) {
        tokio::select! {
            () = self.dom.wait_for_work() => {}
            () = tokio::time::sleep(Duration::from_millis(5)) => {}
        }
        let mut labels = HashMap::new();
        for edit in self.dom.render_immediate_to_vec().edits {
            match edit {
                Mutation::SetAttribute {
                    name: "aria-label",
                    value: dioxus::core::AttributeValue::Text(label),
                    id,
                    ..
                } => {
                    labels.insert(id, label);
                }
                Mutation::NewEventListener { name, id } if name == "click" => {
                    self.buttons.retain(|(old, _)| *old != id);
                    self.buttons.push((id, String::new()));
                }
                _ => {}
            }
        }
        for (id, label) in &mut self.buttons {
            if let Some(new) = labels.remove(id) {
                *label = new;
            }
        }
    }

    async fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let limit = Instant::now() + Duration::from_secs(20);
        while !self.dom.in_scope(ScopeId::APP, || done(self)) {
            assert!(Instant::now() < limit, "never: {what}; {:?}", self.server.library().asked);
            self.turn().await;
        }
    }

    /// Long enough for whatever is started by mistake.
    async fn rest(&mut self) {
        let end = Instant::now() + Duration::from_millis(400);
        while Instant::now() < end {
            self.turn().await;
        }
    }

    fn click(&mut self, label: &str) {
        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
        let (target, _) = self.buttons.iter().rfind(|(_, l)| l == label)
            .unwrap_or_else(|| panic!("no {label} in {:?}", self.buttons));
        let data = dioxus::html::PlatformEventData::new(Box::<dioxus::html::SerializedMouseData>::default());
        let event = Event::new(Rc::new(data) as Rc<dyn std::any::Any>, true);
        self.dom.runtime().handle_event("click", event, *target);
    }

    fn has_button(&self, label: &str) -> bool {
        self.buttons.iter().any(|(_, l)| l == label)
    }

    fn html(&self) -> String {
        dioxus_ssr::render(&self.dom).replace("&#34;", "\"").replace("&#39;", "'")
    }

    /// The deletion whose dialog is open.
    fn deletion(&self) -> Option<AlbumDeletion> {
        self.dom.in_scope(ScopeId::APP, || self.studio.collections.album_deletions.peek().open().cloned())
    }

    fn t(&self) -> ui::Translator {
        self.dom.in_scope(ScopeId::APP, || self.studio.settings_translator())
    }

    /// Every playlist the studio lists, with the ids of its songs.
    async fn playlists(&self) -> Vec<(String, String, Vec<String>)> {
        let rows: Vec<_> = self.dom.in_scope(ScopeId::APP, || {
            self.studio.playlists.peek().iter().map(|p| (p.playlist.id.clone(), p.playlist.name.clone())).collect()
        });
        let mut all = Vec::new();
        for (id, name) in rows {
            let songs = self.core.list_tracks_by_playlist(&id).await.unwrap();
            all.push((id, name, songs.into_iter().map(|song| song.id).collect()));
        }
        all.sort();
        all
    }

    async fn saved(&self) -> Vec<String> {
        let mut saved: Vec<String> =
            self.core.cache().list_offline_tracks().await.unwrap().into_iter().map(|d| d.track_id).collect();
        saved.sort();
        saved
    }

    fn saved_songs(&self, playlist: &str) -> (usize, usize) {
        let playlists = self.studio.playlists.peek();
        let songs = playlists.iter().find(|p| p.playlist.id == playlist).unwrap().songs;
        (songs.saved, songs.total)
    }

    fn copy(&self, target: &PinTarget, saved: usize, total: usize) -> collections::OfflineCopy {
        self.studio.collections.offline_copy(std::slice::from_ref(target), saved, total)
    }

    /// Keeps `playlist` offline until all of it is here.
    async fn keep(&mut self, playlist: &str) -> PinTarget {
        let target = PinTarget::Playlist(playlist.into());
        let pin = target.clone();
        self.on_page(|mut studio| studio.pin_target_offline(pin, "Mine".into()));
        self.until("everything is kept", |app| {
            let (saved, total) = app.saved_songs(playlist);
            saved == total && !app.studio.collections.is_loading(&target)
        })
        .await;
        target
    }
}

fn playlist(id: &str, songs: &[&str]) -> (String, String, String, Vec<String>) {
    let name = if id == "mine" { "Mine" } else { "Other" };
    (id.into(), name.into(), String::new(), songs.iter().map(ToString::to_string).collect())
}

fn two_playlists() -> Library {
    Library { playlists: vec![playlist("mine", &["a"]), playlist("other", &["z"])], ..Default::default() }
}

type Listed = (&'static str, &'static str, &'static [&'static str]);

fn listed(all: &[Listed]) -> Vec<(String, String, Vec<String>)> {
    all.iter()
        .map(|(id, name, songs)| (id.to_string(), name.to_string(), songs.iter().map(ToString::to_string).collect()))
        .collect()
}

#[tokio::test]
async fn every_change_of_a_playlist_ends_when_the_page_that_asked_is_gone() {
    type Change = fn(DesktopStudio, Option<EventHandler<()>>);
    type Case = (&'static str, Change, fn(ui::Translator) -> String, Vec<Listed>);
    let other: Listed = ("other", "Other", &["z"]);
    let changes: [Case; 5] = [
        (
            "/api/playlists/create",
            |mut studio, then| {
                studio.create_playlist("Copy".into(), None, None, Some(vec!["a".into()]), true, then, None);
            },
            |t| t.library_created_playlist_toast("Copy"),
            vec![("mine", "Mine", &["a"]), ("new", "Copy", &["a"]), other],
        ),
        (
            "/api/playlists/update",
            |mut studio, then| studio.update_playlist("mine".into(), Some("Renamed".into()), None, None, then),
            |t| t.library_updated_playlist_toast("Renamed"),
            vec![("mine", "Renamed", &["a"]), other],
        ),
        (
            "/api/playlists/delete",
            |mut studio, then| studio.delete_playlist("mine".into(), "Mine".into(), then),
            |t| t.library_deleted_playlist_toast("Mine"),
            vec![other],
        ),
        (
            "/api/playlists/add-tracks",
            |mut studio, then| studio.add_tracks_to_playlist("mine".into(), "Mine".into(), vec!["z".into()], then),
            |t| t.library_added_to_playlist_toast("Mine"),
            vec![("mine", "Mine", &["a", "z"]), other],
        ),
        (
            "/api/playlists/remove-tracks",
            |mut studio, _| studio.remove_track_from_playlist("mine".into(), "a".into(), "Song".into()),
            |t| t.library_removed_from_playlist_toast("Song"),
            vec![("mine", "Mine", &[]), other],
        ),
    ];
    for (path, change, notice, after) in changes {
        for goes_back in [false, true] {
            let mut app = App::new(two_playlists()).await;
            let mut told = app.dom.in_scope(ScopeId::APP, || Signal::new(false));
            app.server.held.send_replace(Some(path));
            app.on_page(|studio| change(studio, Some(EventHandler::new(move |()| told.set(true)))));
            app.until("the server is asked", |app| app.server.was_asked(path) == 1).await;
            assert!(app.dom.in_scope(ScopeId::APP, || *app.studio.playlist_mutating.peek()));
            if goes_back {
                app.leave_page();
            }
            app.server.held.send_replace(None);
            let notice = notice(app.t());
            app.until(&notice, |app| !*app.studio.playlist_mutating.peek() && app.html().contains(&notice)).await;
            assert_eq!(app.playlists().await, listed(&after), "{path}, back: {goes_back}");
            if goes_back || path == "/api/playlists/remove-tracks" {
                app.rest().await;
                assert!(!app.dom.in_scope(ScopeId::APP, || *told.peek()), "{path}, back: {goes_back}");
            } else {
                app.until("the page hears of it", |_| *told.peek()).await;
            }
        }
    }
}

#[tokio::test]
async fn a_change_the_server_refuses_leaves_the_playlist_and_says_why() {
    let mut library = two_playlists();
    library.replies.insert("/api/playlists/update", (409, json!({ "message": "Name in use" })));
    let mut app = App::new(library).await;
    app.on_page(|mut studio| studio.update_playlist("mine".into(), Some("Other".into()), None, None, None));
    let failed = app.t().library_err_update_playlist("Name in use");
    app.until(&failed, |app| !*app.studio.playlist_mutating.peek() && app.html().contains(&failed)).await;
    assert_eq!(app.playlists().await, listed(&[("mine", "Mine", &["a"]), ("other", "Other", &["z"])]));
}

#[tokio::test]
async fn a_copy_opens_only_while_its_original_is_still_open() {
    for opened_meanwhile in [None, Some("other")] {
        let mut app = App::new(two_playlists()).await;
        app.server.held.send_replace(Some("/api/playlists/create"));
        app.on_page(|mut studio| {
            studio.selected_playlist_id.set(Some("mine".into()));
            studio.create_playlist("Copy".into(), None, None, None, true, None, None);
        });
        app.until("the server is asked", |app| app.server.was_asked("/api/playlists/create") == 1).await;
        if let Some(id) = opened_meanwhile {
            app.on_page(|mut studio| studio.selected_playlist_id.set(Some(id.into())));
        }
        app.server.held.send_replace(None);
        app.until("the copy is there", |app| !*app.studio.playlist_mutating.peek()).await;
        let open = app.dom.in_scope(ScopeId::APP, || app.studio.selected_playlist_id.peek().clone());
        assert_eq!(open.as_deref(), Some(opened_meanwhile.unwrap_or("new")));
    }
}

#[tokio::test]
async fn whatever_brings_new_songs_into_kept_music_downloads_them() {
    type Way = (&'static str, fn(DesktopStudio));
    let ways: [Way; 4] = [
        ("a quiet sync", |mut studio| studio.sync_now(false)),
        ("a new playlist", |mut studio| {
            studio.create_playlist("Copy".into(), None, None, Some(vec!["a".into()]), false, None, None);
        }),
        ("a song that is added", |mut studio| {
            studio.add_tracks_to_playlist("other".into(), "Other".into(), vec!["a".into()], None);
        }),
        ("a mix that is filled again", |mut studio| studio.refresh_mix("drive".into())),
    ];
    for (way, act) in ways {
        let mut library = two_playlists();
        library.playlists.push(("mix".into(), "Drive".into(), String::new(), vec!["m".into()]));
        library.mixes = vec![("drive", "mix")];
        let mut app = App::new(library).await;
        app.keep("mine").await;
        assert_eq!(app.saved().await, ["a"], "{way}");
        // The song came in on another device.
        app.server.library().songs("mine").push("late".into());
        app.on_page(act);
        app.until(way, |app| app.saved_songs("mine") == (2, 2)).await;
        assert_eq!(app.saved().await, ["a", "late"], "{way}");
    }
}

#[tokio::test]
async fn a_mix_that_was_filled_again_shows_its_new_songs_when_it_says_so() {
    for fails in [false, true] {
        let mut library = two_playlists();
        library.playlists.push(("mix".into(), "Drive".into(), String::new(), vec!["m".into()]));
        library.mixes = vec![("drive", "mix")];
        let mut app = App::new(library).await;
        if fails {
            app.server.library().replies.insert("/rest/getPlaylists", (500, json!(null)));
        }
        app.on_page(|mut studio| studio.refresh_mix("drive".into()));
        app.until("the mix is filled", |app| app.studio.collections.refreshing_mix.peek().is_none()).await;
        let songs = app.core.list_tracks_by_playlist("mix").await.unwrap();
        let songs: Vec<_> = songs.iter().map(|song| song.id.as_str()).collect();
        assert_eq!(songs, if fails { vec!["m"] } else { vec!["m", "fresh"] });
        app.turn().await;
        let refreshed = app.t().mix_detail_refreshed_toast();
        assert_eq!(app.html().contains(refreshed), !fails, "{}", app.html());
    }
}

#[tokio::test]
async fn stopping_later_songs_keeps_the_rest_and_stopping_the_first_download_gives_it_up() {
    use collections::OfflineCopy;

    let mut app = App::new(two_playlists()).await;
    let mine = app.keep("mine").await;
    app.server.held.send_replace(Some("/rest/download"));
    app.server.library().songs("mine").push("late".into());
    app.on_page(|mut studio| studio.sync_now(false));
    app.until("the new song loads", |app| app.copy(&mine, 1, 2) == OfflineCopy::Loading { done: 1, total: 2 }).await;
    let stopped = mine.clone();
    app.on_page(|mut studio| studio.stop_offline_download(vec![stopped], "Mine".into()));
    let incomplete = OfflineCopy::Incomplete { done: 1, total: 2 };
    app.until("it has stopped", |app| app.copy(&mine, 1, 2) == incomplete).await;
    app.server.held.send_replace(None);
    app.rest().await;
    assert_eq!(app.saved().await, ["a"]);
    assert_eq!(app.core.list_pinned_targets().await.unwrap().len(), 1);
    // It is not started again behind the listener's back.
    app.on_page(|mut studio| studio.sync_now(false));
    app.rest().await;
    assert_eq!(app.saved().await, ["a"]);
    assert!(app.dom.in_scope(ScopeId::APP, || app.copy(&mine, 1, 2) == incomplete));
    // They ask for the rest.
    app.on_page(|mut studio| studio.pin_target_offline(mine, "Mine".into()));
    app.until("the rest is here", |app| app.saved_songs("mine") == (2, 2)).await;

    let other = PinTarget::Playlist("other".into());
    app.server.held.send_replace(Some("/rest/download"));
    let first = other.clone();
    app.on_page(|mut studio| studio.pin_target_offline(first, "Other".into()));
    app.until("the first download", |app| app.studio.collections.is_loading(&other)).await;
    app.on_page(|mut studio| studio.stop_offline_download(vec![other], "Other".into()));
    app.server.held.send_replace(None);
    let given_up = app.t().library_offline_removed_toast("Other");
    app.until(&given_up, |app| app.html().contains(&given_up)).await;
    assert_eq!(app.saved().await, ["a", "late"]);
    let kept = app.core.list_pinned_targets().await.unwrap();
    assert_eq!(kept.into_iter().map(|pin| pin.target).collect::<Vec<_>>(), [PinTarget::Playlist("mine".into())]);
}

#[tokio::test]
async fn a_copy_with_a_song_that_fails_stays_incomplete_while_it_is_looked_at_again() {
    use collections::OfflineCopy;

    let mut library = two_playlists();
    library.songs("mine").push("gone".into());
    library.broken.insert("gone");
    let mut app = App::new(library).await;
    let mine = PinTarget::Playlist("mine".into());
    let pin = mine.clone();
    app.on_page(|mut studio| studio.pin_target_offline(pin, "Mine".into()));
    let incomplete = OfflineCopy::Incomplete { done: 1, total: 2 };
    app.until("one song failed", |app| {
        app.saved_songs("mine") == (1, 2) && app.copy(&mine, 1, 2) == incomplete
    })
    .await;
    let asked = app.server.was_asked("download gone");
    let end = Instant::now() + Duration::from_millis(1500);
    app.on_page(|mut studio| studio.sync_now(false));
    while Instant::now() < end {
        app.turn().await;
        assert!(app.dom.in_scope(ScopeId::APP, || app.copy(&mine, 1, 2) == incomplete));
    }
    assert_eq!(app.server.was_asked("download gone"), asked, "it waits for its time");
    // At once when the listener asks.
    app.server.library().broken.clear();
    app.on_page(|mut studio| studio.pin_target_offline(mine, "Mine".into()));
    app.until("the rest is here", |app| app.saved_songs("mine") == (2, 2)).await;
}

#[tokio::test]
async fn a_server_that_is_away_costs_no_kept_song_its_turn() {
    use collections::OfflineCopy;

    let mut app = App::new(two_playlists()).await;
    let mine = app.keep("mine").await;
    let asked = |app: &App| app.server.library().asked.iter().filter(|asked| asked.starts_with("download ")).count();
    app.server.library().songs("mine").extend(["b", "c", "d"].map(String::from));
    app.server.library().away = Some(503);
    let before = asked(&app);
    for tries in 1..=3 {
        app.on_page(|mut studio| studio.sync_now(false));
        app.until("one song is asked for", |app| asked(app) == before + tries).await;
        app.until("it waits", |app| app.copy(&mine, 1, 4) == OfflineCopy::Waiting).await;
        app.rest().await;
        assert_eq!(asked(&app), before + tries, "it goes on asking without an answer");
    }
    app.server.library().away = None;
    app.on_page(|mut studio| studio.sync_now(false));
    app.until("every song is here", |app| app.saved_songs("mine") == (4, 4)).await;

    app.server.library().away = Some(504);
    let other = PinTarget::Playlist("other".into());
    app.on_page(|mut studio| studio.pin_target_offline(other, "Other".into()));
    let later = app.t().library_offline_later_toast("Other");
    app.until(&later, |app| app.html().contains(&later)).await;
}

/// The circle of a playlist, as its page shows it.
fn offline_circle_of(id: &str) -> Element {
    let studio = use_desktop_studio();
    let playlists = studio.playlists.read();
    let mine = playlists.iter().find(|p| p.playlist.id == id);
    rsx! {
        if let Some(DesktopPlaylist { pins, songs, .. }) = mine {
            crate::offline_button::OfflineButton {
                target: PinTarget::Playlist(id.into()),
                name: "Mine",
                pins: pins.clone(),
                saved: songs.saved,
                total: songs.total,
            }
        }
    }
}

fn offline_circle() -> Element {
    offline_circle_of("mine")
}

/// Every file of the offline copy: where it is, which file it is and when it was written.
async fn files(app: &App) -> Vec<(String, u64, std::time::SystemTime)> {
    use std::os::unix::fs::MetadataExt;
    let mut files: Vec<_> = app.core.cache().list_offline_tracks().await.unwrap().into_iter()
        .map(|song| {
            let file = std::fs::metadata(&song.local_path).unwrap();
            (song.local_path, file.ino(), file.modified().unwrap())
        })
        .collect();
    files.sort();
    files
}

#[tokio::test]
async fn a_press_that_comes_just_after_the_last_song_can_be_taken_back() {
    let mut app = App::with_page(two_playlists(), offline_circle).await;
    let t = app.t();
    let mine = app.keep("mine").await;
    let key = offline_undo_key(&mine);
    app.server.held.send_replace(Some("/rest/download"));
    app.server.library().songs("mine").push("late".into());
    app.on_page(|mut studio| studio.sync_now(false));
    app.until("the ring", |app| app.has_button(&t.library_offline_loading(1, 2))).await;
    let place = |app: &App, label: &str| app.buttons.iter().rfind(|(_, l)| l == label).map(|(id, _)| *id);
    let ring = place(&app, &t.library_offline_loading(1, 2));
    app.server.held.send_replace(None);
    let remove = t.library_offline_remove();
    app.until("the last song is here", |app| app.has_button(remove)).await;
    assert_eq!(place(&app, remove), ring, "the same place");
    let (before, asked) = (files(&app).await, app.server.library().asked.len());

    app.click(remove);
    app.turn().await;
    let keep = t.library_offline_keep();
    assert!(app.has_button(keep), "the circle changes at once: {:?}", app.buttons);
    let notice = app.dom.in_scope(ScopeId::APP, || app.studio.undo.latest().unwrap());
    assert_eq!((notice.key, notice.message), (key.clone(), t.library_offline_removed_toast("Mine")));
    app.on_page(|mut studio| studio.sync_now(false));
    app.rest().await;
    assert!(app.has_button(keep), "a sync brings it back: {:?}", app.buttons);
    assert_eq!(app.core.list_pinned_targets().await.unwrap().len(), 1, "given up before the time is over");

    assert!(app.on_page(|studio| studio.undo.undo(&key)));
    app.until("the copy is back", |app| app.has_button(remove)).await;
    app.rest().await;
    assert_eq!(files(&app).await, before);
    assert_eq!(app.server.library().asked[asked..].iter().filter(|asked| asked.starts_with("download ")).count(), 0);

    // The same place takes it back as well.
    app.click(remove);
    app.until("it can be taken back", |app| app.has_button(keep)).await;
    app.click(keep);
    app.until("the copy is back", |app| app.has_button(remove)).await;
    assert!(app.dom.in_scope(ScopeId::APP, || app.studio.undo.latest().is_none()));
    assert_eq!(files(&app).await, before);
}

#[tokio::test]
async fn a_copy_is_given_up_when_the_time_is_over_but_not_when_the_window_closes() {
    for closes in [false, true] {
        let mut app = App::with_page(two_playlists(), offline_circle).await;
        let t = app.t();
        let mine = app.keep("mine").await;
        let other = app.keep("other").await;
        app.until("both are here", |app| app.has_button(t.library_offline_remove())).await;
        app.on_page(|mut studio| {
            studio.undo.offer(ui::UndoOffer::new("queue:1", "Song").group("queue"));
            studio.unpin_target_offline(vec![other], "Other".into());
        });
        app.click(t.library_offline_remove());
        app.turn().await;
        let keys = [offline_undo_key(&mine), offline_undo_key(&PinTarget::Playlist("other".into())), "queue:1".into()];
        for key in &keys {
            assert!(app.dom.in_scope(ScopeId::APP, || app.studio.undo.is_open(key)), "{key} was pushed away");
        }
        if closes {
            app.on_page(|studio| {
                spawn(studio.undo.leave());
            });
            app.rest().await;
            assert_eq!(app.core.list_pinned_targets().await.unwrap().len(), 2);
            continue;
        }
        app.on_page(|studio| studio.undo.commit(&keys[0]));
        app.until("it is given up", |app| {
            !app.studio.playlists.peek().iter().any(|p| p.playlist.id == "mine" && !p.pins.is_empty())
        })
        .await;
        let left = app.core.list_pinned_targets().await.unwrap();
        assert_eq!(left.into_iter().map(|pin| pin.target).collect::<Vec<_>>(), [PinTarget::Playlist("other".into())]);
        app.rest().await;
        assert!(app.has_button(t.library_offline_keep()), "{:?}", app.buttons);
    }
}

#[tokio::test]
async fn a_mix_that_is_removed_leaves_with_every_pin_that_holds_it() {
    let pack = PinTarget::SeasonalPack("winter_holiday".into());
    let page = PinTarget::Playlist("xmas".into());
    for (kept, comes_back) in [(vec![&pack], false), (vec![&pack, &page], false), (vec![&pack, &page], true)] {
        let mut library = two_playlists();
        let mark = "soulbeet:contextual:winter_holiday";
        library.playlists.push(("xmas".into(), "Christmas".into(), mark.into(), vec!["x".into()]));
        let mut app = App::with_page(library, || offline_circle_of("xmas")).await;
        let t = app.t();
        for pin in kept.iter().copied().cloned() {
            app.on_page(|mut studio| studio.pin_target_offline(pin, "Christmas".into()));
        }
        app.until("it is kept", |app| app.has_button(t.library_offline_remove())).await;
        app.rest().await;
        assert_eq!(app.core.list_pinned_targets().await.unwrap().len(), kept.len());

        app.click(t.library_offline_remove());
        app.turn().await;
        assert!(app.has_button(t.library_offline_keep()), "{:?}", app.buttons);
        let undo = app.dom.in_scope(ScopeId::APP, || app.studio.undo.latest().unwrap().key);
        if comes_back {
            assert!(app.on_page(|studio| studio.undo.undo(&undo)));
        } else {
            app.on_page(|studio| studio.undo.commit(&undo));
        }
        app.rest().await;
        app.on_page(|mut studio| studio.sync_now(false));
        app.rest().await;
        let circle = if comes_back { t.library_offline_remove() } else { t.library_offline_keep() };
        assert!(app.has_button(circle), "{:?}", app.buttons);
        let mut pins: Vec<_> = app.core.list_pinned_targets().await.unwrap().into_iter().map(|pin| pin.target).collect();
        pins.sort_by_key(|pin| *pin != pack);
        let left = if comes_back { kept } else { Vec::new() };
        assert_eq!(pins.iter().collect::<Vec<_>>(), left);
    }
}

#[tokio::test]
async fn a_first_download_that_waits_is_removed_with_undo() {
    let mut library = two_playlists();
    library.songs("mine").extend(["b", "c", "d"].map(String::from));
    library.hangs.insert("d");
    let mut app = App::with_page(library, offline_circle).await;
    let t = app.t();
    let mine = PinTarget::Playlist("mine".into());
    let pin = mine.clone();
    app.on_page(|mut studio| studio.pin_target_offline(pin, "Mine".into()));
    let waits = |app: &App| app.saved_songs("mine") == (3, 4) && app.has_button(t.library_offline_waiting());
    app.until("one song got no answer", waits).await;
    let before = files(&app).await;
    assert_eq!(before.len(), 3);

    app.click(t.library_offline_waiting());
    app.until("it is removed", |app| app.has_button(t.library_offline_keep())).await;
    app.rest().await;
    assert_eq!(files(&app).await, before, "given up before the time is over");
    let key = offline_undo_key(&mine);
    assert!(app.on_page(|studio| studio.undo.undo(&key)));
    app.until("the copy is back", waits).await;
    assert_eq!(files(&app).await, before);
    assert_eq!(app.core.list_pinned_targets().await.unwrap().len(), 1);

    app.click(t.library_offline_waiting());
    app.until("it is removed", |app| app.has_button(t.library_offline_keep())).await;
    app.on_page(|studio| studio.undo.commit(&key));
    app.rest().await;
    assert!(app.core.list_pinned_targets().await.unwrap().is_empty());
}

fn song_check(song_id: &str) -> Value {
    json!(DeleteGuardPreview {
        can_delete: true,
        sole_owner: true,
        block_reason: None,
        ..fail_closed_guard_preview(song_id.into(), String::new())
    })
}

#[tokio::test]
async fn the_check_of_a_song_answers_only_for_the_song_that_is_asked_about() {
    let mut library = two_playlists();
    library.replies.insert("/api/curation/guard-preview/a", (200, song_check("a")));
    library.replies.insert("/api/curation/guard-preview/z", (200, song_check("z")));
    library.replies.insert("/api/curation/guard-preview/wrong", (200, song_check("a")));
    library.replies.insert("/api/curation/guard-preview/broken", (500, json!({ "message": "SQL state 42" })));
    let mut app = App::new(library).await;
    let t = app.t();
    let found = |app: &App| {
        app.dom.in_scope(ScopeId::APP, || {
            assert!(!*app.studio.guard_loading.peek());
            let found = app.studio.guard_preview.peek().clone().unwrap();
            (found.song_id, found.can_delete, found.block_reason)
        })
    };

    app.server.held.send_replace(Some("/api/curation/guard-preview/a"));
    app.on_page(|mut studio| studio.audit_delete_guard("a".into()));
    app.until("the first check", |app| app.server.was_asked("/api/curation/guard-preview/a") == 1).await;
    let waiting = app.dom.in_scope(ScopeId::APP, || app.studio.guard_preview.peek().clone().unwrap());
    assert!(!waiting.can_delete);
    app.on_page(|mut studio| studio.audit_delete_guard("z".into()));
    app.until("the second check", |app| !*app.studio.guard_loading.peek()).await;
    app.server.held.send_replace(None);
    app.rest().await;
    assert_eq!(found(&app), ("z".into(), true, None));

    for (song, reason) in [("wrong", t.guard_song_check_failed()), ("broken", t.guard_song_check_failed())] {
        app.on_page(|mut studio| studio.audit_delete_guard(song.into()));
        app.until(song, |app| !*app.studio.guard_loading.peek()).await;
        assert_eq!(found(&app), (song.into(), false, Some(reason.to_string())));
    }
    app.on_page(|mut studio| {
        studio.config.write().offline_only = true;
        studio.audit_delete_guard("a".into());
    });
    assert_eq!(found(&app), ("a".into(), false, Some(t.discover_offline_only_active().to_string())));
    app.on_page(|mut studio| {
        let mut config = studio.config.write();
        config.offline_only = false;
        config.soulbeet_base_url = None;
        drop(config);
        studio.audit_delete_guard("a".into());
    });
    let (_, can_delete, reason) = found(&app);
    assert!(!can_delete);
    assert_eq!(reason.as_deref(), no_server_reason(t, false, false));
}

fn album_library() -> Library {
    let mut library = two_playlists();
    library.album = vec!["one", "two"];
    let track = |id: &str| json!({
        "song_id": id, "title": id, "can_delete": true, "is_pending_discovery": false,
        "protected_by_other_listener": false
    });
    library.replies.insert("/api/curation/album-guard-preview/lp", (200, json!({
        "album_id": "lp", "album_name": "LP", "artist": "Band", "total_tracks": 2, "deletable_tracks": 2,
        "pending_discovery_tracks": 0, "protected_tracks": 0, "hard_blocked_tracks": 0,
        "tracks": [track("one"), track("two")]
    })));
    library
}

/// Asks to delete the album, and confirms it.
async fn delete_album(app: &mut App) {
    let album = app.core.get_album("lp").await.unwrap().unwrap();
    let player = app.player;
    app.on_page(|mut studio| {
        let song = |id: &str| PlayerTrack { id: id.into(), ..Default::default() };
        player.state_signal().write().hydrate_restored_session(
            vec![song("one"), song("z"), song("two")],
            1,
            PlaybackStatus::Paused,
        );
        studio.ask_album_deletion(&album);
    });
    app.until("the check", |app| app.deletion().is_some_and(|asked| asked.preview.is_some())).await;
    app.on_page(|mut studio| studio.confirm_album_deletion(player));
    app.until("the server is asked", |app| app.server.was_asked("/api/curation/drop-album") == 1).await;
}

/// Confirms the deletion of the song "a", as when Undo is over.
fn delete_song(app: &mut App) {
    let (player, core) = (app.player, app.core.clone());
    app.on_page(|studio| {
        let song = |id: &str| PlayerTrack { id: id.into(), title: id.into(), ..Default::default() };
        player.state_signal().write().hydrate_restored_session(
            vec![song("z"), song("a")],
            0,
            PlaybackStatus::Paused,
        );
        let item = PendingDropItem::from(&song("a"));
        let cut = player.remove_track_from_queue("a");
        assert!(cut.is_some());
        spawn(studio.send_removal(player, core, item, Removal::Delete, cut));
    });
}

fn queue(app: &App) -> Vec<String> {
    app.dom.in_scope(ScopeId::APP, || {
        app.player.state_signal().peek().queue.iter().map(|song| song.id.clone()).collect()
    })
}

#[tokio::test]
async fn a_deletion_without_a_connection_is_never_sent_at_the_next_start_and_told_once() {
    for is_there in [true, false] {
        let mut app = App::new(two_playlists()).await;
        let said = app.t().undo_not_deleted("a");
        app.server.library().replies.insert("/api/curation/drop", (503, json!(null)));
        delete_song(&mut app);
        app.until("the server is asked", |app| app.server.was_asked("/api/curation/drop") > 0).await;
        app.rest().await;
        assert!(!app.html().contains(&said), "it is still on its way");
        assert_eq!(queue(&app), ["z"]);

        let answer = if is_there { (200, song_check("a")) } else { refusal("unknown_handle") };
        {
            let mut library = app.server.library();
            library.replies.insert("/api/curation/guard-preview/a", answer);
            library.replies.insert("/api/curation/drop", (200, json!({})));
            library.asked.clear();
            if !is_there {
                library.songs("mine").clear();
            }
        }
        let mut app = app.start_again().await;
        let tell = |app: &mut App| {
            let core = app.core.clone();
            app.on_page(|studio| {
                spawn(async move { studio.tell_lost_removals(&core).await });
            });
        };
        tell(&mut app);
        app.rest().await;
        assert_eq!(app.html().matches(&said).count(), usize::from(is_there));
        assert_eq!(app.core.get_track("a").await.unwrap().is_some(), is_there);
        app.on_page(|studio| studio.notices.clear());
        app.on_page(|mut studio| studio.sync_now(true));
        tell(&mut app);
        app.rest().await;
        assert!(!app.html().contains(&said), "once is enough");
        assert_eq!(app.server.was_asked("/api/curation/drop"), 0);
    }
}

#[tokio::test]
async fn a_refused_deletion_returns_and_is_told_once_with_its_reason() {
    for is_late in [false, true] {
        let mut library = two_playlists();
        let refused = refusal("delete_blocked");
        library.replies.insert("/api/curation/drop", if is_late { (503, json!(null)) } else { refused.clone() });
        library.replies.insert("/api/curation/guard-preview/a", (200, song_check("a")));
        let mut app = App::new(library).await;
        let t = app.t();
        let said = t.undo_delete_failed(t.player_heart_reason_refused(), "a");
        let core = app.core.clone();
        delete_song(&mut app);
        assert_eq!(queue(&app), ["z"]);
        if is_late {
            app.until("the server is asked", |app| app.server.was_asked("/api/curation/drop") > 0).await;
            app.rest().await;
            app.server.library().replies.insert("/api/curation/drop", refused);
            core.drain_outbox_last(&AtomicBool::new(false)).await.unwrap();
            let core = core.clone();
            app.on_page(|studio| {
                spawn(async move {
                    studio.tell_refused_changes(&core).await;
                });
            });
        }
        app.until(&said, |app| app.html().contains(&said)).await;
        app.rest().await;
        assert_eq!(app.html().matches(&said).count(), 1);
        assert!(app.core.get_track("a").await.unwrap().is_some());
        let in_queue = queue(&app);
        assert!(is_late || in_queue == ["z", "a"], "{in_queue:?}");

        app.on_page(|studio| studio.notices.clear());
        app.on_page(|studio| {
            spawn(async move { studio.tell_lost_removals(&core).await });
        });
        app.rest().await;
        assert!(!app.html().contains("(a)") && !app.html().contains(&t.undo_not_deleted("a")));
        assert_eq!(queue(&app), in_queue);
    }
}

#[tokio::test]
async fn one_star_from_a_time_without_a_connection_leaves_five_from_elsewhere_and_is_told_once() {
    let mut app = App::new(two_playlists()).await;
    let said = app.t().player_rating_newer_kept("a");
    let core = app.core.clone();
    core.set_offline_only(true);
    core.enqueue_mutation(OutboxMutation::Rate { song_id: "a".into(), rating: 1, discovery_track_id: None })
        .await
        .unwrap();
    let player = app.player;
    app.on_page(|_| {
        let song = PlayerTrack { id: "a".into(), title: "a".into(), rating: 1, ..Default::default() };
        player.state_signal().write().hydrate_restored_session(vec![song], 0, PlaybackStatus::Paused);
    });
    let five = json!({ "status": "ok", "song": { "id": "a", "title": "a", "userRating": 5 } });
    app.server.library().replies.insert("/rest/getSong", (200, json!({ "subsonic-response": five })));
    core.set_offline_only(false);
    app.on_page(|mut studio| {
        spawn(async move { studio.send_curation(&core).await });
    });
    app.until(&said, |app| app.html().contains(&said)).await;
    app.rest().await;
    assert_eq!(app.html().matches(&said).count(), 1);
    assert_eq!(app.server.was_asked("/api/curation/rate"), 0);
    let shown = |app: &App| app.dom.in_scope(ScopeId::APP, || app.player.state_signal().peek().queue[0].rating);
    assert_eq!(shown(&app), 5);

    let mut app = app.start_again().await;
    let core = app.core.clone();
    app.on_page(|mut studio| {
        spawn(async move { studio.send_curation(&core).await });
    });
    app.rest().await;
    assert!(!app.html().contains(&said), "once is enough");
    assert_eq!(app.server.was_asked("/api/curation/rate"), 0);
}

/// What the server says when it refuses, with the reason in `code`.
fn refusal(code: &str) -> (u16, Value) {
    let details = json!({ "code": code, "stage": "input", "message": "said in English" });
    let error = json!({ "message": "said in English", "code": 409, "details": details });
    (409, json!({ "message": "said in English", "code": 409, "data": { "ServerError": error } }))
}

#[tokio::test]
async fn a_deletion_whose_answer_is_lost_is_over_when_the_album_is_gone() {
    for answer in [(504, json!(null)), (404, json!(null)), (410, json!(null)), refusal("unknown_handle")] {
        let mut library = album_library();
        library.replies.insert("/api/curation/drop-album", answer);
        let mut app = App::new(library).await;
        app.server.held.send_replace(Some("/api/curation/drop-album"));
        delete_album(&mut app).await;
        app.server.library().album.clear();
        app.server.held.send_replace(None);
        app.until("the dialog closes", |app| app.deletion().is_none()).await;
        let deleted = app.t().library_album_deleted_toast("LP");
        app.until(&deleted, |app| app.html().contains(&deleted)).await;
        let queue: Vec<_> = app.dom.in_scope(ScopeId::APP, || {
            app.player.state_signal().peek().queue.iter().map(|song| song.id.clone()).collect()
        });
        assert_eq!(queue, ["z"]);
    }
}

#[tokio::test]
async fn a_server_that_still_deletes_when_its_proxy_gives_up_gets_the_time_for_it() {
    let mut library = album_library();
    library.replies.insert("/api/curation/drop-album", (504, json!(null)));
    let mut app = App::new(library).await;
    delete_album(&mut app).await;
    let path = "/api/curation/album-guard-preview/lp";
    app.until("the first look", |app| app.server.was_asked(path) == 2).await;
    app.until("it says so", |app| app.deletion().is_some_and(|asked| asked.step == DeletionStep::Looking)).await;

    // Left, and asked about again.
    let album = app.core.get_album("lp").await.unwrap().unwrap();
    app.on_page(|studio| {
        let mut albums = studio.collections.album_deletions;
        albums.write().leave();
    });
    assert!(app.deletion().is_none());
    let player = app.player;
    app.on_page(|mut studio| {
        studio.ask_album_deletion(&album);
        studio.confirm_album_deletion(player);
    });
    assert!(app.deletion().is_some_and(|asked| asked.step == DeletionStep::Looking));

    app.server.library().album.clear();
    app.until("the dialog closes", |app| app.deletion().is_none()).await;
    let deleted = app.t().library_album_deleted_toast("LP");
    app.until(&deleted, |app| app.html().contains(&deleted)).await;
    assert_eq!(app.server.was_asked("/api/curation/drop-album"), 1);
}

#[tokio::test]
async fn a_deletion_that_failed_is_checked_again_and_can_be_left_while_it_runs() {
    for leaves in [false, true] {
        let mut library = album_library();
        library.replies.insert("/api/curation/drop-album", (500, json!(null)));
        let mut app = App::new(library).await;
        app.server.held.send_replace(Some("/api/curation/drop-album"));
        delete_album(&mut app).await;
        if leaves {
            app.on_page(|studio| {
                let mut albums = studio.collections.album_deletions;
                albums.write().leave();
            });
        }
        app.server.held.send_replace(None);
        let path = "/api/curation/album-guard-preview/lp";
        // The server just told that the album is there, so it can be reached.
        let words = app.t().library_album_still_there_toast("LP");
        app.until("it is checked again", |app| app.server.was_asked(path) == 2 && app.html().contains(&words)).await;
        let asked = app.deletion().map(|asked| (asked.step, asked.preview.is_some()));
        assert_eq!(asked, (!leaves).then_some((DeletionStep::Asked, true)));
        assert!(app.core.get_album("lp").await.unwrap().is_some());
    }
}

#[tokio::test]
async fn an_album_is_called_deleted_when_nothing_here_lists_it_any_more() {
    let mut library = album_library();
    library.replies.insert("/api/curation/drop-album", (504, json!(null)));
    let mut app = App::new(library).await;
    app.on_page(|mut studio| studio.pin_target_offline(PinTarget::Album("lp".into()), "LP".into()));
    let end = Instant::now() + Duration::from_secs(20);
    while app.saved().await != ["one", "two"] {
        assert!(Instant::now() < end, "the album is never kept");
        app.turn().await;
    }
    // The scan on the server ends between the sync of a look and its check.
    let path = "/api/curation/album-guard-preview/lp";
    let album = app.core.get_album("lp").await.unwrap().unwrap();
    let player = app.player;
    app.on_page(|mut studio| studio.ask_album_deletion(&album));
    app.until("the check", |app| app.deletion().is_some_and(|asked| asked.preview.is_some())).await;
    app.server.held.send_replace(Some(path));
    app.on_page(|mut studio| studio.confirm_album_deletion(player));
    app.until("the first look asks", |app| app.server.was_asked(path) == 2).await;
    {
        let mut library = app.server.library();
        library.album.clear();
        library.replies.insert(path, (200, json!({
            "album_id": "lp", "album_name": "LP", "artist": "Band", "total_tracks": 0, "deletable_tracks": 0,
            "pending_discovery_tracks": 0, "protected_tracks": 0, "hard_blocked_tracks": 0, "tracks": []
        })));
    }
    app.server.held.send_replace(None);
    let deleted = app.t().library_album_deleted_toast("LP");
    app.until(&deleted, |app| app.html().contains(&deleted)).await;
    assert!(app.core.get_album("lp").await.unwrap().is_none());
    assert_eq!(app.saved().await, Vec::<String>::new());
    assert!(app.core.list_pinned_targets().await.unwrap().is_empty());
}

#[tokio::test]
async fn an_album_that_is_only_hidden_is_never_called_deleted() {
    let mut library = album_library();
    let track = |id: &str| json!({
        "song_id": id, "title": id, "can_delete": false, "is_pending_discovery": false,
        "protected_by_other_listener": true
    });
    let path = "/api/curation/album-guard-preview/lp";
    library.replies.insert(path, (200, json!({
        "album_id": "lp", "album_name": "LP", "artist": "Band", "total_tracks": 2, "deletable_tracks": 0,
        "pending_discovery_tracks": 0, "protected_tracks": 2, "hard_blocked_tracks": 0,
        "tracks": [track("one"), track("two")]
    })));
    library.replies.insert("/api/curation/drop-album", (504, json!(null)));
    let mut app = App::with_page(library, || {
        let deletion = use_desktop_studio().collections.album_deletions.read().open().cloned();
        rsx! {
            if let Some(deletion) = deletion {
                ui::AlbumDeleteGuardModal { deletion, one_star: ui::OneStarDeletion::Off, on_confirm: |()| {}, on_cancel: |()| {} }
            }
        }
    })
    .await;
    let t = app.t();
    app.server.held.send_replace(Some("/api/curation/drop-album"));
    delete_album(&mut app).await;
    app.server.held.send_replace(Some(path));
    app.until("the first look", |app| app.server.was_asked(path) == 2).await;
    app.rest().await;
    assert!(app.deletion().is_some_and(|asked| asked.step == DeletionStep::Looking));
    let html = app.html();
    assert!(html.contains(&t.guard_album_protected_body(2)), "{html}");
    assert!(html.contains(t.modal_applying()), "{html}");
    assert!(!html.contains(t.guard_album_still_checking()), "{html}");
    app.server.held.send_replace(None);
    let words = t.library_album_still_there_toast("LP");
    app.until(&words, |app| app.html().contains(&words)).await;
}

#[tokio::test]
async fn a_deletion_says_how_it_went_without_the_words_of_the_server() {
    let answer = |deleted: &[&str], protected: &[&str]| {
        (200, json!({
            "album_id": "lp", "album_name": "LP", "deleted_tracks": deleted.len(), "dropped_discovery_tracks": 0,
            "protected_tracks": protected.len(), "blocked_tracks": 0, "deleted_song_ids": deleted,
            "protected_song_ids": protected, "message": "said in English"
        }))
    };
    let t = ui::Translator(ui::Locale::En);
    for (answer, words) in [
        (answer(&["one", "two"], &[]), t.library_album_deleted_toast("LP")),
        (answer(&["one"], &["two"]), t.library_partly_deleted_toast(1, 2, "LP")),
        (answer(&[], &["one", "two"]), t.library_kept_hidden_toast("LP")),
        (refusal("delete_in_use"), format!("{} (LP)", t.errors_code_delete_in_use())),
    ] {
        let mut library = album_library();
        library.replies.insert("/api/curation/drop-album", answer);
        let mut app = App::new(library).await;
        delete_album(&mut app).await;
        app.until(&words, |app| app.html().contains(&words)).await;
        assert!(!app.html().contains("said in English"));
    }
}

#[tokio::test]
async fn the_room_of_a_deleted_album_goes_to_the_downloads_that_wait() {
    let mut library = album_library();
    library.replies.insert("/api/curation/drop-album", (200, json!({
        "album_id": "lp", "album_name": "LP", "deleted_tracks": 2, "dropped_discovery_tracks": 0,
        "protected_tracks": 0, "blocked_tracks": 0, "deleted_song_ids": ["one", "two"], "message": ""
    })));
    let mut app = App::new(library).await;
    let mine = app.keep("mine").await;
    app.server.library().songs("mine").push("b".into());
    app.server.library().away = Some(503);
    app.on_page(|mut studio| studio.sync_now(false));
    app.until("it waits", |app| app.copy(&mine, 1, 2) == collections::OfflineCopy::Waiting).await;
    app.server.library().away = None;
    delete_album(&mut app).await;
    app.until("every song is here", |app| app.saved_songs("mine") == (2, 2)).await;
}

#[tokio::test]
async fn entries_that_wait_for_another_change_say_so() {
    let mut app = App::with_page(two_playlists(), || rsx! { crate::views::library::LibraryView { settings: use_signal(|| None) } }).await;
    let t = app.t();
    app.server.held.send_replace(Some("/api/playlists/update"));
    app.on_page(|mut studio| {
        studio.selected_playlist_id.set(Some("mine".into()));
        studio.update_playlist("other".into(), Some("Renamed".into()), None, None, None);
    });
    app.until("the page is open", |app| app.has_button(t.library_playlist_actions())).await;
    app.click(t.library_playlist_actions());
    // Edit, Duplicate and Delete.
    let reasons = |app: &App| app.html().matches(t.library_playlist_change_running()).count();
    app.until("the menu says why", |app| reasons(app) == 3).await;
    app.server.held.send_replace(None);
    app.until("the change", |app| !*app.studio.playlist_mutating.peek()).await;
    app.turn().await;
    // The menu that is open keeps its size.
    let html = app.html();
    let gone = format!(r#" invisible">{}"#, t.library_playlist_change_running());
    assert_eq!((reasons(&app), html.matches(&gone).count()), (3, 3), "{html}");
    for _ in 0..2 {
        app.click(t.library_playlist_actions());
        app.turn().await;
    }
    assert!(app.html().contains(r#"role="menu""#));
    assert_eq!(reasons(&app), 0);
}

#[tokio::test]
async fn discover_shows_the_mix_of_the_listener_before_the_one_of_somebody_else() {
    let mix = |id: &str, name: &str| {
        (id.to_string(), name.to_string(), "soulbeet:contextual:winter_holiday".to_string(), vec![format!("song-{id}")])
    };
    let library = Library {
        playlists: vec![mix("theirs", "Bob's Christmas"), mix("own", "My Christmas")],
        of_another: HashSet::from(["theirs"]),
        ..Default::default()
    };
    let mut app = App::with_page(library, || rsx! { crate::views::discover::DiscoverView {} }).await;
    app.until("the mix", |app| app.html().contains("Christmas")).await;
    assert!(app.html().contains("My Christmas"), "{}", app.html());
    assert!(!app.html().contains("Bob's Christmas"), "{}", app.html());
}

#[tokio::test]
async fn play_on_a_seasonal_mix_that_is_still_filled_says_so() {
    let mix = json!({
        "slug": "winter_holiday", "kind": "seasonal", "i18n_key": "", "owned_pct": 40,
        "exclude_from_core_taste": true, "track_count": 4, "target_tracks": 25,
        "preparation_state": "preparing", "preparation_phase": "Downloading",
    });
    let mut library = Library::default();
    library.replies.insert("/api/discovery/contextual-mixes", (200, json!([mix])));
    let mut app = App::with_page(library, || rsx! { crate::views::discover::DiscoverView {} }).await;
    app.until("the card", |app| app.has_button("Play Christmas Mix")).await;
    app.click("Play Christmas Mix");
    let notice = app.t().mix_prep_still_preparing_notice("Christmas Mix");
    app.until(&notice, |app| app.html().contains(&notice)).await;
}

/// What the page of a playlist and its menu offer.
#[tokio::test]
async fn a_playlist_of_the_listener_named_like_a_mix_keeps_its_name_and_its_menu() {
    let own = |id: &str, name: &str, comment: &str| {
        (id.to_string(), name.to_string(), comment.to_string(), vec![format!("song-{id}")])
    };
    let library = Library {
        playlists: vec![
            own("own", "Drive Mix", ""),
            own("copy", "Drive Mix (Copy)", ""),
            own("words", "Christmas", "Better than Soulbeet Discovery"),
            own("nav", "Late drive", "soulbeet:contextual:drive"),
            own("theirs", "Party", ""),
            own("their-mix", "Bob's Drive", "soulbeet:contextual:drive"),
        ],
        of_another: HashSet::from(["theirs", "their-mix"]),
        mixes: vec![("drive", "nav")],
        ..Default::default()
    };
    let mut app = App::with_page(library, || rsx! { crate::views::library::LibraryView { settings: use_signal(|| None) } }).await;
    let t = app.t();
    app.until("the mixes are read", |app| app.studio.contextual_mixes.peek().len() == 1).await;
    let own_entries = [t.library_rename_edit(), t.library_duplicate(), t.library_delete_playlist()];
    let mix_entries = [t.mix_detail_refresh_mix(), t.mix_detail_save_as_playlist()];
    let owner_entries = [t.library_rename_edit(), t.library_delete_playlist()];
    for (id, name, actions, there, not_there) in [
        ("own", "Drive Mix", t.library_playlist_actions(), &own_entries[..], &mix_entries[..]),
        ("copy", "Drive Mix (Copy)", t.library_playlist_actions(), &own_entries[..], &mix_entries[..]),
        ("words", "Christmas", t.library_playlist_actions(), &own_entries[..], &mix_entries[..]),
        ("nav", "Drive Mix", t.mix_detail_actions_menu_aria(), &mix_entries[..], &own_entries[..]),
        ("theirs", "Party", t.library_playlist_actions(), &own_entries[1..2], &owner_entries[..]),
        ("their-mix", "Bob's Drive", t.mix_detail_actions_menu_aria(), &mix_entries[1..], &own_entries[..]),
    ] {
        app.on_page(|mut studio| studio.selected_playlist_id.set(None));
        app.until("no page is open", |app| !app.html().contains("</h3>")).await;
        app.buttons.clear();
        app.on_page(|mut studio| studio.selected_playlist_id.set(Some(id.into())));
        app.until("the page is open", |app| app.html().contains(&format!(">{name}</h3>")) && app.has_button(actions)).await;
        app.click(actions);
        app.until("the menu is open", |app| app.html().contains(r#"role="menu""#)).await;
        let html = app.html();
        let menu = &html[html.find(r#"role="menu""#).unwrap_or_else(|| panic!("{id}: no menu"))..];
        for entry in there {
            assert!(menu.contains(entry), "{id}: {entry}");
        }
        for entry in not_there {
            assert!(!menu.contains(entry), "{id}: {entry}");
        }
    }
}

fn catalog_song() -> RemoteCatalogTrack {
    RemoteCatalogTrack {
        id: "deezer:track:1".into(), mbid: String::new(), release_mbid: None, title: "Song".into(),
        artist: "Band".into(), artist_id: None, album: "LP".into(), album_id: None, duration_secs: 60,
        year: None, cover_url: None, variant_label: None, provider: "deezer".into(),
        key: None,
        disc: None,
        position: None,
        release_group_mbid: None,
    }
}

#[tokio::test]
async fn a_song_the_library_has_already_can_be_asked_for_again() {
    let path = "/api/acquire-and-play";
    let owned = json!({ "request_id": "r1", "status": {
        "kind": "already_owned", "navidrome_song_id": "a", "codec": null, "is_lossy": false
    } });
    let mut app = App::new(Library { replies: [(path, (200, owned))].into(), ..Default::default() }).await;
    let (player, song) = (app.player, catalog_song());
    let key = remote_track_acquire_key(&song);
    for press in 1..=2 {
        app.on_page(|mut studio| {
            studio.transfers_snapshot.write().freshness = Freshness::Live;
            studio.acquired_tracks.write().clear();
            studio.acquire_remote(player, song.clone(), false);
            assert!(studio.acquiring_tracks.peek().contains_key(&key), "press {press}");
        });
        app.until("the song is found", |app| {
            app.studio.acquired_tracks.peek().get(&key).is_some_and(|track| track.id == "a")
        })
        .await;
        assert_eq!(app.server.was_asked(path), press);
        assert!(app.on_page(|studio| studio.acquiring_tracks.peek().is_empty()), "press {press}");
    }
}

#[tokio::test]
async fn no_song_is_asked_for_while_the_list_of_transfers_is_old() {
    let mut app = App::new(Library::default()).await;
    let player = app.player;
    let press = |app: &mut App, freshness| {
        app.on_page(|mut studio| {
            studio.transfers_snapshot.write().freshness = freshness;
            studio.acquire_remote(player, catalog_song(), true);
        });
    };
    let path = "/api/acquire-and-play";
    press(&mut app, Freshness::Stale);
    app.rest().await;
    assert_eq!(app.server.was_asked(path), 0);
    let why = app.t().search_held_no_connection();
    assert!(app.html().contains(why), "{}", app.html());
    assert!(app.on_page(|studio| studio.acquiring_tracks.peek().is_empty()), "it can be asked for later");
    press(&mut app, Freshness::Live);
    app.until("the song is asked for", |app| app.server.was_asked(path) == 1).await;
}

#[tokio::test]
async fn songs_go_only_into_playlists_the_listener_owns() {
    let mut library = two_playlists();
    library.playlists.push(playlist("theirs", &["b"]));
    library.playlists.last_mut().unwrap().1 = "Bob's Party".into();
    library.of_another.insert("theirs");
    let mut app = App::with_page(library, || {
        let songs = PlaylistAddition { title: "Song".into(), artist: "Band".into(), song_ids: vec!["a".into()] };
        rsx! { crate::AddToPlaylistModal { songs, on_close: |()| {} } }
    })
    .await;
    app.until("the choices", |app| app.html().contains("Other")).await;
    assert!(app.html().contains("Mine"));
    assert!(!app.html().contains("Bob's Party"), "{}", app.html());
}

/// The playback choices of Settings, in the order they have on every player.
#[tokio::test]
async fn settings_say_what_counts_for_this_device_and_what_for_the_account() {
    let mut app = App::with_page(two_playlists(), || {
        rsx! { crate::views::settings::GeneralSettings { open: |_| {} } }
    })
    .await;
    // Set and drawn at once, before the page hears from the server again.
    let known = |app: &mut App, sync| {
        app.on_page(move |mut studio| studio.endless_sync.set(sync));
        app.dom.render_immediate(&mut NoOpMutations);
    };
    known(&mut app, EndlessSync::Current);
    let html = app.html();
    let places: Vec<_> = [
        ">This device<",
        ">Keep volume consistent<",
        ">Your account<",
        ">Keep playing when the queue ends<",
        "aria-label=\"Queue and radio\"",
        ">Music variety<",
    ]
    .map(|words| html.find(words).unwrap_or_else(|| panic!("{words}: {html}")))
    .into();
    assert!(places.is_sorted(), "{places:?}");
    assert_eq!(html.matches("aria-label=\"Queue and radio\"").count(), 1);

    // Turned off, the variety stays with its choice and takes no press.
    app.on_page(|mut studio| studio.config.write().endless_enabled = false);
    known(&mut app, EndlessSync::Current);
    let html = app.html();
    let variety = &html[html.find(">Music variety<").unwrap()..];
    assert!(variety.contains("aria-disabled=\"true\"") && variety.contains("aria-checked=\"true\""), "{variety}");

    // A choice that differs elsewhere is asked for where the variety was, which keeps its room.
    known(&mut app, EndlessSync::Conflict);
    let html = app.html();
    assert!(html.contains("Keep mine") && html.contains(">Music variety<"), "{html}");
    known(&mut app, EndlessSync::Failed);
    let html = app.html();
    assert!(html.contains("Couldn’t sync queue settings.") && html.contains("Retry"), "{html}");

    // Without a Soulbeet server there is no account these choices could follow.
    app.on_page(|mut studio| studio.server.write().base_url = None);
    known(&mut app, EndlessSync::Current);
    let html = app.html();
    assert!(html.contains(">Keep playing when the queue ends<") && !html.contains("Your account"), "{html}");
}

/// Another device that plays `song`.
pub(super) fn kitchen_with(song: &str) -> ConnectDevice {
    serde_json::from_value(json!({
        "device_id": "kitchen", "name": "Kitchen", "platform": "android", "is_active": true, "last_seen_unix": 0,
        "snapshot": {
            "song_id": song, "title": song, "artist": "Band", "is_playing": true, "position_ms": 1000,
            "duration_ms": 200000, "queue_song_ids": [song, "z"], "queue_index": 0, "volume": 1.0,
            "updated_at_unix": 0,
        },
    }))
    .unwrap()
}

/// The controls go to the kitchen. Here "a" and "b" wait.
fn controls_the_kitchen(app: &mut App) -> Signal<PlayerState> {
    let mut state = app.dom.in_scope(ScopeId::APP, || app.player.state_signal());
    let player = app.player;
    app.on_page(|mut studio| {
        let song = |id: &str| PlayerTrack { id: id.into(), title: id.into(), ..Default::default() };
        state.write().hydrate_restored_session(vec![song("a"), song("b")], 0, PlaybackStatus::Paused);
        studio.enter_remote_control_mode(player, "kitchen".into(), &[kitchen_with("y")]);
    });
    state
}

#[tokio::test]
async fn a_report_of_the_other_device_asks_no_server_for_songs_that_are_shown() {
    let mut app = App::new(Library::default()).await;
    controls_the_kitchen(&mut app);
    app.rest().await;
    let asked = app.server.library().asked.clone();
    let player = app.player;
    for _ in 0..3 {
        app.on_page(|mut studio| studio.mirror_remote_device_into_player(player, &kitchen_with("y")));
        app.rest().await;
    }
    assert_eq!(app.server.library().asked, asked);
}

#[tokio::test]
async fn next_and_delete_while_the_other_device_is_away_change_nothing_and_say_so() {
    let mut app = App::new(Library::default()).await;
    let mut state = controls_the_kitchen(&mut app);
    let player = app.player;
    app.on_page(|_| state.write().remote_away = true);
    let songs = |app: &App| {
        app.dom.in_scope(ScopeId::APP, || {
            let saved = app.studio.saved_local_player.peek();
            (state.peek().clone(), saved.as_ref().map(|saved| saved.state.clone()))
        })
    };
    let before = songs(&app);
    let not_reached = app.t().player_connect_not_reached("Kitchen");
    type Press = fn(DesktopStudio, PlayerContext);
    let presses: [(&str, Press); 4] = [
        ("Four stars", |mut studio, player| {
            let song = player.state_signal().peek().current_track.clone().unwrap();
            studio.rate_track(player, song, 4);
        }),
        ("One star", |mut studio, player| {
            let song = player.state_signal().peek().current_track.clone().unwrap();
            studio.rate_track(player, song, 1);
        }),
        ("Next", |mut studio, player| studio.handle_player_command(player, PlayerCommand::Next)),
        ("Delete", |mut studio, player| {
            let song = player.state_signal().peek().current_track.clone().unwrap();
            studio.decide(player, song, SongDecision::Remove);
        }),
    ];
    for (name, press) in presses {
        app.on_page(|studio| {
            studio.notices.clear();
            press(studio, player);
        });
        app.rest().await;
        assert!(app.html().contains(&not_reached), "{name}: {}", app.html());
        assert!(songs(&app) == before, "{name}: the song here and the one there stay");
        let asks = app.dom.in_scope(ScopeId::APP, || app.studio.guard_modal_track.peek().is_some());
        assert!(!asks, "{name}: nothing offers to delete the song");
        let waits = app.dom.in_scope(ScopeId::APP, || app.studio.undo.latest().is_some());
        assert!(!waits, "{name}: nothing waits for Undo");
    }
}

fn cold_frame() -> CatalogTrack {
    serde_json::from_value(json!({
        "id": "dz-1", "title": "Cold Frame", "artist": "Hollow Pines", "provider": "deezer",
    }))
    .unwrap()
}

#[tokio::test]
async fn a_song_that_came_is_called_playing_only_where_it_really_plays() {
    // Without a connection of its own this app reaches nobody, so the song plays here.
    for (place, song, says) in [
        ("here", "s9", Some("Playing Cold Frame")),
        ("in the kitchen", "y", None),
        ("nowhere, the kitchen is away", "y", Some("Couldn’t reach Kitchen. Nothing was changed.")),
        ("here, this app is cut off", "s9", Some("Playing Cold Frame")),
    ] {
        let mut library = Library::default();
        let owned = json!({ "kind": "already_owned", "navidrome_song_id": "s9", "codec": null, "is_lossy": false });
        library.replies.insert("/api/acquire-and-play", (200, json!({ "request_id": "req-1", "status": owned })));
        let mut app = App::new(library).await;
        let player = app.player;
        if place != "here" {
            let mut state = controls_the_kitchen(&mut app);
            app.on_page(|mut studio| {
                let kitchen = kitchen_with("y");
                let this = ConnectDevice { device_id: studio.config.peek().device_id.clone(), ..kitchen.clone() };
                let listed = match place {
                    "in the kitchen" => vec![this, kitchen],
                    "here, this app is cut off" => vec![],
                    _ => vec![this],
                };
                state.write().remote_away = !listed.iter().any(|device| device.device_id == "kitchen");
                studio.connect_devices.set(listed);
            });
        }
        app.on_page(|mut studio| studio.acquire_remote(player, cold_frame().into(), true));
        app.until("it is there", |app| app.studio.acquired_tracks.peek().len() == 1).await;
        app.turn().await;
        let html = app.html();
        let said = html.split_once("beet-notice-label\">").map(|(_, rest)| rest.split('<').next().unwrap());
        assert_eq!(said, says, "{place}: {html}");
        let now = app.dom.in_scope(ScopeId::APP, || player.current_track().unwrap().id);
        assert_eq!(now, song, "{place}");
    }
}

/// The server goes on with a download while the app is closed, and its row stands in Transfers.
#[tokio::test]
async fn a_song_that_was_asked_for_is_asked_for_once_and_plays_nothing_after_a_restart() {
    let mut library = Library::default();
    let started = json!({ "kind": "started", "batch_id": "b-1", "job_id": "j-1", "backend_ids": ["slskd"] });
    library.replies.insert("/api/acquire-and-play", (200, json!({ "request_id": "req-1", "status": started })));
    let mut app = App::new(library).await;
    let player = app.player;
    app.on_page(|mut studio| studio.acquire_remote(player, cold_frame().into(), true));
    app.until("the server has it", |app| app.studio.active_acquire_requests.peek().len() == 1).await;

    let mut app = app.start_again().await;
    let (player, core) = (app.player, app.core.clone());
    let came: AcquireAndPlayEvent = serde_json::from_value(json!({
        "request_id": "req-1", "artist": "Hollow Pines", "title": "Cold Frame",
        "stage": {
            "stage": "ready", "navidrome_song_id": "s9", "codec": null, "is_lossy": false,
            "already_owned": false, "backend_id": "slskd",
        },
    }))
    .unwrap();
    for _ in 0..2 {
        let (core, came) = (core.clone(), came.clone());
        app.on_page(|mut studio| {
            spawn(async move { handle_desktop_acquire_event(&mut studio, player, &core, came).await });
        });
    }
    app.rest().await;
    assert_eq!(app.server.was_asked("/api/acquire-and-play"), 1);
    assert!(!app.html().contains("beet-notice"), "{}", app.html());
    assert!(app.dom.in_scope(ScopeId::APP, || player.current_track().is_none()));
}

fn search_page() -> Element {
    let transfers = use_signal(|| false);
    crate::source_picks::use_source_picks(transfers);
    ui::use_search_commands_provider();
    crate::views::search::use_catalog(use_callback(|()| {}));
    rsx! { crate::views::search::SearchView {} }
}

#[tokio::test]
async fn in_offline_only_search_finds_what_is_here_and_nothing_goes_to_the_internet() {
    let library = Library { playlists: vec![playlist("mine", &["lantern"])], ..Default::default() };
    let mut app = App::with_page(library, search_page).await;
    app.keep("mine").await;
    let player = app.player;
    let core = app.core.clone();
    app.on_page(|mut studio| {
        core.set_offline_only(true);
        studio.config.write().offline_only = true;
        player.state_signal().write().offline_only = true;
    });
    app.rest().await;
    let before = app.server.library().asked.clone();

    app.on_page(|mut studio| studio.search_seed_query.set("lantern".into()));
    app.until("the song on this device", |app| app.html().contains("lantern\"")).await;
    app.rest().await;
    assert_eq!(app.server.library().asked, before, "the words stay here");

    let album: CatalogAlbum = serde_json::from_value(json!({
        "id": "dz-2", "title": "Glass Atlas", "artist": "Hollow Pines", "provider": "deezer",
    }))
    .unwrap();
    let refused = app.t().modal_offline_refused();
    type Press = Box<dyn Fn(ui::CatalogActions)>;
    let (a, b, c, d, e) = (album.clone(), album.clone(), album.clone(), album.clone(), album);
    let presses: [(&str, Press); 9] = [
        ("a song", Box::new(|on| on.press_song.call(cold_frame()))),
        ("Download and play", Box::new(|on| on.get_song.call((cold_frame(), true)))),
        ("Download only", Box::new(|on| on.get_song.call((cold_frame(), false)))),
        ("an album", Box::new(move |on| on.press_album.call(a.clone()))),
        ("Download album", Box::new(move |on| on.get_album.call(b.clone()))),
        ("Download options", Box::new(|on| on.sources.call(cold_frame().to_track().into()))),
        ("Editions", Box::new(move |on| on.editions.unwrap().call(c.clone()))),
        ("the page of an album", Box::new(move |on| on.open_album.call(d.clone()))),
        ("the page of an artist", Box::new(move |on| {
            on.open_artist.call(("dz-3".into(), e.artist.clone()));
        })),
    ];
    for (name, press) in presses {
        app.on_page(|studio| {
            studio.notices.clear();
            press(consume_context());
        });
        app.rest().await;
        assert!(app.html().contains(refused), "{name}: {}", app.html());
        assert_eq!(app.server.library().asked, before, "{name}");
        let on_its_way = app.dom.in_scope(ScopeId::APP, || !app.studio.acquiring_tracks.peek().is_empty());
        assert!(!on_its_way, "{name}: nothing is on its way");
    }

    app.click("Play lantern by Band");
    app.rest().await;
    assert_eq!(app.dom.in_scope(ScopeId::APP, || player.current_track().unwrap().id), "lantern");
    assert_eq!(app.server.library().asked, before, "it plays from this device");
}

#[tokio::test]
async fn library_settings_keep_word_timing_separate_from_sharing() {
    use crate::views::settings::{SettingsTarget, SettingsView};
    fn checked(app: &App, label: &str) -> Option<bool> {
        let html = app.html();
        let attr = format!("aria-label=\"{label}\"");
        let tag = html.split("<button ")
            .filter_map(|button| button.split_once('>').map(|(tag, _)| tag))
            .find(|tag| tag.contains(&attr))?;
        tag.contains("role=\"switch\"").then(|| tag.contains("aria-checked=\"true\""))
    }

    let mut app = App::with_page(two_playlists(), || {
        let studio = use_desktop_studio();
        let target = use_signal(|| Some(SettingsTarget::Library));
        soulbeet_i18n::use_provide_i18n(ui::Locale::En);
        rsx! {
            if (studio.active_section)() == StudioNavSection::Settings {
                SettingsView { target }
            }
        }
    })
    .await;
    app.core.set_soulbeet_auth(Some(SoulbeetAuth::Bearer("test".into()))).await;
    let settings = |timing| json!({
        "user_id": "test", "accept_shares": true, "lrclib_word_timing": timing,
        "scrobble_discovery_previews": false, "scrobble_discovery_generation": 0,
        "auto_delete_enabled": false
    });
    let endpoint = "/api/settings";
    app.server.library().replies.insert(endpoint, (200, settings(false)));
    app.on_page(|mut studio| studio.active_section.set(StudioNavSection::Settings));
    let t = ui::Translator(ui::Locale::En);
    let label = t.settings_lyrics_word_timing();
    let shares = t.settings_desktop_accept_shares_label();
    app.until("word timing off", |app| checked(app, label) == Some(false)).await;
    assert_eq!(checked(&app, shares), Some(true));
    app.rest().await;
    let reads = app.server.was_asked(endpoint);
    // One library read plus the one-star deletion safety check.
    assert!(reads <= 2, "{reads} requests for library settings");

    // A failed save keeps the confirmed value. Retrying doesn't change sharing.
    app.server.library().replies.insert(endpoint, (500, json!(null)));
    app.click(label);
    app.until("not saved", |app| app.html().contains(t.settings_common_not_saved())).await;
    assert_eq!(checked(&app, label), Some(false));
    app.server.library().replies.insert(endpoint, (200, settings(true)));
    app.click(label);
    app.until("word timing enabled", |app| checked(app, label) == Some(true)).await;
    assert_eq!(checked(&app, shares), Some(true));
    // The failed save checks once for a lost response before the manual retry.
    assert_eq!(app.server.was_asked(endpoint), reads + 3);

    // Another player changes just this preference. An uninterrupted event skips
    // a library sync. Across a gap, also ask for what we may have missed.
    for (previous, rev, on, only) in [(4, 5, false, true), (5, 7, true, false)] {
        app.server.library().replies.insert(endpoint, (200, settings(on)));
        let handled = app.on_page(|mut studio| {
            studio.refresh_single_setting(StateDomain::Settings, previous, rev, Some("lrclib_word_timing"))
        });
        assert_eq!(handled, only);
        app.until("another player's change", |app| checked(app, label) == Some(on)).await;
    }
    let reads = app.server.was_asked(endpoint);

    // A delayed save cannot restore the old session's controls after disconnect.
    app.server.held.send_replace(Some(endpoint));
    app.click(label);
    app.until("saving", |app| app.server.was_asked(endpoint) == reads + 1).await;
    app.click(label);
    app.on_page(|mut studio| studio.invalidate_library_preferences());
    app.rest().await;
    assert_eq!(app.server.was_asked(endpoint), reads + 1, "wait for the pending save");
    let player = app.player;
    app.on_page(|_| player.state_signal().write().offline_only = true);
    app.until("offline", |app| app.html().contains(t.settings_desktop_shares_offline_hint())).await;
    app.server.library().replies.insert(endpoint, (200, settings(false)));
    app.server.held.send_replace(None);
    app.rest().await;
    assert_eq!(checked(&app, label), None);
    assert_eq!(app.server.was_asked(endpoint), reads + 1);

    // Reconnecting to an older server leaves only sharing editable.
    let mut legacy = settings(false);
    legacy.as_object_mut().unwrap().remove("lrclib_word_timing");
    app.server.library().replies.insert(endpoint, (200, legacy.clone()));
    app.on_page(|_| player.state_signal().write().offline_only = false);
    app.until("old server", |app| app.html().contains(t.settings_history_unsupported())).await;
    assert_eq!(checked(&app, label), None);
    assert_eq!(checked(&app, shares), Some(true));
    legacy["accept_shares"] = json!(false);
    app.server.library().replies.insert(endpoint, (200, legacy));
    app.click(shares);
    app.until("sharing disabled", |app| checked(app, shares) == Some(false)).await;
    assert_eq!(checked(&app, label), None);
}

/// On a thread of its own, because an app that hangs never comes back.
#[test]
fn a_library_that_closes_as_its_imports_change_does_not_hang_the_app() {
    let (tell, over) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let mut app = App::new(Library::default()).await;
            app.rest().await;
            let imports = app.core.library_imports().clone();
            app.dom.in_scope(ScopeId::ROOT, || dioxus::core::queue_effect(move || imports.refresh()));
            app.on_page(|mut studio| {
                studio.config.set(DesktopConfig::default());
                studio.core.set(None);
            });
            app.rest().await;
            let _ = tell.send(());
        });
    });
    assert_eq!(over.recv_timeout(Duration::from_secs(30)), Ok(()));
}
