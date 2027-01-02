//! Illustrated covers shared by Quick Moods and mix cards. The browser requests
//! individual, fingerprinted assets. Desktop serves the same files offline.

use dioxus::prelude::*;

use super::normalize_mix_slug;

macro_rules! illustrations {
    ($($name:literal),+ $(,)?) => {
        #[cfg(test)]
        const NAMES: &[&str] = &[$($name),+];

        fn illustration(name: &str) -> Option<(String, String)> {
            match name {
                $($name => {
                    #[cfg(any(target_arch = "wasm32", feature = "server"))]
                    let src = asset!(concat!("/assets/sleeves/drawable-nodpi/sleeve_", $name, ".jpg")).to_string();
                    #[cfg(not(any(target_arch = "wasm32", feature = "server")))]
                    let src = concat!("/studio-sleeves/", $name, ".jpg").to_string();
                    #[cfg(any(target_arch = "wasm32", feature = "server"))]
                    let motion = asset!(concat!("/assets/sleeve_motion/", $name, ".json")).to_string();
                    #[cfg(not(any(target_arch = "wasm32", feature = "server")))]
                    let motion = concat!("/studio-sleeves/", $name, ".json").to_string();
                    Some((src, motion))
                },)+
                _ => None,
            }
        }

        #[cfg(not(target_arch = "wasm32"))]
        pub fn studio_sleeve(path: &str) -> Option<(&'static str, &'static [u8])> {
            match path {
                $(concat!("/studio-sleeves/", $name, ".jpg") => Some(("image/jpeg", include_bytes!(
                    concat!("../../assets/sleeves/drawable-nodpi/sleeve_", $name, ".jpg")
                ))),)+
                $(concat!("/studio-sleeves/", $name, ".json") => Some(("application/json", include_bytes!(
                    concat!("../../assets/sleeve_motion/", $name, ".json")
                ))),)+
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
pub fn illustrated_sleeve(
    slug: &str,
    active: bool,
    enable_hover: bool,
    fallback: impl FnOnce() -> Element,
) -> Element {
    if slug.to_ascii_lowercase().starts_with("mix.custom.") {
        return fallback();
    }
    let name = normalize_mix_slug(slug);
    let name = if name == "adventurous" {
        "deep_cuts"
    } else {
        &name
    };
    let Some((src, motion)) = illustration(name) else {
        return fallback();
    };
    rsx! {
        img { class: "absolute inset-0 size-full object-cover", alt: "", draggable: "false", src }
        canvas {
            class: "absolute inset-0 size-full pointer-events-none",
            "aria-hidden": "true",
            "data-mix-sleeve": "{name}",
            "data-mix-motion": "{motion}",
            "data-mix-active": if active { "true" } else { "false" },
            "data-mix-hover": if enable_hover { "true" } else { "false" },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_illustrated_sleeves_request_a_file() {
        for name in ["late_night", "sunny_day", "focus", "deep_cuts", "mix.taste_island.core.3"] {
            let html = dioxus_ssr::render_element(illustrated_sleeve(name, true, false, || panic!("{name}")));
            assert!(html.contains("data-mix-motion=") && html.contains("data-mix-active=\"true\""));
            assert!(html.contains("<img") && html.contains("alt=\"\""), "{html}");
        }
        let custom = illustrated_sleeve("mix.custom.focus", false, true, || rsx! { "custom" });
        assert_eq!(dioxus_ssr::render_element(custom), "custom");
    }

    #[test]
    fn shared_sleeve_motion_has_interpolatable_keyframes() {
        for name in NAMES {
            let (mime, data) = studio_sleeve(&format!("/studio-sleeves/{name}.json")).unwrap();
            assert_eq!(mime, "application/json");
            let layers: Vec<serde_json::Value> = serde_json::from_slice(data).unwrap();
            assert!(!layers.is_empty(), "{name}");
            for layer in layers {
                let shape = layer["shape"].as_str().unwrap();
                assert!(matches!(shape, "glow" | "ellipse" | "arc" | "box"));
                if shape == "arc" {
                    assert!(layer["start"].is_number() && layer["sweep"].is_number());
                    assert!(layer["width"].as_f64().unwrap() > 0.0);
                }
                let color = layer["color"].as_str().unwrap().strip_prefix('#').unwrap();
                assert!(color.len() == 6 && color.bytes().all(|c| c.is_ascii_hexdigit()));
                assert!(layer["seconds"].as_f64().unwrap() > 0.0);
                let keys: Vec<[f64; 7]> = serde_json::from_value(layer["keys"].clone()).unwrap();
                assert_eq!(keys.first().unwrap()[0], 0.0);
                assert_eq!(keys.last().unwrap()[0], 1.0);
                assert!(keys.windows(2).all(|pair| pair[0][0] < pair[1][0]), "{name}");
                assert!(keys.iter().all(|k| (0.0..=1.0).contains(&k[6])));
            }
        }
    }
}
