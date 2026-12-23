//! Track Sound Profile & "Sounds Like This" section rendered inside `StudioRightDrawer`'s
//! `InspectorTabBody` (320px width). Uses strictly human-translated music language and
//! supports both online full profiles and offline synced library neighbors on Desktop.

use dioxus::prelude::*;
use shared::vibe::{AudioAnalysisTier, SimilarLibraryTrack, TrackSoundProfile};
use soulbeet_i18n::use_i18n;

use crate::{
    ArtFallbackKind, CoverImage, IconCloudOff, IconListPlus, IconPlay, IconRadio, IconRefreshCw,
    PlayerTrack,
};

use super::CoverArtMode;

/// Compact Track Sound Profile + "Sounds Like This" card tuned for 320px Inspector drawers.
#[component]
pub fn TrackSoundProfileSection(
    track: PlayerTrack,
    #[props(default)] profile: Option<TrackSoundProfile>,
    #[props(default)] loading: bool,
    #[props(default)] error: Option<String>,
    #[props(default)] offline_mode: bool,
    #[props(default)] cover_mode: CoverArtMode,
    #[props(default)] on_retry: Option<EventHandler<String>>,
    #[props(default)] on_play_similar: Option<EventHandler<SimilarLibraryTrack>>,
    #[props(default)] on_play_next_similar: Option<EventHandler<SimilarLibraryTrack>>,
    #[props(default)] on_drift_from_here: Option<EventHandler<(PlayerTrack, Vec<SimilarLibraryTrack>)>>,
    #[props(default)] on_jump_to_style: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    // Pending discovery previews are excluded from library sound profiles.
    if track.is_discovery || track.id.trim().is_empty() {
        return rsx! {};
    }

    // Never flash a stale profile from a previously inspected song.
    let matching_profile = profile.filter(|p| p.song_id == track.id);

    if loading && matching_profile.is_none() {
        return rsx! {
            div {
                role: "status",
                aria_label: "{t.vibe_profile_loading_aria()}",
                class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3.5 space-y-3 animate-pulse motion-reduce:animate-none",
                div { class: "flex items-center justify-between gap-2",
                    div { class: "h-3 w-24 rounded bg-beet-surface-high" }
                    div { class: "h-4 w-14 rounded-full bg-beet-surface-high" }
                }
                div { class: "grid grid-cols-2 gap-2",
                    div { class: "h-12 rounded-[8px] bg-beet-surface-high" }
                    div { class: "h-12 rounded-[8px] bg-beet-surface-high" }
                }
                div { class: "space-y-2 pt-1",
                    for idx in 0..3 {
                        div {
                            key: "sp-skel-{idx}",
                            class: "h-11 rounded-[8px] bg-beet-surface-low",
                        }
                    }
                }
            }
        };
    }

    if let Some(ref err_msg) = error {
        if matching_profile.is_none() {
            let retry_id = track.id.clone();
            return rsx! {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3.5 space-y-2.5",
                    div { class: "flex items-center justify-between gap-2",
                        p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                            "{t.vibe_profile_sound_profile()}"
                        }
                        if let Some(retry_cb) = on_retry {
                            button {
                                r#type: "button",
                                aria_label: "{t.vibe_profile_retry_aria()}",
                                class: "inline-flex items-center gap-1 h-7 px-2 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle text-[11px] font-medium text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors shrink-0",
                                onclick: move |_| retry_cb.call(retry_id.clone()),
                                IconRefreshCw { size: 12 }
                                span { "{t.errors_retry()}" }
                            }
                        }
                    }
                    p { class: "text-[12px] text-beet-text-secondary leading-relaxed",
                        "{err_msg}"
                    }
                }
            };
        }
    }

    let Some(prof) = matching_profile else {
        return rsx! {};
    };

    let is_library_only =
        prof.tier == AudioAnalysisTier::LibraryOnly && !prof.has_audio_profile;
    let heading_label = if is_library_only {
        t.vibe_profile_library_details()
    } else {
        t.vibe_profile_sound_profile()
    };
    let similar_heading = if is_library_only {
        t.vibe_profile_similar_library()
    } else {
        t.vibe_profile_sounds_like_this()
    };
    let energy_level = prof.energy_level.map(|lvl| lvl.clamp(1, 5));
    let show_metrics_grid = energy_level.is_some() || prof.pace_bpm.is_some();
    let metrics_grid_class = if energy_level.is_some() && prof.pace_bpm.is_some() {
        "grid grid-cols-2 gap-2 min-w-0"
    } else {
        "grid grid-cols-1 gap-2 min-w-0"
    };

    let drift_track = track.clone();
    let drift_similar = prof.similar_tracks.clone();
    let drift_disabled = offline_mode && prof.similar_tracks.is_empty();

    rsx! {
        div { class: "space-y-3 min-w-0",
            // Sound Profile / Library Details Card
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3.5 space-y-3 min-w-0",
                div { class: "flex items-center justify-between gap-2 min-w-0",
                    p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary truncate",
                        "{heading_label}"
                    }
                    if let Some(ref key_label) = prof.musical_key {
                        span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 tabular-nums-mono text-[10px] font-semibold text-beet-leaf-text shrink-0",
                            "{key_label}"
                        }
                    } else if prof.tier == AudioAnalysisTier::BasicAudio {
                        span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/30 tabular-nums-mono text-[10px] font-semibold text-beet-gold shrink-0",
                            "{t.vibe_profile_partial_scan()}"
                        }
                    }
                }

                if show_metrics_grid {
                    div { class: "{metrics_grid_class}",
                        if let Some(level) = energy_level {
                            div { class: "rounded-[8px] bg-beet-surface-low border border-beet-border-subtle px-2.5 py-2 space-y-1.5 min-w-0",
                                span { class: "block text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                    "{t.vibe_mood_energy()}"
                                }
                                div { class: "flex items-center justify-between gap-1.5 min-w-0",
                                    span { class: "text-[12px] font-semibold text-beet-text-primary truncate min-w-0",
                                        {prof.energy_label.as_deref().unwrap_or_else(|| t.vibe_energy_warm())}
                                    }
                                    div {
                                        class: "flex items-center gap-[3px] shrink-0",
                                        aria_label: "{t.vibe_profile_energy_level_aria(level)}",
                                        for bar in 1u8..=5u8 {
                                            span {
                                                key: "ebar-{bar}",
                                                class: if bar <= level {
                                                    "w-[6px] h-[11px] rounded-[2px] bg-beet-leaf-solid"
                                                } else {
                                                    "w-[6px] h-[11px] rounded-[2px] bg-beet-surface-highest"
                                                },
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(bpm) = prof.pace_bpm {
                            div { class: "rounded-[8px] bg-beet-surface-low border border-beet-border-subtle px-2.5 py-2 space-y-1.5 min-w-0",
                                div { class: "flex items-center justify-between gap-1.5 min-w-0",
                                    span { class: "text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary shrink-0",
                                        "{t.vibe_mood_pace()}"
                                    }
                                    span { class: "tabular-nums-mono text-[10.5px] font-medium text-beet-text-tertiary shrink-0",
                                        "{t.vibe_profile_bpm_value(bpm)}"
                                    }
                                }
                                p { class: "text-[12px] font-semibold text-beet-text-primary truncate min-w-0",
                                    {prof.pace_label.as_deref().unwrap_or_else(|| t.vibe_pace_steady())}
                                }
                            }
                        }
                    }
                }

                if !prof.character_tags.is_empty() {
                    div { class: "flex flex-wrap gap-1.5",
                        for tag in prof.character_tags.iter() {
                            span {
                                key: "ctag-{tag}",
                                class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-[11px] font-medium text-beet-text-primary max-w-full truncate",
                                "{tag}"
                            }
                        }
                    }
                }

                if !prof.styles.is_empty() {
                    div { class: "flex flex-wrap gap-1.5",
                        for style_label in prof.styles.iter() {
                            if let Some(jump_cb) = on_jump_to_style {
                                {
                                    let st = style_label.clone();
                                    rsx! {
                                        button {
                                            key: "st-{style_label}",
                                            r#type: "button",
                                            title: "{t.vibe_profile_jump_to_style(style_label)}",
                                            class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-[11px] font-medium text-beet-accent-text hover:brightness-110 cursor-pointer transition-[filter] max-w-full truncate",
                                            onclick: move |_| jump_cb.call(st.clone()),
                                            "{style_label}"
                                        }
                                    }
                                }
                            } else {
                                span {
                                    key: "st-{style_label}",
                                    class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-[11px] font-medium text-beet-accent-text max-w-full truncate",
                                    "{style_label}"
                                }
                            }
                        }
                    }
                }

                if offline_mode {
                    div { class: "flex items-center gap-1.5 text-[11px] text-beet-text-tertiary leading-snug",
                        IconCloudOff { size: 12, class: "shrink-0 text-beet-gold".to_string() }
                        span { "{t.vibe_profile_offline_note()}" }
                    }
                } else if is_library_only {
                    p { class: "text-[11px] text-beet-text-tertiary leading-snug",
                        "{t.vibe_profile_library_only_note()}"
                    }
                }
            }

            // Drift From Here primary CTA
            if let Some(drift_cb) = on_drift_from_here {
                button {
                    r#type: "button",
                    disabled: drift_disabled,
                    title: "{t.vibe_profile_drift_title()}",
                    class: "w-full inline-flex items-center justify-center gap-2 min-h-[38px] px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12.5px] font-bold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed cursor-pointer transition-[filter]",
                    onclick: move |_| drift_cb.call((drift_track.clone(), drift_similar.clone())),
                    IconRadio { size: 14 }
                    span { "{t.vibe_profile_drift_cta()}" }
                }
            }

            // Sounds Like This list
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3 space-y-2.5 min-w-0",
                div { class: "flex items-center justify-between gap-2 min-w-0",
                    p { class: "text-[12px] font-bold text-beet-text-primary truncate",
                        "{similar_heading}"
                    }
                    span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary shrink-0",
                        "{t.vibe_profile_in_library_count(prof.similar_tracks.len())}"
                    }
                }

                if prof.similar_tracks.is_empty() {
                    p { class: "text-[12px] text-beet-text-tertiary py-1 leading-relaxed",
                        if offline_mode {
                            "{t.vibe_profile_no_similar_offline()}"
                        } else {
                            "{t.vibe_profile_no_similar()}"
                        }
                    }
                } else {
                    div { class: "space-y-1.5 min-w-0",
                        for sim in prof.similar_tracks.iter() {
                            {
                                let sim_play = sim.clone();
                                let sim_next = sim.clone();
                                let art_url = cover_mode.url_for(
                                    sim.cover_art_id.as_deref().or(Some(sim.song_id.as_str())),
                                    128,
                                );
                                rsx! {
                                    div {
                                        key: "sim-{sim.song_id}",
                                        class: "flex items-center gap-2 p-1.5 rounded-[9px] bg-beet-surface-low border border-beet-border-subtle hover:border-beet-border-default transition-colors min-w-0",
                                        div { class: "w-9 h-9 rounded-[6px] overflow-hidden shrink-0",
                                            CoverImage {
                                                src: art_url,
                                                alt: t.vibe_mood_cover_alt(&sim.title),
                                                kind: ArtFallbackKind::Track,
                                                icon_size: 14,
                                            }
                                        }
                                        div { class: "flex-1 min-w-0",
                                            p {
                                                title: "{sim.title}",
                                                class: "text-[12px] font-semibold text-beet-text-primary truncate leading-tight",
                                                "{sim.title}"
                                            }
                                            p {
                                                title: "{sim.artist}",
                                                class: "text-[11px] text-beet-text-secondary truncate leading-tight mt-0.5",
                                                "{sim.artist}"
                                            }
                                            p {
                                                title: "{sim.match_reason}",
                                                class: "text-[10.5px] text-beet-leaf-text truncate leading-tight mt-0.5",
                                                "{sim.match_reason}"
                                            }
                                        }
                                        div { class: "flex items-center gap-1 shrink-0",
                                            if let Some(play_cb) = on_play_similar {
                                                button {
                                                    r#type: "button",
                                                    title: "{t.vibe_profile_play_now_title()}",
                                                    aria_label: "{t.mix_card_play_aria(&sim.title)}",
                                                    class: "w-9 h-9 md:w-7 md:h-7 rounded-full inline-flex items-center justify-center bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary hover:bg-beet-leaf-solid hover:text-beet-leaf-ink hover:border-beet-leaf-solid cursor-pointer transition-colors",
                                                    onclick: move |_| play_cb.call(sim_play.clone()),
                                                    IconPlay { size: 11, filled: true }
                                                }
                                            }
                                            if let Some(next_cb) = on_play_next_similar {
                                                button {
                                                    r#type: "button",
                                                    title: "{t.vibe_profile_play_next_title()}",
                                                    aria_label: "{t.vibe_profile_play_next_aria(&sim.title)}",
                                                    class: "w-9 h-9 md:w-7 md:h-7 rounded-full inline-flex items-center justify-center bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-strong cursor-pointer transition-colors",
                                                    onclick: move |_| next_cb.call(sim_next.clone()),
                                                    IconListPlus { size: 12 }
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_profile() -> TrackSoundProfile {
        TrackSoundProfile {
            song_id: "song-1".into(),
            tier: AudioAnalysisTier::FullAudio,
            has_audio_profile: true,
            energy_level: Some(3),
            energy_label: Some("Warm".into()),
            pace_bpm: Some(96),
            pace_label: Some("Steady".into()),
            musical_key: Some("A minor".into()),
            character_tags: vec!["Acoustic".into(), "Late Night".into()],
            styles: vec!["Dream Pop".into(), "Trip Hop".into()],
            similar_tracks: vec![SimilarLibraryTrack {
                song_id: "song-2".into(),
                title: "A Very Long Track Title That Must Truncate Cleanly".into(),
                artist: "Artist With A Long Name".into(),
                album: Some("Night Tape".into()),
                cover_art_id: Some("cov-2".into()),
                duration_s: Some(240),
                rating: Some(5),
                starred: true,
                suffix: Some("flac".into()),
                content_type: None,
                match_reason: "Close match".into(),
            }],
        }
    }

    #[test]
    fn renders_warm_sound_profile_without_technical_jargon() {
        let mut dom = VirtualDom::new(|| {
            let track = PlayerTrack {
                id: "song-1".into(),
                title: "Seed Track".into(),
                artist: "Seed Artist".into(),
                ..Default::default()
            };
            rsx! {
                TrackSoundProfileSection {
                    track,
                    profile: Some(sample_profile()),
                    on_drift_from_here: Some(EventHandler::new(|_| {})),
                    on_play_similar: Some(EventHandler::new(|_| {})),
                    on_play_next_similar: Some(EventHandler::new(|_| {})),
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Sound Profile"));
        assert!(html.contains("A minor"));
        assert!(html.contains("96 BPM"));
        assert!(html.contains("grid-cols-2"));
        assert!(html.contains("Drift From Here"));
        assert!(html.contains("Sounds Like This"));
        assert!(html.contains("Close match"));
        let lower = html.to_ascii_lowercase();
        for forbidden in ["sonic", "embedding", "centroid", "cosine", "quantile", "pipeline"] {
            assert!(!lower.contains(forbidden), "unexpected jargon: {forbidden}");
        }
    }

    #[test]
    fn pace_only_metric_card_uses_single_column_grid() {
        let mut dom = VirtualDom::new(|| {
            let track = PlayerTrack {
                id: "song-1".into(),
                title: "Seed Track".into(),
                artist: "Seed Artist".into(),
                ..Default::default()
            };
            let mut prof = sample_profile();
            prof.energy_level = None;
            prof.energy_label = None;
            prof.pace_label = Some("Mid-tempo".into());
            rsx! {
                TrackSoundProfileSection {
                    track,
                    profile: Some(prof),
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("grid-cols-1"));
        assert!(!html.contains("grid-cols-2"));
        assert!(html.contains("Mid-tempo"));
        assert!(html.contains("96 BPM"));
    }

    #[test]
    fn skips_stale_profile_for_different_song_id() {
        let mut dom = VirtualDom::new(|| {
            let track = PlayerTrack {
                id: "other-song".into(),
                title: "Other".into(),
                artist: "Other".into(),
                ..Default::default()
            };
            rsx! {
                TrackSoundProfileSection {
                    track,
                    profile: Some(sample_profile()),
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("A minor"));
        assert!(!html.contains("Sounds Like This"));
    }
}
