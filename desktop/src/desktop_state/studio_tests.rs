//! The studio against a server: what it asks, what it says and which songs it keeps.

use super::*;
use dioxus::core::{ElementId, Mutation, NoOpMutations};
use serde_json::{json, Value};
use std::cell::Cell;
use std::rc::Rc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[derive(Default)]
struct Library {
    /// Id, name, comment and songs.
    playlists: Vec<(String, String, String, Vec<String>)>,
    /// The mix the server lists, by the id of its playlist.
    mixes: Vec<(&'static str, &'static str)>,
    /// Songs that can not be downloaded.
    broken: HashSet<&'static str>,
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
                        "id": id, "name": name, "comment": comment, "songCount": songs.len(), "duration": 60
                    }))
                    .collect();
                json!({ "playlists": { "playlist": playlists } })
            }
            "/rest/getPlaylist" => {
                let entry: Vec<Value> = self.songs(id).iter().map(song).collect();
                json!({ "playlist": { "id": id, "name": id, "songCount": entry.len(), "duration": 60, "entry": entry } })
            }
            "/rest/search3" => {
                let songs: Vec<Value> = self.playlists.iter().flat_map(|p| &p.3).map(song).collect();
                json!({ "searchResult3": { "song": songs } })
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
    studio: Cell<Option<(DesktopStudio, Signal<bool>)>>,
    page_scope: Cell<Option<ScopeId>>,
}

#[component]
fn Studio() -> Element {
    let shared = use_context::<Rc<Shared>>();
    let media_controls = use_signal(|| Arc::new(Mutex::new(MediaControlsBridge::default())));
    let mini_actions = use_signal(|| mpsc::unbounded_channel().0);
    let studio = use_studio(shared.config.clone(), media_controls, mini_actions);
    let state = use_signal(PlayerState::default);
    let (position, duration) = (use_signal(|| 0.0), use_signal(|| 0.0));
    let offline_only = ui::use_offline_only_memo(state);
    let command = use_callback(|_| {});
    let player = PlayerContext::new(state, position, duration, offline_only, command);
    use_context_provider(|| studio);
    use_context_provider(|| player);
    let showing = use_signal(|| true);
    use_hook(|| shared.studio.set(Some((studio, showing))));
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
        let server = Server::start(library).await;
        let dir = tempfile::tempdir().unwrap();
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
        let (studio, showing) = shared.studio.get().unwrap();
        let page = shared.page_scope.get().unwrap();
        let mut app = Self { dom, studio, showing, page, core, server, buttons: Vec::new(), _dir: dir };
        let core = app.core.clone();
        app.on_page(|mut studio| {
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

    fn html(&self) -> String {
        dioxus_ssr::render(&self.dom).replace("&#34;", "\"").replace("&#39;", "'")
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
        self.studio.collections.offline_copy(target, true, saved, total)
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
                studio.create_playlist("Copy".into(), None, None, Some(vec!["a".into()]), true, then);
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
            app.until(path, |app| !*app.studio.playlist_mutating.peek()).await;
            app.rest().await;

            assert_eq!(app.playlists().await, listed(&after), "{path}, back: {goes_back}");
            let notice = notice(app.t());
            assert!(app.html().contains(&notice), "{path}, back: {goes_back}: {}", app.html());
            let expected = !goes_back && path != "/api/playlists/remove-tracks";
            assert_eq!(app.dom.in_scope(ScopeId::APP, || *told.peek()), expected, "{path}, back: {goes_back}");
        }
    }
}

#[tokio::test]
async fn a_change_the_server_refuses_leaves_the_playlist_and_says_why() {
    let mut library = two_playlists();
    library.replies.insert("/api/playlists/update", (409, json!({ "message": "Name in use" })));
    let mut app = App::new(library).await;
    app.on_page(|mut studio| studio.update_playlist("mine".into(), Some("Other".into()), None, None, None));
    app.until("the answer", |app| !*app.studio.playlist_mutating.peek()).await;
    app.rest().await;
    assert_eq!(app.playlists().await, listed(&[("mine", "Mine", &["a"]), ("other", "Other", &["z"])]));
    let failed = app.t().library_err_update_playlist("Name in use");
    assert!(app.html().contains(&failed), "{}", app.html());
}

#[tokio::test]
async fn a_copy_opens_only_while_its_original_is_still_open() {
    for opened_meanwhile in [None, Some("other")] {
        let mut app = App::new(two_playlists()).await;
        app.server.held.send_replace(Some("/api/playlists/create"));
        app.on_page(|mut studio| {
            studio.selected_playlist_id.set(Some("mine".into()));
            studio.create_playlist("Copy".into(), None, None, None, true, None);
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
            studio.create_playlist("Copy".into(), None, None, Some(vec!["a".into()]), false, None);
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
    app.on_page(|mut studio| studio.stop_offline_download(stopped, "Mine".into()));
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
    app.on_page(|mut studio| studio.stop_offline_download(other, "Other".into()));
    app.server.held.send_replace(None);
    app.rest().await;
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
async fn entries_that_wait_for_another_change_say_so() {
    let mut app = App::with_page(two_playlists(), || rsx! { crate::views::library::LibraryView {} }).await;
    let t = app.t();
    app.server.held.send_replace(Some("/api/playlists/update"));
    app.on_page(|mut studio| {
        studio.selected_playlist_id.set(Some("mine".into()));
        studio.update_playlist("other".into(), Some("Renamed".into()), None, None, None);
    });
    app.rest().await;
    app.click(t.library_playlist_actions());
    app.rest().await;
    // Edit, Duplicate and Delete.
    assert_eq!(app.html().matches(t.library_playlist_change_running()).count(), 3, "{}", app.html());
    app.server.held.send_replace(None);
    app.until("the change", |app| !*app.studio.playlist_mutating.peek()).await;
    app.turn().await;
    assert!(!app.html().contains(t.library_playlist_change_running()));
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
        ],
        mixes: vec![("drive", "nav")],
        ..Default::default()
    };
    let mut app = App::with_page(library, || rsx! { crate::views::library::LibraryView {} }).await;
    let t = app.t();
    app.until("the mixes are read", |app| app.studio.contextual_mixes.peek().len() == 1).await;
    let own_entries = [t.library_rename_edit(), t.library_duplicate(), t.library_delete_playlist()];
    let mix_entries = [t.mix_detail_refresh_mix(), t.mix_detail_save_as_playlist()];
    for (id, name, actions, there, not_there) in [
        ("own", "Drive Mix", t.library_playlist_actions(), &own_entries[..], &mix_entries[..]),
        ("copy", "Drive Mix (Copy)", t.library_playlist_actions(), &own_entries[..], &mix_entries[..]),
        ("words", "Christmas", t.library_playlist_actions(), &own_entries[..], &mix_entries[..]),
        ("nav", "Drive Mix", t.mix_detail_actions_menu_aria(), &mix_entries[..], &own_entries[..]),
    ] {
        app.on_page(|mut studio| studio.selected_playlist_id.set(None));
        app.rest().await;
        app.on_page(|mut studio| studio.selected_playlist_id.set(Some(id.into())));
        app.rest().await;
        app.click(actions);
        app.rest().await;
        let html = app.html();
        let menu = &html[html.find(r#"role="menu""#).unwrap_or_else(|| panic!("{id}: no menu"))..];
        for entry in there {
            assert!(menu.contains(entry), "{id}: {entry}");
        }
        for entry in not_there {
            assert!(!menu.contains(entry), "{id}: {entry}");
        }
        assert!(html.contains(&format!(">{name}</h3>")), "{id}: {html}");
    }
}
