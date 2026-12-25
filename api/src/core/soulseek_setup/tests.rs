use super::*;
use axum::{
    extract::State,
    routing::{get, put},
    Json, Router,
};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};
use uuid::Uuid;

#[derive(Clone)]
struct Sidecar {
    path: PathBuf,
    online: Arc<AtomicBool>,
    reject: String,
}

impl Sidecar {
    async fn options(State(s): State<Self>) -> Json<Value> {
        let file = std::fs::read_to_string(s.path).unwrap();
        let body: Value = serde_json::from_str(file.split_once('\n').unwrap().1).unwrap();
        Json(json!({
            "web":{"authentication":{"username":body["web"]["authentication"]["username"]}},
            "soulseek":{"username":body["soulseek"]["username"]},
            "shares":body["shares"],
        }))
    }

    async fn application(State(s): State<Self>) -> Json<Value> {
        let online = s.online.load(Ordering::Acquire);
        let login = Config::read(&s.path).unwrap().login;
        Json(json!({
            "server":{"isConnected":online,"isLoggedIn":online},
            "connectionWatchdog":{"isEnabled":false},
            "user":{"username":login.username},
        }))
    }

    async fn connect(State(s): State<Self>) {
        let login = Config::read(&s.path).unwrap().login;
        s.online.store(
            !login.username.is_empty() && login.password != s.reject,
            Ordering::Release,
        );
    }

    async fn disconnect(State(s): State<Self>) {
        s.online.store(false, Ordering::Release);
    }
}

#[tokio::test]
async fn failed_setup_restores_only_a_previously_live_login() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("slskd.yml");
    config::init(&path).unwrap();
    let mut config = Config::read(&path).unwrap();
    let online = Arc::new(AtomicBool::new(false));
    let reject = Uuid::new_v4().to_string();
    let router = Router::new()
        .route("/options", get(Sidecar::options))
        .route("/application", get(Sidecar::application))
        .route("/server", put(Sidecar::connect).delete(Sidecar::disconnect))
        .with_state(Sidecar {
            path: path.clone(),
            online: online.clone(),
            reject: reject.clone(),
        });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let stub = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = Slskd::new(&url, &config).unwrap();
    let login = |password| Login {
        username: "listener".into(),
        password,
    };
    let first = login(Uuid::new_v4().to_string());
    let failure = with_login(&mut config, &client, &path, first, async |_| {
        assert!(online.load(Ordering::Acquire));
        Err("sharing".into())
    })
    .await;
    assert_eq!(failure.unwrap_err(), "sharing");
    assert!(!online.load(Ordering::Acquire));
    assert!(Config::read(&path).unwrap().login == Login::default());

    let saved = login(Uuid::new_v4().to_string());
    config.login = login(saved.password.clone());
    config.save(&path).unwrap();
    for connected in [true, false] {
        online.store(connected, Ordering::Release);
        let failure = with_login(
            &mut config,
            &client,
            &path,
            login(reject.clone()),
            async |_| panic!("sharing must not start after a rejected login"),
        )
        .await;
        assert_eq!(failure.unwrap_err(), "login");
        assert_eq!(online.load(Ordering::Acquire), connected);
        assert!(Config::read(&path).unwrap().login == saved);
        assert!(config.grant.is_none());
    }
    stub.abort();
}

#[test]
fn only_the_submitted_count_is_ready() {
    let mut scan = Scan {
        grant: Uuid::new_v4(),
        files: 2,
        submitted: false,
    };
    assert!(!scan.confirmed(Some(2)));
    scan.submitted = true;
    assert!(!scan.confirmed(None));
    assert!(!scan.confirmed(Some(1)));
    assert!(scan.confirmed(Some(2)));
    scan.files = 0;
    assert!(!scan.confirmed(Some(2)));
    assert!(scan.confirmed(Some(0)));
}
