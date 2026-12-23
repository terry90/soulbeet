//! The playlist imports of the account, for the Activity page.

use api::PlaylistImportDecision;
use dioxus::prelude::*;
use shared::download::ImportChoice;
use soulbeet_i18n::use_i18n;
use ui::{import_refusal, source_refusal, transfer_refusal, PlaylistAnswer, PlaylistRequests};

use crate::auth::use_auth;

/// Asks the server of the page.
pub fn use_playlist_requests() -> PlaylistRequests {
    let t = use_i18n();
    let auth = use_auth();
    PlaylistRequests {
        list: use_callback(move |()| -> PlaylistAnswer<_> {
            Box::pin(async move {
                (auth.call(api::list_import_jobs()).await).map_err(|e| transfer_refusal(&e, t))
            })
        }),
        load_choices: use_callback(move |job: String| -> PlaylistAnswer<_> {
            Box::pin(async move {
                (auth.call(api::playlist_import_choices(job)).await)
                    .map_err(|e| transfer_refusal(&e, t))
            })
        }),
        import: use_callback(
            move |(job, choice): (String, ImportChoice)| -> PlaylistAnswer<_> {
                Box::pin(async move {
                    let decision = PlaylistImportDecision::Import(choice.clone());
                    let answer = auth.call(api::decide_playlist_import(job, decision)).await;
                    (answer.map(|_| ())).map_err(|e| import_refusal(&e, &choice, t))
                })
            },
        ),
        pick_source: use_callback(
            move |(job, place): (String, Option<usize>)| -> PlaylistAnswer<_> {
                Box::pin(async move {
                    (auth.call(api::resolve_import_job_choice(job, place)).await)
                        .map_err(|e| source_refusal(&e, t))
                })
            },
        ),
        retry: use_callback(move |job: String| -> PlaylistAnswer<_> {
            Box::pin(async move {
                (auth.call(api::retry_import_job(job)).await).map_err(|e| transfer_refusal(&e, t))
            })
        }),
        remove: use_callback(move |job: String| -> PlaylistAnswer<_> {
            Box::pin(async move {
                let answer = auth.call(api::dismiss_import_job(job)).await;
                (answer.map(|_| ())).map_err(|e| transfer_refusal(&e, t))
            })
        }),
        clear: use_callback(move |()| -> PlaylistAnswer<_> {
            Box::pin(async move {
                (auth.call(api::clear_finished_import_jobs()).await)
                    .map_err(|e| transfer_refusal(&e, t))
            })
        }),
    }
}
