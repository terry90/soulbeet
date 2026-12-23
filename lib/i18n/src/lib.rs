use core::fmt::{Display, Write as _};

#[cfg(feature = "dioxus")]
pub mod dioxus_hooks;
pub mod format;
mod matching;

#[cfg(feature = "dioxus")]
pub use dioxus_hooks::{use_i18n, use_locale_signal, use_provide_i18n};

/// CLDR plural category for cardinal numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PluralCategory {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

/// Segment of a validated inline rich-text translation (`<strong>`, `<code>`, `<link>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RichSegment {
    Text(String),
    Strong(String),
    Code(String),
    Link(String),
}

/// Standard Germanic / Romance cardinal plural rule (`en`, `de`, `es`): `1` is `One`, everything else is `Other`.
pub const fn plural_rule_one_other(count: u64) -> PluralCategory {
    if count == 1 {
        PluralCategory::One
    } else {
        PluralCategory::Other
    }
}

/// French cardinal plural rule: `0` and `1` are `One`, `2+` are `Other`.
pub const fn plural_rule_french(count: u64) -> PluralCategory {
    if count <= 1 {
        PluralCategory::One
    } else {
        PluralCategory::Other
    }
}

/// Polish cardinal plural rule (`one`, `few`, `many`, `other`).
pub const fn plural_rule_slavic_pl(count: u64) -> PluralCategory {
    let mod10 = count % 10;
    let mod100 = count % 100;
    if count == 1 {
        PluralCategory::One
    } else if matches!(mod10, 2..=4) && !matches!(mod100, 12..=14) {
        PluralCategory::Few
    } else {
        PluralCategory::Many
    }
}

/// East Slavic (Russian/Ukrainian) cardinal plural rule (`one`, `few`, `many`, `other`).
pub const fn plural_rule_slavic_ru(count: u64) -> PluralCategory {
    let mod10 = count % 10;
    let mod100 = count % 100;
    if mod10 == 1 && mod100 != 11 {
        PluralCategory::One
    } else if matches!(mod10, 2..=4) && !matches!(mod100, 12..=14) {
        PluralCategory::Few
    } else {
        PluralCategory::Many
    }
}

/// Arabic cardinal plural rule (`zero`, `one`, `two`, `few`, `many`, `other`).
pub const fn plural_rule_arabic(count: u64) -> PluralCategory {
    let mod100 = count % 100;
    if count == 0 {
        PluralCategory::Zero
    } else if count == 1 {
        PluralCategory::One
    } else if count == 2 {
        PluralCategory::Two
    } else if matches!(mod100, 3..=10) {
        PluralCategory::Few
    } else if matches!(mod100, 11..=99) {
        PluralCategory::Many
    } else {
        PluralCategory::Other
    }
}

/// Languages with no grammatical singular/plural distinction (e.g. Japanese, Chinese, Korean).
pub const fn plural_rule_other_only(_count: u64) -> PluralCategory {
    PluralCategory::Other
}

/// Render a validated `{placeholder}` template using named `Display` arguments.
pub(crate) fn render_template(template: &str, args: &[(&str, &dyn Display)]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let bytes = template.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                    out.push('{');
                    i += 2;
                    continue;
                }
                if let Some(rel_end) = template[i + 1..].find('}') {
                    let end = i + 1 + rel_end;
                    let name = &template[i + 1..end];
                    if let Some((_, val)) = args.iter().find(|(k, _)| *k == name) {
                        let _ = write!(out, "{val}");
                    } else {
                        out.push_str(&template[i..=end]);
                    }
                    i = end + 1;
                } else {
                    out.push('{');
                    i += 1;
                }
            }
            b'}' => {
                if i + 1 < bytes.len() && bytes[i + 1] == b'}' {
                    out.push('}');
                    i += 2;
                } else {
                    out.push('}');
                    i += 1;
                }
            }
            _ => {
                let next_brace = template[i..]
                    .find(['{', '}'])
                    .map(|offset| i + offset)
                    .unwrap_or(bytes.len());
                out.push_str(&template[i..next_brace]);
                i = next_brace;
            }
        }
    }

    out
}

/// Parse a compile-time-validated rich-text template into typed segments (`<strong>`, `<code>`,
/// `<link>`) first, and then interpolate `{placeholder}` values into each segment's inner text so
/// runtime arguments can never close or inject inline tags.
pub fn render_rich_template(template: &str, args: &[(&str, &dyn Display)]) -> Vec<RichSegment> {
    parse_rich_segments(template)
        .into_iter()
        .map(|seg| match seg {
            RichSegment::Text(s) => RichSegment::Text(render_template(&s, args)),
            RichSegment::Strong(s) => RichSegment::Strong(render_template(&s, args)),
            RichSegment::Code(s) => RichSegment::Code(render_template(&s, args)),
            RichSegment::Link(s) => RichSegment::Link(render_template(&s, args)),
        })
        .collect()
}

/// Parse a validated rich-text translation into typed segments (`<strong>`, `<code>`, `<link>`).
pub fn parse_rich_segments(input: &str) -> Vec<RichSegment> {
    let mut segments = Vec::new();
    let mut cursor = 0;

    while cursor < input.len() {
        let Some(rel_open) = input[cursor..].find('<') else {
            push_text(&mut segments, &input[cursor..]);
            break;
        };
        let open_pos = cursor + rel_open;
        if open_pos > cursor {
            push_text(&mut segments, &input[cursor..open_pos]);
        }
        let Some(rel_gt) = input[open_pos + 1..].find('>') else {
            push_text(&mut segments, &input[open_pos..]);
            break;
        };
        let gt_pos = open_pos + 1 + rel_gt;
        let tag_name = &input[open_pos + 1..gt_pos];
        let close_marker = format!("</{tag_name}>");
        let content_start = gt_pos + 1;
        let Some(rel_close) = input[content_start..].find(&close_marker) else {
            push_text(&mut segments, &input[open_pos..]);
            break;
        };
        let content_end = content_start + rel_close;
        let inner = input[content_start..content_end].to_string();
        match tag_name {
            "strong" => segments.push(RichSegment::Strong(inner)),
            "code" => segments.push(RichSegment::Code(inner)),
            "link" => segments.push(RichSegment::Link(inner)),
            _ => push_text(
                &mut segments,
                &input[open_pos..content_end + close_marker.len()],
            ),
        }
        cursor = content_end + close_marker.len();
    }

    segments
}

fn push_text(segments: &mut Vec<RichSegment>, slice: &str) {
    if slice.is_empty() {
        return;
    }
    if let Some(RichSegment::Text(prev)) = segments.last_mut() {
        prev.push_str(slice);
    } else {
        segments.push(RichSegment::Text(slice.to_string()));
    }
}

include!(concat!(env!("OUT_DIR"), "/generated.rs"));
