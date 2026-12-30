use std::cell::RefCell;

use shared::member_remote::MemberGrant;

use super::*;
use crate::components::simple::testing;

fn playing(title: &str) -> MemberPlayer {
    MemberPlayer {
        grant_id: "living".into(),
        session: title.into(),
        owner: "Alex".into(),
        device_name: "Living room".into(),
        title: title.into(),
        artist: "The Trio".into(),
        playing: true,
        position_ms: 30_000,
        duration_ms: 180_000,
        volume: Some(0.65),
    }
}

#[derive(Default)]
struct Server {
    players: Vec<MemberPlayer>,
    reads: usize,
    unavailable: bool,
    access_unavailable: bool,
    access_reads: usize,
    delayed_failure: bool,
    actions: Vec<(String, String, MemberAction)>,
}

type Fake = Rc<RefCell<Server>>;

fn client(server: Fake) -> MemberRemote {
    let list = server.clone();
    let owner = server.clone();
    MemberRemote {
        account: Rc::new(|| Some("sam".into())),
        players: Rc::new(move |account| {
            assert_eq!(account, "sam");
            let mut state = list.borrow_mut();
            state.reads += 1;
            let response = (!state.unavailable)
                .then(|| state.players.clone())
                .ok_or(());
            Box::pin(async move { response })
        }),
        control: Rc::new(move |account, grant, session, action| {
            assert_eq!(account, "sam");
            let mut state = server.borrow_mut();
            state.actions.push((grant, session, action));
            let fail = state.delayed_failure;
            Box::pin(async move {
                if fail {
                    sleep_ms(500).await;
                    Err(())
                } else {
                    Ok(())
                }
            })
        }),
        access: Rc::new(move |_| {
            let mut state = owner.borrow_mut();
            state.access_reads += 1;
            let response = (!state.access_unavailable)
                .then(|| MemberAccess {
                    revision: "0".into(),
                    grants: vec![],
                })
                .ok_or(());
            Box::pin(async move { response })
        }),
        grant: Rc::new(|account, revision, device_id, username| {
            assert_eq!(account, "sam");
            assert_eq!(revision, "0");
            assert_eq!(device_id, "here");
            assert_eq!(username, "Jo");
            Box::pin(async move {
                Ok(MemberAccess {
                    revision: "1".into(),
                    grants: vec![MemberGrant {
                        grant_id: "k".into(),
                        device_id,
                        username,
                        device_name: "My tab".into(),
                    }],
                })
            })
        }),
        revoke: Rc::new(|account, revision, grant| {
            assert_eq!(account, "sam");
            assert_eq!(revision, "1");
            assert_eq!(grant, "k");
            Box::pin(async {
                Ok(MemberAccess {
                    revision: "2".into(),
                    grants: vec![],
                })
            })
        }),
    }
}

pub(in super::super) fn player_without_access() -> MemberRemote {
    client(Rc::new(RefCell::new(Server {
        players: vec![playing("Signals")],
        access_unavailable: true,
        ..Default::default()
    })))
}

fn app(server: Fake) -> Element {
    let page = use_signal(|| Page::List);
    use_context_provider(|| client(server));
    let devices = vec![Choice {
        id: "here".into(),
        name: "My tab".into(),
        browser: true,
    }];
    rsx! {
        button { onclick: move |_| { let mut page = page; page.set(Page::List); }, "Back" }
        Section { account: "sam", page, devices, connected: true, on_open: |_| {} }
    }
}

struct Sheet {
    dom: VirtualDom,
    server: Fake,
}

impl Sheet {
    fn new(server: Server) -> Self {
        let server = Rc::new(RefCell::new(server));
        let mut dom = VirtualDom::new_with_props(app, server.clone());
        dom.rebuild_in_place();
        testing::settle(&mut dom);
        Self { dom, server }
    }

    fn html(&self) -> String {
        dioxus_ssr::render(&self.dom)
    }

    fn click(&mut self, button: usize) {
        let id = testing::listening_now(&self.dom, "click")[button];
        testing::click(&mut self.dom, id);
    }

    async fn wait(&mut self, ms: u64) {
        tokio::time::advance(std::time::Duration::from_millis(ms)).await;
        tokio::task::yield_now().await;
        testing::settle(&mut self.dom);
    }
}

#[tokio::test(start_paused = true)]
async fn next_waits_for_the_same_grant_without_retaining_song_details_or_controls() {
    let mut sheet = Sheet::new(Server {
        players: vec![playing("Signals")],
        ..Default::default()
    });
    assert!(sheet.html().contains("Shared with you"));
    assert!(!sheet.html().contains("Signals"));
    sheet.click(1);
    assert!(sheet.html().contains("Signals"));
    sheet.click(3);
    assert_eq!(
        sheet.server.borrow().actions,
        [("living".into(), "Signals".into(), MemberAction::Next)]
    );
    let other = MemberPlayer {
        grant_id: "other".into(),
        ..playing("Other room")
    };
    sheet.server.borrow_mut().players = vec![other];
    sheet.wait(400).await;
    assert!(!sheet.html().contains("Signals"));
    assert!(!sheet.html().contains("Other room"));
    assert!(!sheet.html().contains("data-member-remote"));
    sheet.wait(2000).await;
    sheet.server.borrow_mut().players = vec![playing("New song")];
    sheet.wait(2000).await;
    assert!(sheet.html().contains("New song"));
    assert_eq!(sheet.server.borrow().actions.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_failed_refresh_forgets_the_player_and_stops_polling() {
    let mut sheet = Sheet::new(Server {
        players: vec![playing("Signals")],
        ..Default::default()
    });
    sheet.click(1);
    sheet.server.borrow_mut().unavailable = true;
    sheet.wait(2000).await;
    assert!(sheet.html().contains("Shared player unavailable"));
    assert!(!sheet.html().contains("Signals"));
    sheet.server.borrow_mut().unavailable = false;
    sheet.wait(6000).await;
    assert_eq!(sheet.server.borrow().reads, 2);
    assert!(!sheet.html().contains("Signals"));
}

#[tokio::test(start_paused = true)]
async fn failed_command_cannot_close_a_different_remote() {
    let mut sheet = Sheet::new(Server {
        players: vec![
            playing("Signals"),
            MemberPlayer {
                grant_id: "b".into(),
                ..playing("Second room")
            },
        ],
        delayed_failure: true,
        ..Default::default()
    });
    sheet.click(1);
    sheet.click(2);
    sheet.click(0);
    sheet.click(2);
    sheet.wait(600).await;
    assert!(sheet.html().contains("Second room"));
    assert_eq!(sheet.server.borrow().actions.len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_failed_list_can_be_retried_and_never_blocks_revocation_on_a_supported_server() {
    let mut sheet = Sheet::new(Server {
        unavailable: true,
        ..Default::default()
    });
    assert!(sheet.html().contains("Share controls"));
    assert!(sheet.html().contains("Try again"));
    sheet.wait(6000).await;
    assert_eq!(sheet.server.borrow().reads, 1);
    assert_eq!(sheet.server.borrow().access_reads, 1);
    sheet.server.borrow_mut().unavailable = false;
    sheet.click(1);
    assert!(!sheet.html().contains("Try again"));
    assert_eq!(sheet.server.borrow().reads, 2);
    assert_eq!(sheet.server.borrow().access_reads, 1);
}

#[tokio::test(start_paused = true)]
async fn removing_and_granting_again_requires_explicit_selection() {
    let mut sheet = Sheet::new(Server {
        players: vec![playing("Signals")],
        ..Default::default()
    });
    sheet.click(1);
    sheet.server.borrow_mut().players.clear();
    sheet.wait(2000).await;
    assert!(!sheet.html().contains("Signals"));
    sheet.server.borrow_mut().players = vec![MemberPlayer {
        grant_id: "new".into(),
        ..playing("Replacement")
    }];
    sheet.wait(2000).await;
    assert!(!sheet.html().contains("Replacement"));
    sheet.wait(2000).await;
    assert!(sheet.html().contains("Shared player unavailable"));
    let reads = sheet.server.borrow().reads;
    sheet.wait(2000).await;
    assert_eq!(sheet.server.borrow().reads, reads);
    sheet.click(0);
    assert!(sheet.html().contains("Shared with you"));
    sheet.click(1);
    assert!(sheet.html().contains("Replacement"));
}

#[tokio::test(start_paused = true)]
async fn incompatible_server_has_no_member_controls() {
    let sheet = Sheet::new(Server {
        unavailable: true,
        access_unavailable: true,
        ..Default::default()
    });
    assert!(!sheet.html().contains("Share controls"));
}

#[tokio::test(start_paused = true)]
async fn granting_and_revoking_use_the_revision_shown_and_only_the_chosen_device() {
    let mut sheet = Sheet::new(Server::default());
    sheet.click(1);
    let fields = testing::listening_now(&sheet.dom, "input");
    testing::type_words(&mut sheet.dom, fields[0], "here");
    assert!(sheet.html().contains("For this browser tab only"));
    testing::type_words(&mut sheet.dom, fields[1], "  Jo ");
    let form = testing::listening_now(&sheet.dom, "submit")[0];
    assert!(!testing::submit_form(&mut sheet.dom, form, &[]));
    assert!(sheet.html().contains("Remove access"));
    sheet.click(2);
    assert!(!sheet.html().contains("Remove access"));
    sheet.wait(6000).await;
    assert_eq!(
        sheet.server.borrow().reads,
        1,
        "no member polling in the owner form"
    );
}
