use std::sync::LazyLock;

use dioxus::prelude::*;

/// The pixel-art beet mark, also served as the web favicon.
pub const LOGO: Asset = asset!("/assets/logo.svg");

const LOGO_SVG: &str = include_str!("../../assets/logo.svg");

static LOGO_DATA_URI: LazyLock<String> = LazyLock::new(|| {
    let mut encoded = String::with_capacity(LOGO_SVG.len() + 64);
    encoded.push_str("data:image/svg+xml;utf8,");
    for ch in LOGO_SVG.trim().chars() {
        match ch {
            '#' => encoded.push_str("%23"),
            '"' => encoded.push_str("%22"),
            '<' => encoded.push_str("%3C"),
            '>' => encoded.push_str("%3E"),
            '\r' | '\n' => {}
            other => encoded.push(other),
        }
    }
    encoded
});

/// Soulbeet's logo. The art is a 16x16 pixel grid, so keep `size` a multiple
/// of 16: anything else puts its pixels between screen pixels and blurs them.
#[component]
pub fn Logo(size: u32, #[props(default)] class: String) -> Element {
    let src = LOGO_DATA_URI.as_str();
    rsx! {
        img {
            src: "{src}",
            width: "{size}",
            height: "{size}",
            alt: "Soulbeet",
            class: "{class}",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_logo_data_uri_is_valid_svg() {
        let uri = LOGO_DATA_URI.as_str();
        assert!(uri.starts_with("data:image/svg+xml;utf8,%3Csvg"));
        assert!(uri.ends_with("%3C/svg%3E"));
        assert!(!uri.contains('#'));
        assert!(!uri.contains('"'));
        assert!(!uri.contains('\n'));
    }
}
