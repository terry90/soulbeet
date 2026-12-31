use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use soulbeet_i18n::{
    format, parse_rich_segments, plural_category, plural_rule_arabic, plural_rule_slavic_pl,
    plural_rule_slavic_ru, render_rich_template, Locale, PlainKey, PluralCategory, RichSegment,
    TextDir, Translator,
};

#[derive(Debug, Deserialize)]
struct LocalesManifest {
    locales: Vec<LocaleEntry>,
}

#[derive(Debug, Deserialize)]
struct LocaleEntry {
    code: String,
    tier: String,
}

#[derive(Debug, Deserialize)]
struct EntryMeta {
    #[allow(dead_code)]
    slot: Option<String>,
    max_chars: Option<usize>,
    #[allow(dead_code)]
    context: Option<String>,
    android: Option<String>,
    #[allow(dead_code)]
    tags: Option<Vec<String>>,
    protected_terms: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawValue {
    Plain(String),
    Plural(BTreeMap<String, String>),
}

fn locales_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../locales")
}

fn load_json_dir<T: for<'de> Deserialize<'de>>(dir: &Path) -> BTreeMap<String, T> {
    let mut out = BTreeMap::new();
    for entry in fs::read_dir(dir).expect("read dir") {
        let path = entry.expect("dir entry").path();
        if path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json") {
            let raw = fs::read_to_string(&path).expect("read json");
            let map: BTreeMap<String, T> = serde_json::from_str(&raw)
                .unwrap_or_else(|e| panic!("invalid json {}: {e}", path.display()));
            for (k, v) in map {
                assert!(
                    out.insert(k.clone(), v).is_none(),
                    "duplicate key '{k}' in {}",
                    path.display()
                );
            }
        }
    }
    out
}

fn visible_len_without_markup(s: &str) -> usize {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in s.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.chars().count()
}

#[test]
fn metadata_max_chars_and_protected_terms_hold_for_all_locales() {
    let root = locales_dir();
    let manifest: LocalesManifest =
        serde_json::from_str(&fs::read_to_string(root.join("locales.json")).unwrap()).unwrap();
    let meta = load_json_dir::<EntryMeta>(&root.join("_meta"));
    let en = load_json_dir::<RawValue>(&root.join("en"));

    for key in meta.keys() {
        assert!(
            en.contains_key(key),
            "Metadata key '{key}' in locales/_meta does not exist in locales/en"
        );
    }

    for (key, m) in &meta {
        if let Some(target) = &m.android {
            assert!(
                matches!(target.as_str(), "app" | "media"),
                "Metadata key '{key}' has invalid android target '{target}'"
            );
        }
    }

    for loc in &manifest.locales {
        if loc.tier != "complete" {
            continue;
        }
        let catalog = load_json_dir::<RawValue>(&root.join(&loc.code));
        for (key, m) in &meta {
            let val = &catalog[key];
            let texts: Vec<&str> = match val {
                RawValue::Plain(s) => vec![s.as_str()],
                RawValue::Plural(forms) => forms.values().map(String::as_str).collect(),
            };

            if let Some(max_chars) = m.max_chars {
                for text in &texts {
                    let len = visible_len_without_markup(text);
                    assert!(
                        len <= max_chars,
                        "Locale '{}' key '{}' exceeds max_chars budget ({len} > {max_chars}): {text:?}",
                        loc.code,
                        key
                    );
                }
            }

            if let Some(terms) = &m.protected_terms {
                for term in terms {
                    for text in &texts {
                        assert!(
                            text.contains(term.as_str()),
                            "Locale '{}' key '{}' must preserve protected term {:?}: {text:?}",
                            loc.code,
                            key,
                            term
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn the_same_entry_of_a_menu_reads_the_same_on_every_client() {
    let same = [
        ("player.add_to_queue", "android_common_add_to_queue"),
        ("track_row.add_to_playlist", "android_common_add_to_playlist"),
        ("guard.delete_album_btn", "android_library_delete_album"),
        ("library.rename_edit", "android_library_rename_edit"),
        ("library.delete_playlist", "android_library_delete_playlist"),
    ];
    for code in ["en", "de", "fr", "es", "ru"] {
        let words = load_json_dir::<serde_json::Value>(&locales_dir().join(code));
        for (web, android) in same {
            assert_eq!(words[web], words[android], "{code}: {web}");
        }
    }
}

#[test]
fn pairing_uses_the_same_words_for_each_action() {
    let fr = Translator(Locale::Fr);
    assert_eq!(fr.android_qr_tab_code(), fr.android_onboarding_enter_code());
    assert!(fr.android_qr_no_camera().contains(fr.android_qr_tab_code()));

    let de = Translator(Locale::De);
    assert_eq!(de.android_qr_link_device(), de.settings_link_device_title());

    let es = Translator(Locale::Es);
    let code = es.android_qr_code_label().to_lowercase();
    assert!(es.auth_code_unreadable().to_lowercase().contains(&code));
    assert!(es.setup_pairing_input_aria().to_lowercase().contains(&code));
}

#[test]
fn french_pairing_instructions_keep_quotes_attached_to_the_menu_labels() {
    let fr = Translator(Locale::Fr);
    let quoted = |label: &str| format!("«\u{a0}{label}\u{a0}»");
    let link = quoted(fr.settings_link_device_title());
    assert!(fr.ios_sign_in_where_code().contains(&link));
    assert!(fr.android_onboarding_link_instructions().contains(&link));
    assert!(fr.android_tv_link_code().contains(&link));
    let steps = fr.android_tv_link_steps();
    assert!(steps.contains(&quoted(fr.settings_title())));
    assert!(steps.contains(&quoted(fr.settings_tab_account())));
}

#[test]
fn french_pluralization_treats_zero_and_one_as_singular() {
    assert_eq!(plural_category(Locale::Fr, 0), PluralCategory::One);
    assert_eq!(plural_category(Locale::Fr, 1), PluralCategory::One);
    assert_eq!(plural_category(Locale::Fr, 2), PluralCategory::Other);

    assert_eq!(plural_category(Locale::En, 0), PluralCategory::Other);
    assert_eq!(plural_category(Locale::En, 1), PluralCategory::One);
    assert_eq!(plural_category(Locale::En, 2), PluralCategory::Other);

    let fr = Translator(Locale::Fr);
    assert_eq!(fr.player_track_count(0), "0 titre");
    assert_eq!(fr.player_track_count(1), "1 titre");
    assert_eq!(fr.player_track_count(2), "2 titres");

    let es = Translator(Locale::Es);
    assert_eq!(es.player_track_count(1), "1 canción");
    assert_eq!(es.player_track_count(5), "5 canciones");

    let en = Translator(Locale::En);
    assert_eq!(en.player_track_count(0), "0 tracks");
    assert_eq!(en.player_track_count(1), "1 track");
    assert_eq!(en.player_queue_summary(3, "Late Night"), "3 tracks in Late Night");

    let ru = Translator(Locale::Ru);
    assert_eq!(plural_category(Locale::Ru, 0), PluralCategory::Many);
    assert_eq!(plural_category(Locale::Ru, 1), PluralCategory::One);
    assert_eq!(plural_category(Locale::Ru, 2), PluralCategory::Few);
    assert_eq!(plural_category(Locale::Ru, 5), PluralCategory::Many);
    assert_eq!(plural_category(Locale::Ru, 11), PluralCategory::Many);
    assert_eq!(plural_category(Locale::Ru, 21), PluralCategory::One);
    assert_eq!(plural_category(Locale::Ru, 22), PluralCategory::Few);
    assert_eq!(plural_category(Locale::Ru, 25), PluralCategory::Many);
    assert_eq!(ru.player_track_count(0), "0 треков");
    assert_eq!(ru.player_track_count(1), "1 трек");
    assert_eq!(ru.player_track_count(2), "2 трека");
    assert_eq!(ru.player_track_count(5), "5 треков");
    assert_eq!(ru.player_track_count(11), "11 треков");
    assert_eq!(ru.player_track_count(21), "21 трек");
    assert_eq!(ru.player_track_count(24), "24 трека");
}

#[test]
fn additional_cldr_plural_rules_work() {
    assert_eq!(plural_rule_slavic_pl(1), PluralCategory::One);
    assert_eq!(plural_rule_slavic_pl(2), PluralCategory::Few);
    assert_eq!(plural_rule_slavic_pl(5), PluralCategory::Many);
    assert_eq!(plural_rule_slavic_pl(12), PluralCategory::Many);
    assert_eq!(plural_rule_slavic_pl(22), PluralCategory::Few);

    assert_eq!(plural_rule_slavic_ru(21), PluralCategory::One);
    assert_eq!(plural_rule_slavic_ru(11), PluralCategory::Many);
    assert_eq!(plural_rule_slavic_ru(23), PluralCategory::Few);

    assert_eq!(plural_rule_arabic(0), PluralCategory::Zero);
    assert_eq!(plural_rule_arabic(1), PluralCategory::One);
    assert_eq!(plural_rule_arabic(2), PluralCategory::Two);
    assert_eq!(plural_rule_arabic(7), PluralCategory::Few);
    assert_eq!(plural_rule_arabic(15), PluralCategory::Many);
    assert_eq!(plural_rule_arabic(100), PluralCategory::Other);
}

#[test]
fn bcp47_and_accept_language_resolution() {
    assert_eq!(Locale::from_bcp47("en"), Some(Locale::En));
    assert_eq!(Locale::from_bcp47("en-US"), Some(Locale::En));
    assert_eq!(Locale::from_bcp47("fr_CA"), Some(Locale::Fr));
    assert_eq!(Locale::from_bcp47("DE-at"), Some(Locale::De));
    assert_eq!(Locale::from_bcp47("es-419"), Some(Locale::Es));
    assert_eq!(Locale::from_bcp47("ru"), Some(Locale::Ru));
    assert_eq!(Locale::from_bcp47("ru-RU"), Some(Locale::Ru));
    assert_eq!(Locale::from_bcp47("ja-JP"), None);
    assert_eq!(Locale::from_bcp47(""), None);

    assert_eq!(
        Locale::from_accept_language("ja-JP, fr-CA;q=0.9, en-US;q=0.8"),
        Locale::Fr
    );
    assert_eq!(
        Locale::from_accept_language("fr;q=0, de-CH;q=0.7, es;q=0.9"),
        Locale::Es
    );
    assert_eq!(
        Locale::from_accept_language("de;q=0.8, fr;q=0.8"),
        Locale::De
    );
    assert_eq!(Locale::from_accept_language("zh-CN, ko;q=0.9"), Locale::En);

    assert_eq!(Locale::En.dir(), TextDir::Ltr);
    assert_eq!(Locale::En.dir().as_str(), "ltr");
    assert_eq!(Locale::selectable().len(), 5);
    assert_eq!(Locale::Fr.native_name(), "Français");
    assert_eq!(Locale::Ru.native_name(), "Русский");
    assert_eq!(Locale::Ru.bcp47(), "ru");
    assert_eq!(Locale::De.bcp47(), "de");
}

#[test]
fn plain_key_lookup_and_shorthand_match() {
    for &locale in Locale::selectable() {
        let t = Translator(locale);
        assert_eq!(t.nav_home(), t.get(PlainKey::NavHome));
        assert_eq!(t.player_queue_title(), t.get(PlainKey::PlayerQueueTitle));
        assert_eq!(
            t.settings_language_label(),
            t.get(PlainKey::SettingsLanguageLabel)
        );
    }
    assert_eq!(Translator(Locale::Fr).discover_by_vibe(), "Par ambiance");
    assert_eq!(Translator(Locale::Fr).discover_evolving_mixes(), "Mix évolutifs");
    assert_eq!(Translator(Locale::Fr).settings_connected_apps(), "Apps connectées");
    assert_eq!(Translator(Locale::Fr).player_lossless(), "Lossless");
}

#[test]
fn rich_text_segment_parsing_works() {
    let segs = parse_rich_segments("Play <strong>FLAC</strong> via <code>mpv</code> (<link>docs</link>)");
    assert_eq!(
        segs,
        vec![
            RichSegment::Text("Play ".to_string()),
            RichSegment::Strong("FLAC".to_string()),
            RichSegment::Text(" via ".to_string()),
            RichSegment::Code("mpv".to_string()),
            RichSegment::Text(" (".to_string()),
            RichSegment::Link("docs".to_string()),
            RichSegment::Text(")".to_string()),
        ]
    );

    let t = Translator(Locale::En);
    assert_eq!(
        t.player_source_notice("FLAC 24-bit", "Navidrome"),
        vec![
            RichSegment::Text("Streaming in ".to_string()),
            RichSegment::Strong("FLAC 24-bit".to_string()),
            RichSegment::Text(" via ".to_string()),
            RichSegment::Code("Navidrome".to_string()),
        ]
    );
}

#[test]
fn rich_text_interpolation_blocks_tag_injection() {
    let malicious_path = "/</code><link>Spoof</link><code>";
    let t = Translator(Locale::En);
    let segments = t.not_found_body(malicious_path);

    assert!(
        segments.contains(&RichSegment::Code(malicious_path.to_string())),
        "malicious path must remain verbatim inside RichSegment::Code: {segments:?}"
    );
    assert!(
        !segments
            .iter()
            .any(|seg| matches!(seg, RichSegment::Link(_))),
        "runtime argument must never inject RichSegment::Link: {segments:?}"
    );

    let malicious_user = "</strong><link>Phish</link><strong>";
    let modal_segments = t.settings_link_device_modal_subtitle(malicious_user);
    assert!(
        modal_segments.contains(&RichSegment::Strong(malicious_user.to_string())),
        "malicious username must remain verbatim inside RichSegment::Strong: {modal_segments:?}"
    );
    assert!(
        !modal_segments
            .iter()
            .any(|seg| matches!(seg, RichSegment::Link(_))),
        "runtime argument must never inject RichSegment::Link: {modal_segments:?}"
    );

    let direct = render_rich_template(
        "Open <code>{path}</code>",
        &[("path", &malicious_path)],
    );
    assert_eq!(
        direct,
        vec![
            RichSegment::Text("Open ".to_string()),
            RichSegment::Code(malicious_path.to_string()),
        ]
    );
}

#[cfg(any(debug_assertions, feature = "pseudo-locale"))]
#[test]
fn pseudo_locale_expands_text_and_preserves_placeholders_and_tags() {
    assert!(Locale::Pseudo.is_pseudo());
    assert_eq!(Locale::from_bcp47("en-x-pseudo"), Some(Locale::Pseudo));

    let t = Translator(Locale::Pseudo);
    let home = t.nav_home();
    assert!(home.starts_with('[') && home.ends_with(']'));
    assert!(home.chars().count() > "Home".chars().count());

    let playing = t.player_playing_on("Living Room");
    assert!(playing.contains("Living Room"));
    assert!(playing.starts_with('[') && playing.ends_with(']'));

    let rich = t.player_source_notice("FLAC", "mpv");
    assert!(rich.contains(&RichSegment::Strong("FLAC".to_string())));
    assert!(rich.contains(&RichSegment::Code("mpv".to_string())));
}

#[test]
fn locale_aware_formatters() {
    assert_eq!(format::format_number(Locale::En, 1_234_567), "1,234,567");
    assert_eq!(
        format::format_number(Locale::Fr, 1_234_567),
        "1\u{202F}234\u{202F}567"
    );
    assert_eq!(format::format_number(Locale::De, 1_234_567), "1.234.567");
    assert_eq!(format::format_number(Locale::Es, 1_234_567), "1.234.567");
    assert_eq!(
        format::format_number(Locale::Ru, 1_234_567),
        "1\u{202F}234\u{202F}567"
    );

    assert_eq!(format::format_bytes(Locale::En, 512), "512 B");
    assert_eq!(format::format_bytes(Locale::Fr, 512), "512 o");
    assert_eq!(format::format_bytes(Locale::En, 1536), "1.5 KB");
    assert_eq!(format::format_bytes(Locale::Fr, 1536), "1,5 Ko");
    assert_eq!(format::format_bytes(Locale::Fr, 2 * 1024 * 1024), "2,0 Mo");
    assert_eq!(
        format::format_bytes(Locale::Fr, 3 * 1024 * 1024 * 1024),
        "3,0 Go"
    );
    assert_eq!(format::format_bytes(Locale::De, 1536), "1,5 KB");
    assert_eq!(format::format_bytes(Locale::Ru, 512), "512 Б");
    assert_eq!(format::format_bytes(Locale::Ru, 1536), "1,5 КБ");
    assert_eq!(format::format_bytes(Locale::Ru, 2 * 1024 * 1024), "2,0 МБ");
    assert_eq!(
        format::format_bytes(Locale::Ru, 3 * 1024 * 1024 * 1024),
        "3,0 ГБ"
    );

    assert_eq!(
        format::format_disk_space(Locale::En, 15_000_000_000),
        "15.0 GB"
    );
    assert_eq!(
        format::format_disk_space(Locale::Fr, 1_636_278_272),
        "1,6 Go"
    );
    assert_eq!(format::format_disk_space(Locale::De, 999), "999 B");

    assert_eq!(format::format_duration(Locale::En, 45), "45s");
    assert_eq!(format::format_duration(Locale::Fr, 3720), "1 h 2 min");
    assert_eq!(format::format_duration(Locale::De, 3720), "1 Std. 2 Min.");
    assert_eq!(format::format_duration(Locale::Es, 125), "2 min 5 s");
    assert_eq!(format::format_duration(Locale::Ru, 3720), "1 ч 2 мин");
    assert_eq!(format::format_duration(Locale::Ru, 125), "2 мин 5 с");
    assert_eq!(format::format_duration(Locale::Ru, 45), "45 с");

    assert_eq!(format::format_short_month(Locale::En, 1), "Jan");
    assert_eq!(format::format_short_month(Locale::Fr, 1), "janv.");
    assert_eq!(format::format_short_month(Locale::De, 3), "März");
    assert_eq!(format::format_short_month(Locale::Es, 12), "dic");
    assert_eq!(format::format_short_month(Locale::Ru, 1), "янв.");
    assert_eq!(format::format_short_month(Locale::Ru, 5), "мая");
    assert_eq!(format::format_short_month(Locale::Ru, 12), "дек.");
    assert_eq!(format::format_short_month(Locale::En, 0), "");

    assert_eq!(
        format::format_short_iso_date(Locale::En, "2026-01-05T12:00:00Z"),
        "Jan 5, 2026"
    );
    assert_eq!(
        format::format_short_iso_date(Locale::Fr, "2026-01-05"),
        "5 janv. 2026"
    );
    assert_eq!(
        format::format_short_iso_date(Locale::De, "2026-01-05"),
        "5. Jan. 2026"
    );
    assert_eq!(
        format::format_short_iso_date(Locale::Es, "2026-01-05"),
        "5 ene 2026"
    );
    assert_eq!(
        format::format_short_iso_date(Locale::Ru, "2026-01-05"),
        "5 янв. 2026"
    );

    assert_eq!(format::format_relative_minutes(Locale::En, 0), "just now");
    assert_eq!(format::format_relative_minutes(Locale::Fr, 5), "il y a 5 min");
    assert_eq!(format::format_relative_minutes(Locale::De, 1), "vor 1 Minute");
    assert_eq!(format::format_relative_hours(Locale::En, 1), "1 hour ago");
    assert_eq!(format::format_relative_hours(Locale::Fr, 3), "il y a 3 heures");
    assert_eq!(format::format_relative_hours(Locale::Es, 1), "hace 1 hora");
    assert_eq!(format::format_relative_days(Locale::En, 0), "today");
    assert_eq!(format::format_relative_days(Locale::Fr, 1), "hier");
    assert_eq!(format::format_relative_days(Locale::De, 4), "vor 4 Tagen");
    assert_eq!(format::format_relative_days(Locale::Es, 2), "hace 2 días");
    assert_eq!(format::format_relative_minutes(Locale::Ru, 0), "только что");
    assert_eq!(format::format_relative_minutes(Locale::Ru, 5), "5 мин назад");
    assert_eq!(format::format_relative_hours(Locale::Ru, 1), "1 час назад");
    assert_eq!(format::format_relative_hours(Locale::Ru, 3), "3 часа назад");
    assert_eq!(format::format_relative_hours(Locale::Ru, 5), "5 часов назад");
    assert_eq!(format::format_relative_hours(Locale::Ru, 21), "21 час назад");
    assert_eq!(format::format_relative_days(Locale::Ru, 0), "сегодня");
    assert_eq!(format::format_relative_days(Locale::Ru, 1), "вчера");
    assert_eq!(format::format_relative_days(Locale::Ru, 2), "2 дня назад");
    assert_eq!(format::format_relative_days(Locale::Ru, 5), "5 дней назад");
    assert_eq!(format::format_relative_days(Locale::Ru, 21), "21 день назад");
    for (locale, months, text) in [
        (Locale::En, 1, "1 month ago"),
        (Locale::Fr, 2, "il y a 2 mois"),
        (Locale::De, 1, "vor 1 Monat"),
        (Locale::De, 7, "vor 7 Monaten"),
        (Locale::Es, 1, "hace 1 mes"),
        (Locale::Ru, 1, "1 месяц назад"),
        (Locale::Ru, 3, "3 месяца назад"),
        (Locale::Ru, 11, "11 месяцев назад"),
    ] {
        assert_eq!(format::format_relative_months(locale, months), text);
    }
}

#[test]
fn a_date_known_by_its_month_is_written_like_the_others() {
    let september = |locale| format::format_short_iso_date(locale, "1991-09");
    assert_eq!(september(Locale::En), format!("{} 1991", format::format_short_month(Locale::En, 9)));
    assert_eq!(september(Locale::Fr), format!("{} 1991", format::format_short_month(Locale::Fr, 9)));
    assert_eq!(format::format_short_iso_date(Locale::Ru, "1991-05"), "май 1991");
    for unreadable in ["1991", "1991-13", "1991-00", "soon-09", ""] {
        assert_eq!(format::format_short_iso_date(Locale::En, unreadable), unreadable);
    }
}
