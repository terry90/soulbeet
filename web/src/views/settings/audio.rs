use super::*;

/// Formats a ReplayGain preamp offset in dB with an explicit sign (e.g., `+0.0 dB`, `-2.5 dB`).
fn format_preamp_db(db: f32) -> String {
    let clamped = sanitize_preamp_db(db);
    if clamped.abs() < 0.05 {
        "+0.0 dB".to_string()
    } else if clamped > 0.0 {
        format!("+{clamped:.1} dB")
    } else {
        format!("{clamped:.1} dB")
    }
}

pub(super) fn replaygain_mode_label(mode: ReplayGainMode, t: ui::Translator) -> &'static str {
    match mode {
        ReplayGainMode::Off => t.settings_audio_rg_off(),
        ReplayGainMode::Track => t.settings_audio_rg_track(),
        ReplayGainMode::Album => t.settings_audio_rg_album(),
        ReplayGainMode::Auto => t.settings_audio_rg_auto(),
    }
}

fn replaygain_mode_description(mode: ReplayGainMode, t: ui::Translator) -> &'static str {
    match mode {
        ReplayGainMode::Off => t.settings_audio_rg_desc_off(),
        ReplayGainMode::Track => t.settings_audio_rg_desc_track(),
        ReplayGainMode::Album => t.settings_audio_rg_desc_album(),
        ReplayGainMode::Auto => t.settings_audio_rg_desc_auto(),
    }
}

pub(super) fn endless_feel_label(feel: EndlessFeel, t: ui::Translator) -> &'static str {
    match feel {
        EndlessFeel::Tight => t.player_endless_feel_tight(),
        EndlessFeel::Balanced => t.player_endless_feel_balanced(),
        EndlessFeel::Adventurous => t.player_endless_feel_adventurous(),
    }
}

#[cfg(feature = "web")]
const LAST_MODE: &str = "soulbeet.web_player.last_enabled_gain.v1";

fn enabled_mode(stored: Option<&str>) -> ReplayGainMode {
    stored
        .map(ReplayGainMode::from_str_lossy)
        .filter(|m| *m != ReplayGainMode::Off)
        .unwrap_or_default()
}

pub(super) fn previous_mode() -> ReplayGainMode {
    #[cfg(feature = "web")]
    let stored = web_sys::window()
        .and_then(|w| w.local_storage().ok().flatten())
        .and_then(|s| s.get_item(LAST_MODE).ok().flatten());
    #[cfg(not(feature = "web"))]
    let stored: Option<String> = None;
    enabled_mode(stored.as_deref())
}

pub(super) fn set_mode(player: ui::PlayerContext, next: ReplayGainMode) {
    #[cfg(feature = "web")]
    if next == ReplayGainMode::Off {
        let old = player.replay_gain_mode();
        if old != ReplayGainMode::Off {
            if let Some(store) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
                let _ = store.set_item(LAST_MODE, old.as_str());
            }
        }
    }
    player.set_replay_gain_mode(next);
}

#[component]
pub(super) fn PlaybackAudioPanel() -> Element {
    let t = ui::use_i18n();
    let player = use_player();
    let mode = player.replay_gain_mode();
    let preamp_db = sanitize_preamp_db(player.replay_gain_preamp_db());
    let is_off = mode == ReplayGainMode::Off;
    let preamp_label = format_preamp_db(preamp_db);

    rsx! {
        ScopeLabel { label: t.settings_this_browser() }
        div { class: "-mx-4 sm:-mx-5 divide-y divide-beet-border-subtle border-t border-beet-border-subtle",
            SettingRow { stack: true,
                div { class: "flex flex-col xl:flex-row xl:items-center justify-between gap-3 xl:gap-5",
                    div { class: "min-w-0 flex-1 space-y-1",
                        p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                            "{t.settings_audio_replaygain_label()}"
                        }
                        p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                            "{replaygain_mode_description(mode, t)}"
                        }
                    }
                    SegmentedControl {
                        aria_label: t.settings_audio_replaygain_aria(),
                        value: mode.as_str().to_string(),
                        full_width_mobile: true,
                        options: ReplayGainMode::ALL
                            .into_iter()
                            .map(|o| SegmentOption::new(o.as_str(), replaygain_mode_label(o, t)))
                            .collect(),
                        on_change: move |val: String| {
                            if let Some(opt) = ReplayGainMode::ALL.into_iter().find(|o| o.as_str() == val) {
                                set_mode(player, opt);
                            }
                        },
                    }
                }
            }

            SettingRow {
                stack: true,
                class: if is_off { "opacity-50".to_string() } else { String::new() },
                div { class: "flex flex-wrap items-center justify-between gap-3",
                    div { class: "min-w-0 space-y-0.5",
                        label {
                            r#for: "replaygain-preamp-slider",
                            class: "text-[14px] font-medium text-beet-text-primary block",
                            "{t.settings_audio_preamp_label()}"
                        }
                        p { class: "text-[12.5px] text-beet-text-secondary",
                            "{t.settings_audio_preamp_description()}"
                        }
                    }
                    div { class: "flex items-center gap-2 shrink-0",
                        SettingBadge { label: preamp_label, tone: BadgeTone::Muted, mono: true }
                        if preamp_db.abs() >= 0.05 && !is_off {
                            button {
                                r#type: "button",
                                class: "min-h-[44px] px-2.5 rounded-full bg-beet-surface border border-beet-border-default text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors",
                                onclick: move |_| player.set_replay_gain_preamp_db(0.0),
                                "{t.settings_audio_reset()}"
                            }
                        }
                    }
                }
                div { class: "flex items-center gap-3",
                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0", "-6 dB" }
                    input {
                        id: "replaygain-preamp-slider",
                        r#type: "range",
                        min: "{MIN_PREAMP_DB}",
                        max: "{MAX_PREAMP_DB}",
                        step: "0.5",
                        value: "{preamp_db}",
                        disabled: is_off,
                        aria_label: "{t.settings_audio_preamp_aria()}",
                        class: "flex-1 min-w-0 min-h-[44px] accent-beet-leaf-solid cursor-pointer disabled:cursor-not-allowed",
                        oninput: move |evt| {
                            if let Ok(val) = evt.value().parse::<f32>() {
                                player.set_replay_gain_preamp_db(val);
                            }
                        },
                    }
                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0", "+6 dB" }
                }
            }
        }
        if mode != ReplayGainMode::default() || preamp_db != 0.0 {
            playback::Restore {
                key: "{mode.as_str()}-{preamp_db}",
                question: t.settings_advanced_reset_browser(),
                values: [
                    (mode != ReplayGainMode::default()).then(|| format!("{} · {}", t.settings_audio_replaygain_label(), replaygain_mode_label(ReplayGainMode::default(), t))),
                    (preamp_db != 0.0).then(|| format!("{} · {}", t.settings_audio_preamp_label(), format_preamp_db(0.0))),
                ].into_iter().flatten().collect(),
                on_restore: move |_| {
                    if mode != ReplayGainMode::default() {
                        set_mode(player, ReplayGainMode::default());
                    }
                    if preamp_db != 0.0 {
                        player.set_replay_gain_preamp_db(0.0);
                    }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_or_invalid_preferences_never_leave_the_switch_off() {
        for stored in [None, Some("off"), Some("invalid")] {
            assert_eq!(enabled_mode(stored), ReplayGainMode::Track);
        }
        for mode in [
            ReplayGainMode::Album,
            ReplayGainMode::Auto,
            ReplayGainMode::Track,
        ] {
            assert_eq!(enabled_mode(Some(mode.as_str())), mode);
        }
    }
}
