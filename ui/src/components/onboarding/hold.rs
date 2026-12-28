//! One rule for when the guide may leave, for the website and the desktop app. The Android app
//! has the same one in its `GuideHold`.

use super::{assistant::AssistantDraft, disk::DiskDraft, playlist_link::FIELD, StartingWay};
use dioxus::prelude::*;

/// How long the guide counts as in use after the last touch, key or movement in it.
const IN_USE_MS: u32 = 1_500;
/// How long an import may take to bring the songs back before the guide has the place again.
const SETTLE_MS: u32 = 3_000;

/// The element the guide stands in. It is on the page without the guide too, because what takes
/// the place of the guide is found behind it.
pub const GUIDE_PLACE: &str = "first-songs-place";
pub(super) const GUIDE: &str = "first-songs";
pub(super) const GUIDE_TITLE: &str = "first-songs-title";

/// What became of the music the page has seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Music {
    There,
    /// The guide has not been on the page since.
    JustGone,
    Forgotten,
}

/// Whether the guide is in use is asked of what is in it now: the focus, a touch a moment ago, a
/// link or the path of a folder in its field. Then it stays, whatever the library does.
#[derive(Clone, Copy, PartialEq)]
pub struct GuideHold {
    link: Signal<String>,
    pub(super) search: Signal<String>,
    pub(super) chosen: Signal<Option<StartingWay>>,
    pub(super) disk: DiskDraft,
    pub(super) assistant: AssistantDraft,
    folded: Signal<bool>,
    focused: Signal<bool>,
    touched: Signal<bool>,
    uses: Signal<u64>,
    /// The listener did not put the focus where it is: the songs were asked for and a closed window
    /// gave it back, or the button that had it went away. Such a focus is no use of the guide.
    unasked: Signal<bool>,
    stands: CopyValue<bool>,
    music: CopyValue<Music>,
    /// Draws the page again after a change that only `stands` and `music` know.
    turn: Signal<u64>,
}

impl GuideHold {
    /// `link` is the one the guide shows. `folded` tells whether the listener skipped the guide
    /// before.
    pub fn use_new(link: Signal<String>, folded: impl FnOnce() -> bool) -> Self {
        Self {
            link,
            search: use_signal(String::new),
            chosen: use_signal(|| None),
            disk: DiskDraft::use_new(),
            assistant: AssistantDraft::use_new(),
            folded: use_signal(folded),
            focused: use_signal(|| false),
            touched: use_signal(|| false),
            uses: use_signal(|| 0),
            unasked: use_signal(|| false),
            stands: use_hook(|| CopyValue::new(false)),
            music: use_hook(|| CopyValue::new(Music::Forgotten)),
            turn: use_signal(|| 0),
        }
    }

    /// Whether the guide has the place below the title of Home. `has_songs` is `None` while the
    /// library is read, and when that failed.
    pub fn stands(mut self, has_songs: Option<bool>) -> bool {
        let _ = (self.turn)();
        let stood = *self.stands.peek();
        let stands = has_songs == Some(false) || (stood && self.in_use());
        let music = *self.music.peek();
        match has_songs {
            Some(true) => self.music.set(Music::There),
            Some(false) if music == Music::There && stood => self.music.set(Music::Forgotten),
            Some(false) if music == Music::There => self.music.set(Music::JustGone),
            _ => {}
        }
        self.stands.set(stands);
        if stands && has_songs != Some(false) && self.focus_counts() {
            self.ask_after_focus();
        }
        if stood && !stands {
            self.pass_focus_on();
        }
        stands
    }

    /// Whether grey bars stand for the guide for a moment: `arriving` songs may take its place
    /// right away, because there was music just now.
    pub fn settles(mut self, arriving: bool) -> bool {
        let _ = (self.turn)();
        if *self.music.peek() != Music::JustGone {
            return false;
        }
        if !arriving {
            self.music.set(Music::Forgotten);
        }
        arriving
    }

    fn settle_no_longer(mut self) {
        if *self.music.peek() == Music::JustGone {
            self.music.set(Music::Forgotten);
            self.turn += 1;
        }
    }

    /// Only the title row and Search are left of the guide.
    pub fn is_folded(self) -> bool {
        (self.folded)()
    }

    pub fn fold(mut self, folded: bool) {
        self.folded.set(folded);
    }

    /// The listener sends the guide away from above the music.
    pub fn leave(mut self) {
        self.stands.set(false);
        self.turn += 1;
        self.pass_focus_on();
    }

    /// The songs of the link `sent` were asked for. The answer can come when the page or the
    /// account is gone.
    pub fn imported(mut self, sent: &str) {
        if self.link.try_peek().is_ok_and(|now| now.trim() == sent) {
            if let Ok(mut link) = self.link.try_write() {
                link.clear();
            }
        }
        self.release_focus();
    }

    /// Returning focus from the scan dialog should not hide the first playable album.
    pub fn release_focus(mut self) {
        if let Ok(mut unasked) = self.unasked.try_write() {
            *unasked = true;
        }
    }

    fn in_use(self) -> bool {
        let typed = || !self.link.read().trim().is_empty() || !self.search.read().trim().is_empty() || self.disk.has_path();
        (self.touched)() || self.focus_counts() || (!(self.folded)() && typed())
    }

    fn focus_counts(self) -> bool {
        (self.focused)() && !(self.unasked)()
    }

    /// A press, a key or a word in the guide.
    pub(super) fn act(mut self) {
        if *self.unasked.peek() {
            self.unasked.set(false);
        }
        self.touch();
    }

    pub(super) fn touch(mut self) {
        self.uses += 1;
        if *self.touched.peek() {
            return;
        }
        self.touched.set(true);
        self.on_the_page(async move {
            loop {
                let seen = *self.uses.peek();
                crate::sleep_ms(IN_USE_MS).await;
                if *self.uses.peek() == seen {
                    break;
                }
            }
            self.touched.set(false);
        });
    }

    pub(super) fn focus_in(mut self) {
        if !*self.focused.peek() {
            self.focused.set(true);
        }
    }

    pub(super) fn focus_out(mut self) {
        self.focused.set(false);
        self.touch();
        // Another window takes the focus from this one, not from the field.
        self.on_the_page(async move {
            if focus_is_in_guide().await == Some(true) {
                self.focus_in();
            }
        });
    }

    /// A browser says nothing when it takes the focused element off the page, so the focus is
    /// looked for before it alone keeps the guide above the music.
    fn ask_after_focus(mut self) {
        self.on_the_page(async move {
            if focus_is_in_guide().await == Some(false) && *self.focused.peek() {
                self.focused.set(false);
                self.touch();
            }
        });
    }

    /// Watches what the guide shows. The focus of an element that goes away is handed to the link
    /// field, or else to the title.
    pub(super) fn watch_focus(mut self) {
        spawn(async move {
            let mut lost = dioxus::document::eval(&format!(
                r#"
                const guide = document.getElementById("{GUIDE}");
                if (!guide) return;
                let held = guide.contains(document.activeElement) ? document.activeElement : null;
                guide.addEventListener("focusin", (event) => held = event.target);
                guide.addEventListener("focusout", ({{ target }}) => setTimeout(() => {{
                    if (held === target && target.isConnected && !guide.contains(document.activeElement)) held = null;
                }}));
                new MutationObserver(() => {{
                    if (!guide.isConnected || !held || held.isConnected) return;
                    held = null;
                    if (document.activeElement && document.activeElement !== document.body) return;
                    dioxus.send(true);
                    (document.getElementById("{FIELD}") || document.getElementById("{GUIDE_TITLE}"))?.focus();
                }}).observe(guide, {{ childList: true, subtree: true }});
                await new Promise(() => {{}});
                "#
            ));
            while lost.recv::<bool>().await.is_ok() {
                self.unasked.set(true);
                self.touch();
            }
        });
    }

    /// A browser says nothing when it takes the focused element off the page.
    pub(super) fn hidden(mut self) {
        if let Ok(mut focused) = self.focused.try_write() {
            *focused = false;
        }
    }

    /// Focus must not fall to the top of the page with the guide.
    fn pass_focus_on(mut self) {
        if !*self.focused.peek() {
            return;
        }
        self.on_the_page(async move {
            self.focused.set(false);
            dioxus::document::eval(&format!(
                r#"
                let frames = 60;
                const pass = () => {{
                    if (document.getElementById("{GUIDE}")) {{
                        if (frames--) requestAnimationFrame(pass);
                        return;
                    }}
                    if (document.activeElement && document.activeElement !== document.body) return;
                    const place = document.getElementById("{GUIDE_PLACE}");
                    const title = [...document.querySelectorAll("main :is(h2, h3)")].find((heading) =>
                        place && place.compareDocumentPosition(heading) & Node.DOCUMENT_POSITION_FOLLOWING);
                    if (!title) return;
                    title.tabIndex = -1;
                    title.focus();
                }};
                pass();
                "#
            ));
        });
    }

    /// Runs `work` for the page that keeps the hold: the guide can go before it is over.
    fn on_the_page(self, work: impl std::future::Future<Output = ()> + 'static) {
        dioxus::core::Runtime::current().in_scope(self.touched.origin_scope(), || spawn(work));
    }
}

/// `None` when the page does not answer.
async fn focus_is_in_guide() -> Option<bool> {
    let here = dioxus::document::eval(&format!(
        r#"return !!document.getElementById("{GUIDE}")?.contains(document.activeElement);"#
    ));
    here.join().await.ok()
}

/// Stands for the guide while it settles, for a few seconds at most.
#[component]
pub fn GuideSettling(hold: GuideHold, children: Element) -> Element {
    use_future(move || async move {
        crate::sleep_ms(SETTLE_MS).await;
        hold.settle_no_longer();
    });
    children
}
