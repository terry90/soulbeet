//! A link to shared music, `/shared/:batch_id?:..query`. It opens the songs over the page and leaves
//! what plays alone.

use std::fmt::{self, Display, Formatter};

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;
use ui::IconLoader;

use crate::web_player::use_studio;
use crate::Route;

/// URL query parameters for `#[route("/shared/:batch_id?:..query")]`.
///
/// Mirrors [`crate::views::ShareCaptureQuery`] so Dioxus 0.7's single percent-decoding
/// pass and `AuthGuard` -> `/login/return?return_to=...` round-trips preserve `?notif=...`
/// cleanly without mangling or stripping query parameters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SharedBatchQuery {
    pub notif: Option<String>,
}

impl SharedBatchQuery {
    fn encode_component(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        for b in raw.as_bytes() {
            if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'.' | b'_' | b'~') {
                out.push(*b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }
}

impl From<&str> for SharedBatchQuery {
    fn from(decoded_query: &str) -> Self {
        if decoded_query.trim().is_empty() {
            return Self::default();
        }
        let mut notif: Option<String> = None;
        for seg in decoded_query.split('&') {
            if let Some(rest) = seg.strip_prefix("notif=") {
                let trimmed = rest.trim();
                if !trimmed.is_empty() {
                    notif = Some(trimmed.to_string());
                }
            }
        }
        Self { notif }
    }
}

impl Display for SharedBatchQuery {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if let Some(notif) = self
            .notif
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            write!(f, "notif={}", Self::encode_component(notif))?;
        }
        Ok(())
    }
}

/// Deep-link landing route for `/shared/:batch_id?:..query`.
///
/// Opens the songs immediately and goes on to Home, without disturbing what plays.
#[component]
pub fn SharedBatchPage(batch_id: String, query: SharedBatchQuery) -> Element {
    let t = use_i18n();
    let mut studio = use_studio();
    let nav = use_navigator();

    use_effect(use_reactive((&batch_id, &query), move |(bid, q)| {
        if !bid.trim().is_empty() {
            studio.open_shared_batch(bid, q.notif, None);
        }
        nav.replace(Route::HomePage {});
    }));

    rsx! {
        div { class: "py-16 flex items-center justify-center gap-2.5 text-[13px] text-beet-text-secondary",
            IconLoader { size: 16, class: "text-beet-accent-text animate-spin".to_string() }
            span { "{t.share_opening()}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_batch_query_round_trips_and_handles_empty() {
        assert_eq!(SharedBatchQuery::from(""), SharedBatchQuery { notif: None });
        assert_eq!(SharedBatchQuery::default().to_string(), "");

        let parsed = SharedBatchQuery::from("notif=notif_abc-123");
        assert_eq!(
            parsed,
            SharedBatchQuery {
                notif: Some("notif_abc-123".into()),
            }
        );
        assert_eq!(parsed.to_string(), "notif=notif_abc-123");

        let parsed_multi = SharedBatchQuery::from("foo=bar&notif=n-42&baz=1");
        assert_eq!(parsed_multi.notif.as_deref(), Some("n-42"));
    }
}
