//! Shared Refined Midnight Studio stylesheet and bundled font assets for both the main
//! Desktop Studio window and the floating `360×110` always-on-top Mini-Player window.
//!
//! Uses `include_str!` for `web/assets/tailwind.css` and a cross-platform `use_asset_handler`
//! route (`/studio-fonts/...`) backed by `include_bytes!` so both windows always stay 100% in
//! sync with the workspace design system without duplicating binary font or CSS assets.

use dioxus::prelude::*;
use dioxus_desktop::use_asset_handler;
use dioxus_desktop::wry::http::{header, Response as HttpResponse, StatusCode};

const STUDIO_CSS: &str = include_str!("../../web/assets/tailwind.css");
const MIX_SLEEVE_ANIM_JS: &str = include_str!("../../web/assets/mix_sleeve_animations.js");
const SPACE_GROTESK_WOFF2: &[u8] =
    include_bytes!("../../web/assets/fonts/SpaceGrotesk-Variable.woff2");
const COMMIT_MONO_WOFF2: &[u8] =
    include_bytes!("../../web/assets/fonts/CommitMono-Variable.woff2");

#[component]
fn MixSleeveAnimationAsset() -> Element {
    use_asset_handler("studio-scripts", move |request, responder| {
        let path = request.uri().path();
        let resp = if path.ends_with("mix_sleeve_animations.js") {
            HttpResponse::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "application/javascript; charset=utf-8")
                .header(header::CACHE_CONTROL, "no-store")
                .body(MIX_SLEEVE_ANIM_JS.as_bytes().to_vec())
                .expect("valid script response")
        } else {
            HttpResponse::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Vec::new())
                .expect("valid 404 response")
        };
        responder.respond(resp);
    });

    rsx! {
        document::Script { src: "/studio-scripts/mix_sleeve_animations.js" }
    }
}

/// Mounts the Refined Midnight Studio stylesheet and bundled `Space Grotesk` + `Commit Mono`
/// variable fonts inside a desktop window document.
#[component]
pub fn StudioAssets(#[props(default = true)] include_mix_animations: bool) -> Element {
    use_asset_handler("studio-sleeves", move |request, responder| {
        let response = match ui::studio_sleeve(request.uri().path()) {
            Some(bytes) => HttpResponse::builder()
                .header(header::CONTENT_TYPE, "image/jpeg")
                .body(bytes.to_vec()),
            None => HttpResponse::builder().status(StatusCode::NOT_FOUND).body(Vec::new()),
        };
        responder.respond(response.expect("valid sleeve response"));
    });

    use_asset_handler("studio-fonts", move |request, responder| {
        let path = request.uri().path();
        let bytes = if path.ends_with("SpaceGrotesk-Variable.woff2") {
            Some(SPACE_GROTESK_WOFF2)
        } else if path.ends_with("CommitMono-Variable.woff2") {
            Some(COMMIT_MONO_WOFF2)
        } else {
            None
        };

        let resp = match bytes {
            Some(data) => HttpResponse::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "font/woff2")
                .header(header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                .body(data.to_vec())
                .expect("valid font response"),
            None => HttpResponse::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Vec::new())
                .expect("valid 404 response"),
        };
        responder.respond(resp);
    });

    rsx! {
        document::Style { "{STUDIO_CSS}" }
        if include_mix_animations {
            MixSleeveAnimationAsset {}
        }
        document::Style {
            "@font-face {{ font-family: \"Space Grotesk\"; src: url(\"/studio-fonts/SpaceGrotesk-Variable.woff2\") format(\"woff2\"); font-weight: 300 700; font-style: normal; font-display: swap; }}
            @font-face {{ font-family: \"Commit Mono\"; src: url(\"/studio-fonts/CommitMono-Variable.woff2\") format(\"woff2\"); font-weight: 200 700; font-style: normal; font-display: swap; }}
            @font-face {{ font-family: \"Commit Mono\"; src: url(\"/studio-fonts/CommitMono-Variable.woff2\") format(\"woff2\"); font-weight: 200 700; font-style: italic; font-display: swap; }}
            html, body {{ background-color: var(--beet-canvas); color: var(--beet-text-primary); margin: 0; padding: 0; overflow: hidden; }}"
        }
    }
}
