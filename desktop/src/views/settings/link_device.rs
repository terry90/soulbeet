//! Settings > Account: a one-time code of the linked server signs in another device.

use std::future::Future;
use std::sync::Arc;

use client_core::error::{CoreError, CoreResult};
use client_core::{error_details, SoulbeetCore};
use dioxus::prelude::*;
use shared::handoff::{CreatePairingResponse, PairingStatusResponse};
use ui::{LinkDeviceModal, PairingAnswer, PairingFailure, PairingRequests, PairingServer};

use super::{DETAIL, DISCLOSURE, LABEL};
use crate::desktop_state::use_desktop_studio;

struct CorePairing(Option<Arc<SoulbeetCore>>);

impl CorePairing {
    fn ask<T: 'static, F>(&self, request: impl FnOnce(Arc<SoulbeetCore>) -> F) -> PairingAnswer<T>
    where
        F: Future<Output = CoreResult<T>> + 'static,
    {
        let asked = self.0.clone().map(request);
        Box::pin(async move {
            match asked {
                Some(answer) => answer.await.map_err(failure),
                None => Err(PairingFailure::Unreachable),
            }
        })
    }
}

impl PairingRequests for CorePairing {
    fn create(&self) -> PairingAnswer<CreatePairingResponse> {
        self.ask(|core| async move { core.create_pairing_code().await })
    }

    fn status(&self, id: String) -> PairingAnswer<PairingStatusResponse> {
        self.ask(|core| async move { core.pairing_status(&id).await })
    }

    fn revoke(&self, id: String) -> PairingAnswer<()> {
        self.ask(|core| async move { core.revoke_pairing_code(&id).await })
    }
}

fn failure(error: CoreError) -> PairingFailure {
    match error {
        CoreError::ServerHttp { status, body } => {
            PairingFailure::from_answer(status, error_details(&body).as_ref(), &body)
        }
        CoreError::Http(_) | CoreError::Offline(_) => PairingFailure::Unreachable,
        _ => PairingFailure::Other,
    }
}

#[component]
pub(super) fn LinkDeviceRow(offline: bool) -> Element {
    let t = ui::use_i18n();
    let studio = use_desktop_studio();
    let mut server = use_signal(|| None::<PairingServer>);
    let username = studio
        .current_username()
        .unwrap_or_else(|| t.settings_session_your_account().to_string());

    rsx! {
        div {
            button {
                id: "settings-link-device",
                class: "{DISCLOSURE} disabled:cursor-not-allowed disabled:hover:bg-transparent",
                aria_haspopup: "dialog",
                disabled: offline,
                onclick: move |_| {
                    let core = studio.core.peek().clone();
                    server.set(Some(PairingServer::new(CorePairing(core))));
                },
                ui::IconQrCode { size: 20, class: "text-beet-text-secondary" }
                span { class: "min-w-0 flex-1 space-y-1",
                    span { class: "block {LABEL}", "{t.settings_link_device_title()}" }
                    span { class: "block {DETAIL} [overflow-wrap:anywhere]",
                        if offline { "{t.settings_desktop_offline()}" }
                        else { "{t.settings_link_device_row_desc(&username)}" }
                    }
                }
                if !offline {
                    ui::IconChevronRight { size: 16, class: "shrink-0 text-beet-text-secondary".to_string() }
                }
            }
            if let Some(open) = server() {
                LinkDeviceModal {
                    server: open,
                    username,
                    address: studio.server.read().base_url.clone().unwrap_or_default(),
                    on_close: move |_| server.set(None),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_of_the_server_becomes_words_and_never_its_text() {
        let refused = |status, body: &str| {
            failure(CoreError::ServerHttp {
                status,
                body: body.into(),
            })
        };
        let wait = r#"{"message":"Too many","data":{"ServerError":{"message":"Too many",
            "code":429,"details":{"reason":"wait","seconds":42}}}}"#;
        assert_eq!(refused(429, wait), PairingFailure::TooMany { seconds: 42 });
        let old = "This account still has the default password. Choose a new one first.";
        assert_eq!(refused(403, old), PairingFailure::ChoosePassword);
        assert_eq!(refused(403, "<html>"), PairingFailure::Other);
        assert_eq!(refused(401, ""), PairingFailure::SignedOut);
        assert_eq!(refused(409, "no such code"), PairingFailure::Gone);
        assert_eq!(refused(502, "<html>"), PairingFailure::Other);
        let offline = CoreError::Offline("offline".into());
        assert_eq!(failure(offline), PairingFailure::Unreachable);
    }
}
