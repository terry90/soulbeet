use dioxus::prelude::*;
use shared::recommendation::CultureSteering;
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    mix_sleeve_theme, render_mix_sleeve_stage, try_use_player, DiscState, IconCloudCheck,
    IconDownload, InPlayer, MixSleeveLayout, PlayDiscButton,
};

/// Formats the localized cultural mix ratio pill (e.g. `45% FR · 55% INTL`).
pub fn format_culture_split_localized(
    local_ratio: f32,
    local_label: &str,
    t: Translator,
) -> String {
    let clamped = if local_ratio.is_finite() {
        local_ratio.clamp(0.0, 1.0)
    } else {
        0.5
    };
    let local_pct = (clamped * 100.0).round() as u8;
    let intl_pct = 100u8.saturating_sub(local_pct);
    let label = local_label.trim();
    let code = if label.is_empty() || label.eq_ignore_ascii_case("LOCAL") {
        t.discover_culture_local_short().to_string()
    } else {
        label.to_ascii_uppercase()
    };
    t.discover_culture_split(local_pct, &code, intl_pct, t.discover_culture_intl_short())
}

/// Formats the cultural mix ratio pill (e.g. `45% FR · 55% INTL`).
pub fn format_culture_split(local_ratio: f32, local_label: &str) -> String {
    format_culture_split_localized(
        local_ratio,
        local_label,
        crate::i18n::active_translator(),
    )
}

/// Normalizes spacing and range dashes in `window_badge` while preserving
/// date ranges or status labels (such as `OFFLINE READY`).
fn format_clean_window(raw: &str) -> String {
    let parts: Vec<&str> = raw
        .split('·')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(" · ").replace(['\u{2013}', '\u{2014}'], "-")
}

/// Rich dark studio hero card for Seasonal & Contextual Discovery packs with adaptive
/// OLED-aware gradient scrim. Clicking anywhere opens the mix detail view.
#[component]
pub fn SeasonalHeroCard(
    title: String,
    subtitle: String,
    #[props(default)] window_badge: Option<String>,
    #[props(default)] artwork_url: Option<String>,
    #[props(default)] mix_slug: Option<String>,
    track_count: u32,
    /// Current effective local-culture share (`0.0..=1.0`).
    local_ratio: f32,
    /// Short region label shown in the ratio pill and steering chips (e.g. `"FR"` or `"LOCAL"`).
    #[props(default = "LOCAL".to_string())]
    local_label: String,
    #[props(default)] steering: CultureSteering,
    #[props(default)] is_pinned_offline: bool,
    #[props(default = true)] exclude_from_core_taste: bool,
    /// The mix of the card in the player.
    #[props(default)]
    now: InPlayer,
    #[props(default = true)] enable_hover: bool,
    #[props(default)] preparing_label: Option<String>,
    #[props(default)] preparing_active: bool,
    #[props(default)] preparing_queued: bool,
    on_play: EventHandler<()>,
    #[props(default)] on_open: Option<EventHandler<()>>,
    #[props(default)] on_pin_offline: Option<EventHandler<()>>,
    #[props(default)] on_steer: Option<EventHandler<CultureSteering>>,
    #[props(default)] class: String,
) -> Element {
    let t = use_i18n();
    let mut failed_art_url = use_signal(|| None::<String>);
    let hero_instance_id = use_hook(super::mix_sleeve_card::next_svg_instance_id);

    let show_art = artwork_url
        .as_ref()
        .filter(|url| !url.is_empty() && failed_art_url.read().as_ref() != Some(*url))
        .cloned();
    let has_photo_art = show_art.is_some();
    let procedural_slug = mix_slug
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let procedural_theme = procedural_slug.as_deref().map(mix_sleeve_theme);
    let section_style = if show_art.is_none() {
        procedural_theme
            .map(|t| format!("border-color:{};", t.border))
            .unwrap_or_default()
    } else {
        String::new()
    };

    let clean_window = window_badge
        .as_deref()
        .map(format_clean_window)
        .filter(|s| !s.is_empty());
    let tracks_upper_label = t.mix_card_tracks_upper(u64::from(track_count));
    let clean_code = local_label.trim().to_ascii_uppercase();
    let more_local_label = if clean_code.is_empty() || clean_code == "LOCAL" {
        t.discover_culture_more_local().to_string()
    } else {
        t.discover_culture_more_code(&clean_code)
    };
    let split_label = format_culture_split_localized(local_ratio, &local_label, t);
    let steering_options = [
        (CultureSteering::MoreLocal, more_local_label),
        (
            CultureSteering::Balanced,
            t.discover_culture_balanced().to_string(),
        ),
        (
            CultureSteering::MoreInternational,
            t.discover_culture_more_intl().to_string(),
        ),
    ];
    let has_detail_route = on_open.is_some();
    let show_inline_controls = !has_detail_route;

    let clean_preparing = preparing_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let player = try_use_player();
    let is_active = now.pauses();
    let play_disabled = track_count == 0 && !now.is_here();
    let card_aria_label = match (clean_window.as_deref(), clean_preparing.as_deref()) {
        (Some(win), Some(prep)) if track_count == 0 => {
            t.mix_card_open_win_status_aria(&title, win, prep)
        }
        (None, Some(prep)) if track_count == 0 => t.mix_card_open_status_aria(&title, prep),
        (Some(win), Some(prep)) => {
            t.mix_card_open_win_tracks_status_aria(&title, win, &tracks_upper_label, prep)
        }
        (None, Some(prep)) => {
            t.mix_card_open_tracks_status_aria(&title, &tracks_upper_label, prep)
        }
        (Some(win), None) => t.mix_card_open_win_tracks_aria(&title, win, &tracks_upper_label),
        (None, None) => t.mix_card_open_tracks_aria(&title, &tracks_upper_label),
    };
    let (prep_pill_cls, prep_dot_cls) = if preparing_active {
        (
            "border-beet-accent/40 text-beet-text-primary",
            "bg-beet-accent animate-pulse motion-reduce:animate-none",
        )
    } else if preparing_queued {
        ("border-beet-accent/30 text-beet-text-primary", "bg-beet-accent")
    } else {
        (
            "border-beet-border-default text-beet-text-secondary",
            "bg-beet-text-tertiary",
        )
    };

    let active_ring = if is_active {
        " ring-1 ring-white/30"
    } else {
        ""
    };

    if has_detail_route {
        return rsx! {
            article {
                "data-mix-sleeve-host": "true",
                class: "group relative rounded-[16px] border border-beet-border-default hover:border-beet-border-strong bg-beet-surface text-left transition-[transform,filter,border-color] duration-200 hover:-translate-y-0.5 hover:brightness-105 active:scale-[0.99]{active_ring} {class}",
                style: "{section_style}",

                div {
                    class: "absolute inset-0 overflow-hidden rounded-[16px] pointer-events-none",
                    aria_hidden: "true",
                    if let Some(url) = show_art {
                        img {
                            src: "{url}",
                            alt: "",
                            aria_hidden: "true",
                            class: "absolute inset-0 w-full h-full object-cover",
                            loading: "lazy",
                            decoding: "async",
                            onerror: move |_| failed_art_url.set(Some(url.clone())),
                        }
                    } else if let (Some(slug), Some(theme)) = (procedural_slug.as_deref(), procedural_theme) {
                        div {
                            class: "absolute inset-0",
                            style: "background:{theme.background};",
                            {render_mix_sleeve_stage(
                                slug,
                                &format!("hero-{hero_instance_id}-{slug}"),
                                MixSleeveLayout::Wide,
                                is_active,
                                enable_hover,
                            )}
                        }
                    } else {
                        div {
                            class: "absolute inset-0",
                            style: "background-image: radial-gradient(circle at 82% 24%, rgba(168, 27, 168, 0.32), transparent 56%), radial-gradient(circle at 18% 85%, rgba(0, 229, 141, 0.16), transparent 52%);",
                        }
                    }

                    {
                        let hero_scrim = if has_photo_art {
                            "linear-gradient(95deg, color-mix(in srgb, var(--beet-canvas) 94%, transparent) 0%, color-mix(in srgb, var(--beet-canvas) 78%, transparent) 54%, color-mix(in srgb, var(--beet-canvas) 42%, transparent) 100%), linear-gradient(0deg, color-mix(in srgb, var(--beet-canvas) 86%, transparent) 0%, transparent 55%)"
                        } else {
                            "linear-gradient(95deg, color-mix(in srgb, var(--beet-canvas) 80%, transparent) 0%, color-mix(in srgb, var(--beet-canvas) 44%, transparent) 54%, color-mix(in srgb, var(--beet-canvas) 6%, transparent) 100%)"
                        };
                        rsx! {
                            div {
                                class: "absolute inset-0",
                                style: "background: {hero_scrim};",
                            }
                        }
                    }
                }

                button {
                    r#type: "button",
                    aria_label: "{card_aria_label}",
                    class: "absolute inset-0 z-0 rounded-[16px] cursor-pointer",
                    onclick: move |_| {
                        if let Some(open_cb) = &on_open {
                            open_cb.call(());
                        }
                    },
                }

                // Balanced DESIGN.md typography & spacing: Space Grotesk display + Commit Mono metadata
                div { class: "relative z-10 pointer-events-none p-5 sm:p-6 flex flex-col justify-between gap-4 max-w-[88%] sm:max-w-lg",
                    div { class: "space-y-1.5",
                        h2 { class: "text-[24px] sm:text-[30px] font-bold leading-[1.12] tracking-[-0.025em] text-beet-text-primary",
                            "{title}"
                        }
                        p { class: "text-[13px] sm:text-[14px] text-beet-text-secondary leading-[1.45]",
                            "{subtitle}"
                        }
                    }
                    div { class: "flex flex-wrap items-center gap-x-2 gap-y-1.5 tabular-nums-mono text-[11px] font-semibold uppercase tracking-[0.05em]",
                        if let Some(ref prep) = clean_preparing {
                            span { class: "inline-flex items-center gap-1.5 max-w-full px-2 py-0.5 rounded-full bg-black/55 backdrop-blur-sm border {prep_pill_cls} text-[10px] tracking-[0.06em]",
                                span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls} shrink-0" }
                                span { class: "truncate", "{prep}" }
                            }
                        }
                        if let Some(ref win) = clean_window {
                            span { class: "text-beet-accent-text", "{win}" }
                            if track_count > 0 || clean_preparing.is_none() {
                                span { class: "text-beet-text-disabled", "·" }
                            }
                        }
                        if track_count > 0 || clean_preparing.is_none() {
                            span { class: "text-beet-text-tertiary", "{tracks_upper_label}" }
                        }
                    }
                }
            }
        };
    }

    // Surfaces without a dedicated Mix Detail route (e.g. Desktop) retain compact inline controls.
    rsx! {
        section {
            "data-mix-sleeve-host": "true",
            aria_label: "{title}",
            class: "relative overflow-hidden rounded-[16px] border border-beet-border-default bg-beet-surface text-left{active_ring} {class}",
            style: "{section_style}",

            if let Some(url) = show_art {
                img {
                    src: "{url}",
                    alt: "",
                    aria_hidden: "true",
                    class: "absolute inset-0 w-full h-full object-cover",
                    loading: "lazy",
                    decoding: "async",
                    onerror: move |_| failed_art_url.set(Some(url.clone())),
                }
            } else if let (Some(slug), Some(theme)) = (procedural_slug.as_deref(), procedural_theme) {
                div {
                    class: "absolute inset-0 pointer-events-none",
                    aria_hidden: "true",
                    style: "background:{theme.background};",
                    {render_mix_sleeve_stage(
                        slug,
                        &format!("hero-{hero_instance_id}-{slug}"),
                        MixSleeveLayout::Wide,
                        is_active,
                        enable_hover,
                    )}
                }
            } else {
                div {
                    class: "absolute inset-0 pointer-events-none",
                    aria_hidden: "true",
                    style: "background-image: radial-gradient(circle at 82% 24%, rgba(168, 27, 168, 0.32), transparent 56%), radial-gradient(circle at 18% 85%, rgba(0, 229, 141, 0.16), transparent 52%);",
                }
            }

            {
                let hero_scrim = if has_photo_art {
                    "linear-gradient(95deg, color-mix(in srgb, var(--beet-canvas) 94%, transparent) 0%, color-mix(in srgb, var(--beet-canvas) 78%, transparent) 54%, color-mix(in srgb, var(--beet-canvas) 42%, transparent) 100%), linear-gradient(0deg, color-mix(in srgb, var(--beet-canvas) 86%, transparent) 0%, transparent 55%)"
                } else {
                    "linear-gradient(95deg, color-mix(in srgb, var(--beet-canvas) 80%, transparent) 0%, color-mix(in srgb, var(--beet-canvas) 44%, transparent) 54%, color-mix(in srgb, var(--beet-canvas) 6%, transparent) 100%)"
                };
                rsx! {
                    div {
                        class: "absolute inset-0 pointer-events-none",
                        aria_hidden: "true",
                        style: "background: {hero_scrim};",
                    }
                }
            }

            div { class: "relative z-10 p-5 sm:p-6 flex flex-col justify-between gap-4",
                div { class: "space-y-1.5",
                    div { class: "flex items-center justify-between gap-4",
                        div { class: "min-w-0 max-w-xl space-y-1.5",
                            h2 { class: "text-[24px] sm:text-[30px] font-bold leading-[1.12] tracking-[-0.025em] text-beet-text-primary",
                                "{title}"
                            }
                            p { class: "text-[13px] sm:text-[14px] text-beet-text-secondary leading-[1.45]",
                                "{subtitle}"
                            }
                        }
                        PlayDiscButton {
                            name: title.clone(),
                            state: if play_disabled { DiscState::Off } else { now.into() },
                            class: "-mr-[6px]",
                            onclick: move |()| now.press(player, || on_play.call(())),
                        }
                    }
                    div { class: "pt-1 flex flex-wrap items-center gap-x-2 gap-y-1.5 tabular-nums-mono text-[11px] font-semibold uppercase tracking-[0.05em]",
                        if let Some(ref prep) = clean_preparing {
                            span { class: "inline-flex items-center gap-1.5 max-w-full px-2 py-0.5 rounded-full bg-black/55 backdrop-blur-sm border {prep_pill_cls} text-[10px] tracking-[0.06em]",
                                span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls} shrink-0" }
                                span { class: "truncate", "{prep}" }
                            }
                        }
                        if let Some(ref win) = clean_window {
                            span { class: "text-beet-accent-text", "{win}" }
                            span { class: "text-beet-text-disabled", "·" }
                        }
                        span { class: "text-beet-text-secondary", "{split_label}" }
                        if track_count > 0 || clean_preparing.is_none() {
                            span { class: "text-beet-text-disabled", "·" }
                            span { class: "text-beet-text-tertiary", "{tracks_upper_label}" }
                        }
                    }
                }

                if show_inline_controls {
                    div { class: "flex flex-wrap items-center justify-between gap-2.5",
                        div { class: "flex flex-wrap items-center gap-2",
                            if let Some(pin_cb) = on_pin_offline {
                                button {
                                    r#type: "button",
                                    aria_pressed: if is_pinned_offline { "true" } else { "false" },
                                    class: if is_pinned_offline {
                                        "inline-flex items-center gap-[8px] h-[44px] md:h-[40px] px-[16px] rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text text-[13px] font-medium transition-colors duration-150 cursor-pointer"
                                    } else {
                                        "inline-flex items-center gap-[8px] h-[44px] md:h-[40px] px-[16px] rounded-full bg-beet-surface-high/90 border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium transition-colors duration-150 cursor-pointer"
                                    },
                                    onclick: move |_| pin_cb.call(()),
                                    if is_pinned_offline {
                                        IconCloudCheck { size: 16 }
                                        span { "{t.discover_culture_pinned_offline()}" }
                                    } else {
                                        IconDownload { size: 16 }
                                        span { "{t.discover_culture_pin_offline()}" }
                                    }
                                }
                            }
                        }

                        if let Some(steer_cb) = on_steer {
                            div {
                                role: "group",
                                aria_label: "{t.discover_culture_steering_aria()}",
                                class: "inline-flex items-center gap-1 p-1 rounded-full bg-beet-sunken/80 border border-beet-border-subtle",
                                for (option, label) in steering_options {
                                    {
                                        let active = steering == option;
                                        let chip_class = if active {
                                            "bg-beet-accent-surface text-beet-accent-text border-beet-accent/40"
                                        } else {
                                            "bg-transparent text-beet-text-secondary border-transparent hover:text-beet-text-primary hover:bg-beet-surface-high/70"
                                        };
                                        rsx! {
                                            button {
                                                key: "{option.as_str()}",
                                                r#type: "button",
                                                aria_pressed: if active { "true" } else { "false" },
                                                class: "h-9 px-3 rounded-full border text-[12px] font-medium transition-colors duration-150 cursor-pointer {chip_class}",
                                                onclick: move |_| steer_cb.call(option),
                                                "{label}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if exclude_from_core_taste {
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "{t.discover_culture_excluded_from_core()}"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::testing::opening_tag;
    use crate::PlayDisc;

    /// The card as desktop shows it.
    #[component]
    fn WithControls(track_count: u32, now: InPlayer) -> Element {
        rsx! {
            SeasonalHeroCard {
                title: "Christmas Mix",
                subtitle: "Festive mix",
                mix_slug: "winter_holiday",
                track_count,
                local_ratio: 0.45,
                now,
                on_play: |_| {},
                on_pin_offline: |_| {},
                on_steer: |_| {},
            }
        }
    }

    #[test]
    fn play_is_the_disc_of_the_other_cards_and_only_the_playing_mix_is_green() {
        for (track_count, now, label, state) in [
            (24, InPlayer::No, "Play Christmas Mix", DiscState::Play),
            (24, InPlayer::Playing, "Pause Christmas Mix", DiscState::Pause),
            (24, InPlayer::Paused, "Play Christmas Mix", DiscState::Play),
            (0, InPlayer::No, "Play Christmas Mix", DiscState::Off),
        ] {
            let mut card = VirtualDom::new_with_props(WithControls, WithControlsProps { track_count, now });
            card.rebuild_in_place();
            let html = dioxus_ssr::render(&card);
            let mut disc = VirtualDom::new_with_props(|state| rsx! { PlayDisc { state } }, state);
            disc.rebuild_in_place();
            assert!(html.contains(&dioxus_ssr::render(&disc)), "{state:?}: {html}");
            assert_eq!(html.contains("bg-beet-leaf-solid"), now.pauses(), "{state:?}: {html}");
            let button = opening_tag(&html, &format!("aria-label=\"{label}\""));
            assert_eq!(button.contains(" disabled=true"), state == DiscState::Off, "{button}");
        }
    }

    #[test]
    fn the_line_that_grows_with_the_status_is_not_beside_the_disc() {
        let html = {
            let mut card = VirtualDom::new_with_props(
                WithControls,
                WithControlsProps { track_count: 24, now: InPlayer::No },
            );
            card.rebuild_in_place();
            dioxus_ssr::render(&card)
        };
        let [title, disc, status] =
            ["Festive mix", "aria-label=\"Play Christmas Mix\"", "24 TRACKS"].map(|part| html.find(part).expect(part));
        assert!(title < disc && disc < status, "{html}");
    }

    #[test]
    fn formats_culture_split_cleanly() {
        assert_eq!(format_culture_split(0.45, "fr"), "45% FR · 55% INTL");
        assert_eq!(format_culture_split(1.2, "jp"), "100% JP · 0% INTL");
        assert_eq!(format_culture_split(-0.5, ""), "0% LOCAL · 100% INTL");
        assert_eq!(format_culture_split(f32::NAN, "de"), "50% DE · 50% INTL");
    }

    #[test]
    fn renders_clean_clickable_card_when_detail_route_is_present() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                SeasonalHeroCard {
                    title: "Christmas Mix".to_string(),
                    subtitle: "Festive mix".to_string(),
                    window_badge: Some("NOV 19 - DEC 24".to_string()),
                    track_count: 24,
                    local_ratio: 0.45,
                    local_label: "FR".to_string(),
                    steering: CultureSteering::Balanced,
                    on_play: |_| {},
                    on_open: |_| {},
                    on_steer: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("<article"), "{html}");
        assert!(!html.contains("role=\"button\""), "{html}");
        assert!(html.contains("var(--beet-canvas)"), "{html}");
        assert!(html.contains("NOV 19 - DEC 24"), "{html}");
        assert!(!html.contains("AUTO-CLEANS"), "{html}");
        assert_eq!(
            html.matches("<button").count(),
            1,
            "hero card with detail route should render only the stretched primary button: {html}"
        );
        assert!(!html.contains("role=\"group\""), "{html}");
    }

    #[test]
    fn renders_inline_controls_when_no_detail_route_is_present() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                SeasonalHeroCard {
                    title: "Christmas Mix".to_string(),
                    subtitle: "Festive mix".to_string(),
                    window_badge: Some("DISCOVERY TRIAGE · OFFLINE READY".to_string()),
                    track_count: 24,
                    local_ratio: 0.45,
                    local_label: "FR".to_string(),
                    steering: CultureSteering::Balanced,
                    on_play: |_| {},
                    on_pin_offline: |_| {},
                    on_steer: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("role=\"group\""), "{html}");
        assert!(html.contains("aria-pressed=\"true\""), "{html}");
        assert!(html.contains("OFFLINE READY"), "{html}");
        assert!(html.contains("Pin Offline"), "{html}");
    }

    #[test]
    fn renders_procedural_mix_sleeve_art_when_mix_slug_provided_without_artwork() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                SeasonalHeroCard {
                    title: "Christmas Mix".to_string(),
                    subtitle: "Festive mix".to_string(),
                    mix_slug: Some("winter_holiday".to_string()),
                    track_count: 25,
                    local_ratio: 0.45,
                    local_label: "FR".to_string(),
                    on_play: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("id=\"ms-hero-"), "{html}");
        assert!(html.contains("-winter-holiday-wh-rg\""), "{html}");
        assert!(html.contains("linear-gradient(135deg, #2c1220"), "{html}");
    }

    #[test]
    fn preparing_seasonal_hero_respects_three_state_grammar_and_disables_play_when_empty() {
        let play_is_off = |html: &str| {
            opening_tag(html, "aria-label=\"Play Christmas Mix\"").contains(" disabled=true")
        };
        // Active preparing pulses
        let mut dom_active = VirtualDom::new(|| {
            rsx! {
                SeasonalHeroCard {
                    title: "Christmas Mix".to_string(),
                    subtitle: "Festive mix".to_string(),
                    window_badge: Some("NOV 19 - DEC 24".to_string()),
                    mix_slug: Some("winter_holiday".to_string()),
                    track_count: 0,
                    local_ratio: 0.45,
                    local_label: "FR".to_string(),
                    preparing_label: Some("Downloading 2/15".to_string()),
                    preparing_active: true,
                    on_play: |_| {},
                }
            }
        });
        dom_active.rebuild_in_place();
        let html_active = dioxus_ssr::render(&dom_active);
        assert!(html_active.contains("Downloading 2/15"), "{html_active}");
        assert!(html_active.contains("animate-pulse"), "{html_active}");
        assert!(play_is_off(&html_active), "{html_active}");
        assert!(!html_active.contains("0 TRACKS"), "{html_active}");

        // Queued hero does NOT pulse and includes status in aria-label when detail route is set
        let mut dom_queued = VirtualDom::new(|| {
            rsx! {
                SeasonalHeroCard {
                    title: "Christmas Mix".to_string(),
                    subtitle: "Festive mix".to_string(),
                    window_badge: Some("NOV 19 - DEC 24".to_string()),
                    mix_slug: Some("winter_holiday".to_string()),
                    track_count: 0,
                    local_ratio: 0.45,
                    local_label: "FR".to_string(),
                    preparing_label: Some("Queued".to_string()),
                    preparing_queued: true,
                    on_play: |_| {},
                    on_open: |_| {},
                }
            }
        });
        dom_queued.rebuild_in_place();
        let html_queued = dioxus_ssr::render(&dom_queued);
        assert!(html_queued.contains("Queued"), "{html_queued}");
        assert!(!html_queued.contains("animate-pulse"), "{html_queued}");
        assert!(html_queued.contains("border-beet-accent/30"), "{html_queued}");
        assert!(html_queued.contains("max-w-[88%]"), "{html_queued}");
        assert!(
            html_queued.contains("aria-label=\"Open Christmas Mix, NOV 19 - DEC 24, Queued\""),
            "{html_queued}"
        );

        // Idle pending hero uses neutral border & dot and never pulses
        let mut dom_pending = VirtualDom::new(|| {
            rsx! {
                SeasonalHeroCard {
                    title: "Christmas Mix".to_string(),
                    subtitle: "Festive mix".to_string(),
                    mix_slug: Some("winter_holiday".to_string()),
                    track_count: 0,
                    local_ratio: 0.45,
                    local_label: "FR".to_string(),
                    preparing_label: Some("Pending".to_string()),
                    on_play: |_| {},
                }
            }
        });
        dom_pending.rebuild_in_place();
        let html_pending = dioxus_ssr::render(&dom_pending);
        assert!(html_pending.contains("Pending"), "{html_pending}");
        assert!(!html_pending.contains("animate-pulse"), "{html_pending}");
        assert!(html_pending.contains("bg-beet-text-tertiary"), "{html_pending}");
        assert!(html_pending.contains("border-beet-border-default"), "{html_pending}");
        assert!(play_is_off(&html_pending), "{html_pending}");
    }
}
