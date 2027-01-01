//! Illustrated covers shared by Quick Moods and mix cards. The browser requests
//! individual, fingerprinted assets. Desktop serves the same files offline.

use dioxus::prelude::*;

use super::normalize_mix_slug;

macro_rules! illustrations {
    ($($name:literal),+ $(,)?) => {
        fn illustration(name: &str) -> Option<String> {
            match name {
                $($name => {
                    #[cfg(any(target_arch = "wasm32", feature = "server"))]
                    let src = asset!(concat!("/assets/sleeves/drawable-nodpi/sleeve_", $name, ".jpg")).to_string();
                    #[cfg(not(any(target_arch = "wasm32", feature = "server")))]
                    let src = concat!("/studio-sleeves/", $name, ".jpg").to_string();
                    Some(src)
                },)+
                _ => None,
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        pub fn studio_sleeve(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("/studio-sleeves/", $name, ".jpg") => Some(include_bytes!(
                    concat!("../../assets/sleeves/drawable-nodpi/sleeve_", $name, ".jpg")
                )),)+
                _ => None,
            }
        }
    };
}

illustrations!(
    "late_night",
    "sunny_day",
    "focus",
    "deep_cuts",
    "drive",
    "rainy_day",
    "taste_island_core_1",
    "taste_island_core_2",
    "taste_island_core_3",
    "taste_island_core_4",
    "taste_island_core_5",
    "taste_island_core_6",
);

/// Keep the procedural artwork for other mixes, including custom sleeves.
pub fn illustrated_sleeve(slug: &str, fallback: impl FnOnce() -> Element) -> Element {
    if slug.to_ascii_lowercase().starts_with("mix.custom.") {
        return fallback();
    }
    let name = normalize_mix_slug(slug);
    let name = if name == "adventurous" {
        "deep_cuts"
    } else {
        &name
    };
    let Some(src) = illustration(name) else {
        return fallback();
    };
    rsx! {
        img { class: "absolute inset-0 size-full object-cover", alt: "", draggable: "false", src }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_illustrated_sleeves_request_a_file() {
        for name in ["late_night", "sunny_day", "focus", "deep_cuts", "mix.taste_island.core.3"] {
            let html = dioxus_ssr::render_element(illustrated_sleeve(name, || panic!("{name}")));
            assert!(html.contains("<img") && html.contains("alt=\"\""), "{html}");
        }
        let custom = illustrated_sleeve("mix.custom.focus", || rsx! { "custom" });
        assert_eq!(dioxus_ssr::render_element(custom), "custom");
    }
}
