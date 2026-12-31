use std::collections::HashMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, StatusCode, Uri};
use axum::response::{IntoResponse, Redirect, Response};
use axum::Router;
use futures::StreamExt;
use serde_json::{json, Value};
use shared::failure::FailureCode;
use soulbeet::local_catalog::manifest::{
    pack, pack_additions, sign, Manifest, PackMeta, Part, SigningKey, MANIFEST_FILE,
};

use url::Url;

use super::*;
use crate::connection::test_util::{announced_never_sent, serve_on_loopback};
use crate::db::test_db;

const V1: &str = "20261230-002619-1";
const V2: &str = "20270130-002619-1";
const V3: &str = "20270228-002619-1";
/// Additions, which come between V2 and V3.
const A1: &str = "20270206-002619-1";
const A2: &str = "20270213-002619-1";
const PART: u64 = 20_000;
const PLENTY: u64 = 1_000_000_000_000;

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

fn pack_meta(generation: &str) -> PackMeta {
    let day = match generation {
        A1 => "2027-02-06",
        A2 => "2027-02-13",
        _ => "2026-12-30",
    };
    PackMeta {
        generation: generation.parse().unwrap(),
        issue: 1000,
        source_date: day.parse().unwrap(),
        counts: Default::default(),
        popularity: None,
        last_album: None,
        part_bytes: PART,
    }
}

#[derive(Clone)]
enum Answer {
    Bytes(Vec<u8>),
    /// Announces all of them and stops after some.
    CutAfter(usize, Vec<u8>),
    Stalls,
    Missing,
    Elsewhere(String),
}

/// Where catalogs are published, and what a server in `dir` asks of it.
#[derive(Default)]
struct Site {
    files: Mutex<HashMap<String, Answer>>,
    asked: Mutex<Vec<String>>,
    dir: Mutex<PathBuf>,
    most_copies: AtomicUsize,
}

impl Site {
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *lock(&self.asked))
    }

    /// The parts of additions asked for since the last look, when no others were.
    fn additions_asked(&self) -> Vec<usize> {
        let is_other = |name: &String| name.starts_with("catalog-");
        assert!(!lock(&self.asked).iter().any(is_other));
        self.parts_asked()
    }

    /// The parts asked for since the last look, by number.
    fn parts_asked(&self) -> Vec<usize> {
        (self.asked().iter())
            .filter_map(|name| name.strip_suffix(".zst")?.rsplit('-').next()?.parse().ok())
            .collect()
    }

    fn set(&self, name: &str, answer: Answer) {
        lock(&self.files).insert(name.into(), answer);
    }

    fn bytes(&self, name: &str) -> Vec<u8> {
        match lock(&self.files).get(name) {
            Some(Answer::Bytes(bytes)) => bytes.clone(),
            _ => panic!("{name} is not served"),
        }
    }
}

async fn serve(State(site): State<Arc<Site>>, uri: Uri) -> Response {
    let name = uri.path().trim_start_matches('/').to_string();
    let copies = copies(&lock(&site.dir));
    site.most_copies.fetch_max(copies, Ordering::SeqCst);
    lock(&site.asked).push(name.clone());
    let answer = lock(&site.files).get(&name).cloned();
    match answer {
        Some(Answer::Bytes(bytes)) => bytes.into_response(),
        Some(Answer::CutAfter(sent, bytes)) => {
            let first = futures::stream::iter([Ok(bytes[..sent].to_vec())]);
            let gone = futures::stream::once(async {
                tokio::time::sleep(Duration::from_millis(50)).await;
                Err(std::io::Error::other("gone"))
            });
            let length = [(header::CONTENT_LENGTH, bytes.len())];
            (length, Body::from_stream(first.chain(gone))).into_response()
        }
        Some(Answer::Stalls) => announced_never_sent(1000),
        Some(Answer::Elsewhere(url)) => Redirect::temporary(&url).into_response(),
        Some(Answer::Missing) | None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Catalog files on the disk of the server, whole or not.
fn copies(catalog: &Path) -> usize {
    let snapshots = std::fs::read_dir(catalog.join("snapshots"));
    let snapshots = snapshots.into_iter().flatten().flatten();
    (snapshots.map(|entry| entry.path()))
        .chain([catalog.join("staging")])
        .filter(|folder| folder.join(Kind::Full.file()).exists())
        .count()
}

/// One server with its disk, its database and the site it downloads from.
struct World {
    dir: tempfile::TempDir,
    db: SqlitePool,
    site: Arc<Site>,
    url: Url,
    activated: Arc<Mutex<Vec<Option<String>>>>,
    /// Generations whose lookups fail.
    unreadable: Arc<Mutex<Vec<String>>>,
    /// How long the readers take to move to another catalog.
    move_takes: Arc<Mutex<Duration>>,
    probe_takes: Arc<Mutex<Duration>>,
    probing: Arc<()>,
}

impl World {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let site = Arc::new(Site::default());
        *lock(&site.dir) = dir.path().join("catalog");
        let app = Router::new().fallback(serve).with_state(site.clone());
        let (addr, _) = serve_on_loopback(app).await;
        let world = Self {
            dir,
            db: test_db::migrated().await,
            site,
            url: format!("http://{addr}/manifest.json").parse().unwrap(),
            activated: Arc::default(),
            unreadable: Arc::default(),
            move_takes: Arc::default(),
            probe_takes: Arc::default(),
            probing: Arc::default(),
        };
        world.set_free(PLENTY);
        world
    }

    fn catalog_dir(&self) -> PathBuf {
        self.dir.path().join("catalog")
    }

    fn set_free(&self, bytes: u64) {
        std::fs::write(self.dir.path().join("free"), bytes.to_string()).unwrap();
    }

    async fn publish(&self, generation: &str) -> Manifest {
        let file = self.build(generation, 60_000).await;
        self.publish_file(&file, generation)
    }

    /// A file that names itself, with this many bytes of noise.
    async fn build(&self, generation: &str, noise: i64) -> PathBuf {
        let file = self.dir.path().join("built.db");
        let _ = std::fs::remove_file(&file);
        let url = format!("sqlite://{}?mode=rwc", file.display());
        let db = SqlitePool::connect(&url).await.unwrap();
        sqlx::query("CREATE TABLE album (title TEXT, noise BLOB)")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO album VALUES (?, randomblob(?))")
            .bind(generation)
            .bind(noise)
            .execute(&db)
            .await
            .unwrap();
        db.close().await;
        file
    }

    fn publish_file(&self, file: &Path, generation: &str) -> Manifest {
        let out = self.empty_folder();
        let manifest = pack(file, &out, pack_meta(generation), &key()).unwrap();
        assert!(manifest.parts.len() >= 3);
        self.serve_folder(&out);
        manifest
    }

    /// Lists additions beside the full catalog that is published.
    async fn publish_additions(&self, generation: &str) -> Vec<Part> {
        let file = self.build(generation, 40_000).await;
        let out = self.empty_folder();
        let full = Manifest::parse(&self.site.bytes(MANIFEST_FILE)).unwrap();
        let both = pack_additions(&file, &out, pack_meta(generation), full).unwrap();
        let signature = sign(&std::fs::read(out.join(MANIFEST_FILE)).unwrap(), &key());
        std::fs::write(out.join("manifest.json.sig"), signature).unwrap();
        self.serve_folder(&out);
        let parts = both.additions.unwrap().parts;
        assert_eq!(parts.len(), 3);
        parts
    }

    fn empty_folder(&self) -> PathBuf {
        let out = self.dir.path().join("site");
        let _ = std::fs::remove_dir_all(&out);
        out
    }

    fn serve_folder(&self, out: &Path) {
        for entry in std::fs::read_dir(out).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            self.site
                .set(name, Answer::Bytes(std::fs::read(&path).unwrap()));
        }
    }

    /// Signs the published manifest again after a change.
    fn change_manifest(&self, change: impl FnOnce(&mut Value)) {
        let mut json = serde_json::from_slice(&self.site.bytes("manifest.json")).unwrap();
        change(&mut json);
        let bytes = json.to_string().into_bytes();
        let signature = sign(&bytes, &key()).into_bytes();
        self.site.set("manifest.json", Answer::Bytes(bytes));
        self.site.set("manifest.json.sig", Answer::Bytes(signature));
    }

    /// The catalog as a started server has it, before it goes on with anything.
    async fn started(&self) -> Arc<Catalog> {
        self.started_with(vec![key().verifying_key()]).await
    }

    async fn started_with(&self, trusted: Vec<VerifyingKey>) -> Arc<Catalog> {
        let (heard, unreadable) = (self.activated.clone(), self.unreadable.clone());
        let move_takes = self.move_takes.clone();
        let (probe_takes, probing) = (self.probe_takes.clone(), self.probing.clone());
        let reader = Reader {
            probe: Box::new(move |files| {
                let unreadable = lock(&unreadable).clone();
                let (takes, probing) = (*lock(&probe_takes), probing.clone());
                Box::pin(async move {
                    let _probing = probing;
                    tokio::time::sleep(takes).await;
                    for file in [Some(files.full), files.additions].into_iter().flatten() {
                        if unreadable.contains(&title(&file).await?) {
                            return Err("no such column".into());
                        }
                    }
                    Ok(())
                })
            }),
            activated: Box::new(move |snapshot| {
                lock(&heard).push(snapshot.map(|s| named(&s)));
                Box::pin(tokio::time::sleep(*lock(&move_takes)))
            }),
        };
        let source = Source::new(
            self.url.clone(),
            trusted,
            Duration::from_millis(400),
            vec![Duration::from_millis(1); 2],
        );
        let catalog = Catalog::new(
            self.db.clone(),
            Store::new(self.catalog_dir()),
            Ok(source),
            reader,
            FreeSpaceReads::new(told_in_a_file, Duration::from_secs(5)),
        );
        catalog.open_installed().await;
        catalog
    }

    async fn with_installed(&self, generations: &[&str]) -> Arc<Catalog> {
        let catalog = self.started().await;
        for generation in generations {
            self.publish(generation).await;
            install(&catalog).await.unwrap();
            assert_eq!(active_of(&catalog).as_deref(), Some(*generation));
        }
        self.site.asked();
        catalog
    }

    async fn setting(&self, key: &str) -> Option<String> {
        AppConfig::get_in(&self.db, key).await.unwrap()
    }

    async fn set(&self, key: &str, value: &str) {
        AppConfig::set_in(&self.db, key, value).await.unwrap();
    }

    /// Moves the disk with the catalog away, or back.
    fn mount(&self, is_there: bool) {
        let (here, away) = (self.catalog_dir(), self.dir.path().join("unmounted"));
        let (from, to) = if is_there { (away, here) } else { (here, away) };
        std::fs::rename(from, to).unwrap();
    }
}

fn told_in_a_file(volume: &Path) -> Result<u64, String> {
    let told = (volume.ancestors()).find_map(|dir| std::fs::read_to_string(dir.join("free")).ok());
    told.unwrap().parse().map_err(|_| "unreadable".into())
}

async fn title(file: &Path) -> Result<String, String> {
    let db = SqlitePool::connect(&format!("sqlite://{}?mode=ro&immutable=1", file.display()))
        .await
        .map_err(|e| e.to_string())?;
    let title = sqlx::query_scalar("SELECT title FROM album")
        .fetch_one(&db)
        .await
        .map_err(|e| e.to_string());
    db.close().await;
    title
}

/// Asks for an installation and waits for its end.
async fn install(catalog: &Arc<Catalog>) -> Result<CatalogStatus, Failure> {
    catalog.control(CatalogControl::Install).await?;
    ended(catalog).await;
    catalog.status().await
}

/// What a server does once the time it chose for an update has come.
async fn update_due(catalog: &Arc<Catalog>) {
    catalog.update().await;
    let saved = AppConfig::get_in(&catalog.db, keys::CATALOG_DUE)
        .await
        .unwrap();
    if let Some(saved) = saved {
        let mut due: Value = serde_json::from_str(&saved).unwrap();
        due["at"] = json!(1);
        AppConfig::set_in(&catalog.db, keys::CATALOG_DUE, &due.to_string())
            .await
            .unwrap();
        catalog.update().await;
    }
}

async fn ended(catalog: &Arc<Catalog>) {
    let _ = tokio::time::timeout(Duration::from_secs(20), catalog.slot.lock())
        .await
        .expect("the run ends");
}

async fn until(what: &str, holds: impl Fn() -> bool) {
    for _ in 0..500 {
        if holds() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("never: {what}");
}

/// The full catalog, and its additions behind a plus.
fn named(snapshot: &Snapshot) -> String {
    let generations: Vec<_> = (snapshot.ids().iter())
        .map(|id| id.generation.to_string())
        .collect();
    generations.join("+")
}

fn with(full: &str, additions: &str) -> String {
    format!("{full}+{additions}")
}

fn active_of(catalog: &Catalog) -> Option<String> {
    catalog.active().map(|s| named(&s))
}

fn previous_of(catalog: &Catalog) -> Option<String> {
    catalog.previous().map(|s| named(&s))
}

fn code(failed: Result<CatalogStatus, Failure>) -> FailureCode {
    failed.unwrap_err().code
}

fn last_code(status: &CatalogStatus) -> Option<FailureCode> {
    status.last_failure.as_ref().map(|failure| failure.code)
}

#[tokio::test]
async fn nothing_is_asked_of_the_network_while_no_catalog_is_installed() {
    let world = World::new().await;
    world.publish(V1).await;
    let catalog = world.started().await;
    catalog.finish_interrupted().await;
    let status = catalog
        .control(CatalogControl::UpdateItself(true))
        .await
        .unwrap();
    assert!(status.updates_itself && status.active.is_none() && status.offer.is_none());
    catalog.update().await;
    catalog.control(CatalogControl::Cancel).await.unwrap();
    catalog.control(CatalogControl::Remove).await.unwrap();
    catalog.update().await;
    catalog.close().await;
    assert_eq!(world.site.asked(), Vec::<String>::new());
    assert!(!world.catalog_dir().exists());
}

#[tokio::test]
async fn a_catalog_is_offered_with_its_cost_and_then_installed() {
    let world = World::new().await;
    let manifest = world.publish(V1).await;
    let catalog = world.started().await;

    let status = catalog.control(CatalogControl::Check).await.unwrap();
    let offer = status.offer.unwrap();
    assert_eq!(offer.snapshot.generation, V1);
    assert_eq!(offer.snapshot.source_date, "2026-12-30");
    assert_eq!(offer.transfer_bytes, manifest.full().transfer_bytes());
    assert_eq!(
        offer.needed_bytes,
        manifest.file_bytes + CATALOG_RESERVE_BYTES
    );
    assert_eq!(offer.free_bytes, PLENTY);
    assert!(status.checked_at.is_some());
    assert_eq!(world.site.asked(), ["manifest.json", "manifest.json.sig"]);

    let status = install(&catalog).await.unwrap();
    assert_eq!(status.active.unwrap().installed_bytes, manifest.file_bytes);
    assert_eq!(
        (status.offer, status.run, status.last_failure),
        (None, None, None)
    );
    assert_eq!(world.site.parts_asked(), [0, 1, 2, 3]);
    let snapshot = catalog.active().unwrap();
    assert_eq!(title(&snapshot.files().full).await.unwrap(), V1);
    assert_eq!(
        std::fs::read(snapshot.files().full).unwrap(),
        std::fs::read(world.dir.path().join("built.db")).unwrap()
    );
    assert_eq!(*lock(&world.activated), [Some(V1.to_string())]);
    assert!(!world.catalog_dir().join("staging").exists());

    let status = catalog.control(CatalogControl::Check).await.unwrap();
    assert!(status.offer.is_none(), "it is the newest one");

    drop(catalog);
    let restarted = world.started().await;
    assert_eq!(active_of(&restarted).as_deref(), Some(V1));
}

#[tokio::test]
async fn a_catalog_nobody_trusted_signed_is_not_downloaded() {
    let world = World::new().await;
    world.publish(V1).await;
    let catalog = world.started().await;
    let changed = [world.site.bytes("manifest.json"), b" ".to_vec()].concat();
    world.site.set("manifest.json", Answer::Bytes(changed));
    assert_eq!(
        code(install(&catalog).await),
        FailureCode::TransferChecksumMismatch
    );
    world.publish(V1).await;
    world
        .site
        .set("manifest.json.sig", Answer::Bytes(b"AAAA".to_vec()));
    assert_eq!(
        code(install(&catalog).await),
        FailureCode::TransferChecksumMismatch
    );

    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
    assert!(!world.catalog_dir().exists());
}

#[tokio::test]
async fn a_catalog_signed_with_the_spare_key_is_accepted_and_with_a_later_one_asks_for_an_update() {
    let world = World::new().await;
    world.publish(V1).await;
    let in_use = SigningKey::from_bytes(&[8; 32]).verifying_key();
    let catalog = world.started_with(vec![in_use]).await;
    let failure = install(&catalog).await.unwrap_err();
    assert_eq!(failure.code, FailureCode::BackendResponseUnreadable);
    assert!(failure.message.contains("may need an update"));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());

    let spare = key().verifying_key();
    let catalog = world.started_with(vec![in_use, spare]).await;
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
}

#[tokio::test]
async fn a_changed_part_is_asked_for_again_and_never_used() {
    let world = World::new().await;
    let manifest = world.publish(V1).await;
    let catalog = world.started().await;
    let name = &manifest.parts[1].name;
    let right = world.site.bytes(name);
    let mut wrong = right.clone();
    wrong[100] ^= 1;
    world.site.set(name, Answer::Bytes(wrong));

    let status = install(&catalog).await.unwrap();
    assert_eq!(
        last_code(&status),
        Some(FailureCode::TransferChecksumMismatch)
    );
    assert!(status.active.is_none());
    assert_eq!(
        world.site.parts_asked(),
        [0, 1, 1],
        "a second time, no more"
    );

    world.site.set(name, Answer::Bytes(right));
    assert_eq!(
        install(&catalog).await.unwrap().active.unwrap().generation,
        V1
    );
    assert_eq!(
        world.site.parts_asked(),
        [1, 2, 3],
        "the first part is kept"
    );
}

#[tokio::test]
async fn a_cut_download_goes_on_at_the_part_that_is_missing() {
    let world = World::new().await;
    let manifest = world.publish(V1).await;
    let catalog = world.started().await;
    let name = &manifest.parts[2].name;
    let whole = world.site.bytes(name);
    for broken in [
        Answer::CutAfter(whole.len() / 2, whole.clone()),
        Answer::Bytes(whole[..whole.len() - 1].to_vec()),
        Answer::Stalls,
    ] {
        world.site.set(name, broken);
        let status = install(&catalog).await.unwrap();
        assert_eq!(
            last_code(&status),
            Some(FailureCode::TransferConnectionFailed)
        );
        let left = status.offer.unwrap().needed_bytes - CATALOG_RESERVE_BYTES;
        assert_eq!(left, manifest.file_bytes - 2 * PART, "two parts are there");
    }
    assert_eq!(world.site.parts_asked(), [0, 1, 2, 2, 2, 2, 2, 2, 2, 2, 2]);

    // The failure and the parts outlive a restart.
    drop(catalog);
    let catalog = world.started().await;
    let failure = catalog.status().await.unwrap().last_failure.unwrap();
    assert_eq!(failure.code, FailureCode::TransferConnectionFailed);
    world.site.set(name, Answer::Bytes(whole));
    let status = install(&catalog).await.unwrap();
    assert_eq!(
        (
            status.active.unwrap().generation.as_str(),
            status.last_failure
        ),
        (V1, None)
    );
    assert_eq!(world.site.parts_asked(), [2, 3]);
}

#[tokio::test]
async fn an_installation_goes_on_after_the_server_restarts() {
    let world = World::new().await;
    let manifest = world.publish(V1).await;
    let name = &manifest.parts[2].name;
    let whole = world.site.bytes(name);
    world.site.set(name, Answer::Stalls);
    let catalog = world.started().await;
    catalog.control(CatalogControl::Install).await.unwrap();
    let status = catalog.status().await.unwrap();
    assert_eq!(
        status.run.unwrap().total_bytes,
        manifest.full().transfer_bytes()
    );
    until("the third part is asked for", || {
        lock(&world.site.asked).contains(name)
    })
    .await;
    catalog.close().await;
    assert!(catalog.claim().is_err(), "nothing starts any more");
    drop(catalog);
    world.site.asked();

    world.site.set(name, Answer::Bytes(whole));
    let catalog = world.started().await;
    assert_eq!(
        world.site.asked(),
        Vec::<String>::new(),
        "a start does not wait"
    );
    catalog.finish_interrupted().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert_eq!(world.site.parts_asked(), [2, 3]);
}

#[tokio::test]
async fn a_manifest_that_lies_about_sizes_is_stopped_at_what_it_lists() {
    type Lie = fn(&mut Value);
    let lies: [(Lie, FailureCode); 4] = [
        (
            |m| m["parts"][0]["bytes"] = json!(m["parts"][0]["bytes"].as_u64().unwrap() - 1),
            FailureCode::TransferChecksumMismatch,
        ),
        (
            |m| {
                m["parts"][3]["raw_bytes"] =
                    json!(m["parts"][3]["raw_bytes"].as_u64().unwrap() - 1);
                m["file_bytes"] = json!(m["file_bytes"].as_u64().unwrap() - 1);
            },
            FailureCode::TransferChecksumMismatch,
        ),
        (
            |m| {
                m["parts"][3]["raw_bytes"] =
                    json!(m["parts"][3]["raw_bytes"].as_u64().unwrap() + 1);
                m["file_bytes"] = json!(m["file_bytes"].as_u64().unwrap() + 1);
            },
            FailureCode::TransferChecksumMismatch,
        ),
        (
            |m| m["file_sha256"] = json!("0".repeat(64)),
            FailureCode::TransferChecksumMismatch,
        ),
    ];
    for (lie, expected) in lies {
        let world = World::new().await;
        world.publish(V1).await;
        world.change_manifest(lie);
        let catalog = world.started().await;
        let status = install(&catalog).await.unwrap();
        assert_eq!(last_code(&status), Some(expected));
        assert!(status.active.is_none() && catalog.active().is_none());
    }

    let world = World::new().await;
    world.publish(V1).await;
    world.change_manifest(|m| m["file_bytes"] = json!(1));
    let catalog = world.started().await;
    assert_eq!(
        code(install(&catalog).await),
        FailureCode::TransferChecksumMismatch
    );
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
}

#[tokio::test]
async fn a_catalog_for_a_newer_soulbeet_is_refused_before_it_is_downloaded() {
    let world = World::new().await;
    world.publish(V1).await;
    world.change_manifest(|m| m["schema"] = json!(2));
    let catalog = world.started().await;
    assert_eq!(
        code(install(&catalog).await),
        FailureCode::BackendResponseUnreadable
    );
    world.publish(V1).await;
    world.change_manifest(|m| m["schema"] = json!(0));
    assert_eq!(code(install(&catalog).await), FailureCode::MetadataNotFound);
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
}

#[tokio::test]
async fn a_file_that_answers_no_lookups_is_not_used() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    lock(&world.unreadable).push(V2.into());
    world.publish(V2).await;
    let status = install(&catalog).await.unwrap();
    assert_eq!(
        last_code(&status),
        Some(FailureCode::TransferChecksumMismatch)
    );
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert_eq!(copies(&world.catalog_dir()), 1, "it is not kept");

    let file = world.dir.path().join("no.db");
    std::fs::write(&file, vec![7; 70_000]).unwrap();
    world.publish_file(&file, V3);
    let status = install(&catalog).await.unwrap();
    assert_eq!(
        last_code(&status),
        Some(FailureCode::TransferChecksumMismatch)
    );
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
}

#[tokio::test]
async fn a_long_look_at_a_new_catalog_ends_when_the_installation_is_stopped() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    world.publish(V2).await;
    *lock(&world.probe_takes) = Duration::from_secs(3600);
    let idle = Arc::strong_count(&world.probing);
    catalog.control(CatalogControl::Install).await.unwrap();
    until("the look at it", || {
        Arc::strong_count(&world.probing) > idle
    })
    .await;
    catalog.control(CatalogControl::Cancel).await.unwrap();
    ended(&catalog).await;
    until("its end", || Arc::strong_count(&world.probing) == idle).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
}

#[tokio::test]
async fn an_update_that_does_not_fit_changes_nothing() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    let manifest = world.publish(V3).await;
    // The version before the active one makes room, the active one never does.
    let needed = CATALOG_RESERVE_BYTES + manifest.file_bytes
        - std::fs::read_dir(world.catalog_dir().join("snapshots").join(V1))
            .unwrap()
            .map(|file| file.unwrap().metadata().unwrap().blocks() * 512)
            .sum::<u64>();
    world.set_free(needed - 1);
    assert_eq!(code(install(&catalog).await), FailureCode::DownloadDiskFull);
    let offer = catalog.status().await.unwrap().offer.unwrap();
    assert_eq!(offer.shortfall(), Some(1));
    for _ in 0..2 {
        update_due(&catalog).await;
    }
    let status = catalog.status().await.unwrap();
    assert_eq!(status.last_failure, None, "the offer says what is missing");
    assert_eq!(status.offer.unwrap().shortfall(), Some(1));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1), "still there");

    // What the file system says once the old version is gone is what counts.
    world.set_free(needed);
    let status = install(&catalog).await.unwrap();
    assert_eq!(last_code(&status), Some(FailureCode::DownloadDiskFull));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));

    world.set_free(CATALOG_RESERVE_BYTES + manifest.file_bytes);
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
}

#[tokio::test]
async fn a_download_stops_before_a_disk_that_fills_up_meanwhile_is_full() {
    let world = World::new().await;
    let manifest = world.publish(V1).await;
    let name = &manifest.parts[1].name;
    let whole = world.site.bytes(name);
    world.site.set(name, Answer::Stalls);
    let catalog = world.started().await;
    catalog.control(CatalogControl::Install).await.unwrap();
    until("the second part is asked for", || {
        lock(&world.site.asked).contains(name)
    })
    .await;
    world.set_free(CATALOG_RESERVE_BYTES);
    world.site.set(name, Answer::Bytes(whole));
    ended(&catalog).await;
    let status = catalog.status().await.unwrap();
    assert_eq!(last_code(&status), Some(FailureCode::DownloadDiskFull));
    assert_eq!(world.site.parts_asked(), [0, 1]);
}

#[tokio::test]
async fn a_stopped_installation_leaves_nothing_behind() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let manifest = world.publish(V2).await;
    let name = &manifest.parts[1].name;
    world.site.set(name, Answer::Stalls);
    catalog.control(CatalogControl::Install).await.unwrap();
    until("the second part is asked for", || {
        lock(&world.site.asked).contains(name)
    })
    .await;
    let status = catalog.control(CatalogControl::Cancel).await.unwrap();
    assert!(status.run.unwrap().is_stopping);
    ended(&catalog).await;
    let status = catalog.status().await.unwrap();
    assert_eq!((status.run, status.last_failure), (None, None));
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert!(!world.catalog_dir().join("staging").exists());
    assert_eq!(world.setting(keys::CATALOG_INSTALLING).await, None);

    world.publish(V2).await;
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V2), "the stop is over");
}

#[tokio::test]
async fn a_second_installation_is_refused_while_one_runs() {
    let world = World::new().await;
    world.publish(V1).await;
    let catalog = world.started().await;
    let (one, two) = tokio::join!(
        catalog.control(CatalogControl::Install),
        catalog.control(CatalogControl::Install)
    );
    let (started, refused) = if one.is_ok() { (one, two) } else { (two, one) };
    assert!(started.is_ok());
    assert_eq!(code(refused), FailureCode::AlreadyRunning);
    ended(&catalog).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert_eq!(world.site.parts_asked(), [0, 1, 2, 3], "each once");
}

/// The first steps of an installation of what is new, up to a crash.
async fn install_steps(catalog: &Arc<Catalog>, steps: usize) {
    let wanted = catalog.look().await.unwrap().unwrap().remove(0);
    if steps >= 1 {
        catalog.make_room(&wanted).await.unwrap();
    }
    if steps >= 2 {
        assert_eq!(catalog.stage(&wanted).await.unwrap(), 0);
    }
    if steps >= 3 {
        catalog.download(&wanted, 0).await.unwrap();
    }
    if steps >= 4 {
        catalog.check(&wanted).await.unwrap();
    }
    if steps >= 5 {
        catalog.promote(wanted.id()).await.unwrap();
    }
    if steps >= 6 {
        catalog.switch_to(wanted.id()).await.unwrap();
    }
}

#[tokio::test]
async fn a_crash_between_any_two_steps_leaves_a_working_catalog() {
    for steps in 0..=6 {
        let world = World::new().await;
        let catalog = world.with_installed(&[V1]).await;
        world.publish(V2).await;
        install_steps(&catalog, steps).await;
        drop(catalog);
        world.site.asked();

        let catalog = world.started().await;
        let before = if steps == 6 { V2 } else { V1 };
        assert_eq!(active_of(&catalog).as_deref(), Some(before), "{steps}");
        let file = catalog.active().unwrap().files().full;
        assert_eq!(title(&file).await.unwrap(), before, "{steps}");

        catalog.finish_interrupted().await;
        let after = if steps >= 2 { V2 } else { V1 };
        assert_eq!(active_of(&catalog).as_deref(), Some(after), "{steps}");
        let parts: &[usize] = if steps == 2 { &[0, 1, 2, 3] } else { &[] };
        assert_eq!(world.site.parts_asked(), parts, "{steps}");
        assert!(!world.catalog_dir().join("staging").exists(), "{steps}");
        assert_eq!(world.setting(keys::CATALOG_INSTALLING).await, None);
        assert_eq!(copies(&world.catalog_dir()), 1 + (after == V2) as usize);
    }
}

#[tokio::test]
async fn going_back_is_kept_until_something_newer_is_published() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let refused = catalog.control(CatalogControl::GoBack).await;
    assert_eq!(code(refused), FailureCode::UnknownHandle);
    world.publish(V2).await;
    install(&catalog).await.unwrap();

    let status = catalog.control(CatalogControl::GoBack).await.unwrap();
    assert_eq!(status.active.unwrap().generation, V1);
    assert_eq!(status.previous.unwrap().generation, V2);
    assert_eq!(lock(&world.activated).last(), Some(&Some(V1.to_string())));
    catalog.update().await;
    assert!(catalog.status().await.unwrap().offer.is_none());
    drop(catalog);
    let catalog = world.started().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V2));

    world.publish(V3).await;
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1));
}

#[tokio::test]
async fn an_older_catalog_never_replaces_a_newer_one() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V2]).await;
    world.publish(V1).await;
    catalog.update().await;
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
}

#[tokio::test]
async fn a_removed_catalog_stays_on_the_disk_until_its_last_reader_is_done() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    let held = catalog.active().unwrap();
    let status = catalog.control(CatalogControl::Remove).await.unwrap();
    assert!(status.active.is_none() && status.previous.is_none());
    assert_eq!(lock(&world.activated).last(), Some(&None));
    assert_eq!(title(&held.files().full).await.unwrap(), V2);
    assert_eq!(copies(&world.catalog_dir()), 1, "the unread one is gone");
    drop(held);
    assert_eq!(copies(&world.catalog_dir()), 0);
    catalog.update().await;
    assert_eq!(world.site.asked(), Vec::<String>::new());
    drop(catalog);
    assert!(world.started().await.active().is_none());
}

#[tokio::test]
async fn there_are_never_three_copies_on_the_disk() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let held = catalog.active().unwrap();
    world.publish(V2).await;
    install(&catalog).await.unwrap();
    world.publish(V3).await;
    world.site.asked();

    // The installation waits for the reader of the oldest one before it downloads.
    catalog.control(CatalogControl::Install).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
    assert_eq!(title(&held.files().full).await.unwrap(), V1);
    drop(held);
    ended(&catalog).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V2));
    assert_eq!(world.site.most_copies.load(Ordering::SeqCst), 2);
    assert_eq!(copies(&world.catalog_dir()), 2);
}

#[tokio::test]
async fn a_failed_update_keeps_the_working_copy_and_says_so() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let manifest = world.publish(V2).await;
    world.site.set(&manifest.parts[1].name, Answer::Missing);
    update_due(&catalog).await;
    let status = catalog.status().await.unwrap();
    assert_eq!(status.active.unwrap().generation, V1);
    let failure = status.last_failure.unwrap();
    assert_eq!(
        failure.message,
        "There is no music catalog to download right now. Try again later."
    );
    assert_eq!(
        world.site.parts_asked(),
        [0, 1],
        "what is not there is asked for once"
    );

    drop(catalog);
    let catalog = world.started().await;
    assert_eq!(catalog.status().await.unwrap().last_failure, Some(failure));
    assert_eq!(copies(&world.catalog_dir()), 2, "the parts are kept");
    let status = catalog.control(CatalogControl::Cancel).await.unwrap();
    assert_eq!(status.last_failure, None);
    assert_eq!(copies(&world.catalog_dir()), 1);
}

#[tokio::test]
async fn a_catalog_that_failed_its_checks_is_not_downloaded_again_every_day() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    lock(&world.unreadable).push(V2.into());
    world.publish(V2).await;
    update_due(&catalog).await;
    assert_eq!(world.site.parts_asked(), [0, 1, 2, 3]);
    for _ in 0..2 {
        update_due(&catalog).await;
        let status = catalog.status().await.unwrap();
        assert_eq!(
            last_code(&status),
            Some(FailureCode::TransferChecksumMismatch)
        );
    }
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());

    // The administrator can still try, and a later one is not held back.
    lock(&world.unreadable).clear();
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    world.publish(V3).await;
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
}

#[tokio::test]
async fn an_unreachable_publisher_is_forgotten_once_it_answers_again() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let manifest = world.site.bytes("manifest.json");
    world.site.set("manifest.json", Answer::Stalls);
    catalog.update().await;
    let status = catalog.status().await.unwrap();
    assert_eq!(
        last_code(&status),
        Some(FailureCode::TransferConnectionFailed)
    );
    world.site.set("manifest.json", Answer::Bytes(manifest));
    catalog.update().await;
    assert_eq!(catalog.status().await.unwrap().last_failure, None);
}

#[tokio::test]
async fn updates_wait_for_the_administrator_when_they_are_off() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    world.publish(V2).await;
    let off = CatalogControl::UpdateItself(false);
    assert!(!catalog.control(off).await.unwrap().updates_itself);
    update_due(&catalog).await;
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
    let status = catalog.status().await.unwrap();
    assert_eq!(status.offer.unwrap().snapshot.generation, V2, "it is told");
    assert_eq!(status.starts_at, None);
    let on = CatalogControl::UpdateItself(true);
    let status = catalog.control(on).await.unwrap();
    assert!(status.updates_itself && status.starts_at.is_some());
    catalog.update().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
}

#[tokio::test]
async fn a_broken_catalog_gives_way_to_the_one_before_it_and_is_repaired() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    let broken = catalog.active().unwrap().files().full;
    drop(catalog);
    std::fs::write(&broken, b"cut").unwrap();

    let catalog = world.started().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    let status = catalog.status().await.unwrap();
    assert_eq!(last_code(&status), Some(FailureCode::MetadataUnavailable));
    let status = catalog.control(CatalogControl::Check).await.unwrap();
    assert_eq!(status.offer.unwrap().snapshot.generation, V2);
    assert_eq!(
        status.last_failure.map(|f| f.code),
        Some(FailureCode::MetadataUnavailable)
    );
    let status = install(&catalog).await.unwrap();
    assert_eq!(
        (active_of(&catalog).as_deref(), status.last_failure),
        (Some(V2), None)
    );
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1));

    lock(&world.unreadable).extend([V1.to_string(), V2.to_string()]);
    drop(catalog);
    let catalog = world.started().await;
    assert!(catalog.active().is_none());
    assert_eq!(copies(&world.catalog_dir()), 2, "a start gives nothing up");
}

#[tokio::test]
async fn a_redirect_to_an_address_without_encryption_is_refused() {
    let world = World::new().await;
    world.publish(V1).await;
    let real = world.url.join("/real.json").unwrap().to_string();
    let bytes = world.site.bytes("manifest.json");
    world.site.set("real.json", Answer::Bytes(bytes));
    world.site.set("manifest.json", Answer::Elsewhere(real));
    let catalog = world.started().await;
    assert_eq!(
        code(install(&catalog).await),
        FailureCode::TransferConnectionFailed
    );
    assert_eq!(world.site.asked(), ["manifest.json"]);
}

#[tokio::test]
async fn a_removal_is_finished_when_the_browser_is_closed_meanwhile() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    *lock(&world.move_takes) = Duration::from_millis(200);
    let asked = catalog.control(CatalogControl::Remove);
    let closed = tokio::time::timeout(Duration::from_millis(100), asked).await;
    assert!(closed.is_err());
    ended(&catalog).await;
    assert!(catalog.active().is_none());
    assert_eq!(copies(&world.catalog_dir()), 0);
}

#[tokio::test]
async fn a_disk_that_comes_back_is_used_again_and_nothing_is_downloaded() {
    for by_hand in [true, false] {
        let world = World::new().await;
        drop(world.with_installed(&[V1, V2]).await);
        world.mount(false);
        let catalog = world.started().await;
        assert!(catalog.active().is_none());
        catalog.update().await;
        assert_eq!(world.site.asked(), Vec::<String>::new());
        let status = catalog.status().await.unwrap();
        assert_eq!(last_code(&status), Some(FailureCode::MetadataUnavailable));

        world.mount(true);
        if by_hand {
            catalog.control(CatalogControl::Check).await.unwrap();
        } else {
            catalog.update().await;
        }
        assert_eq!(active_of(&catalog).as_deref(), Some(V2));
        assert_eq!(previous_of(&catalog).as_deref(), Some(V1));
        assert_eq!(lock(&world.activated).last(), Some(&Some(V2.to_string())));
        let status = catalog.status().await.unwrap();
        assert_eq!((status.last_failure, status.offer), (None, None));
        assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
        assert_eq!(copies(&world.catalog_dir()), 2);
    }
}

#[tokio::test]
async fn a_database_from_a_backup_uses_the_catalog_that_is_on_the_disk() {
    let world = World::new().await;
    drop(world.with_installed(&[V2]).await);
    world.set(keys::CATALOG_ACTIVE, V1).await;
    for _ in 0..2 {
        let catalog = world.started().await;
        assert_eq!(active_of(&catalog).as_deref(), Some(V2));
        assert_eq!(catalog.status().await.unwrap().last_failure, None);
    }
    let catalog = world.started().await;
    world.publish(V3).await;
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V2));
}

#[tokio::test]
async fn a_first_installation_that_the_line_cut_goes_on_the_next_day() {
    let world = World::new().await;
    let manifest = world.publish(V1).await;
    let name = &manifest.parts[2].name;
    let whole = world.site.bytes(name);
    let catalog = world.started().await;
    world.site.set(name, Answer::Stalls);
    install(&catalog).await.unwrap();
    world.site.asked();

    // A look at the size keeps what is there, also over a restart.
    catalog.control(CatalogControl::Check).await.unwrap();
    drop(catalog);
    let catalog = world.started().await;
    world.site.set(name, Answer::Bytes(whole.clone()));
    catalog.update().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert_eq!(world.site.parts_asked(), [2, 3]);

    // Not once the administrator has dismissed it.
    let world = World::new().await;
    let manifest = world.publish(V1).await;
    world.site.set(&manifest.parts[2].name, Answer::Missing);
    let catalog = world.started().await;
    install(&catalog).await.unwrap();
    catalog.control(CatalogControl::Cancel).await.unwrap();
    world.site.asked();
    catalog.update().await;
    assert_eq!(world.site.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn parts_of_a_catalog_that_was_withdrawn_do_not_stay_on_the_disk() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let manifest = world.publish(V2).await;
    world.site.set(&manifest.parts[2].name, Answer::Missing);
    update_due(&catalog).await;
    assert_eq!(copies(&world.catalog_dir()), 2);
    world.publish(V1).await;
    catalog.update().await;
    assert_eq!(copies(&world.catalog_dir()), 1);
}

#[tokio::test]
async fn the_version_before_the_active_one_gives_its_space_back_after_a_week() {
    let days_ago = |days: i64| (chrono::Utc::now().timestamp() - days * 24 * 3600).to_string();
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    catalog.retire_after_a_week().await;
    world.set(keys::CATALOG_SWITCHED_AT, &days_ago(6)).await;
    catalog.retire_after_a_week().await;
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1));
    world.set(keys::CATALOG_SWITCHED_AT, &days_ago(8)).await;
    catalog.retire_after_a_week().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(previous_of(&catalog), None);
    assert_eq!(copies(&world.catalog_dir()), 1);
    drop(catalog);
    let catalog = world.started().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(catalog.status().await.unwrap().last_failure, None);

    // One that was gone back from does not come back by itself.
    world.publish(V3).await;
    install(&catalog).await.unwrap();
    catalog.control(CatalogControl::GoBack).await.unwrap();
    world.set(keys::CATALOG_SWITCHED_AT, &days_ago(8)).await;
    catalog.retire_after_a_week().await;
    world.site.asked();
    catalog.update().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
    assert_eq!(copies(&world.catalog_dir()), 1);
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
}

#[tokio::test]
async fn a_start_leaves_a_folder_alone_that_is_not_its_own() {
    let world = World::new().await;
    let staging = world.catalog_dir().join("staging");
    std::fs::create_dir_all(&staging).unwrap();
    std::fs::write(staging.join("mix.flac"), "mine").unwrap();
    let catalog = world.started().await;
    catalog.control(CatalogControl::Cancel).await.unwrap();
    catalog.control(CatalogControl::Remove).await.unwrap();
    assert!(staging.join("mix.flac").exists());
}

#[tokio::test]
async fn a_start_finishes_a_deletion_that_a_power_cut_stopped() {
    for left in [
        "catalog.db",
        "additions.db",
        "manifest.json",
        "manifest.json.sig",
    ] {
        let world = World::new().await;
        let staging = world.catalog_dir().join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        std::fs::write(staging.join(left), "part").unwrap();
        world.started().await;
        assert!(!staging.exists(), "{left}");
    }
}

#[tokio::test]
async fn only_space_that_an_old_catalog_really_takes_counts_as_room() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    world.publish(V3).await;
    let needed = async || {
        let status = catalog.control(CatalogControl::Check).await.unwrap();
        status.offer.unwrap().needed_bytes
    };
    let before = needed().await;
    // As a file system that compresses has it: long, and small on the disk.
    let old = world.catalog_dir().join("snapshots").join(V1);
    let file = std::fs::File::create(old.join("large")).unwrap();
    file.set_len(1_000_000_000).unwrap();
    assert_eq!(needed().await, before);
}

#[tokio::test]
async fn a_restarted_server_still_knows_what_it_found() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    world.publish(V2).await;
    let before = catalog.control(CatalogControl::Check).await.unwrap();
    assert!(before.checked_at.is_some() && before.starts_at.is_some());
    assert_eq!(before.offer.as_ref().unwrap().snapshot.generation, V2);
    drop(catalog);
    world.site.asked();
    let after = world.started().await.status().await.unwrap();
    assert_eq!(after, before);
    assert_eq!(world.site.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn a_look_at_the_size_plans_no_installation() {
    let world = World::new().await;
    world.publish(V1).await;
    let catalog = world.started().await;
    let status = catalog.control(CatalogControl::Check).await.unwrap();
    assert!(status.offer.is_some());
    assert_eq!(status.starts_at, None);
}

#[tokio::test]
async fn an_update_starts_at_a_moment_of_the_week_that_a_restart_does_not_change() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    world.publish(V2).await;
    let week = 7 * 24 * 3600;
    let mut moments = Vec::new();
    for _ in 0..8 {
        world.site.asked();
        catalog.update().await;
        assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
        let at = catalog.status().await.unwrap().starts_at.unwrap();
        let wait = at - chrono::Utc::now().timestamp();
        assert!((-1..=week).contains(&wait), "{wait}");
        drop(world.started().await);
        catalog.update().await;
        assert_eq!(catalog.status().await.unwrap().starts_at, Some(at));
        moments.push(at);
        world.set(keys::CATALOG_DUE, "").await;
    }
    moments.sort_unstable();
    moments.dedup();
    assert!(moments.len() > 1, "each server has its own");

    // The clock was years ahead when it was chosen.
    let far = json!({"generation": V2, "at": 9_999_999_999i64, "by_hand": false});
    world.set(keys::CATALOG_DUE, &far.to_string()).await;
    catalog.update().await;
    let at = catalog.status().await.unwrap().starts_at.unwrap();
    assert!(at - chrono::Utc::now().timestamp() <= week);

    install(&catalog).await.unwrap();
    assert_eq!(
        active_of(&catalog).as_deref(),
        Some(V2),
        "asked for, at once"
    );
}

#[tokio::test]
async fn an_installation_by_hand_that_was_cut_goes_on_with_automatic_updates_off() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let off = CatalogControl::UpdateItself(false);
    catalog.control(off).await.unwrap();
    let manifest = world.publish(V2).await;
    let name = &manifest.parts[2].name;
    let whole = world.site.bytes(name);
    world.site.set(name, Answer::Stalls);
    install(&catalog).await.unwrap();
    assert!(lock(&catalog.retries).is_waiting());
    world.site.asked();
    world.site.set(name, Answer::Bytes(whole));
    catalog.update().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(world.site.parts_asked(), [2, 3]);
    assert!(!lock(&catalog.retries).is_waiting());
}

#[tokio::test]
async fn only_what_can_pass_by_itself_is_tried_again_early() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let manifest = world.site.bytes("manifest.json");
    world.site.set("manifest.json", Answer::Missing);
    catalog.update().await;
    assert!(lock(&catalog.retries).is_waiting());
    drop(catalog);
    let catalog = world.started().await;
    assert!(lock(&catalog.retries).is_waiting(), "also after a restart");
    world.site.set("manifest.json", Answer::Bytes(manifest));
    catalog.update().await;
    assert!(!lock(&catalog.retries).is_waiting());

    world.change_manifest(|m| m["schema"] = json!(9));
    catalog.update().await;
    let status = catalog.status().await.unwrap();
    assert_eq!(
        last_code(&status),
        Some(FailureCode::BackendResponseUnreadable)
    );
    assert!(!lock(&catalog.retries).is_waiting(), "not before tomorrow");
}

impl World {
    /// Publishes the same catalog again with another number and list.
    fn withdraw(&self, issue: u64, generations: &[&str]) {
        self.change_manifest(|m| {
            m["issue"] = json!(issue);
            m["withdrawn"] = json!(generations);
        });
    }
}

#[tokio::test]
async fn a_withdrawn_catalog_gives_way_to_the_other_copy() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    let off = CatalogControl::UpdateItself(false);
    catalog.control(off).await.unwrap();
    let before = ["manifest.json", "manifest.json.sig"].map(|name| (name, world.site.bytes(name)));
    world.withdraw(1001, &[V2]);
    catalog.update().await;
    let is_back = async |catalog: &Arc<Catalog>| {
        let status = catalog.status().await.unwrap();
        assert_eq!(status.active.unwrap().generation, V1);
        assert_eq!((status.previous, status.offer), (None, None));
        assert_eq!(copies(&world.catalog_dir()), 1);
    };
    is_back(&catalog).await;
    assert_eq!(lock(&world.activated).last(), Some(&Some(V1.to_string())));
    let status = catalog.status().await.unwrap();
    assert_eq!(status.withdrawn.unwrap().generation, V2);

    // Whoever sends the manifest from before the withdrawal changes nothing.
    for (name, bytes) in before {
        world.site.set(name, Answer::Bytes(bytes));
    }
    for _ in 0..2 {
        update_due(&catalog).await;
        let refused = install(&catalog).await.unwrap_err();
        assert_eq!(refused.code, FailureCode::TransferDisappeared);
        is_back(&catalog).await;
    }
    drop(catalog);
    let catalog = world.started().await;
    update_due(&catalog).await;
    assert!(install(&catalog).await.is_err());
    is_back(&catalog).await;
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());

    let status = catalog.control(CatalogControl::Cancel).await.unwrap();
    assert_eq!(status.withdrawn, None, "dismissed");
    world.publish(V3).await;
    world.withdraw(1002, &[V2]);
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
}

#[tokio::test]
async fn without_another_copy_a_withdrawn_catalog_is_not_replaced_before_a_good_one_is_there() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    world.withdraw(1001, &[V1]);
    catalog.update().await;
    let status = catalog.status().await.unwrap();
    assert!(status.active.is_none() && status.offer.is_none());
    assert_eq!(status.withdrawn.unwrap().generation, V1);
    assert_eq!(lock(&world.activated).last(), Some(&None));
    assert_eq!(copies(&world.catalog_dir()), 0);
    for action in [CatalogControl::Check, CatalogControl::Install] {
        let refused = catalog.control(action).await;
        assert_eq!(code(refused), FailureCode::TransferDisappeared);
    }

    // Dismissing a failure does not end the wait for a good one, nor does a restart.
    catalog.control(CatalogControl::Cancel).await.unwrap();
    drop(catalog);
    let catalog = world.started().await;
    assert!(catalog.active().is_none());
    let status = catalog.status().await.unwrap();
    assert_eq!(status.withdrawn.unwrap().generation, V1);
    world.publish(V2).await;
    world.withdraw(1002, &[V1]);
    update_due(&catalog).await;
    let status = catalog.status().await.unwrap();
    assert_eq!(status.active.unwrap().generation, V2);
    assert_eq!(status.withdrawn, None);
}

#[tokio::test]
async fn a_catalog_withdrawn_while_it_downloads_is_not_installed() {
    for restarts in [false, true] {
        let world = World::new().await;
        let mut catalog = world.with_installed(&[V1]).await;
        let manifest = world.publish(V2).await;
        let name = &manifest.parts[2].name;
        let whole = world.site.bytes(name);
        world.site.set(name, Answer::Stalls);
        catalog.control(CatalogControl::Install).await.unwrap();
        until("the third part is asked for", || {
            lock(&world.site.asked).contains(name)
        })
        .await;
        if restarts {
            catalog.close().await;
            catalog = world.started().await;
        }
        world.withdraw(1001, &[V2]);
        world.site.set(name, Answer::Bytes(whole));
        if restarts {
            catalog.finish_interrupted().await;
        }
        ended(&catalog).await;
        assert_eq!(active_of(&catalog).as_deref(), Some(V1));
        assert_eq!(copies(&world.catalog_dir()), 1, "nothing of it is kept");
        catalog.update().await;
        let status = catalog.status().await.unwrap();
        assert_eq!((status.offer, status.last_failure), (None, None));
        assert_eq!(status.withdrawn, None, "it was never in use");
    }
}

#[tokio::test]
async fn a_withdrawn_copy_cannot_be_gone_back_to() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    world.withdraw(1001, &[V1]);
    catalog.update().await;
    let status = catalog.status().await.unwrap();
    assert_eq!(status.active.unwrap().generation, V2);
    assert_eq!((status.previous, status.withdrawn), (None, None));
    assert_eq!(copies(&world.catalog_dir()), 1);
}

#[tokio::test]
async fn a_withdrawn_catalog_on_a_disk_that_comes_back_is_not_used() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    world.withdraw(1001, &[V2]);
    world.mount(false);
    // The answer is remembered although nothing can be done about it yet.
    catalog.ask().await.unwrap();
    drop(catalog);
    let _ = std::fs::remove_dir_all(world.catalog_dir());
    world.mount(true);
    world.set(keys::CATALOG_ACTIVE, V2).await;
    world.site.set("manifest.json", Answer::Missing);
    let catalog = world.started().await;
    assert_ne!(active_of(&catalog).as_deref(), Some(V2));
}

#[tokio::test]
async fn an_update_removes_the_old_catalog_first_only_when_that_is_allowed_and_needed() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let manifest = world.publish(V2).await;
    let one = CATALOG_RESERVE_BYTES + manifest.file_bytes;
    let old = std::fs::read_dir(world.catalog_dir().join("snapshots").join(V1))
        .unwrap()
        .map(|file| file.unwrap().metadata().unwrap().blocks() * 512)
        .sum::<u64>();
    world.set_free(one - old);
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    let status = catalog.status().await.unwrap();
    assert_eq!(status.offer.unwrap().shortfall(), Some(old));
    assert_eq!(status.starts_at, None);

    let allow = CatalogControl::ReplaceFirst(true);
    let status = catalog.control(allow).await.unwrap();
    let offer = status.offer.unwrap();
    assert!(status.may_replace_first && offer.replaces_first);
    assert_eq!(offer.shortfall(), None);

    // The old one is gone for good, so a download that is cut goes on by itself.
    let name = &manifest.parts[1].name;
    let whole = world.site.bytes(name);
    world.site.set(name, Answer::Stalls);
    let held = catalog.active().unwrap();
    let updating = tokio::spawn({
        let catalog = catalog.clone();
        async move { catalog.update().await }
    });
    until("the readers are told", || {
        lock(&world.activated).last() == Some(&None)
    })
    .await;
    world.site.asked();
    assert_eq!(title(&held.files().full).await.unwrap(), V1);
    world.set_free(one);
    drop(held);
    updating.await.unwrap();
    assert_eq!(world.site.most_copies.load(Ordering::SeqCst), 1);
    let status = catalog.status().await.unwrap();
    assert!(status.active.is_none());
    assert_eq!(
        last_code(&status),
        Some(FailureCode::TransferConnectionFailed)
    );
    drop(catalog);
    let catalog = world.started().await;
    assert!(lock(&catalog.retries).is_waiting());
    world.site.set(name, Answer::Bytes(whole));
    catalog.update().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));

    // With room for both, both are kept.
    world.set_free(PLENTY);
    world.publish(V3).await;
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V2));
}

#[tokio::test]
async fn a_failed_look_is_repeated_and_an_update_starts_when_its_time_has_come() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    world.publish(V2).await;
    catalog.control(CatalogControl::Check).await.unwrap();
    world.site.asked();
    let updates = tokio::spawn({
        let catalog = catalog.clone();
        async move { catalog.update_daily().await }
    });
    let looks = || {
        lock(&world.site.asked)
            .iter()
            .any(|name| name == "manifest.json")
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!looks(), "it looked today");

    lock(&catalog.retries).wait_only(Duration::from_millis(100));
    catalog.replanned.notify_one();
    until("it looks again", looks).await;
    ended(&catalog).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));

    let soon = chrono::Utc::now().timestamp() + 1;
    let due = json!({"generation": V2, "at": soon, "by_hand": false});
    world.set(keys::CATALOG_DUE, &due.to_string()).await;
    let on = CatalogControl::UpdateItself(true);
    catalog.control(on).await.unwrap();
    until("the update is installed", || {
        active_of(&catalog).as_deref() == Some(V2)
    })
    .await;
    catalog.close().await;
    updates.await.unwrap();
}

#[tokio::test]
async fn a_key_that_is_no_longer_trusted_leaves_nothing_that_holds_up_the_next_one() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    // Whoever has the stolen key numbers a manifest as high as it goes.
    world.withdraw(1 << 40, &[]);
    catalog.update().await;
    drop(catalog);

    let next = SigningKey::from_bytes(&[8; 32]);
    let catalog = world.started_with(vec![next.verifying_key()]).await;
    world.publish(V2).await;
    let signature = sign(&world.site.bytes("manifest.json"), &next).into_bytes();
    world
        .site
        .set("manifest.json.sig", Answer::Bytes(signature));
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
}

#[tokio::test]
async fn parts_that_are_here_are_kept_when_the_same_catalog_gets_another_manifest() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V2]).await;
    let manifest = world.publish(V3).await;
    let name = &manifest.parts[2].name;
    let whole = world.site.bytes(name);
    world.site.set(name, Answer::Missing);
    update_due(&catalog).await;
    world.site.asked();

    world.withdraw(1001, &[V1]);
    world.site.set(name, Answer::Bytes(whole));
    catalog.update().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
    assert_eq!(world.site.parts_asked(), [2, 3]);
}

#[tokio::test]
async fn a_catalog_asked_for_again_after_it_failed_its_checks_goes_on_after_a_cut() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    lock(&world.unreadable).push(V2.into());
    let manifest = world.publish(V2).await;
    update_due(&catalog).await;
    // Once more by hand, and then not again every day.
    install(&catalog).await.unwrap();
    world.site.asked();
    update_due(&catalog).await;
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
    lock(&world.unreadable).clear();

    let name = &manifest.parts[2].name;
    let whole = world.site.bytes(name);
    world.site.set(name, Answer::Stalls);
    install(&catalog).await.unwrap();
    world.site.set(name, Answer::Bytes(whole));
    catalog.update().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
}

impl World {
    /// A server that has to remove V1 before it can install V2, and may.
    async fn with_room_for_one(&self) -> (Arc<Catalog>, Manifest) {
        let catalog = self.with_installed(&[V1]).await;
        let manifest = self.publish(V2).await;
        self.set_free(CATALOG_RESERVE_BYTES + manifest.file_bytes - 1);
        let allow = CatalogControl::ReplaceFirst(true);
        catalog.control(allow).await.unwrap();
        (catalog, manifest)
    }
}

#[tokio::test]
async fn the_old_catalog_is_not_removed_for_one_whose_parts_are_not_there() {
    let world = World::new().await;
    let (catalog, manifest) = world.with_room_for_one().await;
    world.site.set(&manifest.parts[3].name, Answer::Missing);
    update_due(&catalog).await;
    let status = catalog.status().await.unwrap();
    assert_eq!(status.active.unwrap().generation, V1);
    assert_eq!(
        status.last_failure.map(|f| f.code),
        Some(FailureCode::TransferDisappeared)
    );
}

#[tokio::test]
async fn an_update_waits_for_the_space_of_the_catalog_it_removed() {
    let world = World::new().await;
    let (catalog, manifest) = world.with_room_for_one().await;
    let updating = tokio::spawn({
        let catalog = catalog.clone();
        async move { update_due(&catalog).await }
    });
    // Some file systems give it back seconds after the removal.
    until("the old one is gone", || copies(&world.catalog_dir()) == 0).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    world.set_free(CATALOG_RESERVE_BYTES + manifest.file_bytes);
    updating.await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
}

#[tokio::test]
async fn an_update_that_ended_with_the_server_after_the_old_one_was_removed_goes_on_at_the_start() {
    let world = World::new().await;
    let (catalog, _) = world.with_room_for_one().await;
    catalog.look().await.unwrap().unwrap();
    let due = json!({"generation": V2, "at": 1, "by_hand": false});
    world.set(keys::CATALOG_DUE, &due.to_string()).await;
    world.set_free(PLENTY);
    catalog.deactivate().await.unwrap();
    drop(catalog);

    let catalog = world.started().await;
    assert_eq!(active_of(&catalog), None);
    catalog.finish_interrupted().await;
    let updates = tokio::spawn({
        let catalog = catalog.clone();
        async move { catalog.update_daily().await }
    });
    until("the new one is installed", || {
        active_of(&catalog).as_deref() == Some(V2)
    })
    .await;
    catalog.close().await;
    updates.await.unwrap();
}

#[tokio::test]
async fn a_clock_that_was_ahead_does_not_keep_the_other_copy_for_years() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    let year = chrono::Utc::now().timestamp() + 365 * 24 * 3600;
    world
        .set(keys::CATALOG_SWITCHED_AT, &year.to_string())
        .await;
    catalog.retire_after_a_week().await;
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1));
    let saved = world.setting(keys::CATALOG_SWITCHED_AT).await.unwrap();
    assert!(
        saved.parse::<i64>().unwrap() < year - 1000,
        "a week from now"
    );
}

/// Additions on the disk of the server, whole or not.
fn additions_kept(world: &World) -> usize {
    let folders = std::fs::read_dir(world.catalog_dir().join("additions"));
    folders.into_iter().flatten().count()
}

impl World {
    /// A server with V2 and A1, and V1 to go back to.
    async fn with_additions(&self) -> Arc<Catalog> {
        let catalog = self.with_installed(&[V1, V2]).await;
        self.publish_additions(A1).await;
        install(&catalog).await.unwrap();
        assert_eq!(active_of(&catalog), Some(with(V2, A1)));
        self.site.asked();
        catalog
    }
}

#[tokio::test]
async fn an_installation_takes_the_full_catalog_and_then_its_additions() {
    let world = World::new().await;
    let full = world.publish(V2).await;
    let additions = world.publish_additions(A1).await;
    let catalog = world.started().await;
    let status = catalog.control(CatalogControl::Check).await.unwrap();
    let offer = status.offer.unwrap();
    let monthly: u64 = additions.iter().map(|part| part.bytes).sum();
    let quarterly = full.full().transfer_bytes();
    assert_eq!(offer.transfer_bytes, quarterly + monthly);
    assert_eq!(
        (offer.quarterly_bytes, offer.monthly_bytes),
        (Some(quarterly), Some(monthly))
    );
    let raw: u64 = additions.iter().map(|part| part.raw_bytes).sum();
    assert_eq!(offer.snapshot.installed_bytes, full.file_bytes + raw);
    assert_eq!(
        offer.needed_bytes,
        full.file_bytes + raw + CATALOG_RESERVE_BYTES
    );
    assert_eq!(offer.snapshot.source_date, "2027-02-06");
    world.site.asked();

    let status = install(&catalog).await.unwrap();
    let active = status.active.unwrap();
    assert_eq!(
        (&*active.generation, &*active.source_date),
        (V2, "2027-02-06")
    );
    assert_eq!(active.installed_bytes, full.file_bytes + raw);
    assert_eq!((status.offer, status.last_failure), (None, None));
    assert_eq!(world.site.parts_asked(), [0, 1, 2, 3, 0, 1, 2]);
    assert_eq!(
        *lock(&world.activated),
        [Some(V2.to_string()), Some(with(V2, A1))],
        "the full one answers while the rest is on its way"
    );
    let files = catalog.active().unwrap().files();
    assert_eq!(title(&files.additions.unwrap()).await.unwrap(), A1);

    drop(catalog);
    let restarted = world.started().await;
    assert_eq!(active_of(&restarted), Some(with(V2, A1)));
    assert!(!world.catalog_dir().join("staging").exists());
    assert_eq!(world.setting(keys::CATALOG_DUE).await, None);
}

#[tokio::test]
async fn additions_come_at_a_moment_within_a_day_and_only_with_automatic_updates() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    world.publish_additions(A1).await;
    let mut moments = Vec::new();
    for _ in 0..8 {
        catalog.update().await;
        assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
        let at = catalog.status().await.unwrap().starts_at.unwrap();
        let wait = at - chrono::Utc::now().timestamp();
        assert!((-1..=24 * 3600).contains(&wait), "{wait}");
        drop(world.started().await);
        catalog.update().await;
        assert_eq!(catalog.status().await.unwrap().starts_at, Some(at));
        moments.push(at);
        world.set(keys::CATALOG_DUE, "").await;
    }
    moments.sort_unstable();
    moments.dedup();
    assert!(moments.len() > 1, "each server has its own");

    let off = CatalogControl::UpdateItself(false);
    catalog.control(off).await.unwrap();
    update_due(&catalog).await;
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
    let status = catalog.status().await.unwrap();
    assert_eq!(status.offer.unwrap().snapshot.source_date, "2027-02-06");
    let on = CatalogControl::UpdateItself(true);
    catalog.control(on).await.unwrap();
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog), Some(with(V2, A1)));
    assert_eq!(world.site.additions_asked(), [0, 1, 2]);
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1), "not touched");
}

#[tokio::test]
async fn an_update_by_hand_takes_both_files_also_when_automatic_updates_are_off() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let off = CatalogControl::UpdateItself(false);
    catalog.control(off).await.unwrap();
    world.publish(V2).await;
    let additions = world.publish_additions(A1).await;
    let whole = world.site.bytes(&additions[1].name);
    world.site.set(&additions[1].name, Answer::Stalls);
    let status = install(&catalog).await.unwrap();
    assert_eq!(
        last_code(&status),
        Some(FailureCode::TransferConnectionFailed)
    );
    assert_eq!(status.active.unwrap().generation, V2, "it stays in use");
    let offer = status.offer.expect("the rest can be asked for again");
    assert_eq!(offer.snapshot.source_date, "2027-02-06");
    assert!(lock(&catalog.retries).is_waiting());
    drop(catalog);
    world.site.asked();

    // It was asked for, so the rest goes on by itself.
    let catalog = world.started().await;
    world.site.set(&additions[1].name, Answer::Bytes(whole));
    catalog.update().await;
    assert_eq!(active_of(&catalog), Some(with(V2, A1)));
    assert_eq!(world.site.additions_asked(), [1, 2]);
}

#[tokio::test]
async fn a_crash_between_any_two_steps_of_additions_leaves_a_working_catalog() {
    for steps in 0..=6 {
        let world = World::new().await;
        let catalog = world.with_additions().await;
        world.publish_additions(A2).await;
        install_steps(&catalog, steps).await;
        drop(catalog);
        world.site.asked();

        let catalog = world.started().await;
        let before = with(V2, if steps == 6 { A2 } else { A1 });
        assert_eq!(active_of(&catalog), Some(before), "{steps}");
        catalog.finish_interrupted().await;
        let after = with(V2, if steps >= 2 { A2 } else { A1 });
        assert_eq!(active_of(&catalog), Some(after), "{steps}");
        assert_eq!(previous_of(&catalog).as_deref(), Some(V1), "{steps}");
        let parts: &[usize] = if steps == 2 { &[0, 1, 2] } else { &[] };
        assert_eq!(world.site.additions_asked(), parts, "{steps}");
        assert!(!world.catalog_dir().join("staging").exists(), "{steps}");
        assert_eq!(world.setting(keys::CATALOG_INSTALLING).await, None);
        assert_eq!(additions_kept(&world), 1, "{steps}");
    }
}

#[tokio::test]
async fn a_power_cut_between_the_two_files_keeps_the_first_and_fetches_the_second() {
    for steps in [5, 6] {
        let world = World::new().await;
        let catalog = world.with_installed(&[V1]).await;
        let off = CatalogControl::UpdateItself(false);
        catalog.control(off).await.unwrap();
        world.publish(V2).await;
        world.publish_additions(A1).await;
        let by_hand = json!({"generation": V2, "at": 1, "by_hand": true});
        world.set(keys::CATALOG_DUE, &by_hand.to_string()).await;
        install_steps(&catalog, steps).await;
        drop(catalog);
        world.site.asked();

        let catalog = world.started().await;
        catalog.finish_interrupted().await;
        assert_eq!(active_of(&catalog).as_deref(), Some(V2), "{steps}");
        let updates = tokio::spawn({
            let catalog = catalog.clone();
            async move { catalog.update_daily().await }
        });
        until("the additions are there", || {
            active_of(&catalog) == Some(with(V2, A1))
        })
        .await;
        assert_eq!(world.site.additions_asked(), [0, 1, 2], "{steps}");
        catalog.close().await;
        updates.await.unwrap();
    }
}

#[tokio::test]
async fn broken_additions_never_take_the_full_catalog_away() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    lock(&world.unreadable).push(A1.into());
    world.publish_additions(A1).await;
    update_due(&catalog).await;
    assert_eq!(world.site.additions_asked(), [0, 1, 2]);
    let status = catalog.status().await.unwrap();
    assert_eq!(
        last_code(&status),
        Some(FailureCode::TransferChecksumMismatch)
    );
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1));
    assert_eq!(additions_kept(&world), 0);
    update_due(&catalog).await;
    assert_eq!(
        world.site.additions_asked(),
        Vec::<usize>::new(),
        "not every day"
    );

    lock(&world.unreadable).clear();
    world.publish_additions(A2).await;
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog), Some(with(V2, A2)));
}

#[tokio::test]
async fn additions_that_a_manifest_lists_wrongly_do_not_hold_up_the_full_catalog() {
    let world = World::new().await;
    let catalog = world.with_additions().await;
    world.publish_additions(A2).await;
    let wrong = |m: &mut Value| m["additions"]["base"] = json!(V1);
    world.change_manifest(wrong);
    install(&catalog).await.unwrap();
    let status = catalog.status().await.unwrap();
    assert_eq!((status.offer, status.last_failure), (None, None));
    assert_eq!(active_of(&catalog), Some(with(V2, A1)));

    // What it withdraws counts too.
    world.withdraw(3000, &[V2]);
    catalog.update().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));

    let world = World::new().await;
    world.publish(V2).await;
    world.publish_additions(A1).await;
    world.change_manifest(wrong);
    let catalog = world.started().await;
    install(&catalog).await.unwrap();
    drop(catalog);
    let catalog = world.started().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
}

#[tokio::test]
async fn additions_that_are_damaged_or_gone_from_the_disk_are_fetched_again() {
    for is_gone in [false, true] {
        let world = World::new().await;
        let catalog = world.with_additions().await;
        let file = catalog.active().unwrap().files().additions.unwrap();
        drop(catalog);
        if is_gone {
            std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
        } else {
            std::fs::write(&file, "cut").unwrap();
        }

        let catalog = world.started().await;
        assert_eq!(active_of(&catalog).as_deref(), Some(V2));
        assert_eq!(previous_of(&catalog).as_deref(), Some(V1));
        assert_eq!(catalog.status().await.unwrap().last_failure, None);
        update_due(&catalog).await;
        assert_eq!(active_of(&catalog), Some(with(V2, A1)));
        assert_eq!(world.site.additions_asked(), [0, 1, 2]);
    }
}

#[tokio::test]
async fn newer_additions_replace_the_ones_before_once_nobody_reads_them() {
    let world = World::new().await;
    let catalog = world.with_additions().await;
    let held = catalog.active().unwrap();
    let old = held.files().additions.unwrap();
    world.publish_additions(A2).await;
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog), Some(with(V2, A2)));
    assert_eq!(world.site.additions_asked(), [0, 1, 2]);
    assert_eq!(title(&old).await.unwrap(), A1, "a request still reads it");
    drop(held);
    assert_eq!(additions_kept(&world), 1);
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1));

    // Older ones never come back.
    world.publish_additions(A1).await;
    update_due(&catalog).await;
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog), Some(with(V2, A2)));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
}

#[tokio::test]
async fn the_next_full_catalog_drops_the_additions_of_the_one_before() {
    let world = World::new().await;
    let catalog = world.with_additions().await;
    world.publish(V3).await;
    world.withdraw(2000, &[]);
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V3));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V2));
    assert_eq!(additions_kept(&world), 0);
    assert_eq!(world.setting(keys::CATALOG_ADDITIONS).await, None);

    catalog.control(CatalogControl::GoBack).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    drop(catalog);
    let catalog = world.started().await;
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
}

#[tokio::test]
async fn additions_go_with_their_own_full_catalog_only() {
    let world = World::new().await;
    let catalog = world.with_additions().await;
    let status = catalog.control(CatalogControl::GoBack).await.unwrap();
    assert_eq!(status.offer, None);
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V2));
    assert_eq!(additions_kept(&world), 0);
    update_due(&catalog).await;
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());

    // Back on the newer one, they fit again.
    let status = catalog.control(CatalogControl::GoBack).await.unwrap();
    assert_eq!(status.offer.unwrap().snapshot.source_date, "2027-02-06");
    update_due(&catalog).await;
    assert_eq!(active_of(&catalog), Some(with(V2, A1)));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1));
}

#[tokio::test]
async fn additions_that_are_still_read_are_not_removed_under_the_ones_that_come_back() {
    let world = World::new().await;
    let catalog = world.with_additions().await;
    let held = catalog.active().unwrap();
    catalog.control(CatalogControl::GoBack).await.unwrap();
    catalog.control(CatalogControl::GoBack).await.unwrap();
    catalog.control(CatalogControl::Install).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(world.site.additions_asked(), Vec::<usize>::new());
    let file = held.files().additions.unwrap();
    assert_eq!(title(&file).await.unwrap(), A1);
    drop(held);
    ended(&catalog).await;
    assert_eq!(active_of(&catalog), Some(with(V2, A1)));
    let file = catalog.active().unwrap().files().additions.unwrap();
    assert_eq!(title(&file).await.unwrap(), A1);
}

#[tokio::test]
async fn withdrawn_additions_are_dropped_and_the_full_catalog_stays() {
    let world = World::new().await;
    let catalog = world.with_additions().await;
    let off = CatalogControl::UpdateItself(false);
    catalog.control(off).await.unwrap();
    world.withdraw(2000, &[A1]);
    catalog.update().await;
    let status = catalog.status().await.unwrap();
    let (active, withdrawn) = (status.active.unwrap(), status.withdrawn.unwrap());
    assert_eq!(active.source_date, "2026-12-30");
    assert_eq!(withdrawn.source_date, "2027-02-06");
    assert_eq!((status.offer, status.last_failure), (None, None));
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1));
    assert_eq!(lock(&world.activated).last(), Some(&Some(V2.to_string())));
    assert_eq!(additions_kept(&world), 0);
    drop(catalog);

    let catalog = world.started().await;
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
    world.publish_additions(A2).await;
    world.withdraw(2001, &[A1]);
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog), Some(with(V2, A2)));
    assert_eq!(catalog.status().await.unwrap().withdrawn, None);
}

#[tokio::test]
async fn a_withdrawn_full_catalog_takes_its_additions_with_it() {
    let world = World::new().await;
    let catalog = world.with_additions().await;
    world.withdraw(2000, &[V2]);
    catalog.update().await;
    let status = catalog.status().await.unwrap();
    assert_eq!(status.withdrawn.unwrap().generation, V2);
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert_eq!((previous_of(&catalog), status.offer), (None, None));
    let kept = (copies(&world.catalog_dir()), additions_kept(&world));
    assert_eq!(kept, (1, 0));
}

#[tokio::test]
async fn additions_withdrawn_while_others_download_do_not_end_that() {
    let world = World::new().await;
    let catalog = world.with_additions().await;
    let additions = world.publish_additions(A2).await;
    let whole = world.site.bytes(&additions[2].name);
    world.site.set(&additions[2].name, Answer::Stalls);
    catalog.control(CatalogControl::Install).await.unwrap();
    until("the third part is asked for", || {
        lock(&world.site.asked).contains(&additions[2].name)
    })
    .await;
    world.withdraw(2000, &[A1]);
    world.site.set(&additions[2].name, Answer::Bytes(whole));
    ended(&catalog).await;
    assert_eq!(active_of(&catalog), Some(with(V2, A2)));
    assert_eq!(catalog.status().await.unwrap().withdrawn, None);
    assert_eq!(additions_kept(&world), 1);
}

#[tokio::test]
async fn additions_whose_full_catalog_is_withdrawn_meanwhile_are_not_called_damaged() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    let additions = world.publish_additions(A1).await;
    let whole = world.site.bytes(&additions[2].name);
    world.site.set(&additions[2].name, Answer::Stalls);
    catalog.control(CatalogControl::Install).await.unwrap();
    until("the third part is asked for", || {
        lock(&world.site.asked).contains(&additions[2].name)
    })
    .await;
    world.withdraw(2000, &[V2]);
    world.site.set(&additions[2].name, Answer::Bytes(whole));
    ended(&catalog).await;
    let status = catalog.status().await.unwrap();
    assert_eq!(active_of(&catalog).as_deref(), Some(V1));
    assert_eq!(last_code(&status), Some(FailureCode::TransferDisappeared));
    assert_eq!(world.setting(keys::CATALOG_REFUSED).await, None);
    assert_eq!(additions_kept(&world), 0);
    catalog.update().await;
    let status = catalog.status().await.unwrap();
    assert_eq!((status.offer, status.last_failure), (None, None));
}

#[tokio::test]
async fn additions_that_do_not_fit_on_the_disk_cost_nothing_that_is_there() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1, V2]).await;
    let additions = world.publish_additions(A1).await;
    let raw: u64 = additions.iter().map(|part| part.raw_bytes).sum();
    world.set_free(CATALOG_RESERVE_BYTES + raw - 1);
    let allow = CatalogControl::ReplaceFirst(true);
    catalog.control(allow).await.unwrap();
    update_due(&catalog).await;
    assert_eq!(code(install(&catalog).await), FailureCode::DownloadDiskFull);
    let offer = catalog.status().await.unwrap().offer.unwrap();
    assert_eq!((offer.shortfall(), offer.replaces_first), (Some(1), false));
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1));
    world.set_free(CATALOG_RESERVE_BYTES + raw);
    install(&catalog).await.unwrap();
    assert_eq!(active_of(&catalog), Some(with(V2, A1)));
}

#[tokio::test]
async fn a_disk_with_room_for_only_the_full_catalog_gets_that_and_its_additions_later() {
    let world = World::new().await;
    let full = world.publish(V2).await;
    let additions = world.publish_additions(A1).await;
    let raw: u64 = additions.iter().map(|part| part.raw_bytes).sum();
    world.set_free(CATALOG_RESERVE_BYTES + full.file_bytes + raw - 1);
    let catalog = world.started().await;
    let off = CatalogControl::UpdateItself(false);
    catalog.control(off).await.unwrap();
    let status = catalog.control(CatalogControl::Check).await.unwrap();
    let offer = status.offer.unwrap();
    assert_eq!(offer.shortfall(), None);
    assert_eq!(offer.transfer_bytes, full.full().transfer_bytes());
    assert_eq!(offer.needed_bytes, CATALOG_RESERVE_BYTES + full.file_bytes);
    assert_eq!(offer.snapshot.source_date, "2026-12-30");
    assert_eq!(offer.snapshot.installed_bytes, full.file_bytes);

    let status = install(&catalog).await.unwrap();
    assert_eq!(status.last_failure, None);
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert_eq!(world.site.parts_asked(), [0, 1, 2, 3]);

    world.set_free(CATALOG_RESERVE_BYTES + raw - 1);
    catalog.update().await;
    let status = catalog.status().await.unwrap();
    assert_eq!(status.last_failure, None, "the offer says what is missing");
    let offer = status.offer.unwrap();
    assert_eq!(offer.snapshot.source_date, "2027-02-06");
    assert_eq!(offer.shortfall(), Some(1));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());

    world.set_free(CATALOG_RESERVE_BYTES + raw);
    catalog.update().await;
    assert_eq!(active_of(&catalog), Some(with(V2, A1)));
}

#[tokio::test]
async fn the_catalog_in_use_does_not_go_first_for_additions_that_can_wait() {
    let world = World::new().await;
    let catalog = world.with_installed(&[V1]).await;
    let full = world.publish(V2).await;
    let additions = world.publish_additions(A1).await;
    let raw: u64 = additions.iter().map(|part| part.raw_bytes).sum();
    let allow = CatalogControl::ReplaceFirst(true);
    catalog.control(allow).await.unwrap();
    catalog.control(CatalogControl::Check).await.unwrap();
    for (missing, replaces_first) in [(1, false), (raw + 1, true)] {
        world.set_free(CATALOG_RESERVE_BYTES + full.file_bytes + raw - missing);
        let offer = catalog.status().await.unwrap().offer.unwrap();
        assert_eq!(offer.replaces_first, replaces_first, "{missing}");
    }
    world.set_free(CATALOG_RESERVE_BYTES + full.file_bytes);
    install(&catalog).await.unwrap();
    assert_eq!(previous_of(&catalog).as_deref(), Some(V1), "still there");
}

#[tokio::test]
async fn a_full_catalog_that_does_not_fit_is_offered_with_all_that_is_missing() {
    let world = World::new().await;
    let full = world.publish(V2).await;
    let additions = world.publish_additions(A1).await;
    let raw: u64 = additions.iter().map(|part| part.raw_bytes).sum();
    world.set_free(CATALOG_RESERVE_BYTES + full.file_bytes - 1);
    let catalog = world.started().await;
    assert_eq!(code(install(&catalog).await), FailureCode::DownloadDiskFull);
    let offer = catalog.status().await.unwrap().offer.unwrap();
    assert_eq!(offer.shortfall(), Some(raw + 1));
    assert_eq!(world.site.parts_asked(), Vec::<usize>::new());
}

#[tokio::test]
async fn stopping_during_the_second_file_keeps_the_first() {
    let world = World::new().await;
    world.publish(V2).await;
    let additions = world.publish_additions(A1).await;
    world.site.set(&additions[1].name, Answer::Stalls);
    let catalog = world.started().await;
    catalog.control(CatalogControl::Install).await.unwrap();
    until("the second file is on its way", || {
        lock(&world.site.asked).contains(&additions[1].name)
    })
    .await;
    let run = catalog.status().await.unwrap().run.unwrap();
    let monthly: u64 = additions.iter().map(|part| part.bytes).sum();
    assert_eq!(run.total_bytes, monthly);
    catalog.control(CatalogControl::Cancel).await.unwrap();
    ended(&catalog).await;
    let status = catalog.status().await.unwrap();
    assert_eq!((status.run, status.last_failure), (None, None));
    assert_eq!(active_of(&catalog).as_deref(), Some(V2));
    assert!(!world.catalog_dir().join("staging").exists());
}

#[tokio::test]
async fn the_additions_are_those_that_are_published_when_the_full_catalog_is_there() {
    let world = World::new().await;
    let full = world.publish(V2).await;
    let old = world.publish_additions(A1).await;
    let whole = world.site.bytes(&full.parts[3].name);
    world.site.set(&full.parts[3].name, Answer::Stalls);
    let catalog = world.started().await;
    catalog.control(CatalogControl::Install).await.unwrap();
    until("the last part is asked for", || {
        lock(&world.site.asked).contains(&full.parts[3].name)
    })
    .await;
    // A month later on a slow line.
    world.publish_additions(A2).await;
    for part in old {
        world.site.set(&part.name, Answer::Missing);
    }
    world.site.set(&full.parts[3].name, Answer::Bytes(whole));
    ended(&catalog).await;
    assert_eq!(active_of(&catalog), Some(with(V2, A2)));
    assert_eq!(catalog.status().await.unwrap().last_failure, None);
}

#[tokio::test]
async fn removing_the_catalog_removes_its_additions() {
    let world = World::new().await;
    let catalog = world.with_additions().await;
    catalog.control(CatalogControl::Remove).await.unwrap();
    let kept = (copies(&world.catalog_dir()), additions_kept(&world));
    assert_eq!(kept, (0, 0));
    assert_eq!(world.setting(keys::CATALOG_ADDITIONS).await, None);
}
