//! The library imports of the account, for the badge of the window and the tab of the Activity
//! page.

use std::future::Future;
use std::pin::Pin;

use client_core::{ImportRequestRefused, LibraryImportsClient};
use dioxus::core::Task;
use dioxus::prelude::*;
use shared::download::ImportChoice;
use shared::import_card::{ImportControl, ImportRefusal, OpenKind};
use shared::import_list::ImportsView;
use shared::library_import::{LibraryImportBatch, LibraryImportMode, LibraryScanPreview};
use ui::{
    friendly_failure_message, import_refusal_text, use_held_ms, use_player, ImportHandlers,
    ImportWindowRequests, Translator,
};

use crate::desktop_state::use_desktop_studio;

type Answer<T> = Pin<Box<dyn Future<Output = Result<T, String>>>>;

#[derive(Clone, Copy, PartialEq)]
pub struct DesktopImports {
    client: Signal<Option<LibraryImportsClient>>,
    view: Signal<ImportsView>,
    // Whoever shows only these is not drawn again with every file.
    open_songs: Memo<usize>,
    unfinished: Memo<usize>,
    is_running: Memo<bool>,
}

/// Follows the imports for as long as the window is there.
pub fn use_library_imports_provider() -> DesktopImports {
    let studio = use_desktop_studio();
    let player = use_player();
    let mut client = use_signal(|| None);
    let mut view = use_signal(ImportsView::default);
    let mut follower = use_signal(|| None::<Task>);
    use_effect(move || {
        let imports = (studio.core.read().as_ref()).map(|core| core.library_imports().clone());
        if let Some(task) = follower.take() {
            task.cancel();
        }
        view.set(
            imports
                .as_ref()
                .map(LibraryImportsClient::view)
                .unwrap_or_default(),
        );
        let views = imports.as_ref().map(LibraryImportsClient::subscribe);
        client.set(imports);
        let Some(mut views) = views else {
            return;
        };
        follower.set(Some(spawn(async move {
            while views.changed().await.is_ok() {
                let now = views.borrow_and_update().clone();
                view.set(now);
            }
        })));
    });
    let is_listed = use_memo(move || studio.has_soulbeet_server() && !player.offline_only());
    let open_songs = use_memo(move || match is_listed() {
        true => view.read().open_songs as usize,
        false => 0,
    });
    let unfinished = use_memo(move || match is_listed() {
        true => view.read().unfinished(),
        false => 0,
    });
    let is_running = use_memo(move || is_listed() && view.read().is_running());
    use_context_provider(|| DesktopImports {
        client,
        view,
        open_songs,
        unfinished,
        is_running,
    })
}

impl DesktopImports {
    pub fn view(self) -> ReadSignal<ImportsView> {
        self.view.into()
    }

    /// How many songs of all imports need their listener.
    pub fn open_songs(self) -> usize {
        (self.open_songs)()
    }

    /// How many imports are not over.
    pub fn unfinished(self) -> usize {
        (self.unfinished)()
    }

    /// Whether one brings songs right now.
    pub fn is_running(self) -> bool {
        (self.is_running)()
    }

    /// Whether the cards are in sight, also for a server that is connected later.
    pub fn show(self, is_shown: bool) {
        if let Some(imports) = self.client.read().as_ref() {
            imports.show(is_shown);
        }
    }

    fn tell(self, what: impl FnOnce(&LibraryImportsClient)) {
        if let Some(imports) = self.client.peek().as_ref() {
            what(imports);
        }
    }

    /// Asks the server. Resolves to why it refused, if it did.
    fn ask<F>(self, t: Translator, ask: impl FnOnce(LibraryImportsClient) -> F) -> Answer<()>
    where
        F: Future<Output = Result<(), ImportRefusal>> + 'static,
    {
        let answer = self.client.peek().clone().map(ask);
        Box::pin(async move {
            match answer {
                Some(answer) => {
                    (answer.await).map_err(|refusal| import_refusal_text(t, refusal).to_string())
                }
                None => Err(t.errors_server_unreachable().to_string()),
            }
        })
    }

    pub fn use_handlers(self, t: Translator) -> ImportHandlers {
        let held_ms = use_held_ms();
        ImportHandlers {
            refresh: use_callback(move |()| self.tell(LibraryImportsClient::refresh)),
            control: use_callback(move |(batch, control): (String, ImportControl)| {
                let held_ms = held_ms();
                self.ask(t, move |imports| async move {
                    imports.control(&batch, control, held_ms).await
                })
            }),
            import: use_callback(
                move |(batch, item, choice): (String, String, ImportChoice)| {
                    let held_ms = held_ms();
                    self.ask(t, move |imports| async move {
                        imports.import(&batch, &item, choice, held_ms).await
                    })
                },
            ),
            remove: use_callback(move |(batch, item): (String, String)| {
                let held_ms = held_ms();
                self.ask(t, move |imports| async move {
                    imports.remove(&batch, &item, held_ms).await
                })
            }),
            show_kind: use_callback(move |(batch, kind): (String, OpenKind)| {
                self.tell(|imports| imports.show_kind(&batch, kind));
            }),
            turn: use_callback(move |(batch, forward): (String, bool)| {
                self.tell(|imports| imports.turn(&batch, forward));
            }),
            read_again: use_callback(move |batch: String| {
                self.tell(|imports| imports.read_again(&batch));
            }),
            clock: use_callback(move |()| {
                (self.client.peek().as_ref()).map_or(0, LibraryImportsClient::now_ms)
            }),
        }
    }

    pub fn use_window(self, t: Translator) -> ImportWindowRequests {
        let unreachable = move || t.errors_server_unreachable().to_string();
        ImportWindowRequests {
            scan: use_callback(move |source| -> Answer<LibraryScanPreview> {
                let imports = self.client.peek().clone();
                Box::pin(async move {
                    let imports = imports.ok_or_else(unreachable)?;
                    (imports.scan(source).await).map_err(|refused| window_text(t, refused))
                })
            }),
            start: use_callback(
                move |(source, mode): (Option<String>, LibraryImportMode)| -> Answer<LibraryImportBatch> {
                    let imports = self.client.peek().clone();
                    Box::pin(async move {
                        let imports = imports.ok_or_else(unreachable)?;
                        (imports.start(source, mode).await)
                            .map_err(|refused| window_text(t, refused))
                    })
                },
            ),
        }
    }
}

/// Why a folder could not be looked at, or not be imported.
fn window_text(t: Translator, refused: ImportRequestRefused) -> String {
    let failure = refused.failure();
    match (ImportRefusal::from(refused), failure) {
        (ImportRefusal::Said(_), Some(failure)) => friendly_failure_message(&failure, t),
        (refusal, _) => import_refusal_text(t, refusal).to_string(),
    }
}
