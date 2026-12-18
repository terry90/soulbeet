use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct LocalesManifest {
    default: String,
    locales: Vec<LocaleEntry>,
}

#[derive(Debug, Deserialize)]
struct LocaleEntry {
    code: String,
    tier: String,
}

#[derive(Debug, Deserialize)]
struct EntryMeta {
    android: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum RawValue {
    Plain(String),
    Plural(BTreeMap<String, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AndroidModule {
    App,
    Media,
}

const PLURAL_ORDER: &[&str] = &["zero", "one", "two", "few", "many", "other"];

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut check_only = false;
    for arg in &args {
        match arg.as_str() {
            "--check" => check_only = true,
            "--help" | "-h" => {
                println!("Usage: i18n-sync [--check]");
                println!("Generates Android strings.xml and locales_config.xml from locales/.");
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                return ExitCode::from(2);
            }
        }
    }

    match run(check_only) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("i18n-sync error: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn repo_root() -> PathBuf {
    let from_manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    if from_manifest.join("locales/locales.json").is_file() {
        return from_manifest;
    }
    env::current_dir().expect("current_dir")
}

fn run(check_only: bool) -> Result<(), String> {
    let root = repo_root();
    let locales_dir = root.join("locales");
    let manifest: LocalesManifest = read_json(&locales_dir.join("locales.json"))?;

    if manifest.default != "en" {
        return Err(format!(
            "Expected default locale 'en', found '{}'",
            manifest.default
        ));
    }

    let meta = load_json_dir::<EntryMeta>(&locales_dir.join("_meta"))?;
    let en_catalog = load_json_dir::<RawValue>(&locales_dir.join("en"))?;

    let mut app_keys: Vec<(String, String)> = Vec::new();
    let mut media_keys: Vec<(String, String)> = Vec::new();
    let mut seen_xml_names: BTreeMap<String, (String, AndroidModule)> = BTreeMap::new();

    for (key, entry_meta) in &meta {
        let Some(target) = entry_meta.android.as_deref() else {
            continue;
        };
        let module = match target {
            "app" => AndroidModule::App,
            "media" => AndroidModule::Media,
            other => {
                return Err(format!(
                    "Key '{key}' in locales/_meta has unsupported android target '{other}'"
                ));
            }
        };
        if !en_catalog.contains_key(key) {
            return Err(format!(
                "Android metadata key '{key}' does not exist in locales/en"
            ));
        }

        let xml_name = to_android_xml_name(key);
        if let Some((prev_key, prev_mod)) = seen_xml_names.insert(xml_name.clone(), (key.clone(), module))
        {
            return Err(format!(
                "Android resource name collision '{xml_name}' between '{prev_key}' ({prev_mod:?}) and '{key}' ({module:?})"
            ));
        }

        match module {
            AndroidModule::App => app_keys.push((key.clone(), xml_name)),
            AndroidModule::Media => media_keys.push((key.clone(), xml_name)),
        }
    }

    app_keys.sort_by(|a, b| a.1.cmp(&b.1));
    media_keys.sort_by(|a, b| a.1.cmp(&b.1));

    // Precompute canonical English parameter lists for every Android key.
    let mut en_params_by_key: BTreeMap<String, Vec<ParamSpec>> = BTreeMap::new();
    for (key, _) in app_keys.iter().chain(media_keys.iter()) {
        let params = extract_en_param_specs(&en_catalog[key])?;
        en_params_by_key.insert(key.clone(), params);
    }

    let mut expected_files: BTreeMap<PathBuf, String> = BTreeMap::new();

    // Generate locales_config.xml
    let locales_config_path = root.join("android/app/src/main/res/xml/locales_config.xml");
    expected_files.insert(locales_config_path, render_locales_config(&manifest));

    // Generate strings.xml for each locale and each module.
    for loc in &manifest.locales {
        let catalog = if loc.code == "en" {
            en_catalog.clone()
        } else {
            let dir = locales_dir.join(&loc.code);
            if dir.is_dir() {
                load_json_dir::<RawValue>(&dir)?
            } else if loc.tier == "complete" {
                return Err(format!(
                    "Complete locale '{}' directory not found at {}",
                    loc.code,
                    dir.display()
                ));
            } else {
                BTreeMap::new()
            }
        };

        let values_dir = android_values_dir(&loc.code);

        if !app_keys.is_empty() {
            let xml = render_strings_xml(
                &loc.code,
                loc.tier == "complete",
                &app_keys,
                &catalog,
                &en_params_by_key,
            )?;
            let path = root
                .join("android/app/src/main/res")
                .join(&values_dir)
                .join("strings.xml");
            expected_files.insert(path, xml);
        }

        if !media_keys.is_empty() {
            let xml = render_strings_xml(
                &loc.code,
                loc.tier == "complete",
                &media_keys,
                &catalog,
                &en_params_by_key,
            )?;
            let path = root
                .join("android/android-media/src/main/res")
                .join(&values_dir)
                .join("strings.xml");
            expected_files.insert(path, xml);
        }
    }

    if check_only {
        let mut out_of_date = Vec::new();
        for (path, expected) in &expected_files {
            let rel = path.strip_prefix(&root).unwrap_or(path);
            match fs::read_to_string(path) {
                Ok(actual) if actual == *expected => {}
                Ok(actual) => {
                    eprintln!("Out of date: {}", rel.display());
                    print_simple_diff(&actual, expected);
                    out_of_date.push(rel.display().to_string());
                }
                Err(_) => {
                    eprintln!("Missing generated file: {}", rel.display());
                    out_of_date.push(rel.display().to_string());
                }
            }
        }
        if !out_of_date.is_empty() {
            return Err(format!(
                "{} Android localization file(s) out of sync. Run `cargo run -p i18n-sync` to update.",
                out_of_date.len()
            ));
        }
        println!(
            "i18n-sync: all {} Android localization files are up to date.",
            expected_files.len()
        );
    } else {
        let mut written = 0usize;
        for (path, expected) in &expected_files {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
            }
            let needs_write = match fs::read_to_string(path) {
                Ok(existing) => existing != *expected,
                Err(_) => true,
            };
            if needs_write {
                fs::write(path, expected)
                    .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
                written += 1;
            }
        }
        println!(
            "i18n-sync: synced {} Android localization files ({written} updated).",
            expected_files.len()
        );
    }

    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParamSpec {
    name: String,
    is_integer: bool,
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    serde_json::from_str(&raw).map_err(|e| format!("invalid JSON in {}: {e}", path.display()))
}

fn load_json_dir<T: for<'de> Deserialize<'de>>(dir: &Path) -> Result<BTreeMap<String, T>, String> {
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .map_err(|e| format!("failed to read {}: {e}", dir.display()))?
        .filter_map(|e| {
            let p = e.ok()?.path();
            (p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("json")).then_some(p)
        })
        .collect();
    files.sort();

    let mut out = BTreeMap::new();
    for path in files {
        let map: BTreeMap<String, T> = read_json(&path)?;
        for (k, v) in map {
            if out.insert(k.clone(), v).is_some() {
                return Err(format!("Duplicate key '{k}' in {}", path.display()));
            }
        }
    }
    Ok(out)
}

fn to_android_xml_name(key: &str) -> String {
    key.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

fn android_values_dir(bcp47: &str) -> String {
    if bcp47 == "en" {
        return "values".to_string();
    }
    let parts: Vec<&str> = bcp47.split('-').collect();
    match parts.as_slice() {
        [lang] => format!("values-{lang}"),
        [lang, region] if region.len() == 2 => {
            format!("values-{lang}-r{}", region.to_ascii_uppercase())
        }
        _ => format!("values-b+{}", bcp47.replace('-', "+")),
    }
}

fn render_locales_config(manifest: &LocalesManifest) -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    out.push_str(
        "<!-- Generated by tools/i18n-sync from locales/locales.json. Do not edit manually. -->\n",
    );
    out.push_str("<locale-config xmlns:android=\"http://schemas.android.com/apk/res/android\">\n");
    for loc in &manifest.locales {
        let _ = writeln!(out, "    <locale android:name=\"{}\" />", loc.code);
    }
    out.push_str("</locale-config>\n");
    out
}

fn render_strings_xml(
    locale_code: &str,
    is_complete: bool,
    keys: &[(String, String)],
    catalog: &BTreeMap<String, RawValue>,
    en_params_by_key: &BTreeMap<String, Vec<ParamSpec>>,
) -> Result<String, String> {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n");
    let _ = writeln!(
        out,
        "<!-- Generated by tools/i18n-sync from locales/{locale_code}/. Do not edit manually. -->"
    );
    out.push_str("<resources>\n");

    for (key, xml_name) in keys {
        let Some(value) = catalog.get(key) else {
            if is_complete {
                return Err(format!(
                    "Complete locale '{locale_code}' is missing Android key '{key}'"
                ));
            }
            continue;
        };
        let params = &en_params_by_key[key];
        match value {
            RawValue::Plain(text) => {
                let escaped = format_android_text(text, params)?;
                let _ = writeln!(out, "    <string name=\"{xml_name}\">{escaped}</string>");
            }
            RawValue::Plural(forms) => {
                let _ = writeln!(out, "    <plurals name=\"{xml_name}\">");
                for &qty in PLURAL_ORDER {
                    if let Some(text) = forms.get(qty) {
                        let escaped = format_android_text(text, params)?;
                        let _ = writeln!(out, "        <item quantity=\"{qty}\">{escaped}</item>");
                    }
                }
                out.push_str("    </plurals>\n");
            }
        }
    }

    out.push_str("</resources>\n");
    Ok(out)
}

fn extract_en_param_specs(value: &RawValue) -> Result<Vec<ParamSpec>, String> {
    match value {
        RawValue::Plain(text) => {
            let names = extract_placeholders(text)?;
            Ok(names
                .into_iter()
                .map(|name| ParamSpec {
                    is_integer: name == "count",
                    name,
                })
                .collect())
        }
        RawValue::Plural(forms) => {
            let mut ordered = Vec::new();
            let mut seen = BTreeSet::new();
            // Always put `count` first as %1$d for Android plurals.
            let mut has_count = false;
            for text in forms.values() {
                for p in extract_placeholders(text)? {
                    if p == "count" {
                        has_count = true;
                    }
                }
            }
            if has_count {
                ordered.push(ParamSpec {
                    name: "count".to_string(),
                    is_integer: true,
                });
                seen.insert("count".to_string());
            }

            if let Some(other) = forms.get("other") {
                for name in extract_placeholders(other)? {
                    if seen.insert(name.clone()) {
                        ordered.push(ParamSpec {
                            name,
                            is_integer: false,
                        });
                    }
                }
            }
            for &qty in PLURAL_ORDER {
                if let Some(text) = forms.get(qty) {
                    for name in extract_placeholders(text)? {
                        if seen.insert(name.clone()) {
                            ordered.push(ParamSpec {
                                name,
                                is_integer: false,
                            });
                        }
                    }
                }
            }
            Ok(ordered)
        }
    }
}

fn extract_placeholders(text: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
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
                    end += 1;
                }
                if end >= chars.len() {
                    return Err(format!("Unclosed '{{' in {text:?}"));
                }
                let name: String = chars[start..end].iter().collect();
                if !out.contains(&name) {
                    out.push(name);
                }
                i = end + 1;
            }
            '}' => {
                if i + 1 < chars.len() && chars[i + 1] == '}' {
                    i += 2;
                    continue;
                }
                return Err(format!("Unmatched '}}' in {text:?}"));
            }
            _ => i += 1,
        }
    }
    Ok(out)
}

fn format_android_text(text: &str, params: &[ParamSpec]) -> Result<String, String> {
    let has_format_args = !params.is_empty();
    let mut out = String::with_capacity(text.len() + 16);
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        if i == 0 && matches!(ch, '@' | '?') {
            out.push('\\');
            out.push(ch);
            i += 1;
            continue;
        }
        match ch {
            '{' => {
                if i + 1 < chars.len() && chars[i + 1] == '{' {
                    out.push('{');
                    i += 2;
                    continue;
                }
                let start = i + 1;
                let mut end = start;
                while end < chars.len() && chars[end] != '}' {
                    end += 1;
                }
                if end >= chars.len() {
                    return Err(format!("Unclosed '{{' in {text:?}"));
                }
                let name: String = chars[start..end].iter().collect();
                let Some((idx, spec)) = params.iter().enumerate().find(|(_, p)| p.name == name)
                else {
                    return Err(format!("Unknown placeholder '{{{name}}}' in {text:?}"));
                };
                let conv = if spec.is_integer { 'd' } else { 's' };
                let _ = write!(out, "%{}${conv}", idx + 1);
                i = end + 1;
            }
            '}' => {
                if i + 1 < chars.len() && chars[i + 1] == '}' {
                    out.push('}');
                    i += 2;
                } else {
                    return Err(format!("Unmatched '}}' in {text:?}"));
                }
            }
            '&' => {
                out.push_str("&amp;");
                i += 1;
            }
            '<' => {
                out.push_str("&lt;");
                i += 1;
            }
            '>' => {
                out.push_str("&gt;");
                i += 1;
            }
            '\'' => {
                out.push_str("\\'");
                i += 1;
            }
            '"' => {
                out.push_str("\\\"");
                i += 1;
            }
            '\\' => {
                out.push_str("\\\\");
                i += 1;
            }
            '\n' => {
                out.push_str("\\n");
                i += 1;
            }
            '\t' => {
                out.push_str("\\t");
                i += 1;
            }
            '%' if has_format_args => {
                out.push_str("%%");
                i += 1;
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }

    Ok(out)
}

fn print_simple_diff(actual: &str, expected: &str) {
    let actual_lines: Vec<&str> = actual.lines().collect();
    let expected_lines: Vec<&str> = expected.lines().collect();
    let max_len = actual_lines.len().max(expected_lines.len());
    for idx in 0..max_len {
        let a = actual_lines.get(idx).copied();
        let e = expected_lines.get(idx).copied();
        if a != e {
            if let Some(line) = a {
                eprintln!("  - L{}: {line}", idx + 1);
            }
            if let Some(line) = e {
                eprintln!("  + L{}: {line}", idx + 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_xml_escaping_handles_special_chars_and_leading_sigils() {
        assert_eq!(
            format_android_text("1★ & Skip", &[]).unwrap(),
            "1★ &amp; Skip"
        );
        assert_eq!(
            format_android_text("What's \"new\"\nLine 2", &[]).unwrap(),
            "What\\'s \\\"new\\\"\\nLine 2"
        );
        assert_eq!(
            format_android_text("@user ?query <tag>", &[]).unwrap(),
            "\\@user ?query &lt;tag&gt;"
        );
        assert_eq!(
            format_android_text("?leading", &[]).unwrap(),
            "\\?leading"
        );
    }

    #[test]
    fn placeholder_reordering_uses_en_canonical_positions() {
        let params = vec![
            ParamSpec {
                name: "count".to_string(),
                is_integer: true,
            },
            ParamSpec {
                name: "playlist".to_string(),
                is_integer: false,
            },
        ];
        assert_eq!(
            format_android_text("In {playlist}: {count} Titel (100%)", &params).unwrap(),
            "In %2$s: %1$d Titel (100%%)"
        );
    }

    #[test]
    fn bcp47_maps_to_android_values_dir() {
        assert_eq!(android_values_dir("en"), "values");
        assert_eq!(android_values_dir("fr"), "values-fr");
        assert_eq!(android_values_dir("pt-BR"), "values-pt-rBR");
        assert_eq!(android_values_dir("zh-Hans-CN"), "values-b+zh+Hans+CN");
    }
}
