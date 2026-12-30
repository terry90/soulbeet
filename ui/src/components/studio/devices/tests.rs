use std::cell::RefCell;

use dioxus::html::{PlatformEventData, SerializedCancelData};
use shared::device_move::{DeviceMove, MoveEnd};

use super::*;
use crate::components::simple::{later, testing};
use crate::{monotonic_ms, use_device_moves, PlaybackStatus, PlayerContext, PlayerState, PlayerTrack};

fn holds(song: &str, title: &str, playing: bool) -> PlaybackSnapshot {
    serde_json::from_value(serde_json::json!({
        "song_id": song, "title": title, "is_playing": playing, "position_ms": 104_000,
        "duration_ms": 252_000, "queue_song_ids": [song], "queue_index": 0, "volume": 0.5,
        "updated_at_unix": 1
    }))
    .unwrap()
}

fn device(id: &str, name: &str, snapshot: Option<PlaybackSnapshot>) -> ConnectDevice {
    ConnectDevice {
        device_id: id.into(),
        name: name.into(),
        platform: DevicePlatform::Android,
        is_active: false,
        last_seen_unix: 0,
        snapshot,
    }
}

fn end(id: &str) -> MoveEnd {
    MoveEnd { device_id: id.into(), name: "Living room".into() }
}

fn kitchen(playing: bool, away: bool) -> Elsewhere {
    let (id, name) = ("k".into(), "Kitchen".into());
    Elsewhere { id, name, platform: DevicePlatform::Android, playing, away }
}

#[derive(Clone, PartialEq)]
struct Case {
    song: bool,
    playing: bool,
    devices: Vec<ConnectDevice>,
    status: ConnectHubStatus,
    offline: bool,
    elsewhere: Option<Elsewhere>,
    question: Option<MoveQuestion>,
    /// Where the music was sent to, and whether its time to answer is over.
    sent: Option<(&'static str, bool)>,
}

impl Default for Case {
    fn default() -> Self {
        let devices = vec![
            device("k", "Kitchen", None),
            device("here", "Studio tab", None),
            device("l", "Living room", Some(holds("s9", "Night Bus", false))),
            device("b", "Bedroom", Some(holds("s1", "Signal Path", false))),
        ];
        Self {
            song: true,
            playing: true,
            devices,
            status: ConnectHubStatus::Connected,
            offline: false,
            elsewhere: None,
            question: None,
            sent: None,
        }
    }
}

thread_local! {
    static DONE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<Option<Signal<Case>>> = const { RefCell::new(None) };
}

fn note(what: String) {
    DONE.with_borrow_mut(|done| done.push(what));
}

fn app(first: Case) -> Element {
    let case = use_signal(|| first);
    use_hook(|| SHOWN.set(Some(case)));
    let shown = case();
    let state = use_signal(|| {
        let mut state = PlayerState::default();
        state.current_track = shown.song.then(|| PlayerTrack {
            id: "s1".into(),
            title: "Signal Path".into(),
            artist: "Analog Wave".into(),
            ..Default::default()
        });
        state.offline_only = shown.offline;
        state.status = if shown.playing { PlaybackStatus::Playing } else { PlaybackStatus::Paused };
        state
    });
    let (position, duration) = (use_signal(|| 0.0), use_signal(|| 0.0));
    let offline = use_memo(|| false);
    let player = PlayerContext::new(state, position, duration, offline, Callback::new(|_| {}));
    use_context_provider(|| player);
    let moves = use_device_moves();
    use_hook(|| {
        if let Some((to, over)) = shown.sent {
            let end = |id: &str| MoveEnd { device_id: id.into(), name: "Kitchen".into() };
            let (from, to) = match to {
                "here" => (Some(end("k")), None),
                to => (None, Some(end(to))),
            };
            let music = holds("s1", "Signal Path", true);
            moves.ask(DeviceMove::new("m1".into(), from, to, &music, monotonic_ms()));
            if over {
                moves.unanswered("m1");
            }
        }
        if let Some(question) = shown.question.clone() {
            moves.ask_which(Some(question));
        }
    });
    rsx! {
        DevicesSheet {
            this: ThisDevice::Browser,
            devices: shown.devices,
            status: shown.status,
            local_device_id: "here",
            own_name: "Studio tab",
            elsewhere: shown.elsewhere,
            moves,
            on_act: move |act| {
                if let DeviceAct::MoveTo { device_id, .. } = &act {
                    let held = holds("s9", "Night Bus", false);
                    moves.ask_which(Some(MoveQuestion { device: end(device_id), held }));
                }
                note(format!("{act:?}"));
            },
            on_rename: move |name| note(format!("rename {name}")),
            on_open_status: move |()| note("status".into()),
            on_go_online: move |()| note("go online".into()),
            on_close: move |()| note("close".into()),
        }
    }
}

struct Sheet {
    dom: VirtualDom,
}

impl Sheet {
    fn new(case: Case) -> Self {
        DONE.set(Vec::new());
        let mut dom = VirtualDom::new_with_props(app, case);
        dom.rebuild_in_place();
        Self { dom }
    }

    /// The page without the sentences that only keep room in the card.
    fn html(&self) -> String {
        let html = dioxus_ssr::render(&self.dom);
        let mut parts = html.split(r#"<div class="col-start-1 row-start-1 min-w-0 invisible"#);
        let shown = parts.next().unwrap_or_default().to_string();
        parts.fold(shown, |shown, part| shown + part.split_once("</div>").map_or("", |(_, rest)| rest))
    }

    /// Presses the first button after `place` in the page.
    fn press_after(&mut self, place: &str) {
        self.press(place, 0);
    }

    /// Presses the button that has `words` in it.
    fn press_on(&mut self, words: &str) {
        self.press(words, 1);
    }

    fn press(&mut self, place: &str, before: usize) {
        let html = self.html();
        let at = html.find(place).unwrap_or_else(|| panic!("{place} in {html}"));
        self.press_nth(html[..at].matches("<button").count() - before);
    }

    fn press_nth(&mut self, button: usize) {
        // The page around the panel and the panel itself listen as well.
        let target = testing::listening_now(&self.dom, "click")[button + 2];
        testing::click(&mut self.dom, target);
    }

    fn escape(&mut self) {
        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
        let data = PlatformEventData::new(Box::new(SerializedCancelData {}));
        let event = Event::new(Rc::new(data) as Rc<dyn std::any::Any>, true);
        let dialog = testing::listening_now(&self.dom, "cancel")[0];
        self.dom.runtime().handle_event("cancel", event.clone(), dialog);
        testing::settle(&mut self.dom);
        assert!(!event.default_action_enabled(), "the browser closes nothing by itself");
    }

    fn show(&mut self, change: impl FnOnce(&mut Case)) {
        let mut case = SHOWN.with_borrow(|shown| shown.unwrap());
        self.dom.in_scope(ScopeId::ROOT, || change(&mut case.write()));
        testing::settle(&mut self.dom);
    }

    /// The rows without what only keeps room.
    fn rows(&self) -> Vec<(String, String)> {
        let html = self.html();
        html.split("data-device=\"")
            .skip(1)
            .map(|row| {
                let id = row.split('"').next().unwrap().to_string();
                (id, row.split("</li>").next().unwrap().to_string())
            })
            .collect()
    }

    fn ids(&self) -> Vec<String> {
        self.rows().into_iter().map(|(id, _)| id).collect()
    }
}

fn done() -> Vec<String> {
    DONE.take()
}

#[test]
fn every_other_device_is_one_tap_away_and_says_what_it_holds() {
    let sheet = Sheet::new(Case::default());
    let html = sheet.html();
    assert!(html.contains("Move the music to"), "{html}");
    assert_eq!(sheet.ids(), ["k", "l", "b"], "this device is in the card and not in the list");
    let rows = sheet.rows();
    assert!(rows[0].1.contains("Nothing playing"), "{}", rows[0].1);
    assert!(rows[1].1.contains("Paused · Night Bus"), "{}", rows[1].1);
    assert!(rows[2].1.contains("Paused · Signal Path"), "{}", rows[2].1);
    // Only a device with music of its own asks, and it says so before.
    assert!(!rows[0].1.contains("aria-expanded=\"false\" class=\"w-full"), "{}", rows[0].1);
    assert!(rows[1].1.contains(r#"aria-expanded="false""#), "{}", rows[1].1);
    let empty = Sheet::new(Case { song: false, playing: false, ..Case::default() });
    let html = empty.html();
    assert!(html.contains("Control another device") && html.contains("Nothing playing here"), "{html}");
}

#[test]
fn a_double_tap_moves_the_music_once() {
    let mut sheet = Sheet::new(Case::default());
    sheet.press_after(r#"data-device="k""#);
    sheet.press_after(r#"data-device="k""#);
    assert_eq!(done(), [format!("{:?}", DeviceAct::move_to("k"))]);
}

#[test]
fn a_device_with_its_own_music_asks_which_one_should_play() {
    let held = holds("s9", "Night Bus", false);
    let question = Some(MoveQuestion { device: end("l"), held: held.clone() });
    let row = |sheet: &Sheet| sheet.rows()[1].1.clone();
    let mut sheet = Sheet::new(Case { question: question.clone(), ..Case::default() });
    let html = row(&sheet);
    assert!(html.contains("What should play there?"), "{html}");
    assert!(html.contains("Moves there from this browser. Replaces Night Bus and its queue."), "{html}");
    assert!(html.contains("Already there."), "{html}");
    let choices = html.split_once("-question").expect("the question is open").1;
    assert_eq!(choices.matches("<button").count(), 2);

    later(600);
    sheet.press_after(r#"-question""#);
    let agreed = DeviceAct::MoveTo { device_id: "l".into(), replaces: Some(gives_way(&held)) };
    assert_eq!(done(), [format!("{agreed:?}")]);

    let mut sheet = Sheet::new(Case { question: question.clone(), ..Case::default() });
    let html = sheet.html();
    let shown = html.find("data-open").expect("the question is open");
    let there = html[shown..].find("Already there.").unwrap() + shown;
    later(600);
    sheet.press_nth(html[..there].matches("<button").count() - 1);
    assert_eq!(done(), [format!("{:?}", DeviceAct::Control(Some("l".into())))]);

    let mut sheet = Sheet::new(Case { question, ..Case::default() });
    later(600);
    sheet.press_after(r#"data-device="l""#);
    assert!(done().is_empty(), "a second tap on the row takes the question back");
    assert!(!row(&sheet).contains("What should play there?"));
}

#[test]
fn the_way_back_takes_the_place_of_the_device_that_plays() {
    let mut sheet = Sheet::new(Case::default());
    sheet.show(|case| case.elsewhere = Some(kitchen(true, false)));
    assert_eq!(sheet.ids(), ["here", "l", "b"]);
    let html = sheet.html();
    assert!(html.contains("Playing on Kitchen"), "{html}");
    assert!(sheet.rows()[0].1.contains("This browser"), "{html}");
    sheet.show(|case| case.elsewhere = None);
    assert_eq!(sheet.ids(), ["k", "l", "b"]);
    // Opened while another device plays, this device comes first.
    let sheet = Sheet::new(Case { elsewhere: Some(kitchen(true, false)), ..Case::default() });
    assert_eq!(sheet.ids(), ["here", "l", "b"]);
}

#[test]
fn there_is_always_a_way_back_also_without_a_connection() {
    for (status, says) in [
        (ConnectHubStatus::Unavailable, "Devices can’t be reached"),
        (ConnectHubStatus::Connecting, "Looking for devices…"),
        (ConnectHubStatus::Connected, "No other device is online"),
    ] {
        let elsewhere = Some(kitchen(true, true));
        let mut sheet = Sheet::new(Case { elsewhere, status, devices: Vec::new(), ..Case::default() });
        let html = sheet.html();
        assert!(html.contains(says), "{html}");
        assert!(html.contains("Reconnecting"), "{html}");
        assert_eq!(sheet.ids(), ["here"]);
        sheet.press_after(r#"data-device="here""#);
        assert_eq!(done(), [format!("{:?}", DeviceAct::move_to("here"))]);
    }
    let mut sheet = Sheet::new(Case {
        devices: Vec::new(),
        status: ConnectHubStatus::Unavailable,
        ..Case::default()
    });
    assert!(sheet.html().contains("Your music keeps playing here."));
    assert!(sheet.ids().is_empty());
    sheet.press_on("Service status");
    assert_eq!(done(), ["close", "status"], "the page is not opened behind Devices");
    let mut sheet = Sheet::new(Case { devices: Vec::new(), offline: true, ..Case::default() });
    let html = sheet.html();
    assert!(html.contains("Offline only") && !html.contains("Service status"), "{html}");
    sheet.press_on("Go online</button>");
    assert_eq!(done(), ["go online"]);
}

#[test]
fn a_row_of_a_device_that_leaves_stays_and_does_nothing() {
    let mut sheet = Sheet::new(Case::default());
    sheet.show(|case| case.devices.retain(|device| device.device_id != "k"));
    assert_eq!(sheet.ids(), ["k", "l", "b"], "nothing below it moves");
    assert!(sheet.rows()[0].1.contains("No longer online"));
    sheet.press_after(r#"data-device="k""#);
    assert!(done().is_empty());
}

#[tokio::test]
async fn while_the_music_is_on_its_way_no_other_device_can_be_chosen() {
    let mut sheet = Sheet::new(Case { sent: Some(("k", false)), ..Case::default() });
    let html = sheet.html();
    assert!(html.contains("Moving to Kitchen…") && html.contains("beet-seam-light"), "{html}");
    let rows = sheet.rows();
    assert!(rows[0].1.contains(r#"aria-busy="true""#), "{}", rows[0].1);
    assert!(rows.iter().all(|(_, row)| row.contains(r#"aria-disabled="true""#)));
    sheet.press_after(r#"data-device="l""#);
    assert!(done().is_empty());
}

#[tokio::test]
async fn without_an_answer_the_listener_decides_where_it_plays() {
    let open = |to| Case { sent: Some((to, true)), ..Case::default() };
    let sheet = Sheet::new(open("k"));
    let html = sheet.html();
    assert!(html.contains("Kitchen did not answer"), "{html}");
    assert!(html.contains("Paused on this browser at 01:44"), "{html}");
    let press = |to: &'static str, words: &str| {
        let mut sheet = Sheet::new(open(to));
        sheet.press_on(words);
        done()
    };
    assert_eq!(press("k", ">Play here<"), [format!("{:?}", DeviceAct::Stay)]);
    assert_eq!(press("k", ">Try again<"), [format!("{:?}", DeviceAct::Again)]);
    // It cannot be asked again while it is gone.
    let gone = Sheet::new(open("cellar")).html();
    assert!(gone.contains(">Play here<") && !gone.contains(">Try again<"), "{gone}");
    let back = Sheet::new(Case { elsewhere: Some(kitchen(false, false)), ..open("here") }).html();
    assert!(back.contains(r#"text-[13px]">Play on Kitchen<"#), "{back}");
}

#[test]
fn escape_ends_the_renaming_first_and_then_closes_devices_alone() {
    let mut sheet = Sheet::new(Case::default());
    let room = |sheet: &Sheet| dioxus_ssr::render(&sheet.dom).matches("min-w-0 invisible").count();
    let before = room(&sheet);
    sheet.press_on("Rename this device");
    assert!(sheet.html().contains("<input"), "{}", sheet.html());
    assert!(room(&sheet) > before, "the card keeps its height");
    sheet.escape();
    assert!(done().is_empty(), "Devices stays open");
    assert!(!sheet.html().contains("<input"));
    sheet.escape();
    assert_eq!(done(), ["close"]);
}

/// The two answers of the open question.
fn answers(sheet: &Sheet) -> String {
    sheet.html().split_once("-question").expect("the question is open").1.to_string()
}

#[test]
fn a_press_that_was_meant_for_something_else_does_nothing() {
    let mut sheet = Sheet::new(Case::default());
    sheet.press_after(r#"data-device="l""#);
    assert_eq!(done().len(), 1);
    // The question has opened where the finger still is.
    sheet.press_after(r#"-question""#);
    sheet.press_after(r#"data-device="b""#);
    assert!(done().is_empty(), "one press counts for the whole list");
    later(600);
    sheet.press_after(r#"data-device="b""#);
    assert_eq!(done(), [format!("{:?}", DeviceAct::move_to("b"))]);
    // It closed the other question, and the rows under that one went up.
    sheet.press_after(r#"data-device="k""#);
    assert!(done().is_empty());

    let mut sheet = Sheet::new(Case::default());
    later(10_000);
    sheet.show(|case| case.elsewhere = Some(kitchen(true, false)));
    sheet.press_after(r#"data-device="here""#);
    assert!(done().is_empty(), "Kitchen stood there a moment ago");
    later(600);
    sheet.press_after(r#"data-device="here""#);
    assert_eq!(done(), [format!("{:?}", DeviceAct::move_to("here"))]);
}

#[test]
fn a_press_on_a_row_that_is_off_counts_as_the_last_one() {
    let mut sheet = Sheet::new(Case::default());
    sheet.show(|case| case.devices.retain(|device| device.device_id != "k"));
    later(600);
    sheet.press_after(r#"data-device="k""#);
    sheet.press_after(r#"data-device="b""#);
    assert!(done().is_empty());
    later(600);
    sheet.press_after(r#"data-device="b""#);
    assert_eq!(done().len(), 1, "a press of its own counts");
}

#[test]
fn a_new_device_takes_nobodys_press_away() {
    let mut sheet = Sheet::new(Case::default());
    sheet.show(|case| case.devices.push(device("n", "Attic", None)));
    sheet.press_after(r#"data-device="k""#);
    assert_eq!(done().len(), 1, "it came to the end of the list");

    let mut sheet = Sheet::new(Case { devices: Vec::new(), ..Case::default() });
    later(600);
    sheet.show(|case| case.devices = Case::default().devices);
    sheet.press_after(r#"data-device="k""#);
    assert!(done().is_empty(), "Service status could have been there");
}

#[test]
fn a_question_stays_open_when_its_device_leaves() {
    let question = Some(MoveQuestion { device: end("l"), held: holds("s9", "Night Bus", false) });
    let mut sheet = Sheet::new(Case { question, ..Case::default() });
    sheet.show(|case| case.devices.retain(|device| device.device_id != "l"));
    later(600);
    assert!(sheet.rows()[1].1.contains("No longer online"), "{}", sheet.rows()[1].1);
    assert_eq!(answers(&sheet).split("</li>").next().unwrap().matches(r#"aria-disabled="true""#).count(), 2);
    sheet.press_after(r#"-question""#);
    assert!(done().is_empty());
    later(600);
    sheet.show(|case| case.devices = Case::default().devices);
    assert!(!answers(&sheet).contains(r#"aria-disabled="true""#), "it came back");
    sheet.show(|case| case.devices.retain(|device| device.device_id != "l"));
    later(600);
    sheet.press_after(r#"data-device="l""#);
    assert!(!sheet.html().contains("-question"), "the listener closes it");
    assert_eq!(sheet.ids(), ["k", "l", "b"]);
}

#[test]
fn a_device_that_was_away_when_devices_opened_has_a_row_when_its_control_ends() {
    let mut case = Case { elsewhere: Some(kitchen(true, true)), ..Case::default() };
    case.devices.retain(|device| device.device_id != "k");
    let mut sheet = Sheet::new(case);
    assert_eq!(sheet.ids(), ["here", "l", "b"]);
    sheet.show(|case| case.elsewhere = None);
    assert_eq!(sheet.ids(), ["k", "l", "b"], "nothing moves up");
    assert!(sheet.rows()[0].1.contains("No longer online"));
}

#[test]
fn without_a_connection_no_other_device_is_said_to_be_gone() {
    let question = Some(MoveQuestion { device: end("l"), held: holds("s9", "Night Bus", false) });
    for (status, offline, says) in [
        (ConnectHubStatus::Connecting, false, "Looking for devices…"),
        (ConnectHubStatus::Connected, false, "Looking for devices…"),
        (ConnectHubStatus::Unavailable, false, "Devices can’t be reached"),
        (ConnectHubStatus::Unavailable, true, "Offline only"),
    ] {
        let mut sheet = Sheet::new(Case { question: question.clone(), offline, ..Case::default() });
        sheet.show(|case| (case.devices, case.status) = (Vec::new(), status));
        let html = sheet.html();
        let (over, rows) = html.split_once("data-device=").unwrap();
        assert!(!html.contains("No longer online"), "{html}");
        assert!(over.contains("data-no-connection") && over.contains(says), "{over}");
        assert!(!rows.contains(says), "said once: {rows}");
        assert!(rows.contains("Paused · Signal Path") && rows.contains("-question"), "{rows}");
        assert_eq!(sheet.ids(), ["k", "l", "b"]);
        later(600);
        for place in [r#"data-device="b""#, r#"-question""#] {
            sheet.press_after(place);
            later(600);
        }
        assert!(done().is_empty(), "nothing can be reached");
        assert_eq!(over.contains("Service status"), says == "Devices can’t be reached");
    }
}

#[test]
fn bringing_music_to_a_device_with_its_own_asks_under_the_card() {
    let own = holds("s1", "Signal Path", false);
    let question = Some(MoveQuestion { device: end("here"), held: own.clone() });
    let mut case = Case { question, playing: false, ..Case::default() };
    case.devices[0].snapshot = Some(holds("s7", "Paper Lanterns", true));
    case.devices[0].is_active = true;
    let mut sheet = Sheet::new(case.clone());
    assert_eq!(sheet.ids(), ["here", "k", "l", "b"]);
    let html = answers(&sheet);
    assert!(sheet.html().contains("What should play here?"));
    assert!(html.contains("Moves here from Kitchen. Replaces Signal Path and its queue."), "{html}");
    assert!(html.contains("Paper Lanterns") && html.contains("Kitchen keeps playing without you."), "{html}");
    later(600);
    sheet.press_after(r#"-question""#);
    let agreed = DeviceAct::MoveTo { device_id: "here".into(), replaces: Some(gives_way(&own)) };
    assert_eq!(done()[0], format!("{agreed:?}"));

    let mut sheet = Sheet::new(case);
    sheet.show(|case| case.devices.retain(|device| device.device_id != "k"));
    let html = answers(&sheet);
    assert!(html.contains("Kitchen · No longer online"), "{html}");
    later(600);
    sheet.press_after(r#"-question""#);
    assert!(done().is_empty());
    later(600);
    sheet.press_after(r#"data-device="here""#);
    assert_eq!(sheet.ids(), ["k", "l", "b"]);
}

#[test]
fn a_press_on_a_device_ends_the_renaming() {
    let mut sheet = Sheet::new(Case::default());
    sheet.press_on("Rename this device");
    assert!(sheet.html().contains("<input"));
    later(600);
    sheet.press_after(r#"data-device="k""#);
    assert!(!sheet.html().contains("<input"));
}

#[tokio::test]
async fn the_card_has_room_from_the_start_for_everything_about_its_device() {
    let mut there = kitchen(true, false);
    there.name = "Chrome on Windows".into();
    let sheet = Sheet::new(Case { elsewhere: Some(there), devices: Vec::new(), ..Case::default() });
    let html = dioxus_ssr::render(&sheet.dom);
    for line in [
        "Reconnecting to Chrome on Windows…",
        "Paused on Chrome on Windows for a moment",
        "Chrome on Windows did not answer",
        "Nothing playing on Chrome on Windows",
        "Nothing playing here",
    ] {
        assert!(html.contains(&format!(">{line}<")), "{line} in {html}");
    }
}

#[test]
fn a_long_name_gives_way_before_its_number_in_the_rows() {
    let name = "Samsung Internet on Android";
    let devices = vec![device("a", name, None), device("b", name, None), device("here", "Studio tab", None)];
    let sheet = Sheet::new(Case { devices, ..Case::default() });
    let rows: Vec<String> = sheet.rows().into_iter().map(|(_, row)| row).collect();
    let cut = r#"<span class="min-w-0 truncate">Samsung Internet on Android</span>"#;
    let number = r#"<span class="shrink-0 whitespace-pre"> (2)</span>"#;
    assert!(rows[0].contains(cut) && !rows[0].contains("whitespace-pre"), "{}", rows[0]);
    assert!(rows[1].contains(&format!("{cut}{number}")), "{}", rows[1]);
}

#[tokio::test]
async fn equal_names_keep_their_number_in_every_sentence() {
    let mut case = Case { sent: Some(("here", true)), elsewhere: Some(kitchen(false, false)), ..Case::default() };
    case.devices.insert(0, device("a", "Kitchen", None));
    let html = Sheet::new(case).html();
    assert!(html.contains(r#"title="Play on Kitchen (2)""#), "{html}");
    assert!(html.contains("Kitchen (2) did not answer"), "{html}");
}

#[tokio::test(start_paused = true)]
async fn returning_to_connect_can_restore_sharing_but_never_reopens_a_remote() {
    fn supported(case: Case) -> Element {
        use_context_provider(members::tests::player_without_access);
        app(case)
    }

    let offline = Case { devices: vec![], status: ConnectHubStatus::Unavailable, ..Case::default() };
    let mut dom = VirtualDom::new_with_props(supported, offline.clone());
    dom.rebuild_in_place();
    testing::settle(&mut dom);
    let mut sheet = Sheet { dom };
    assert!(!sheet.html().contains("Share controls"));
    sheet.show(|case| *case = Case::default());
    assert!(sheet.html().contains("Share controls"));
    sheet.press_on("Alex");
    assert!(sheet.html().contains("Signals"));
    sheet.show(|case| *case = offline);
    assert!(!sheet.html().contains("Signals"));
    sheet.show(|case| *case = Case::default());
    assert!(sheet.html().contains("Shared player unavailable"));
    assert!(!sheet.html().contains("Signals"));
    sheet.escape();
    assert!(sheet.html().contains("Shared with you"));
}
