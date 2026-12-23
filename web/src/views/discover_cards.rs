//! Shared Discover & Home sleeve cards and two-level preview modals.
//!
//! All user-facing copy uses warm, plain music language with zero technical or
//! internal scoring terminology.

use std::collections::HashMap;

use dioxus::prelude::*;
use shared::recommendation::{ContextualMixSummary, CultureSteering};
use ui::i18n::{
    format_decade_label_localized, format_mix_prep_status_localized,
    format_mix_subtitle_localized, format_mix_title_localized, format_mix_window_badge_localized,
};
use ui::{
    format_daily_mix_tags, format_duration, format_mix_sleeve_tag_localized, friendly_error,
    mix_sleeve_theme, normalize_mix_slug, render_mix_sleeve_art_for_layout,
    render_mix_sleeve_stage, use_i18n, use_player, ArtFallbackKind, CoverImage, IconChevronRight,
    IconPause, IconPlay, IconRefreshCw, MixSleeveLayout, Modal, PlayerTrack, Translator,
};

use crate::auth::use_auth;
use crate::web_player::{is_player_track_hidden_by_pending_drop, use_studio};

fn steering_blend_label(steering: CultureSteering, t: Translator) -> &'static str {
    match steering {
        CultureSteering::MoreLocal => t.discover_culture_local_leaning(),
        CultureSteering::Balanced => t.discover_culture_balanced(),
        CultureSteering::MoreInternational => t.discover_culture_intl_leaning(),
    }
}

/// Slim horizontal Seasonal Spotlight banner for Discover and Home.
/// Clicking the banner opens Mix Detail (where Culture Steering lives); the Play button plays immediately.
#[component]
pub fn SeasonalSpotlightStrip(
    pack: ContextualMixSummary,
    #[props(default)] is_active: bool,
    on_play: EventHandler<String>,
    on_open: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let theme = mix_sleeve_theme(&pack.slug);
    let title = format_mix_title_localized(&pack, t);
    let window_badge = format_mix_window_badge_localized(&pack, t);
    let prep_status = format_mix_prep_status_localized(&pack, t);
    let is_active_prep = pack.is_actively_preparing();
    let steering_label =
        steering_blend_label(pack.steering.unwrap_or(CultureSteering::Balanced), t);
    let tracks_label = t.mix_card_tracks_lower(u64::from(pack.track_count));
    let subtitle_line = if pack.track_count == 0 {
        prep_status
            .clone()
            .unwrap_or_else(|| t.mix_prep_preparing_seasonal_tracks().to_string())
    } else {
        t.discover_seasonal_blend_subtitle(&tracks_label, steering_label)
    };
    let slug_open = pack.slug.clone();
    let slug_play = pack.slug.clone();
    let play_disabled = pack.track_count == 0;
    let active_ring = if is_active {
        " ring-1 ring-white/30"
    } else {
        ""
    };

    rsx! {
        article {
            "data-mix-sleeve-host": "true",
            class: "group relative min-h-[112px] rounded-[15px] border flex items-center justify-between gap-4 px-4 sm:px-5 py-3.5 transition-[transform,filter,border-color] duration-150 hover:-translate-y-0.5 hover:brightness-105 active:scale-[0.99]{active_ring}",
            style: "background:{theme.background};border-color:{theme.border};",

            div {
                class: "absolute inset-0 overflow-hidden rounded-[15px] pointer-events-none",
                aria_hidden: "true",
                {render_mix_sleeve_stage(
                    &pack.slug,
                    &format!("seasonal-strip-{}", pack.slug),
                    MixSleeveLayout::Wide,
                    is_active,
                    true,
                )}
                div {
                    class: "absolute inset-0",
                    style: "background:linear-gradient(95deg, rgba(11, 4, 20, 0.78) 0%, rgba(11, 4, 20, 0.48) 58%, rgba(11, 4, 20, 0.14) 100%);",
                }
            }

            button {
                r#type: "button",
                aria_label: t.mix_card_open_aria(&title),
                class: "absolute inset-0 z-0 rounded-[15px] cursor-pointer",
                onclick: move |_| on_open.call(slug_open.clone()),
            }

            div { class: "relative z-10 pointer-events-none min-w-0 flex-1 space-y-1",
                div { class: "flex flex-wrap items-center gap-1.5 min-w-0",
                    span {
                        class: "inline-flex items-center px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] shrink-0",
                        style: "background:{theme.pill_bg};color:{theme.pill_fg};border-color:{theme.border};",
                        "{t.discover_seasonal_spotlight()}"
                    }
                    if let Some(ref win) = window_badge {
                        span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.05em] text-beet-text-tertiary truncate",
                            "{win}"
                        }
                    }
                    if let Some(ref prep) = prep_status {
                        span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-black/55 border border-beet-accent/35 text-beet-accent-text tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.05em]",
                            if is_active_prep {
                                span { class: "w-1.5 h-1.5 rounded-full bg-beet-accent animate-pulse motion-reduce:animate-none shrink-0" }
                            }
                            span { class: "truncate", "{prep}" }
                        }
                    }
                }
                h3 { class: "text-[18px] sm:text-[20px] font-bold tracking-[-0.025em] leading-tight text-beet-text-primary truncate",
                    "{title}"
                }
                p { class: "text-[12px] sm:text-[13px] text-beet-text-secondary truncate",
                    "{subtitle_line}"
                }
            }

            button {
                r#type: "button",
                disabled: play_disabled,
                aria_label: t.mix_card_play_aria(&title),
                title: t.mix_card_play_aria(&title),
                class: "relative z-10 w-11 h-11 rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center shrink-0 shadow-lg hover:brightness-105 hover:scale-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-[transform,filter] cursor-pointer",
                onclick: move |evt| {
                    evt.stop_propagation();
                    on_play.call(slug_play.clone());
                },
                IconPlay { size: 16, filled: true, class: "ml-0.5".to_string() }
            }
        }
    }
}

/// Compact atmospheric Moment card with direct Play button and click-to-open detail.
#[component]
pub fn MomentSleeveCard(
    mix: ContextualMixSummary,
    #[props(default = "moment".to_string())] id_prefix: String,
    #[props(default)] is_active: bool,
    #[props(default)] class: String,
    on_play: EventHandler<String>,
    on_open: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let theme = mix_sleeve_theme(&mix.slug);
    let tag = format_mix_sleeve_tag_localized(&mix, t);
    let title = format_mix_title_localized(&mix, t);
    let subtitle = format_mix_subtitle_localized(&mix, t);
    let slug_open = mix.slug.clone();
    let slug_play = mix.slug.clone();
    let art_prefix = format!("{id_prefix}-{}", mix.slug);
    let active_ring = if is_active {
        " ring-1 ring-white/30"
    } else {
        ""
    };

    rsx! {
        article {
            "data-mix-sleeve-host": "true",
            class: "group relative h-[144px] rounded-[15px] border flex flex-col justify-between p-3.5 text-left transition-[transform,filter,border-color] duration-150 hover:-translate-y-0.5 hover:brightness-110 active:scale-[0.99] min-w-0{active_ring} {class}",
            style: "background:{theme.background};border-color:{theme.border};",

            div {
                class: "absolute inset-0 overflow-hidden rounded-[15px] pointer-events-none",
                aria_hidden: "true",
                {render_mix_sleeve_stage(&mix.slug, &art_prefix, MixSleeveLayout::Wide, is_active, true)}
                div {
                    class: "absolute inset-0",
                    style: "background:linear-gradient(180deg, rgba(11, 4, 20, 0.24) 0%, rgba(11, 4, 20, 0.34) 48%, rgba(11, 4, 20, 0.78) 100%);",
                }
            }

            button {
                r#type: "button",
                aria_label: t.mix_card_open_aria(&title),
                class: "absolute inset-0 z-0 rounded-[15px] cursor-pointer",
                onclick: move |_| on_open.call(slug_open.clone()),
            }

            div { class: "relative z-10 pointer-events-none flex items-center justify-between gap-2 min-w-0",
                span {
                    class: "min-w-0 max-w-full inline-flex items-center px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] pointer-events-none",
                    style: "background:{theme.pill_bg};color:{theme.pill_fg};border-color:{theme.border};",
                    span { class: "truncate", "{tag}" }
                }
                button {
                    r#type: "button",
                    aria_label: t.mix_card_play_aria(&title),
                    title: t.mix_card_play_aria(&title),
                    class: "pointer-events-auto w-11 h-11 sm:w-9 sm:h-9 rounded-full bg-black/55 backdrop-blur-sm border border-white/20 text-beet-text-primary hover:bg-beet-leaf-solid hover:text-beet-leaf-ink hover:border-transparent flex items-center justify-center shrink-0 transition-colors cursor-pointer",
                    onclick: move |evt| {
                        evt.stop_propagation();
                        on_play.call(slug_play.clone());
                    },
                    IconPlay { size: 14, filled: true, class: "ml-0.5".to_string() }
                }
            }

            div { class: "relative z-10 pointer-events-none min-w-0",
                h3 { class: "text-[16px] font-bold tracking-[-0.02em] leading-snug text-beet-text-primary truncate",
                    "{title}"
                }
                p { class: "text-[12px] text-beet-text-secondary/90 truncate mt-0.5",
                    "{subtitle}"
                }
            }
        }
    }
}

/// Two-zone Daily Mix sleeve card with bespoke radial artwork header, anchor artists, genres, and track count.
#[component]
pub fn DailyMixCard(
    mix: ContextualMixSummary,
    #[props(default = "daily".to_string())] id_prefix: String,
    #[props(default)] is_active: bool,
    #[props(default)] class: String,
    on_play: EventHandler<String>,
    on_open: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let theme = mix_sleeve_theme(&mix.slug);
    let tag = format_mix_sleeve_tag_localized(&mix, t);
    let title = format_mix_title_localized(&mix, t);
    let artists_line = format_mix_subtitle_localized(&mix, t);
    let tags_line = format_daily_mix_tags(&mix);
    let tracks_label = t.mix_card_tracks_lower(u64::from(mix.track_count));
    let slug_open = mix.slug.clone();
    let slug_play = mix.slug.clone();
    let art_prefix = format!("{id_prefix}-{}", mix.slug);
    let active_ring = if is_active {
        " ring-1 ring-white/30"
    } else {
        ""
    };

    rsx! {
        article {
            class: "group relative rounded-[15px] bg-beet-surface-low border hover:-translate-y-0.5 transition-[transform,border-color] duration-150 overflow-hidden flex flex-col text-left min-w-0{active_ring} {class}",
            style: "border-color:{theme.border};",

            button {
                r#type: "button",
                aria_label: t.mix_card_open_aria(&title),
                class: "absolute inset-0 z-0 rounded-[15px] cursor-pointer",
                onclick: move |_| on_open.call(slug_open.clone()),
            }

            div { class: "relative h-[112px] overflow-hidden bg-beet-sunken shrink-0 pointer-events-none",
                div {
                    class: "absolute inset-0 pointer-events-none",
                    aria_hidden: "true",
                    {render_mix_sleeve_art_for_layout(&mix.slug, &art_prefix, MixSleeveLayout::Wide)}
                }
                div {
                    class: "absolute inset-0 pointer-events-none",
                    aria_hidden: "true",
                    style: "background:linear-gradient(180deg, rgba(11, 3, 18, 0.14) 0%, rgba(11, 3, 18, 0.80) 100%);",
                }
                div { class: "relative z-10 h-full p-3 flex flex-col justify-between pointer-events-none",
                    div { class: "flex items-center justify-between gap-2 min-w-0",
                        span {
                            class: "min-w-0 max-w-full inline-flex items-center px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] pointer-events-none",
                            style: "background:{theme.pill_bg};color:{theme.pill_fg};border-color:{theme.border};",
                            span { class: "truncate", "{tag}" }
                        }
                        button {
                            r#type: "button",
                            aria_label: t.mix_card_play_aria(&title),
                            title: t.mix_card_play_aria(&title),
                            class: "pointer-events-auto w-11 h-11 sm:w-9 sm:h-9 rounded-full bg-black/55 backdrop-blur-sm border border-white/20 text-beet-text-primary hover:bg-beet-leaf-solid hover:text-beet-leaf-ink hover:border-transparent flex items-center justify-center shrink-0 transition-colors cursor-pointer",
                            onclick: move |evt| {
                                evt.stop_propagation();
                                on_play.call(slug_play.clone());
                            },
                            IconPlay { size: 14, filled: true, class: "ml-0.5".to_string() }
                        }
                    }
                    h3 { class: "pointer-events-none text-[16px] font-bold tracking-[-0.025em] leading-tight text-beet-text-primary truncate",
                        "{title}"
                    }
                }
            }

            div { class: "relative z-10 pointer-events-none px-3 py-2.5 flex flex-col gap-1 min-w-0",
                p {
                    class: "text-[12px] text-beet-text-secondary truncate",
                    title: "{artists_line}",
                    "{artists_line}"
                }
                div { class: "flex items-center justify-between gap-2 min-w-0",
                    if let Some(ref tags) = tags_line {
                        span { class: "text-[11px] text-beet-text-tertiary truncate min-w-0",
                            "{tags}"
                        }
                    } else {
                        span { class: "text-[11px] text-beet-text-tertiary truncate min-w-0",
                            "{t.mix_card_from_your_library()}"
                        }
                    }
                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                        "{tracks_label}"
                    }
                }
            }
        }
    }
}

/// Compact horizontal mini-sleeve for Rolling Discovery mixes (Fresh Picks, Comfort Zone, Deep Cuts).
#[component]
pub fn RollingMiniSleeve(
    mix: ContextualMixSummary,
    #[props(default = "rolling".to_string())] id_prefix: String,
    #[props(default)] is_active: bool,
    #[props(default)] class: String,
    on_play: EventHandler<String>,
    on_open: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let theme = mix_sleeve_theme(&mix.slug);
    let title = format_mix_title_localized(&mix, t);
    let slug_open = mix.slug.clone();
    let slug_play = mix.slug.clone();
    let art_prefix = format!("{id_prefix}-{}", mix.slug);
    let play_disabled = mix.track_count == 0;
    let status_line = if mix.track_count == 0 {
        format_mix_prep_status_localized(&mix, t)
            .unwrap_or_else(|| t.mix_prep_ready_on_refresh().to_string())
    } else {
        t.mix_card_tracks_lower(u64::from(mix.track_count))
    };
    let active_ring = if is_active {
        " ring-1 ring-white/30"
    } else {
        ""
    };

    rsx! {
        article {
            class: "group relative min-h-[64px] rounded-[12px] bg-beet-surface-low hover:bg-beet-surface border border-beet-border-default hover:border-beet-border-strong px-3 py-2.5 flex items-center gap-3 transition-[transform,background-color,border-color] duration-150 hover:-translate-y-0.5 min-w-0{active_ring} {class}",

            button {
                r#type: "button",
                aria_label: t.mix_card_open_aria(&title),
                class: "absolute inset-0 z-0 rounded-[12px] cursor-pointer",
                onclick: move |_| on_open.call(slug_open.clone()),
            }

            div {
                class: "relative z-10 pointer-events-none w-10 h-10 rounded-[8px] overflow-hidden shrink-0 border",
                style: "background:{theme.background};border-color:{theme.border};",
                {render_mix_sleeve_art_for_layout(&mix.slug, &art_prefix, MixSleeveLayout::Square)}
            }

            div { class: "relative z-10 pointer-events-none min-w-0 flex-1",
                h4 { class: "text-[13px] font-semibold tracking-[-0.01em] text-beet-text-primary truncate",
                    "{title}"
                }
                p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary truncate mt-0.5",
                    "{status_line}"
                }
            }

            button {
                r#type: "button",
                disabled: play_disabled,
                aria_label: t.mix_card_play_aria(&title),
                title: t.mix_card_play_aria(&title),
                class: "relative z-10 w-11 h-11 sm:w-9 sm:h-9 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-leaf-solid hover:text-beet-leaf-ink hover:border-transparent flex items-center justify-center shrink-0 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                onclick: move |evt| {
                    evt.stop_propagation();
                    on_play.call(slug_play.clone());
                },
                IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
            }
        }
    }
}

/// Vault sleeve card for Forgotten Gems and Fresh Arrivals.
#[component]
pub fn VaultSleeveCard(
    mix: ContextualMixSummary,
    #[props(default = "vault".to_string())] id_prefix: String,
    #[props(default)] is_active: bool,
    on_play: EventHandler<String>,
    on_open: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let theme = mix_sleeve_theme(&mix.slug);
    let title = format_mix_title_localized(&mix, t);
    let subtitle = match normalize_mix_slug(&mix.slug).as_str() {
        "forgotten_gems" => t.mix_subtitle_vault_forgotten_short().to_string(),
        "fresh_arrivals" => t.mix_subtitle_vault_fresh_short().to_string(),
        _ => format_mix_subtitle_localized(&mix, t),
    };
    let tracks_label = t.mix_card_tracks_lower(u64::from(mix.track_count));
    let slug_open = mix.slug.clone();
    let slug_play = mix.slug.clone();
    let art_prefix = format!("{id_prefix}-{}", mix.slug);
    let active_ring = if is_active {
        " ring-1 ring-white/30"
    } else {
        ""
    };

    rsx! {
        article {
            "data-mix-sleeve-host": "true",
            class: "group relative min-h-[136px] rounded-[15px] border flex flex-col justify-between p-3.5 text-left transition-[transform,filter,border-color] duration-150 hover:-translate-y-0.5 hover:brightness-110 active:scale-[0.99] min-w-0{active_ring}",
            style: "background:{theme.background};border-color:{theme.border};",

            div {
                class: "absolute inset-0 overflow-hidden rounded-[15px] pointer-events-none",
                aria_hidden: "true",
                {render_mix_sleeve_stage(&mix.slug, &art_prefix, MixSleeveLayout::Wide, is_active, true)}
                div {
                    class: "absolute inset-0",
                    style: "background:linear-gradient(180deg, rgba(11, 4, 20, 0.20) 0%, rgba(11, 4, 20, 0.36) 50%, rgba(11, 4, 20, 0.80) 100%);",
                }
            }

            button {
                r#type: "button",
                aria_label: t.mix_card_open_aria(&title),
                class: "absolute inset-0 z-0 rounded-[15px] cursor-pointer",
                onclick: move |_| on_open.call(slug_open.clone()),
            }

            div { class: "relative z-10 pointer-events-none flex items-center justify-between gap-2 min-w-0",
                span { class: "tabular-nums-mono text-[11px] font-semibold text-beet-leaf-text truncate pointer-events-none",
                    "{tracks_label}"
                }
                button {
                    r#type: "button",
                    aria_label: t.mix_card_play_aria(&title),
                    title: t.mix_card_play_aria(&title),
                    class: "pointer-events-auto w-11 h-11 sm:w-9 sm:h-9 rounded-full bg-black/55 backdrop-blur-sm border border-white/20 text-beet-text-primary hover:bg-beet-leaf-solid hover:text-beet-leaf-ink hover:border-transparent flex items-center justify-center shrink-0 transition-colors cursor-pointer",
                    onclick: move |evt| {
                        evt.stop_propagation();
                        on_play.call(slug_play.clone());
                    },
                    IconPlay { size: 14, filled: true, class: "ml-0.5".to_string() }
                }
            }

            div { class: "relative z-10 pointer-events-none min-w-0",
                h3 { class: "text-[16px] font-bold tracking-[-0.02em] leading-snug text-beet-text-primary truncate",
                    "{title}"
                }
                p { class: "text-[12px] text-beet-text-secondary/85 truncate mt-0.5",
                    "{subtitle}"
                }
            }
        }
    }
}

/// Layered-vinyl Time Capsules hub sleeve aggregating qualifying decade mixes (>= 10 tracks).
#[component]
pub fn TimeCapsulesHubCard(
    decades: Vec<ContextualMixSummary>,
    #[props(default)] class: String,
    on_open: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let theme = mix_sleeve_theme("time_capsules");
    let count = decades.len();
    let count_label = t.discover_decade_count(count as u64);
    let decade_labels: Vec<String> = decades
        .iter()
        .map(|d| {
            format_decade_label_localized(&d.slug, t)
                .unwrap_or_else(|| format_mix_title_localized(d, t))
        })
        .collect();
    let summary_subtitle = decade_labels.join(" · ");

    rsx! {
        article {
            class: "group relative min-h-[136px] rounded-[15px] border flex flex-col justify-between p-3.5 text-left transition-[transform,filter,border-color] duration-150 hover:-translate-y-0.5 hover:brightness-110 active:scale-[0.99] min-w-0 {class}",
            style: "background:{theme.background};border-color:{theme.border};",

            div {
                class: "absolute inset-0 overflow-hidden rounded-[15px] pointer-events-none",
                aria_hidden: "true",
                {render_mix_sleeve_art_for_layout("time_capsules", "vault-capsules-hub", MixSleeveLayout::Wide)}
                div {
                    class: "absolute inset-0",
                    style: "background:linear-gradient(180deg, rgba(11, 4, 20, 0.16) 0%, rgba(11, 4, 20, 0.34) 50%, rgba(11, 4, 20, 0.78) 100%);",
                }
            }

            button {
                r#type: "button",
                aria_label: t.discover_open_time_capsules_aria(&summary_subtitle),
                class: "absolute inset-0 z-0 rounded-[15px] cursor-pointer",
                onclick: move |_| on_open.call(()),
            }

            div { class: "relative z-10 pointer-events-none flex items-center justify-between gap-2 min-w-0",
                span {
                    class: "inline-flex items-center px-2 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em]",
                    style: "background:{theme.pill_bg};color:{theme.pill_fg};border-color:{theme.border};",
                    "{count_label}"
                }
                span { class: "w-9 h-9 rounded-full bg-black/50 border border-white/20 text-beet-text-primary flex items-center justify-center shrink-0 group-hover:bg-beet-surface-highest transition-colors",
                    IconChevronRight { size: 15 }
                }
            }

            div { class: "relative z-10 pointer-events-none min-w-0 space-y-1.5",
                h3 { class: "text-[16px] font-bold tracking-[-0.02em] leading-snug text-beet-text-primary truncate",
                    "{t.discover_time_capsules()}"
                }
                div { class: "flex flex-wrap items-center gap-1.5",
                    for lbl in decade_labels.iter() {
                        span {
                            key: "cap-chip-{lbl}",
                            class: "tabular-nums-mono text-[10.5px] font-semibold px-2 py-0.5 rounded-full bg-black/50 border border-white/15 text-beet-text-primary",
                            "{lbl}"
                        }
                    }
                }
            }
        }
    }
}

/// Modal displaying selectable sleeves (All Moments or Time Capsules) with a direct Play
/// button on every card and a live track preview list right below in the same modal.
#[component]
pub fn MixSheetPreviewModal(
    title: String,
    subtitle: String,
    mixes: Vec<ContextualMixSummary>,
    #[props(default)] pinned_slugs: Vec<String>,
    #[props(default)] is_decade_mode: bool,
    on_play: EventHandler<String>,
    on_close: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let player = use_player();
    let studio = use_studio();

    let initial_slug = mixes.first().map(|m| m.slug.clone()).unwrap_or_default();
    let mut selected_slug = use_signal(move || initial_slug);
    let mut tracks_cache = use_signal(HashMap::<String, Vec<PlayerTrack>>::new);
    let mut loading_slug = use_signal(|| None::<String>);
    let mut preview_error = use_signal(|| None::<String>);
    let mut preview_req_id = use_signal(|| 0u64);
    let mut retry_tick = use_signal(|| 0u32);

    // Keep selected_slug valid if the available list changes while open.
    let active_slug = {
        let cur = selected_slug();
        if mixes.iter().any(|m| m.slug == cur) {
            cur
        } else {
            mixes.first().map(|m| m.slug.clone()).unwrap_or_default()
        }
    };

    use_effect(use_reactive(&active_slug, move |slug| {
        let _retry = retry_tick();
        if selected_slug.peek().as_str() != slug.as_str() {
            selected_slug.set(slug.clone());
        }
        // Always increment preview_req_id before early returns so switching to a cached
        // or empty sleeve immediately invalidates any in-flight fetch for another sleeve.
        let next_req = preview_req_id.peek().wrapping_add(1);
        preview_req_id.set(next_req);
        preview_error.set(None);
        if slug.is_empty() {
            loading_slug.set(None);
            return;
        }
        if tracks_cache.peek().contains_key(&slug) {
            loading_slug.set(None);
            return;
        }
        loading_slug.set(Some(slug.clone()));
        spawn(async move {
            match auth
                .call(api::get_contextual_mix_playlist(slug.clone(), Some(false)))
                .await
            {
                Ok(data) => {
                    if *preview_req_id.peek() == next_req {
                        let converted: Vec<PlayerTrack> = data
                            .tracks
                            .iter()
                            .map(|t| studio.track_from_contextual(t))
                            .collect();
                        tracks_cache.write().insert(slug, converted);
                        loading_slug.set(None);
                    }
                }
                Err(err) => {
                    if *preview_req_id.peek() == next_req {
                        preview_error.set(Some(friendly_error(&err)));
                        loading_slug.set(None);
                    }
                }
            }
        });
    }));

    let active_mix = mixes.iter().find(|m| m.slug == active_slug).cloned();
    let cached_tracks = tracks_cache.read().get(&active_slug).cloned();
    let pending_drops = studio.pending_drops.read();
    let visible_tracks: Vec<PlayerTrack> = cached_tracks
        .unwrap_or_default()
        .into_iter()
        .filter(|t| !is_player_track_hidden_by_pending_drop(&pending_drops, t))
        .collect();
    drop(pending_drops);
    let is_loading_preview = loading_slug().as_deref() == Some(active_slug.as_str());

    let grid_class = if is_decade_mode {
        match mixes.len() {
            1 => "grid grid-cols-1 max-w-sm gap-3",
            2 => "grid grid-cols-1 sm:grid-cols-2 gap-3",
            _ => "grid grid-cols-1 sm:grid-cols-3 gap-3",
        }
    } else {
        "grid grid-cols-2 sm:grid-cols-2 lg:grid-cols-3 gap-2.5"
    };

    rsx! {
        Modal {
            grows: true,
            on_close,
            max_width_class: Some("max-w-3xl".to_string()),
            header: rsx! {
                div { class: "min-w-0",
                    h2 { class: "text-[17px] font-bold tracking-[-0.02em] text-beet-text-primary truncate",
                        "{title}"
                    }
                    p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                        "{subtitle}"
                    }
                }
            },

            div { class: "space-y-4",
                // Selectable sleeves grid
                div { class: "{grid_class}",
                    for (idx, mix) in mixes.iter().enumerate() {
                        {
                            let theme = mix_sleeve_theme(&mix.slug);
                            let is_selected = mix.slug == active_slug;
                            let is_pinned = pinned_slugs.iter().any(|s| s == &mix.slug);
                            let mix_title = if is_decade_mode {
                                format_decade_label_localized(&mix.slug, t)
                                    .unwrap_or_else(|| format_mix_title_localized(mix, t))
                            } else {
                                format_mix_title_localized(mix, t)
                            };
                            let mix_sub = format_mix_subtitle_localized(mix, t);
                            let top_badge = if is_decade_mode {
                                t.mix_card_tracks_lower(u64::from(mix.track_count))
                            } else if is_pinned {
                                t.mix_card_active_now().to_string()
                            } else {
                                format_mix_sleeve_tag_localized(mix, t).to_string()
                            };
                            let slug_select = mix.slug.clone();
                            let slug_play = mix.slug.clone();
                            let card_min_h = if is_decade_mode { "min-h-[132px]" } else { "min-h-[104px]" };
                            let border_style = if is_selected {
                                "border-color:var(--beet-leaf-solid);box-shadow:0 0 0 1px var(--beet-leaf-solid);"
                            } else {
                                ""
                            };
                            let art_prefix = format!("sheet-{idx}-{}", mix.slug);

                            rsx! {
                                article {
                                    key: "sheet-sleeve-{mix.slug}",
                                    class: "group relative {card_min_h} rounded-[13px] border flex flex-col justify-between p-3.5 text-left transition-[transform,border-color] duration-150 hover:-translate-y-0.5 min-w-0 overflow-hidden",
                                    style: "background:{theme.background};border-color:{theme.border};{border_style}",

                                    div {
                                        class: "absolute inset-0 overflow-hidden rounded-[13px] pointer-events-none",
                                        aria_hidden: "true",
                                        {render_mix_sleeve_art_for_layout(&mix.slug, &art_prefix, MixSleeveLayout::Wide)}
                                        div {
                                            class: "absolute inset-0",
                                            style: "background:linear-gradient(180deg, rgba(11, 4, 20, 0.22) 0%, rgba(11, 4, 20, 0.42) 50%, rgba(11, 4, 20, 0.82) 100%);",
                                        }
                                    }

                                    button {
                                        r#type: "button",
                                        aria_pressed: if is_selected { "true" } else { "false" },
                                        aria_label: t.mix_card_preview_aria(&mix_title),
                                        class: "absolute inset-0 z-0 rounded-[13px] cursor-pointer",
                                        onclick: move |_| {
                                            preview_error.set(None);
                                            selected_slug.set(slug_select.clone());
                                        },
                                    }

                                    div { class: "relative z-10 pointer-events-none flex items-center justify-between gap-2 min-w-0",
                                        span {
                                            class: if is_selected || is_pinned {
                                                "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.05em] pointer-events-none truncate"
                                            } else {
                                                "inline-flex items-center px-2 py-0.5 rounded-full bg-black/45 border border-white/15 text-beet-text-secondary tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.05em] pointer-events-none truncate"
                                            },
                                            "{top_badge}"
                                        }
                                        button {
                                            r#type: "button",
                                            aria_label: t.mix_card_play_aria(&mix_title),
                                            title: t.mix_card_play_aria(&mix_title),
                                            class: "pointer-events-auto w-11 h-11 sm:w-9 sm:h-9 rounded-full bg-black/55 backdrop-blur-sm border border-white/20 text-beet-text-primary hover:bg-beet-leaf-solid hover:text-beet-leaf-ink hover:border-transparent flex items-center justify-center shrink-0 transition-colors cursor-pointer",
                                            onclick: move |evt| {
                                                evt.stop_propagation();
                                                on_play.call(slug_play.clone());
                                            },
                                            IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                                        }
                                    }

                                    div { class: "relative z-10 pointer-events-none min-w-0",
                                        if is_decade_mode {
                                            div { class: "text-[24px] font-bold tracking-[-0.03em] leading-none text-beet-text-primary",
                                                "{mix_title}"
                                            }
                                            p { class: "text-[11.5px] text-beet-text-secondary/90 truncate mt-1",
                                                "{mix_sub}"
                                            }
                                        } else {
                                            div { class: "text-[15px] font-bold tracking-[-0.02em] text-beet-text-primary truncate",
                                                "{mix_title}"
                                            }
                                            p { class: "text-[11.5px] text-beet-text-secondary/90 truncate mt-0.5",
                                                "{mix_sub}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Track preview panel right below inside the same modal
                if let Some(ref selected) = active_mix {
                    {
                        let preview_heading = if is_decade_mode {
                            let lbl = format_decade_label_localized(&selected.slug, t)
                                .unwrap_or_else(|| format_mix_title_localized(selected, t));
                            t.discover_time_capsule_heading(&lbl)
                        } else {
                            format_mix_title_localized(selected, t)
                        };
                        let play_btn_label = if is_decade_mode {
                            let lbl = format_decade_label_localized(&selected.slug, t)
                                .unwrap_or_else(|| format_mix_title_localized(selected, t));
                            t.mix_card_play_aria(&lbl)
                        } else {
                            t.mix_card_play_aria(format_mix_title_localized(selected, t))
                        };
                        let preview_sub = format_mix_subtitle_localized(selected, t);
                        let play_slug = selected.slug.clone();
                        let tracks_for_play_all = visible_tracks.clone();
                        let count_label = t.mix_card_tracks_lower(u64::from(selected.track_count));

                        rsx! {
                            section { class: "rounded-[12px] bg-beet-sunken border border-beet-border-default p-3.5 sm:p-4 space-y-3",
                                div { class: "flex flex-wrap items-center justify-between gap-2.5",
                                    div { class: "min-w-[140px] flex-1",
                                        h3 { class: "text-[15px] font-bold tracking-[-0.015em] text-beet-text-primary truncate",
                                            "{preview_heading}"
                                        }
                                        p { class: "text-[12px] text-beet-text-secondary truncate mt-0.5",
                                            "{preview_sub} · {count_label}"
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-[38px] px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12.5px] font-semibold hover:brightness-105 transition-[filter] shrink-0 cursor-pointer",
                                        onclick: move |_| {
                                            if !tracks_for_play_all.is_empty() {
                                                player.play_queue(tracks_for_play_all.clone(), 0);
                                                player.set_playback_source(Some(play_slug.clone()), None);
                                            } else {
                                                on_play.call(play_slug.clone());
                                            }
                                        },
                                        IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                                        span { class: "sm:hidden", "{t.vibe_studio_play()}" }
                                        span { class: "hidden sm:inline", "{play_btn_label}" }
                                    }
                                }

                                if is_loading_preview {
                                    div {
                                        role: "status",
                                        aria_label: "{t.discover_loading_preview_aria()}",
                                        class: "space-y-1.5",
                                        for i in 0..4 {
                                            div {
                                                key: "sheet-skel-{i}",
                                                class: "h-12 rounded-[8px] bg-beet-surface border border-beet-border-subtle px-3 flex items-center gap-3 animate-pulse motion-reduce:animate-none",
                                                div { class: "w-8 h-8 rounded-[6px] bg-beet-surface-high shrink-0" }
                                                div { class: "flex-1 min-w-0 space-y-1.5",
                                                    div { class: "h-3 w-40 max-w-[60%] rounded bg-beet-surface-high" }
                                                    div { class: "h-2.5 w-28 max-w-[40%] rounded bg-beet-surface-high/70" }
                                                }
                                            }
                                        }
                                    }
                                } else if let Some(ref err) = preview_error() {
                                    div { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle p-4 text-center space-y-2",
                                        p { class: "text-[12.5px] text-beet-text-secondary", "{err}" }
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-[38px] px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer",
                                            onclick: move |_| {
                                                preview_error.set(None);
                                                retry_tick += 1;
                                            },
                                            IconRefreshCw { size: 13 }
                                            span { "{t.vibe_mood_try_again()}" }
                                        }
                                    }
                                } else if visible_tracks.is_empty() {
                                    p { class: "text-center text-[12.5px] text-beet-text-tertiary py-5",
                                        "{t.discover_no_tracks_in_mix()}"
                                    }
                                } else {
                                    div {
                                        role: "list",
                                        aria_label: t.discover_preview_tracks_aria(&preview_heading),
                                        class: "space-y-1.5 sm:max-h-[300px] sm:overflow-y-auto pr-1 studio-scrollbar",
                                        for (idx, tr) in visible_tracks.iter().enumerate() {
                                            {
                                                let all_tracks = visible_tracks.clone();
                                                let play_src = active_slug.clone();
                                                let is_playing = !tr.id.is_empty() && player.is_track_playing(&tr.id);
                                                let sub_line = match tr.album.as_deref().map(str::trim).filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case(&tr.title)) {
                                                    Some(album) => format!("{} · {album}", tr.artist),
                                                    None => tr.artist.clone(),
                                                };
                                                let title_cls = if is_playing {
                                                    "text-[13px] font-semibold text-beet-leaf-text truncate"
                                                } else {
                                                    "text-[13px] font-semibold text-beet-text-primary truncate"
                                                };
                                                rsx! {
                                                    button {
                                                        key: "sheet-tr-{idx}-{tr.id}",
                                                        r#type: "button",
                                                        class: "w-full flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors cursor-pointer min-w-0",
                                                        onclick: move |_| {
                                                            if is_playing {
                                                                player.toggle_play_pause();
                                                            } else {
                                                                player.play_queue(all_tracks.clone(), idx);
                                                                player.set_playback_source(Some(play_src.clone()), None);
                                                            }
                                                        },
                                                        span { class: "w-5 text-center tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                                            if is_playing {
                                                                IconPause { size: 12, class: "text-beet-leaf-text mx-auto".to_string() }
                                                            } else {
                                                                "{idx + 1}"
                                                            }
                                                        }
                                                        div { class: "w-8 h-8 rounded-[6px] overflow-hidden bg-beet-surface-low border border-beet-border-subtle shrink-0",
                                                            CoverImage {
                                                                src: tr.cover_art_url.clone(),
                                                                alt: tr.title.clone(),
                                                                kind: ArtFallbackKind::Track,
                                                                icon_size: 14,
                                                            }
                                                        }
                                                        div { class: "min-w-0 flex-1",
                                                            div { class: "{title_cls}", "{tr.title}" }
                                                            div { class: "text-[11.5px] text-beet-text-secondary truncate", "{sub_line}" }
                                                        }
                                                        if let Some(dur) = tr.duration_secs {
                                                            span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                                                "{format_duration(dur)}"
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::recommendation::{ContextualMixKind, TasteIslandMeta};

    fn sample_mix(slug: &str, kind: ContextualMixKind, track_count: u32) -> ContextualMixSummary {
        ContextualMixSummary {
            slug: slug.to_string(),
            kind,
            i18n_key: format!("mix.{}.{}", kind.as_str(), slug),
            custom_name: None,
            custom_description: None,
            built_in: true,
            country_code: None,
            local_pct: None,
            owned_pct: 75,
            offline_priority: slug == "drive",
            exclude_from_core_taste: kind == ContextualMixKind::Seasonal,
            steering: None,
            active_from: None,
            active_until: None,
            expires_at: None,
            navidrome_playlist_id: None,
            weather_badge: None,
            track_count,
            target_tracks: 25,
            valid_until_unix_ms: None,
            preparation_state: None,
            preparation_phase: None,
            preparation_current: None,
            preparation_total: None,
            taste_island: None,
        }
    }

    #[test]
    fn daily_mix_card_renders_clean_artists_without_technical_metrics() {
        let mut dm = sample_mix("taste_island_core_1", ContextualMixKind::Moment, 42);
        dm.i18n_key = "mix.taste_island.core".to_string();
        dm.taste_island = Some(TasteIslandMeta {
            island_index: 1,
            specialty: None,
            anchor_artists: vec!["Kishi Bashi".into(), "Bon Iver".into()],
            top_tags: vec!["Indie Folk".into(), "Rock".into()],
            pool_size: 181,
            avg_bpm: Some(118),
            avg_energy_pct: Some(79),
        });

        let mut dom = VirtualDom::new_with_props(
            |mix: ContextualMixSummary| {
                rsx! {
                    DailyMixCard {
                        mix,
                        on_play: |_| {},
                        on_open: |_| {},
                    }
                }
            },
            dm,
        );
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);

        assert!(html.contains("Daily Mix 1"), "{html}");
        assert!(html.contains("Kishi Bashi · Bon Iver"), "{html}");
        assert!(html.contains("Indie Folk · Rock"), "{html}");
        assert!(html.contains("42 tracks"), "{html}");
        assert!(html.contains("Play Daily Mix 1"), "{html}");
        assert!(!html.contains("118"), "{html}");
        assert!(!html.contains("79"), "{html}");
        assert!(!html.contains("BPM"), "{html}");
        assert!(!html.contains("Taste Island"), "{html}");
    }

    #[test]
    fn time_capsules_hub_and_seasonal_strip_render_cleanly() {
        let d90 = sample_mix("decade_90s", ContextualMixKind::Moment, 22);
        let d2000 = sample_mix("decade_2000s", ContextualMixKind::Moment, 47);
        let seasonal = sample_mix("winter_holiday", ContextualMixKind::Seasonal, 25);

        let mut dom = VirtualDom::new_with_props(
            |(decades, pack): (Vec<ContextualMixSummary>, ContextualMixSummary)| {
                rsx! {
                    div {
                        SeasonalSpotlightStrip {
                            pack,
                            on_play: |_| {},
                            on_open: |_| {},
                        }
                        TimeCapsulesHubCard {
                            decades,
                            on_open: |_| {},
                        }
                    }
                }
            },
            (vec![d90, d2000], seasonal),
        );
        dom.rebuild_in_place();
        let html = dioxus::ssr::render(&dom);

        assert!(html.contains("Seasonal Spotlight"), "{html}");
        assert!(html.contains("Christmas Mix"), "{html}");
        assert!(html.contains("Play Christmas Mix"), "{html}");
        assert!(html.contains("Time Capsules"), "{html}");
        assert!(html.contains("2 Decades"), "{html}");
        assert!(html.contains(">1990s<"), "{html}");
        assert!(html.contains(">2000s<"), "{html}");
    }
}
