//! Editorial "Your Sound" listening portrait panel shared across Web and Desktop.
//!
//! Renders 4 rhythm stats, Comfort vs. Exploration balance bar, Rising Artists (last 30 days),
//! clickable Favorite Eras bars (switching to Play a Mood pre-filtered to that era), and
//! clickable Signature Sounds chips (pre-filtering Play a Mood to that style).

use dioxus::prelude::*;
use shared::vibe::{VibeFilter, YourSoundPortrait};
use soulbeet_i18n::{format as i18n_format, use_i18n};

use crate::{
    ArtFallbackKind, CoverImage, IconPlay, IconRefreshCw, IconSlidersHorizontal, IconTrendingUp,
    IconWifiOff,
};

use super::CoverArtMode;

/// Editorial listening portrait panel for Discover's "Your Sound" tab.
#[component]
pub fn YourSoundPortraitPanel(
    portrait: Option<YourSoundPortrait>,
    loading: bool,
    error: Option<String>,
    #[props(default)] offline_mode: bool,
    #[props(default)] cover_mode: CoverArtMode,
    on_retry: EventHandler<()>,
    on_open_play_a_mood: EventHandler<VibeFilter>,
    #[props(default)] on_click_artist: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();

    if offline_mode {
        return rsx! {
            div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-6 flex items-start gap-3.5",
                IconWifiOff { size: 20, class: "text-beet-gold shrink-0 mt-0.5".to_string() }
                div { class: "space-y-1 min-w-0",
                    h2 { class: "text-[16px] font-bold text-beet-text-primary",
                        "{t.vibe_portrait_offline_title()}"
                    }
                    p { class: "text-[13px] text-beet-text-secondary leading-relaxed",
                        "{t.vibe_portrait_offline_body()}"
                    }
                }
            }
        };
    }

    if loading && portrait.is_none() {
        return rsx! {
            div {
                role: "status",
                aria_label: "{t.vibe_portrait_loading_aria()}",
                class: "space-y-4 animate-pulse motion-reduce:animate-none",
                div { class: "h-28 rounded-[16px] bg-beet-surface border border-beet-border-subtle" }
                div { class: "grid grid-cols-2 md:grid-cols-4 gap-3",
                    for idx in 0..4 {
                        div {
                            key: "ys-skel-{idx}",
                            class: "h-20 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                        }
                    }
                }
                div { class: "grid grid-cols-1 lg:grid-cols-2 gap-4",
                    div { class: "h-48 rounded-[14px] bg-beet-surface border border-beet-border-subtle" }
                    div { class: "h-48 rounded-[14px] bg-beet-surface border border-beet-border-subtle" }
                }
            }
        };
    }

    if let Some(ref err_msg) = error {
        if portrait.is_none() {
            return rsx! {
                div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-6 flex flex-wrap items-center justify-between gap-4",
                    div { class: "space-y-1 min-w-0",
                        h2 { class: "text-[16px] font-bold text-beet-text-primary",
                            "{t.vibe_portrait_load_error_title()}"
                        }
                        p { class: "text-[13px] text-beet-text-secondary", "{err_msg}" }
                    }
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-[12.5px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors shrink-0",
                        onclick: move |_| on_retry.call(()),
                        IconRefreshCw { size: 14 }
                        span { "{t.vibe_mood_try_again()}" }
                    }
                }
            };
        }
    }

    let Some(data) = portrait else {
        return rsx! {};
    };

    let hero_lead = data
        .sound_feel_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(data.listening_style.editorial_summary.as_str());

    let core_sound_filter = {
        let top_styles: Vec<String> = data
            .signature_sounds
            .iter()
            .take(2)
            .map(|s| s.label.clone())
            .collect();
        VibeFilter {
            styles: top_styles,
            ..Default::default()
        }
    };

    let stats: Vec<(String, String, Option<String>)> = if !data.rhythm_stats.is_empty() {
        data.rhythm_stats
            .iter()
            .take(4)
            .map(|s| (s.label.clone(), s.value.clone(), s.detail.clone()))
            .collect()
    } else {
        vec![
            (
                t.vibe_portrait_stat_songs_in_library().to_string(),
                i18n_format::format_number(t.0, u64::from(data.total_tracks)),
                None,
            ),
            (
                t.vibe_portrait_stat_total_plays().to_string(),
                i18n_format::format_number(t.0, data.total_plays),
                None,
            ),
            (
                t.vibe_portrait_stat_favorites().to_string(),
                i18n_format::format_number(t.0, u64::from(data.favorites_count)),
                None,
            ),
            (
                t.vibe_portrait_stat_library_explored().to_string(),
                format!("{}%", data.explored_pct),
                Some(t.vibe_portrait_songs_played(u64::from(data.played_tracks))),
            ),
        ]
    };

    let comfort_pct = data.listening_style.comfort_pct.min(100);
    let explore_pct = data.listening_style.exploration_balance.min(100);
    let max_era_share = data
        .favorite_eras
        .iter()
        .map(|e| e.share_pct)
        .max()
        .unwrap_or(1)
        .max(1);

    rsx! {
        div { class: "space-y-5 min-w-0",
            // Header
            div { class: "flex flex-wrap items-end justify-between gap-3 min-w-0",
                div { class: "min-w-0",
                    h2 { class: "text-[18px] font-bold tracking-[-0.015em] text-beet-text-primary",
                        "{t.vibe_panel_your_sound()}"
                    }
                    p { class: "text-[12.5px] text-beet-text-secondary mt-0.5",
                        "{t.vibe_portrait_subtitle()}"
                    }
                }
                button {
                    r#type: "button",
                    class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors shrink-0",
                    onclick: move |_| on_open_play_a_mood.call(VibeFilter::default()),
                    IconSlidersHorizontal { size: 13 }
                    span { "{t.vibe_portrait_tune_cta()}" }
                }
            }

            // Editorial Hero Banner
            section { class: "rounded-[16px] bg-gradient-to-br from-beet-surface-high/90 via-beet-surface to-beet-surface-low border border-beet-border-default p-5 flex flex-col sm:flex-row sm:items-center justify-between gap-4 min-w-0",
                div { class: "space-y-2 min-w-0 flex-1",
                    span { class: "inline-flex items-center px-2.5 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-[11px] font-semibold text-beet-accent-text",
                        "{t.vibe_portrait_badge()}"
                    }
                    p { class: "text-[15px] sm:text-[16px] font-medium text-beet-text-primary leading-relaxed",
                        "{hero_lead}"
                    }
                }
                button {
                    r#type: "button",
                    class: "inline-flex items-center justify-center gap-2 h-10 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12.5px] font-bold hover:brightness-105 cursor-pointer transition-[filter] shrink-0",
                    onclick: move |_| on_open_play_a_mood.call(core_sound_filter.clone()),
                    IconPlay { size: 13, filled: true }
                    span { "{t.vibe_portrait_mix_core_cta()}" }
                }
            }

            // 4 Rhythm Stat Tiles
            div { class: "grid grid-cols-2 md:grid-cols-4 gap-3 min-w-0",
                for (label, value, detail) in stats.into_iter() {
                    div {
                        key: "stat-{label}",
                        class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3.5 space-y-1 min-w-0",
                        p { class: "tabular-nums-mono text-[20px] sm:text-[22px] font-bold text-beet-text-primary leading-tight truncate",
                            "{value}"
                        }
                        p { class: "text-[12px] font-medium text-beet-text-secondary truncate",
                            "{label}"
                        }
                        if let Some(ref det) = detail {
                            p { class: "text-[11px] text-beet-text-tertiary truncate",
                                "{det}"
                            }
                        }
                    }
                }
            }

            // Listening Style Balance + Favorite Eras
            div { class: "grid grid-cols-1 lg:grid-cols-2 gap-4 min-w-0",
                // Comfort vs Exploration
                div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-4 space-y-3.5 min-w-0",
                    div { class: "flex flex-wrap items-center justify-between gap-2",
                        h3 { class: "text-[14.5px] font-bold text-beet-text-primary",
                            "{t.vibe_portrait_listening_style()}"
                        }
                        span { class: "inline-flex items-center px-2.5 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-[11px] font-semibold text-beet-leaf-text",
                            "{data.listening_style.label}"
                        }
                    }
                    p { class: "text-[12.5px] text-beet-text-secondary leading-relaxed",
                        "{data.listening_style.editorial_summary}"
                    }
                    div { class: "space-y-2 pt-1",
                        div {
                            class: "h-2.5 w-full rounded-full bg-beet-surface-high overflow-hidden flex",
                            aria_label: "{t.vibe_portrait_balance_aria(comfort_pct, explore_pct)}",
                            div {
                                class: "h-full bg-beet-leaf-solid transition-[width] duration-300",
                                style: "width: {comfort_pct}%;",
                            }
                            div {
                                class: "h-full bg-beet-accent-text transition-[width] duration-300",
                                style: "width: {explore_pct}%;",
                            }
                        }
                        div { class: "flex items-center justify-between gap-2 text-[12px] font-semibold",
                            span { class: "text-beet-leaf-text", "{t.vibe_portrait_comfort_pct(comfort_pct)}" }
                            span { class: "text-beet-accent-text", "{t.vibe_portrait_exploration_pct(explore_pct)}" }
                        }
                    }
                }

                // Clickable Favorite Eras
                div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-4 space-y-3 min-w-0",
                    div { class: "flex flex-wrap items-center justify-between gap-2",
                        h3 { class: "text-[14.5px] font-bold text-beet-text-primary",
                            "{t.vibe_portrait_favorite_eras()}"
                        }
                        span { class: "text-[11.5px] text-beet-leaf-text",
                            "{t.vibe_portrait_select_era_hint()}"
                        }
                    }
                    if data.favorite_eras.is_empty() {
                        p { class: "text-[12.5px] text-beet-text-tertiary py-3",
                            "{t.vibe_portrait_empty_eras()}"
                        }
                    } else {
                        div { class: "space-y-2 min-w-0",
                            for era in data.favorite_eras.iter() {
                                {
                                    let width_pct = ((u32::from(era.share_pct) * 100) / u32::from(max_era_share)).clamp(8, 100);
                                    let start_y = era.start_year;
                                    let end_y = era.end_year;
                                    let era_lbl = era.label.clone();
                                    rsx! {
                                        button {
                                            key: "era-{era.decade}",
                                            r#type: "button",
                                            title: "{t.vibe_portrait_open_era_title(&era_lbl)}",
                                            class: "w-full grid grid-cols-[56px_1fr_84px] items-center gap-2.5 py-1.5 px-2 rounded-[8px] hover:bg-beet-surface-high/60 text-left cursor-pointer transition-colors min-w-0",
                                            onclick: move |_| {
                                                on_open_play_a_mood.call(VibeFilter {
                                                    year_range: Some((start_y, end_y)),
                                                    ..Default::default()
                                                });
                                            },
                                            span { class: "tabular-nums-mono text-[12px] font-semibold text-beet-text-primary truncate",
                                                "{era.label}"
                                            }
                                            div { class: "h-2 rounded-full bg-beet-surface-low overflow-hidden min-w-0",
                                                div {
                                                    class: "h-full rounded-full bg-beet-leaf-solid",
                                                    style: "width: {width_pct}%;",
                                                }
                                            }
                                            span { class: "tabular-nums-mono text-[11px] text-beet-text-secondary text-right truncate",
                                                "{era.share_pct}% · {era.track_count}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Rising Artists (Last 30 Days)
            div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-4 space-y-3 min-w-0",
                div { class: "flex flex-wrap items-center justify-between gap-2",
                    h3 { class: "text-[14.5px] font-bold text-beet-text-primary",
                        "{t.vibe_portrait_rising_artists()}"
                    }
                    span { class: "text-[12px] text-beet-text-tertiary",
                        "{t.vibe_portrait_rising_subtitle()}"
                    }
                }
                if data.rising_artists.is_empty() {
                    p { class: "text-[12.5px] text-beet-text-tertiary py-2",
                        "{t.vibe_portrait_empty_rising()}"
                    }
                } else {
                    div { class: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-2.5 min-w-0",
                        for artist in data.rising_artists.iter() {
                            {
                                let art_url = cover_mode.url_for(artist.cover_art_id.as_deref(), 128);
                                let artist_name = artist.name.clone();
                                let clickable = on_click_artist.is_some();
                                let cls = if clickable {
                                    "flex items-center gap-3 p-2.5 rounded-[11px] bg-beet-surface-low border border-beet-border-subtle hover:border-beet-border-strong hover:bg-beet-surface-high/50 text-left cursor-pointer transition-colors min-w-0"
                                } else {
                                    "flex items-center gap-3 p-2.5 rounded-[11px] bg-beet-surface-low border border-beet-border-subtle text-left min-w-0"
                                };
                                rsx! {
                                    button {
                                        key: "ra-{artist.name}",
                                        r#type: "button",
                                        disabled: !clickable,
                                        class: "{cls}",
                                        onclick: move |_| {
                                            if let Some(cb) = on_click_artist {
                                                cb.call(artist_name.clone());
                                            }
                                        },
                                        div { class: "w-11 h-11 rounded-[8px] overflow-hidden shrink-0",
                                            CoverImage {
                                                src: art_url,
                                                alt: "{artist.name}",
                                                kind: ArtFallbackKind::Artist,
                                                icon_size: 16,
                                            }
                                        }
                                        div { class: "flex-1 min-w-0 space-y-0.5",
                                            p { class: "text-[13px] font-bold text-beet-text-primary truncate leading-tight",
                                                "{artist.name}"
                                            }
                                            p { class: "text-[11.5px] text-beet-text-secondary truncate leading-tight",
                                                "{t.vibe_portrait_artist_plays(artist.recent_plays, artist.total_plays)}"
                                            }
                                            div { class: "inline-flex items-center gap-1 text-[11px] font-semibold text-beet-leaf-text",
                                                IconTrendingUp { size: 12 }
                                                span { class: "truncate", "{artist.badge}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Clickable Signature Sounds
            div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-4 space-y-3 min-w-0",
                div { class: "flex flex-wrap items-center justify-between gap-2",
                    h3 { class: "text-[14.5px] font-bold text-beet-text-primary",
                        "{t.vibe_portrait_signature_sounds()}"
                    }
                    span { class: "text-[12px] text-beet-text-tertiary",
                        "{t.vibe_portrait_signature_hint()}"
                    }
                }
                if data.signature_sounds.is_empty() {
                    p { class: "text-[12.5px] text-beet-text-tertiary py-1",
                        "{t.vibe_portrait_empty_signature()}"
                    }
                } else {
                    div { class: "flex flex-wrap gap-2",
                        for sound in data.signature_sounds.iter() {
                            {
                                let style_label = sound.label.clone();
                                rsx! {
                                    button {
                                        key: "sig-{sound.label}",
                                        r#type: "button",
                                        title: "{t.vibe_portrait_open_style_title(&style_label)}",
                                        class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-accent-surface border border-beet-accent/40 text-[12px] font-semibold text-beet-accent-text hover:brightness-110 cursor-pointer transition-[filter]",
                                        onclick: move |_| {
                                            on_open_play_a_mood.call(VibeFilter {
                                                styles: vec![style_label.clone()],
                                                ..Default::default()
                                            });
                                        },
                                        span { "{sound.label}" }
                                        span { class: "tabular-nums-mono text-[10.5px] opacity-80",
                                            "{sound.share_pct}%"
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::vibe::{
        AudioAnalysisTier, FavoriteEraPortrait, ListeningStylePortrait, RhythmStat,
        RisingArtistPortrait, SignatureSoundPortrait,
    };

    #[test]
    fn renders_portrait_sections_without_jargon() {
        let mut dom = VirtualDom::new(|| {
            let portrait = YourSoundPortrait {
                tier: AudioAnalysisTier::FullAudio,
                total_tracks: 420,
                total_plays: 1850,
                played_tracks: 310,
                favorites_count: 88,
                explored_pct: 74,
                listening_style: ListeningStylePortrait {
                    exploration_balance: 38,
                    comfort_pct: 62,
                    label: "Thoughtful Explorer".into(),
                    editorial_summary: "You return to trusted favorites while exploring fresh corners.".into(),
                },
                rhythm_stats: vec![RhythmStat {
                    label: "Songs in Library".into(),
                    value: "420".into(),
                    detail: None,
                }],
                rising_artists: vec![RisingArtistPortrait {
                    name: "Khruangbin".into(),
                    recent_plays: 19,
                    total_plays: 44,
                    badge: "Climbing fast".into(),
                    cover_art_id: None,
                }],
                favorite_eras: vec![FavoriteEraPortrait {
                    decade: 1990,
                    label: "1990s".into(),
                    start_year: 1990,
                    end_year: 1999,
                    track_count: 95,
                    share_pct: 32,
                }],
                signature_sounds: vec![SignatureSoundPortrait {
                    label: "Dream Pop".into(),
                    track_count: 64,
                    share_pct: 22,
                }],
                sound_feel_summary: Some("Mostly warm, mid-tempo sessions around 106 BPM.".into()),
            };
            rsx! {
                YourSoundPortraitPanel {
                    portrait: Some(portrait),
                    loading: false,
                    error: None,
                    on_retry: |_| {},
                    on_open_play_a_mood: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Thoughtful Explorer"));
        assert!(html.contains("62% Comfort"));
        assert!(html.contains("38% Exploration"));
        assert!(html.contains("Khruangbin"));
        assert!(html.contains("1990s"));
        assert!(html.contains("Dream Pop"));
        let lower = html.to_ascii_lowercase();
        for forbidden in ["sonic", "embedding", "centroid", "cosine", "quantile", "pipeline"] {
            assert!(!lower.contains(forbidden), "unexpected jargon: {forbidden}");
        }
    }
}
