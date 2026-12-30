use std::cell::RefCell;
use std::future::Future;
use std::path::PathBuf;
use std::rc::Rc;

use super::*;
use crate::audio_mpv::tests::write_silent_wav;

struct Clip {
    orders: Option<mpsc::UnboundedSender<Order>>,
    said: mpsc::UnboundedReceiver<ClipReport>,
}

impl Clip {
    async fn says(&mut self) -> Option<ClipReport> {
        tokio::time::timeout(Duration::from_secs(5), self.said.recv()).await.expect("in time")
    }

    async fn is_quiet(&mut self, ms: u64) {
        let said = tokio::time::timeout(Duration::from_millis(ms), self.said.recv()).await;
        assert!(said.is_err(), "{said:?}");
    }

    fn sound(&self) {
        self.orders.as_ref().unwrap().send(Order::Sound).unwrap();
    }
}

/// Plays silence of that length without an output of this computer, and gives what comes of it.
async fn with_clip<F: Future<Output = ()>>(seconds: u32, test: impl FnOnce(Clip) -> F) {
    with_clip_tapped(Instant::now(), seconds, test).await;
}

async fn with_clip_tapped<F: Future<Output = ()>>(at: Instant, seconds: u32, test: impl FnOnce(Clip) -> F) {
    let folder = tempfile::tempdir().unwrap();
    let path: PathBuf = folder.path().join("clip.wav");
    if seconds > 0 {
        write_silent_wav(&path, seconds);
    }
    let source = MpvPlaybackSource::LocalFile { path: path.display().to_string() };
    let options = MpvInitOptions { audio_output: Some("null".into()), ..Default::default() };
    let (orders, inbox) = mpsc::unbounded_channel();
    let (tell, said) = mpsc::unbounded_channel();
    let reports = Rc::new(RefCell::new(tell));
    let player = play(at, source, options, false, inbox, move |report| {
        let _ = reports.borrow().send(report);
    });
    tokio::join!(player, test(Clip { orders: Some(orders), said }));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clip_is_silent_until_it_may_sound_and_says_when_it_ends() {
    with_clip(1, |mut clip| async move {
        assert_eq!(clip.says().await, Some(ClipReport::Ready));
        clip.is_quiet(300).await;
        clip.sound();
        assert_eq!(clip.says().await, Some(ClipReport::Sounding));
        assert_eq!(clip.says().await, Some(ClipReport::Ended));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clip_that_is_stopped_says_nothing_more() {
    with_clip(20, |mut clip| async move {
        assert_eq!(clip.says().await, Some(ClipReport::Ready));
        clip.sound();
        assert_eq!(clip.says().await, Some(ClipReport::Sounding));
        clip.orders = None;
        assert_eq!(clip.says().await, None, "the player is gone");
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clip_that_may_sound_too_late_never_does() {
    with_clip(20, |mut clip| async move {
        assert_eq!(clip.says().await, Some(ClipReport::Ready));
        tokio::time::sleep(Duration::from_millis(CLIP_DEADLINE_MS)).await;
        clip.sound();
        clip.is_quiet(400).await;
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clip_that_is_ready_too_late_never_asks_for_the_silence_of_the_music() {
    let tapped = Instant::now() - Duration::from_millis(CLIP_DEADLINE_MS - OUTPUT_MS);
    with_clip_tapped(tapped, 20, |mut clip| async move {
        assert_eq!(clip.says().await, Some(ClipReport::Failed));
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_source_that_is_not_there_fails() {
    with_clip(0, |mut clip| async move {
        assert_eq!(clip.says().await, Some(ClipReport::Failed));
    })
    .await;
}
