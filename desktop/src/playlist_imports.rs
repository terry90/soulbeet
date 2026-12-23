//! The playlist imports of the account, for the Activity page.

use client_core::PlaylistImportsClient;
use dioxus::prelude::*;
use shared::download::ImportChoice;
use ui::{use_i18n, PlaylistAnswer, PlaylistRequests};

use crate::desktop_state::{refusal_reason, use_desktop_studio};

/// Asks the server of the window.
pub fn use_playlist_requests() -> PlaylistRequests {
    let t = use_i18n();
    let studio = use_desktop_studio();
    let client = use_callback(move |()| -> Result<PlaylistImportsClient, String> {
        (studio.core.read().as_ref())
            .map(|core| core.playlist_imports().clone())
            .ok_or_else(|| t.errors_server_unreachable().to_string())
    });
    PlaylistRequests {
        list: use_callback(move |()| -> PlaylistAnswer<_> {
            let client = client.call(());
            Box::pin(async move { client?.list().await.map_err(|e| refusal_reason(t, &e)) })
        }),
        load_choices: use_callback(move |job: String| -> PlaylistAnswer<_> {
            let client = client.call(());
            Box::pin(
                async move { (client?.choices(&job).await).map_err(|e| refusal_reason(t, &e)) },
            )
        }),
        import: use_callback(
            move |(job, choice): (String, ImportChoice)| -> PlaylistAnswer<_> {
                let client = client.call(());
                Box::pin(async move {
                    (client?.import(&job, choice).await).map_err(|e| refusal_reason(t, &e))
                })
            },
        ),
        pick_source: use_callback(
            move |(job, place): (String, Option<usize>)| -> PlaylistAnswer<_> {
                let client = client.call(());
                Box::pin(async move {
                    (client?.pick_source(&job, place).await).map_err(|e| refusal_reason(t, &e))
                })
            },
        ),
        retry: use_callback(move |job: String| -> PlaylistAnswer<_> {
            let client = client.call(());
            Box::pin(async move { (client?.retry(&job).await).map_err(|e| refusal_reason(t, &e)) })
        }),
        remove: use_callback(move |job: String| -> PlaylistAnswer<_> {
            let client = client.call(());
            Box::pin(async move { (client?.remove(&job).await).map_err(|e| refusal_reason(t, &e)) })
        }),
        clear: use_callback(move |()| -> PlaylistAnswer<_> {
            let client = client.call(());
            Box::pin(async move { client?.clear().await.map_err(|e| refusal_reason(t, &e)) })
        }),
    }
}
