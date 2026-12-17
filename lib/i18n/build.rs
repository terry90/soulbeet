use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct LocalesManifest {
    default: String,
    locales: Vec<LocaleEntry>,
}

#[derive(Debug, Deserialize)]
struct LocaleEntry {
    code: String,
    native_name: String,
    #[allow(dead_code)]
    english_name: String,
    tier: String,
    dir: String,
    plural_rule: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum RawValue {
    Plain(String),
    Plural(BTreeMap<String, String>),
}

const VALID_PLURAL_CATEGORIES: &[&str] = &["zero", "one", "two", "few", "many", "other"];
const ALLOWED_RICH_TAGS: &[&str] = &["strong", "code", "link"];

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let locales_dir = manifest_dir.join("../../locales");
    assert!(
        locales_dir.is_dir(),
        "locales directory not found at {}",
        locales_dir.display()
    );

    emit_rerun_for_tree(&locales_dir);

    let locales_json_path = locales_dir.join("locales.json");
    let manifest: LocalesManifest = read_json(&locales_json_path);

    assert_eq!(
        manifest.default, "en",
        "locales.json default locale must be 'en', found '{}'",
        manifest.default
    );
    assert!(
        !manifest.locales.is_empty() && manifest.locales[0].code == "en",
        "locales.json must list 'en' as the first locale"
    );

    let mut seen_codes = BTreeSet::new();
    for loc in &manifest.locales {
        assert!(
            seen_codes.insert(loc.code.clone()),
            "Duplicate locale code '{}' in locales.json",
            loc.code
        );
        assert!(
            loc.code != "pseudo" && loc.code != "en-x-pseudo",
            "Reserved pseudo-locale code '{}' must not be declared in locales.json",
            loc.code
        );
        assert!(
            matches!(loc.tier.as_str(), "complete" | "community"),
            "Locale '{}' has invalid tier '{}'; expected 'complete' or 'community'",
            loc.code,
            loc.tier
        );
        assert!(
            matches!(loc.dir.as_str(), "ltr" | "rtl"),
            "Locale '{}' has invalid dir '{}'; expected 'ltr' or 'rtl'",
            loc.code,
            loc.dir
        );
        required_plural_forms(&loc.plural_rule, &loc.code);
    }

    // Load English (reference) catalog.
    let en_dir = locales_dir.join("en");
    let en_catalog = load_locale_catalog(&en_dir, "en", true);
    assert!(
        !en_catalog.is_empty(),
        "English locale catalog at {} is empty",
        en_dir.display()
    );

    // Validate English entries first.
    let mut key_specs: BTreeMap<String, KeySpec> = BTreeMap::new();
    for (key, value) in &en_catalog {
        let spec = validate_en_entry(key, value);
        key_specs.insert(key.clone(), spec);
    }

    // Check identifier collisions across keys.
    let mut seen_pascal = BTreeMap::new();
    let mut seen_snake = BTreeMap::new();
    for key in key_specs.keys() {
        let pascal = to_pascal_case(key);
        let snake = to_snake_case(key);
        if let Some(prev) = seen_pascal.insert(pascal.clone(), key.clone()) {
            panic!("Key '{key}' collides with '{prev}' as PascalCase identifier '{pascal}'");
        }
        if let Some(prev) = seen_snake.insert(snake.clone(), key.clone()) {
            panic!("Key '{key}' collides with '{prev}' as snake_case identifier '{snake}'");
        }
    }

    // Load and validate every locale catalog against English.
    let mut resolved_catalogs: Vec<BTreeMap<String, RawValue>> =
        Vec::with_capacity(manifest.locales.len());
    resolved_catalogs.push(en_catalog.clone());

    for loc in manifest.locales.iter().skip(1) {
        let loc_dir = locales_dir.join(&loc.code);
        let is_complete = loc.tier == "complete";
        let raw_catalog = load_locale_catalog(&loc_dir, &loc.code, is_complete);

        // Check for orphan / extra keys not in en.
        for key in raw_catalog.keys() {
            assert!(
                key_specs.contains_key(key),
                "Locale '{}' contains extra key '{}' not present in 'en'",
                loc.code,
                key
            );
        }

        let mut resolved = BTreeMap::new();
        for (key, spec) in &key_specs {
            match raw_catalog.get(key) {
                Some(val) => {
                    validate_translated_entry(&loc.code, &loc.plural_rule, key, val, spec);
                    resolved.insert(key.clone(), val.clone());
                }
                None => {
                    if is_complete {
                        panic!(
                            "Locale '{}' (tier: complete) is missing required key '{}'",
                            loc.code, key
                        );
                    } else {
                        println!(
                            "cargo:warning=soulbeet-i18n: community locale '{}' is missing key '{}'; falling back to 'en'",
                            loc.code, key
                        );
                        resolved.insert(key.clone(), en_catalog[key].clone());
                    }
                }
            }
        }
        resolved_catalogs.push(resolved);
    }

    let generated = generate_rust(&manifest, &key_specs, &resolved_catalogs);
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out_dir.join("generated.rs"), generated).expect("write generated.rs");
}

fn emit_rerun_for_tree(dir: &Path) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut entries: Vec<_> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read directory {}: {e}", dir.display()))
        .map(|entry| entry.expect("dir entry"))
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type().expect("file type");
        if file_type.is_dir() {
            emit_rerun_for_tree(&path);
        } else if file_type.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json") {
            println!("cargo:rerun-if-changed={}", path.display());
        }
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> T {
    let raw = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("invalid JSON in {}: {e}", path.display()))
}

fn load_locale_catalog(
    dir: &Path,
    locale_code: &str,
    required: bool,
) -> BTreeMap<String, RawValue> {
    if !dir.is_dir() {
        if required {
            panic!(
                "Required locale directory '{}' not found at {}",
                locale_code,
                dir.display()
            );
        }
        println!(
            "cargo:warning=soulbeet-i18n: community locale directory '{}' not found; falling back to 'en'",
            dir.display()
        );
        return BTreeMap::new();
    }

    let mut json_files: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", dir.display()))
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            (path.is_file() && path.extension().and_then(|s| s.to_str()) == Some("json"))
                .then_some(path)
        })
        .collect();
    json_files.sort();

    let mut catalog: BTreeMap<String, RawValue> = BTreeMap::new();
    let mut key_sources: BTreeMap<String, PathBuf> = BTreeMap::new();

    for path in json_files {
        let domain_map: BTreeMap<String, RawValue> = read_json(&path);
        for (key, value) in domain_map {
            assert!(
                !key.is_empty(),
                "Empty translation key in {}",
                path.display()
            );
            if let Some(prev_path) = key_sources.insert(key.clone(), path.clone()) {
                panic!(
                    "Duplicate translation key '{}' in locale '{}' (defined in {} and {})",
                    key,
                    locale_code,
                    prev_path.display(),
                    path.display()
                );
            }
            catalog.insert(key, value);
        }
    }

    catalog
}

fn required_plural_forms(plural_rule: &str, locale_code: &str) -> &'static [&'static str] {
    match plural_rule {
        "en" | "fr" | "de" | "es" => &["one", "other"],
        "slavic_pl" | "slavic_ru" => &["one", "few", "many", "other"],
        "arabic" => &["zero", "one", "two", "few", "many", "other"],
        "other_only" => &["other"],
        other => panic!(
            "Locale '{}' has unsupported plural_rule '{}'",
            locale_code, other
        ),
    }
}

#[derive(Debug, Clone)]
enum KeyKind {
    Plain,
    Interpolated {
        params: Vec<String>,
    },
    Rich {
        params: Vec<String>,
        tag_counts: BTreeMap<String, usize>,
    },
    Plural {
        extra_params: Vec<String>,
        other_placeholders: BTreeSet<String>,
        all_placeholders: BTreeSet<String>,
        tag_counts: BTreeMap<String, usize>,
    },
}

#[derive(Debug, Clone)]
struct KeySpec {
    kind: KeyKind,
}

fn validate_en_entry(key: &str, value: &RawValue) -> KeySpec {
    match value {
        RawValue::Plain(text) => {
            assert!(!text.is_empty(), "Key '{key}' in locale 'en' has an empty string value");
            let params = extract_placeholders_ordered(text, "en", key);
            let tag_counts = parse_and_validate_rich_tags(text, "en", key);
            let kind = if !tag_counts.is_empty() {
                KeyKind::Rich { params, tag_counts }
            } else if !params.is_empty() {
                KeyKind::Interpolated { params }
            } else {
                KeyKind::Plain
            };
            KeySpec { kind }
        }
        RawValue::Plural(forms) => {
            validate_plural_forms_present("en", "en", key, forms);
            let mut ordered_params = Vec::new();
            let mut all_placeholders = BTreeSet::new();

            // Check `other` first for canonical parameter order and rich-text tags.
            let other_text = &forms["other"];
            let other_ordered = extract_placeholders_ordered(other_text, "en", key);
            let other_placeholders: BTreeSet<String> = other_ordered.iter().cloned().collect();
            let tag_counts = parse_and_validate_rich_tags(other_text, "en", key);

            for p in &other_ordered {
                if !ordered_params.contains(p) {
                    ordered_params.push(p.clone());
                }
                all_placeholders.insert(p.clone());
            }

            for (cat, text) in forms {
                assert!(
                    !text.is_empty(),
                    "Key '{key}' (plural form '{cat}') in locale 'en' has an empty string value"
                );
                let form_params = extract_placeholders_ordered(text, "en", key);
                for p in form_params {
                    if !ordered_params.contains(&p) {
                        ordered_params.push(p.clone());
                    }
                    all_placeholders.insert(p);
                }
                let form_tags = parse_and_validate_rich_tags(text, "en", key);
                assert_eq!(
                    form_tags, tag_counts,
                    "Key '{key}' plural form '{cat}' in locale 'en' has mismatched rich-text tags vs 'other'"
                );
            }

            let extra_params: Vec<String> = ordered_params
                .into_iter()
                .filter(|p| p != "count")
                .collect();

            KeySpec {
                kind: KeyKind::Plural {
                    extra_params,
                    other_placeholders,
                    all_placeholders,
                    tag_counts,
                },
            }
        }
    }
}

fn validate_translated_entry(
    locale_code: &str,
    plural_rule: &str,
    key: &str,
    value: &RawValue,
    spec: &KeySpec,
) {
    match (&spec.kind, value) {
        (KeyKind::Plain, RawValue::Plain(text)) => {
            assert!(
                !text.is_empty(),
                "Key '{key}' in locale '{locale_code}' has an empty string value"
            );
            let params = extract_placeholders_ordered(text, locale_code, key);
            assert!(
                params.is_empty(),
                "Key '{key}' in locale '{locale_code}' has unexpected placeholders {params:?} not in 'en'"
            );
            let tags = parse_and_validate_rich_tags(text, locale_code, key);
            assert!(
                tags.is_empty(),
                "Key '{key}' in locale '{locale_code}' has unexpected rich-text tags {tags:?} not in 'en'"
            );
        }
        (KeyKind::Interpolated { params: en_params }, RawValue::Plain(text)) => {
            assert!(
                !text.is_empty(),
                "Key '{key}' in locale '{locale_code}' has an empty string value"
            );
            let en_set: BTreeSet<&str> = en_params.iter().map(String::as_str).collect();
            let loc_params = extract_placeholders_ordered(text, locale_code, key);
            let loc_set: BTreeSet<&str> = loc_params.iter().map(String::as_str).collect();
            assert_eq!(
                loc_set, en_set,
                "Key '{key}' in locale '{locale_code}' has placeholder mismatch: expected {en_set:?}, found {loc_set:?}"
            );
            let tags = parse_and_validate_rich_tags(text, locale_code, key);
            assert!(
                tags.is_empty(),
                "Key '{key}' in locale '{locale_code}' has unexpected rich-text tags {tags:?} not in 'en'"
            );
        }
        (
            KeyKind::Rich {
                params: en_params,
                tag_counts: en_tags,
            },
            RawValue::Plain(text),
        ) => {
            assert!(
                !text.is_empty(),
                "Key '{key}' in locale '{locale_code}' has an empty string value"
            );
            let en_set: BTreeSet<&str> = en_params.iter().map(String::as_str).collect();
            let loc_params = extract_placeholders_ordered(text, locale_code, key);
            let loc_set: BTreeSet<&str> = loc_params.iter().map(String::as_str).collect();
            assert_eq!(
                loc_set, en_set,
                "Key '{key}' in locale '{locale_code}' has placeholder mismatch: expected {en_set:?}, found {loc_set:?}"
            );
            let loc_tags = parse_and_validate_rich_tags(text, locale_code, key);
            assert_eq!(
                &loc_tags, en_tags,
                "Key '{key}' in locale '{locale_code}' has rich-text tag mismatch: expected {en_tags:?}, found {loc_tags:?}"
            );
        }
        (
            KeyKind::Plural {
                extra_params,
                other_placeholders,
                all_placeholders,
                tag_counts: en_tags,
            },
            RawValue::Plural(forms),
        ) => {
            validate_plural_forms_present(locale_code, plural_rule, key, forms);
            for (cat, text) in forms {
                assert!(
                    !text.is_empty(),
                    "Key '{key}' (plural form '{cat}') in locale '{locale_code}' has an empty string value"
                );
                let form_params: BTreeSet<String> =
                    extract_placeholders_ordered(text, locale_code, key)
                        .into_iter()
                        .collect();
                for p in &form_params {
                    assert!(
                        all_placeholders.contains(p),
                        "Key '{key}' (plural form '{cat}') in locale '{locale_code}' uses unknown placeholder '{{{p}}}' not in 'en'"
                    );
                }
                for required_extra in extra_params {
                    assert!(
                        form_params.contains(required_extra),
                        "Key '{key}' (plural form '{cat}') in locale '{locale_code}' is missing placeholder '{{{required_extra}}}'"
                    );
                }
                if cat == "other" {
                    assert_eq!(
                        &form_params, other_placeholders,
                        "Key '{key}' plural form 'other' in locale '{locale_code}' has placeholder mismatch: expected {other_placeholders:?}, found {form_params:?}"
                    );
                }
                let loc_tags = parse_and_validate_rich_tags(text, locale_code, key);
                assert_eq!(
                    &loc_tags, en_tags,
                    "Key '{key}' (plural form '{cat}') in locale '{locale_code}' has rich-text tag mismatch: expected {en_tags:?}, found {loc_tags:?}"
                );
            }
        }
        (KeyKind::Plural { .. }, RawValue::Plain(_)) => {
            panic!(
                "Key '{key}' in locale '{locale_code}' must be a plural object to match 'en', found plain string"
            );
        }
        (_, RawValue::Plural(_)) => {
            panic!(
                "Key '{key}' in locale '{locale_code}' must be a plain string to match 'en', found plural object"
            );
        }
    }
}

fn validate_plural_forms_present(
    locale_code: &str,
    plural_rule: &str,
    key: &str,
    forms: &BTreeMap<String, String>,
) {
    for cat in forms.keys() {
        assert!(
            VALID_PLURAL_CATEGORIES.contains(&cat.as_str()),
            "Key '{key}' in locale '{locale_code}' has unknown CLDR plural category '{cat}'"
        );
    }
    for req in required_plural_forms(plural_rule, locale_code) {
        assert!(
            forms.contains_key(*req),
            "Key '{key}' in locale '{locale_code}' (plural_rule '{plural_rule}') is missing required plural form '{req}'"
        );
    }
}

fn extract_placeholders_ordered(text: &str, locale_code: &str, key: &str) -> Vec<String> {
    let mut result = Vec::new();
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '{' => {
                if i + 1 < chars.len() && chars[i + 1] == '{' {
                    i += 2;
                    continue;
                }
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && chars[end] != '}' {
                    assert!(
                        chars[end] != '{',
                        "Key '{key}' in locale '{locale_code}' has nested '{{' inside placeholder"
                    );
                    end += 1;
                }
                assert!(
                    end < chars.len(),
                    "Key '{key}' in locale '{locale_code}' has unclosed '{{' placeholder"
                );
                let name: String = chars[start..end].iter().collect();
                assert!(
                    is_valid_placeholder_ident(&name),
                    "Key '{key}' in locale '{locale_code}' has invalid placeholder '{{{name}}}'"
                );
                if !result.contains(&name) {
                    result.push(name);
                }
                i = end + 1;
            }
            '}' => {
                if i + 1 < chars.len() && chars[i + 1] == '}' {
                    i += 2;
                    continue;
                }
                panic!("Key '{key}' in locale '{locale_code}' has unmatched '}}' brace");
            }
            _ => i += 1,
        }
    }
    result
}

fn is_valid_placeholder_ident(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_lowercase() {
        return false;
    }
    if !chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_') {
        return false;
    }
    !matches!(
        name,
        "self" | "super" | "crate" | "type" | "match" | "fn" | "let" | "in" | "ref" | "mut"
    )
}

fn parse_and_validate_rich_tags(
    text: &str,
    locale_code: &str,
    key: &str,
) -> BTreeMap<String, usize> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut open_tag: Option<String> = None;
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if bytes[i] == b'<' {
            let Some(rel_close) = text[i + 1..].find('>') else {
                panic!("Key '{key}' in locale '{locale_code}' has unclosed '<' tag");
            };
            let close = i + 1 + rel_close;
            let raw_tag = &text[i + 1..close];
            if let Some(closing_name) = raw_tag.strip_prefix('/') {
                assert!(
                    ALLOWED_RICH_TAGS.contains(&closing_name),
                    "Key '{key}' in locale '{locale_code}' uses unsupported closing tag '</{closing_name}>'"
                );
                match open_tag.take() {
                    Some(expected) if expected == closing_name => {}
                    Some(expected) => panic!(
                        "Key '{key}' in locale '{locale_code}' has mismatched closing tag '</{closing_name}>', expected '</{expected}>'"
                    ),
                    None => panic!(
                        "Key '{key}' in locale '{locale_code}' has unexpected closing tag '</{closing_name}>' without matching open tag"
                    ),
                }
            } else {
                assert!(
                    ALLOWED_RICH_TAGS.contains(&raw_tag),
                    "Key '{key}' in locale '{locale_code}' uses unsupported inline tag '<{raw_tag}>'"
                );
                assert!(
                    open_tag.is_none(),
                    "Key '{key}' in locale '{locale_code}' nests '<{raw_tag}>' inside another inline tag, which is not supported"
                );
                open_tag = Some(raw_tag.to_string());
                *counts.entry(raw_tag.to_string()).or_insert(0) += 1;
            }
            i = close + 1;
        } else {
            i += 1;
        }
    }

    if let Some(unclosed) = open_tag {
        panic!("Key '{key}' in locale '{locale_code}' has unclosed inline tag '<{unclosed}>'");
    }

    counts
}

fn to_pascal_case(key: &str) -> String {
    let mut out = String::new();
    for segment in key.split(['.', '_', '-']).filter(|s| !s.is_empty()) {
        let mut chars = segment.chars();
        if let Some(first) = chars.next() {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        }
    }
    out
}

fn to_snake_case(key: &str) -> String {
    let mut out = String::new();
    for (idx, segment) in key.split(['.', '_', '-']).filter(|s| !s.is_empty()).enumerate() {
        if idx > 0 {
            out.push('_');
        }
        out.push_str(&segment.to_ascii_lowercase());
    }
    out
}

fn pseudo_localize(input: &str) -> String {
    let mut body = String::new();
    let mut visible_chars = 0usize;
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        if chars[i] == '{' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                body.push_str("{{");
                visible_chars += 1;
                i += 2;
                continue;
            }
            body.push('{');
            i += 1;
            while i < chars.len() && chars[i] != '}' {
                body.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                body.push('}');
                i += 1;
            }
            continue;
        }
        if chars[i] == '<' {
            body.push('<');
            i += 1;
            while i < chars.len() && chars[i] != '>' {
                body.push(chars[i]);
                i += 1;
            }
            if i < chars.len() {
                body.push('>');
                i += 1;
            }
            continue;
        }
        visible_chars += 1;
        body.push(accent_char(chars[i]));
        i += 1;
    }

    // Expand visible text by ~35% (at least 2 padding chars) to expose tight layouts.
    let pad_len = ((visible_chars * 35).div_ceil(100)).max(2);
    let mut pad = String::with_capacity(pad_len + 1);
    pad.push(' ');
    const PAD_CYCLE: &[char] = &['ẋ', 'ḗ', 'ƞ', 'ǿ', 'ŭ'];
    for idx in 0..pad_len {
        pad.push(PAD_CYCLE[idx % PAD_CYCLE.len()]);
    }

    format!("[{body}{pad}]")
}

fn accent_char(c: char) -> char {
    match c {
        'a' => 'ȧ',
        'b' => 'ƀ',
        'c' => 'ƈ',
        'd' => 'ḓ',
        'e' => 'ḗ',
        'f' => 'ƒ',
        'g' => 'ɠ',
        'h' => 'ħ',
        'i' => 'ī',
        'j' => 'ĵ',
        'k' => 'ķ',
        'l' => 'ŀ',
        'm' => 'ḿ',
        'n' => 'ƞ',
        'o' => 'ǿ',
        'p' => 'ƥ',
        'q' => 'ɋ',
        'r' => 'ř',
        's' => 'ş',
        't' => 'ŧ',
        'u' => 'ŭ',
        'v' => 'ṽ',
        'w' => 'ẇ',
        'x' => 'ẋ',
        'y' => 'ẏ',
        'z' => 'ẑ',
        'A' => 'Ȧ',
        'B' => 'Ɓ',
        'C' => 'Ƈ',
        'D' => 'Ḓ',
        'E' => 'Ḗ',
        'F' => 'Ƒ',
        'G' => 'Ɠ',
        'H' => 'Ħ',
        'I' => 'Ī',
        'J' => 'Ĵ',
        'K' => 'Ķ',
        'L' => 'Ŀ',
        'M' => 'Ḿ',
        'N' => 'Ƞ',
        'O' => 'Ǿ',
        'P' => 'Ƥ',
        'Q' => 'Ɋ',
        'R' => 'Ř',
        'S' => 'Ş',
        'T' => 'Ŧ',
        'U' => 'Ŭ',
        'V' => 'Ṽ',
        'W' => 'Ẇ',
        'X' => 'Ẋ',
        'Y' => 'Ẏ',
        'Z' => 'Ẑ',
        other => other,
    }
}

fn generate_rust(
    manifest: &LocalesManifest,
    key_specs: &BTreeMap<String, KeySpec>,
    catalogs: &[BTreeMap<String, RawValue>],
) -> String {
    let mut out = String::with_capacity(32 * 1024);
    let real_count = manifest.locales.len();
    let pseudo_count = real_count + 1;

    out.push_str("// @generated by lib/i18n/build.rs from locales/. Do not edit manually.\n\n");

    // TextDir enum
    out.push_str(
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]\n\
         pub enum TextDir {\n\
         \x20   Ltr,\n\
         \x20   Rtl,\n\
         }\n\n\
         impl TextDir {\n\
         \x20   pub const fn as_str(self) -> &'static str {\n\
         \x20       match self {\n\
         \x20           Self::Ltr => \"ltr\",\n\
         \x20           Self::Rtl => \"rtl\",\n\
         \x20       }\n\
         \x20   }\n\
         }\n\n",
    );

    // Locale enum
    out.push_str(
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]\n\
         #[repr(u8)]\n\
         pub enum Locale {\n",
    );
    for (idx, loc) in manifest.locales.iter().enumerate() {
        let variant = to_pascal_case(&loc.code);
        if idx == 0 {
            out.push_str("    #[default]\n");
        }
        let _ = writeln!(out, "    {variant} = {idx},");
    }
    out.push_str("    #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    let _ = writeln!(out, "    Pseudo = {real_count},");
    out.push_str("}\n\n");

    // Locale impl
    out.push_str("impl Locale {\n");
    out.push_str("    #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    let _ = writeln!(out, "    pub const COUNT: usize = {pseudo_count};");
    out.push_str("    #[cfg(not(any(debug_assertions, feature = \"pseudo-locale\")))]\n");
    let _ = writeln!(out, "    pub const COUNT: usize = {real_count};\n");

    out.push_str("    pub const ALL: &'static [Locale] = &[\n");
    for loc in &manifest.locales {
        let variant = to_pascal_case(&loc.code);
        let _ = writeln!(out, "        Locale::{variant},");
    }
    out.push_str("        #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    out.push_str("        Locale::Pseudo,\n");
    out.push_str("    ];\n\n");

    out.push_str("    const SELECTABLE: &'static [Locale] = &[\n");
    for loc in &manifest.locales {
        let variant = to_pascal_case(&loc.code);
        let _ = writeln!(out, "        Locale::{variant},");
    }
    out.push_str("    ];\n\n");

    out.push_str(
        "    /// Returns all real user-facing locales (excluding dev pseudo-localization).\n\
         \x20   pub const fn selectable() -> &'static [Locale] {\n\
         \x20       Self::SELECTABLE\n\
         \x20   }\n\n",
    );

    // bcp47
    out.push_str("    pub const fn bcp47(self) -> &'static str {\n        match self {\n");
    for loc in &manifest.locales {
        let variant = to_pascal_case(&loc.code);
        let _ = writeln!(out, "            Self::{variant} => {:?},", loc.code);
    }
    out.push_str("            #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    out.push_str("            Self::Pseudo => \"en-x-pseudo\",\n");
    out.push_str("        }\n    }\n\n");

    // native_name
    out.push_str("    pub const fn native_name(self) -> &'static str {\n        match self {\n");
    for loc in &manifest.locales {
        let variant = to_pascal_case(&loc.code);
        let _ = writeln!(out, "            Self::{variant} => {:?},", loc.native_name);
    }
    out.push_str("            #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    out.push_str("            Self::Pseudo => \"[Ƥşḗŭḓǿ]\",\n");
    out.push_str("        }\n    }\n\n");

    // dir
    out.push_str("    pub const fn dir(self) -> TextDir {\n        match self {\n");
    for loc in &manifest.locales {
        let variant = to_pascal_case(&loc.code);
        let dir_variant = if loc.dir == "rtl" { "Rtl" } else { "Ltr" };
        let _ = writeln!(out, "            Self::{variant} => TextDir::{dir_variant},");
    }
    out.push_str("            #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    out.push_str("            Self::Pseudo => TextDir::Ltr,\n");
    out.push_str("        }\n    }\n\n");

    // is_pseudo
    out.push_str("    pub const fn is_pseudo(self) -> bool {\n");
    out.push_str("        #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    out.push_str("        {\n            matches!(self, Self::Pseudo)\n        }\n");
    out.push_str("        #[cfg(not(any(debug_assertions, feature = \"pseudo-locale\")))]\n");
    out.push_str("        {\n            let _ = self;\n            false\n        }\n");
    out.push_str("    }\n\n");

    // from_bcp47
    out.push_str(
        "    pub fn from_bcp47(tag: &str) -> Option<Locale> {\n\
         \x20       let normalized = tag.trim().replace('_', \"-\").to_ascii_lowercase();\n\
         \x20       if normalized.is_empty() {\n\
         \x20           return None;\n\
         \x20       }\n\
         \x20       match normalized.as_str() {\n",
    );
    for loc in &manifest.locales {
        let variant = to_pascal_case(&loc.code);
        let lower = loc.code.to_ascii_lowercase();
        let _ = writeln!(out, "            {lower:?} => return Some(Self::{variant}),");
    }
    out.push_str("            #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    out.push_str("            \"en-x-pseudo\" | \"pseudo\" => return Some(Self::Pseudo),\n");
    out.push_str(
        "            _ => {}\n\
         \x20       }\n\
         \x20       let primary = normalized.split('-').next().unwrap_or(\"\");\n\
         \x20       match primary {\n",
    );
    for loc in &manifest.locales {
        let variant = to_pascal_case(&loc.code);
        let lower = loc.code.to_ascii_lowercase();
        if !lower.contains('-') {
            let _ = writeln!(out, "            {lower:?} => Some(Self::{variant}),");
        }
    }
    out.push_str("            _ => None,\n        }\n    }\n\n");

    // from_accept_language
    out.push_str(
        "    pub fn from_accept_language(header: &str) -> Locale {\n\
         \x20       let mut candidates: Vec<(f32, usize, Locale)> = Vec::new();\n\
         \x20       for (order, raw_part) in header.split(',').enumerate() {\n\
         \x20           let mut pieces = raw_part.trim().split(';');\n\
         \x20           let Some(lang_tag) = pieces.next().map(str::trim).filter(|s| !s.is_empty()) else {\n\
         \x20               continue;\n\
         \x20           };\n\
         \x20           let mut quality = 1.0_f32;\n\
         \x20           let mut valid = true;\n\
         \x20           for param in pieces {\n\
         \x20               let param = param.trim();\n\
         \x20               if let Some(val) = param.strip_prefix(\"q=\").or_else(|| param.strip_prefix(\"Q=\")) {\n\
         \x20                   match val.trim().parse::<f32>() {\n\
         \x20                       Ok(q) if (0.0..=1.0).contains(&q) => quality = q,\n\
         \x20                       _ => valid = false,\n\
         \x20                   }\n\
         \x20               }\n\
         \x20           }\n\
         \x20           if !valid || quality <= 0.0 {\n\
         \x20               continue;\n\
         \x20           }\n\
         \x20           if let Some(locale) = Self::from_bcp47(lang_tag) {\n\
         \x20               if !locale.is_pseudo() {\n\
         \x20                   candidates.push((quality, order, locale));\n\
         \x20               }\n\
         \x20           }\n\
         \x20       }\n\
         \x20       candidates.sort_by(|a, b| {\n\
         \x20           b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1))\n\
         \x20       });\n\
         \x20       candidates.first().map(|(_, _, loc)| *loc).unwrap_or(Locale::En)\n\
         \x20   }\n",
    );
    out.push_str("}\n\n");

    // plural_category function
    out.push_str(
        "pub fn plural_category(locale: Locale, count: u64) -> crate::PluralCategory {\n\
         \x20   match locale {\n",
    );
    for loc in &manifest.locales {
        let variant = to_pascal_case(&loc.code);
        let helper = match loc.plural_rule.as_str() {
            "en" | "de" | "es" => "crate::plural_rule_one_other",
            "fr" => "crate::plural_rule_french",
            "slavic_pl" => "crate::plural_rule_slavic_pl",
            "slavic_ru" => "crate::plural_rule_slavic_ru",
            "arabic" => "crate::plural_rule_arabic",
            "other_only" => "crate::plural_rule_other_only",
            _ => unreachable!(),
        };
        let _ = writeln!(out, "        Locale::{variant} => {helper}(count),");
    }
    out.push_str("        #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    out.push_str("        Locale::Pseudo => crate::plural_rule_one_other(count),\n");
    out.push_str("    }\n}\n\n");

    // PlainKey enum and PLAIN_TABLE
    let plain_keys: Vec<&String> = key_specs
        .iter()
        .filter_map(|(k, spec)| matches!(spec.kind, KeyKind::Plain).then_some(k))
        .collect();

    out.push_str(
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]\n\
         #[repr(u16)]\n\
         pub enum PlainKey {\n",
    );
    for (idx, key) in plain_keys.iter().enumerate() {
        let variant = to_pascal_case(key);
        let _ = writeln!(out, "    {variant} = {idx},");
    }
    out.push_str("}\n\n");

    let _ = writeln!(out, "pub const PLAIN_KEY_COUNT: usize = {};\n", plain_keys.len());
    out.push_str(
        "static PLAIN_TABLE: [[&str; Locale::COUNT]; PLAIN_KEY_COUNT] = [\n",
    );
    for key in &plain_keys {
        out.push_str("    [\n");
        for catalog in catalogs {
            let RawValue::Plain(ref text) = catalog[*key] else {
                unreachable!()
            };
            let _ = writeln!(out, "        {text:?},");
        }
        let RawValue::Plain(ref en_text) = catalogs[0][*key] else {
            unreachable!()
        };
        let pseudo = pseudo_localize(en_text);
        out.push_str("        #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
        let _ = writeln!(out, "        {pseudo:?},");
        out.push_str("    ],\n");
    }
    out.push_str("];\n\n");

    // Translator struct and methods
    out.push_str(
        "#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]\n\
         pub struct Translator(pub Locale);\n\n\
         impl Translator {\n\
         \x20   pub const fn new(locale: Locale) -> Self {\n\
         \x20       Self(locale)\n\
         \x20   }\n\n\
         \x20   pub const fn locale(self) -> Locale {\n\
         \x20       self.0\n\
         \x20   }\n\n\
         \x20   #[inline(always)]\n\
         \x20   pub fn get(self, key: PlainKey) -> &'static str {\n\
         \x20       PLAIN_TABLE[key as usize][self.0 as usize]\n\
         \x20   }\n",
    );

    for (key, spec) in key_specs {
        let method = to_snake_case(key);
        match &spec.kind {
            KeyKind::Plain => {
                let variant = to_pascal_case(key);
                let _ = write!(
                    out,
                    "\n    #[inline(always)]\n    pub fn {method}(self) -> &'static str {{\n        self.get(PlainKey::{variant})\n    }}\n"
                );
            }
            KeyKind::Interpolated { params } => {
                out.push('\n');
                write_param_signature(&mut out, &method, params, "String");
                write_template_table(&mut out, key, catalogs);
                write_render_call(&mut out, params, false);
                out.push_str("    }\n");
            }
            KeyKind::Rich { params, .. } => {
                out.push('\n');
                if params.is_empty() {
                    let _ = writeln!(
                        out,
                        "    pub fn {method}(self) -> Vec<crate::RichSegment> {{"
                    );
                    write_template_table(&mut out, key, catalogs);
                    out.push_str("        crate::parse_rich_segments(TEMPLATES[self.0 as usize])\n    }\n");
                } else {
                    write_param_signature(&mut out, &method, params, "Vec<crate::RichSegment>");
                    write_template_table(&mut out, key, catalogs);
                    write_render_call(&mut out, params, true);
                    out.push_str("    }\n");
                }
            }
            KeyKind::Plural {
                extra_params,
                tag_counts,
                ..
            } => {
                let is_rich = !tag_counts.is_empty();
                let ret_ty = if is_rich {
                    "Vec<crate::RichSegment>"
                } else {
                    "String"
                };
                out.push('\n');
                let _ = write!(out, "    pub fn {method}(self, count: u64");
                for p in extra_params {
                    let _ = write!(out, ", {p}: impl core::fmt::Display");
                }
                let _ = writeln!(out, ") -> {ret_ty} {{");
                out.push_str("        let template = match (self.0, plural_category(self.0, count)) {\n");
                for (loc_idx, loc) in manifest.locales.iter().enumerate() {
                    let variant = to_pascal_case(&loc.code);
                    let RawValue::Plural(ref forms) = catalogs[loc_idx][key] else {
                        unreachable!()
                    };
                    for cat in ["zero", "one", "two", "few", "many"] {
                        if let Some(text) = forms.get(cat) {
                            let cat_variant = to_pascal_case(cat);
                            let _ = writeln!(
                                out,
                                "            (Locale::{variant}, crate::PluralCategory::{cat_variant}) => {text:?},"
                            );
                        }
                    }
                    let other_text = &forms["other"];
                    let _ = writeln!(out, "            (Locale::{variant}, _) => {other_text:?},");
                }
                // Pseudo plural forms derived from en.
                let RawValue::Plural(ref en_forms) = catalogs[0][key] else {
                    unreachable!()
                };
                out.push_str("            #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
                if let Some(one_text) = en_forms.get("one") {
                    let pseudo_one = pseudo_localize(one_text);
                    let _ = writeln!(
                        out,
                        "            (Locale::Pseudo, crate::PluralCategory::One) => {pseudo_one:?},"
                    );
                }
                let pseudo_other = pseudo_localize(&en_forms["other"]);
                out.push_str("            #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
                let _ = writeln!(out, "            (Locale::Pseudo, _) => {pseudo_other:?},");
                out.push_str("        };\n");

                if is_rich {
                    let _ = write!(
                        out,
                        "        let rendered = crate::render_template(template, &[(\"count\", &count)"
                    );
                    for p in extra_params {
                        let _ = write!(out, ", ({p:?}, &{p})");
                    }
                    out.push_str("]);\n");
                    out.push_str("        crate::parse_rich_segments(&rendered)\n");
                } else {
                    let _ = write!(
                        out,
                        "        crate::render_template(template, &[(\"count\", &count)"
                    );
                    for p in extra_params {
                        let _ = write!(out, ", ({p:?}, &{p})");
                    }
                    out.push_str("])\n");
                }
                out.push_str("    }\n");
            }
        }
    }

    out.push_str("}\n");
    out
}

fn write_param_signature(out: &mut String, method: &str, params: &[String], ret_ty: &str) {
    let _ = write!(out, "    pub fn {method}(self");
    for p in params {
        let _ = write!(out, ", {p}: impl core::fmt::Display");
    }
    let _ = writeln!(out, ") -> {ret_ty} {{");
}

fn write_template_table(out: &mut String, key: &str, catalogs: &[BTreeMap<String, RawValue>]) {
    out.push_str("        static TEMPLATES: [&str; Locale::COUNT] = [\n");
    for catalog in catalogs {
        let RawValue::Plain(ref text) = catalog[key] else {
            unreachable!()
        };
        let _ = writeln!(out, "            {text:?},");
    }
    let RawValue::Plain(ref en_text) = catalogs[0][key] else {
        unreachable!()
    };
    let pseudo = pseudo_localize(en_text);
    out.push_str("            #[cfg(any(debug_assertions, feature = \"pseudo-locale\"))]\n");
    let _ = writeln!(out, "            {pseudo:?},");
    out.push_str("        ];\n");
}

fn write_render_call(out: &mut String, params: &[String], parse_rich: bool) {
    if parse_rich {
        out.push_str("        let rendered = crate::render_template(TEMPLATES[self.0 as usize], &[");
    } else {
        out.push_str("        crate::render_template(TEMPLATES[self.0 as usize], &[");
    }
    for (idx, p) in params.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "({p:?}, &{p})");
    }
    if parse_rich {
        out.push_str("]);\n");
        out.push_str("        crate::parse_rich_segments(&rendered)\n");
    } else {
        out.push_str("])\n");
    }
}
