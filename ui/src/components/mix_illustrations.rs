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

/// Resolve the artwork once, before choosing a still or animated presentation.
pub(super) fn illustrated_sleeve(slug: &str, active: bool, enable_hover: bool) -> Option<Element> {
    let normalized = normalize_mix_slug(slug);
    let name = match normalized.as_str() {
        "adventurous" => "deep_cuts",
        "deep_focus" | "focus_flow" => "focus",
        other => other,
    };
    let (src, motion) = illustration(name)?;
    Some(rsx! {
        img { class: "absolute inset-0 size-full object-cover", alt: "", draggable: "false", src }
        if active || enable_hover {
            canvas {
                class: "absolute inset-0 size-full pointer-events-none",
                "aria-hidden": "true",
                "data-mix-sleeve": "{name}",
                "data-mix-motion": "{motion}",
                "data-mix-active": if active { "true" } else { "false" },
                "data-mix-hover": if enable_hover { "true" } else { "false" },
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_layout_uses_the_same_illustration() {
        use crate::components::{render_mix_sleeve_art_for_layout, render_mix_sleeve_stage, MixSleeveLayout};
        for name in NAMES {
            for layout in [MixSleeveLayout::Square, MixSleeveLayout::Wide] {
                let still = dioxus_ssr::render_element(render_mix_sleeve_art_for_layout(name, "row", layout));
                let playing = dioxus_ssr::render_element(render_mix_sleeve_stage(name, "card", layout, true, true));
                assert!(still.contains("<img") && !still.contains("<canvas"), "{name}");
                assert!(playing.contains(&format!("data-mix-sleeve=\"{name}\"")), "{name}");
                assert!(playing.contains("data-mix-motion=") && !playing.contains("<svg"), "{name}");
            }
        }
    }

    #[test]
    fn only_illustrated_sleeves_request_a_file() {
        for (slug, name) in [
            ("mix.moment.late-night", "late_night"),
            ("mix.rolling.adventurous", "deep_cuts"),
            ("drive_mix", "drive"),
            ("focus_flow", "focus"),
            ("mix.taste_island.core.3", "taste_island_core_3"),
            ("mix.taste_island.core_5", "taste_island_core_5"),
        ] {
            let html = dioxus_ssr::render_element(illustrated_sleeve(slug, true, false).unwrap());
            assert!(html.contains(&format!("data-mix-sleeve=\"{name}\"")), "{slug}");
            assert!(html.contains("data-mix-motion=") && html.contains("data-mix-active=\"true\""));
            assert!(html.contains("<img") && html.contains("alt=\"\""), "{html}");
        }
        for other in [" mix.custom.focus ", "mix.custom.drive_mix", "autumn", "taste_island_core_7"] {
            let art = crate::components::render_mix_sleeve_stage(
                other, "personal", crate::components::MixSleeveLayout::Square, false, true,
            );
            assert!(!dioxus_ssr::render_element(art).contains("data-mix-motion="), "{other}");
        }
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
