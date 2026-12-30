use crate::{plural_rule_slavic_ru, Locale, PluralCategory};

/// Format an unsigned integer with locale-appropriate thousands separators.
pub fn format_number(locale: Locale, value: u64) -> String {
    let digits = value.to_string();
    let sep = match locale {
        Locale::Fr | Locale::Ru => "\u{202F}",
        Locale::De | Locale::Es => ".",
        Locale::En => ",",
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        Locale::Pseudo => ",",
    };

    let len = digits.len();
    if len <= 3 {
        return digits;
    }

    let mut out = String::with_capacity(len + (len / 3) * sep.len());
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(ch);
    }
    out
}

/// Format a byte size with locale-appropriate units (French uses `o`/`Ko`/`Mo`/`Go`/`To`)
/// and decimal separators.
pub fn format_bytes(locale: Locale, bytes: u64) -> String {
    scaled_bytes(locale, bytes, 1024)
}

/// Format space on a disk in decimal units, as disks are sold and file managers count.
pub fn format_disk_space(locale: Locale, bytes: u64) -> String {
    scaled_bytes(locale, bytes, 1000)
}

fn scaled_bytes(locale: Locale, bytes: u64, step: u64) -> String {
    let units: [&str; 5] = match locale {
        Locale::Fr => ["o", "Ko", "Mo", "Go", "To"],
        Locale::Ru => ["Б", "КБ", "МБ", "ГБ", "ТБ"],
        Locale::En | Locale::De | Locale::Es => ["B", "KB", "MB", "GB", "TB"],
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        Locale::Pseudo => ["B", "KB", "MB", "GB", "TB"],
    };

    if bytes < step {
        return format!("{} {}", format_number(locale, bytes), units[0]);
    }

    let mut val = bytes as f64;
    let mut unit_idx = 0usize;
    while val >= step as f64 && unit_idx + 1 < units.len() {
        val /= step as f64;
        unit_idx += 1;
    }

    let decimal_sep = match locale {
        Locale::Fr | Locale::De | Locale::Es | Locale::Ru => ',',
        Locale::En => '.',
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        Locale::Pseudo => '.',
    };

    let raw = format!("{val:.1}");
    let localized = if decimal_sep == '.' {
        raw
    } else {
        raw.replace('.', &decimal_sep.to_string())
    };
    format!("{localized} {}", units[unit_idx])
}

/// Format a duration in seconds as a compact locale-aware human string.
pub fn format_duration(locale: Locale, total_seconds: u64) -> String {
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;

    match locale {
        Locale::Fr => {
            if hours > 0 {
                if minutes == 0 {
                    format!("{hours} h")
                } else {
                    format!("{hours} h {minutes} min")
                }
            } else if minutes > 0 {
                if seconds == 0 {
                    format!("{minutes} min")
                } else {
                    format!("{minutes} min {seconds} s")
                }
            } else {
                format!("{seconds} s")
            }
        }
        Locale::De => {
            if hours > 0 {
                if minutes == 0 {
                    format!("{hours} Std.")
                } else {
                    format!("{hours} Std. {minutes} Min.")
                }
            } else if minutes > 0 {
                if seconds == 0 {
                    format!("{minutes} Min.")
                } else {
                    format!("{minutes} Min. {seconds} Sek.")
                }
            } else {
                format!("{seconds} Sek.")
            }
        }
        Locale::Es => {
            if hours > 0 {
                if minutes == 0 {
                    format!("{hours} h")
                } else {
                    format!("{hours} h {minutes} min")
                }
            } else if minutes > 0 {
                if seconds == 0 {
                    format!("{minutes} min")
                } else {
                    format!("{minutes} min {seconds} s")
                }
            } else {
                format!("{seconds} s")
            }
        }
        Locale::Ru => {
            if hours > 0 {
                if minutes == 0 {
                    format!("{hours} ч")
                } else {
                    format!("{hours} ч {minutes} мин")
                }
            } else if minutes > 0 {
                if seconds == 0 {
                    format!("{minutes} мин")
                } else {
                    format!("{minutes} мин {seconds} с")
                }
            } else {
                format!("{seconds} с")
            }
        }
        Locale::En => format_duration_en(hours, minutes, seconds),
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        Locale::Pseudo => format_duration_en(hours, minutes, seconds),
    }
}

fn format_duration_en(hours: u64, minutes: u64, seconds: u64) -> String {
    if hours > 0 {
        if minutes == 0 {
            format!("{hours}h")
        } else {
            format!("{hours}h {minutes}m")
        }
    } else if minutes > 0 {
        if seconds == 0 {
            format!("{minutes}m")
        } else {
            format!("{minutes}m {seconds}s")
        }
    } else {
        format!("{seconds}s")
    }
}

/// Return the short localized month name for `month` in `1..=12`, or `""` if out of range.
pub const fn format_short_month(locale: Locale, month: u8) -> &'static str {
    const EN: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const FR: [&str; 12] = [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.",
        "déc.",
    ];
    const DE: [&str; 12] = [
        "Jan.", "Feb.", "März", "Apr.", "Mai", "Juni", "Juli", "Aug.", "Sep.", "Okt.", "Nov.",
        "Dez.",
    ];
    const ES: [&str; 12] = [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sept", "oct", "nov", "dic",
    ];
    const RU: [&str; 12] = [
        "янв.",
        "февр.",
        "мар.",
        "апр.",
        "мая",
        "июн.",
        "июл.",
        "авг.",
        "сент.",
        "окт.",
        "нояб.",
        "дек.",
    ];

    if month < 1 || month > 12 {
        return "";
    }
    let idx = (month - 1) as usize;
    match locale {
        Locale::En => EN[idx],
        Locale::Fr => FR[idx],
        Locale::De => DE[idx],
        Locale::Es => ES[idx],
        Locale::Ru => RU[idx],
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        Locale::Pseudo => EN[idx],
    }
}

fn month_and_year(locale: Locale, iso: &str) -> Option<String> {
    let (year, month) = iso.split_once('-')?;
    let (year, month) = (year.parse::<u16>().ok()?, month.parse::<u8>().ok()?);
    let name = match (locale, month) {
        // Without a day it is not in the genitive.
        (Locale::Ru, 5) => "май",
        _ => format_short_month(locale, month),
    };
    (!name.is_empty()).then(|| format!("{name} {year}"))
}

/// Format an ISO-8601 date (`YYYY-MM-DD` or `YYYY-MM-DDT...`) as a locale-aware short date.
/// One known by its month (`YYYY-MM`) gets no day.
/// Returns the input unchanged if it cannot be parsed as a valid date prefix.
pub fn format_short_iso_date(locale: Locale, iso: &str) -> String {
    if let Some(month) = month_and_year(locale, iso) {
        return month;
    }
    let date_part = iso.get(..10).unwrap_or(iso);
    let mut parts = date_part.split('-');
    let (Some(y_str), Some(m_str), Some(d_str), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return iso.to_string();
    };
    let (Ok(year), Ok(month), Ok(day)) = (
        y_str.parse::<u16>(),
        m_str.parse::<u8>(),
        d_str.parse::<u8>(),
    ) else {
        return iso.to_string();
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return iso.to_string();
    }

    let month_name = format_short_month(locale, month);
    match locale {
        Locale::Fr => format!("{day} {month_name} {year}"),
        Locale::De => format!("{day}. {month_name} {year}"),
        Locale::Es | Locale::Ru => format!("{day} {month_name} {year}"),
        Locale::En => format!("{month_name} {day}, {year}"),
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        Locale::Pseudo => format!("{month_name} {day}, {year}"),
    }
}

/// Format a relative past duration in minutes.
pub fn format_relative_minutes(locale: Locale, minutes: u64) -> String {
    if minutes == 0 {
        return match locale {
            Locale::Fr => "à l'instant".to_string(),
            Locale::De => "gerade eben".to_string(),
            Locale::Es => "ahora mismo".to_string(),
            Locale::Ru => "только что".to_string(),
            Locale::En => "just now".to_string(),
            #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
            Locale::Pseudo => "just now".to_string(),
        };
    }

    match locale {
        Locale::Fr => format!("il y a {minutes} min"),
        Locale::De => {
            if minutes == 1 {
                "vor 1 Minute".to_string()
            } else {
                format!("vor {minutes} Minuten")
            }
        }
        Locale::Es => format!("hace {minutes} min"),
        Locale::Ru => format!("{minutes} мин назад"),
        Locale::En => format!("{minutes} min ago"),
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        Locale::Pseudo => format!("{minutes} min ago"),
    }
}

/// Format a relative past duration in hours.
pub fn format_relative_hours(locale: Locale, hours: u64) -> String {
    if hours == 0 {
        return format_relative_minutes(locale, 0);
    }

    match locale {
        Locale::Fr => {
            if hours <= 1 {
                format!("il y a {hours} heure")
            } else {
                format!("il y a {hours} heures")
            }
        }
        Locale::De => {
            if hours == 1 {
                "vor 1 Stunde".to_string()
            } else {
                format!("vor {hours} Stunden")
            }
        }
        Locale::Es => {
            if hours == 1 {
                "hace 1 hora".to_string()
            } else {
                format!("hace {hours} horas")
            }
        }
        Locale::Ru => match plural_rule_slavic_ru(hours) {
            PluralCategory::One => format!("{hours} час назад"),
            PluralCategory::Few => format!("{hours} часа назад"),
            _ => format!("{hours} часов назад"),
        },
        Locale::En => format_relative_hours_en(hours),
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        Locale::Pseudo => format_relative_hours_en(hours),
    }
}

fn format_relative_hours_en(hours: u64) -> String {
    if hours == 1 {
        "1 hour ago".to_string()
    } else {
        format!("{hours} hours ago")
    }
}

/// Format a relative past duration in days.
pub fn format_relative_days(locale: Locale, days: u64) -> String {
    match (locale, days) {
        (Locale::Fr, 0) => "aujourd'hui".to_string(),
        (Locale::Fr, 1) => "hier".to_string(),
        (Locale::Fr, n) => format!("il y a {n} jours"),
        (Locale::De, 0) => "heute".to_string(),
        (Locale::De, 1) => "gestern".to_string(),
        (Locale::De, n) => format!("vor {n} Tagen"),
        (Locale::Es, 0) => "hoy".to_string(),
        (Locale::Es, 1) => "ayer".to_string(),
        (Locale::Es, n) => format!("hace {n} días"),
        (Locale::Ru, 0) => "сегодня".to_string(),
        (Locale::Ru, 1) => "вчера".to_string(),
        (Locale::Ru, n) => match plural_rule_slavic_ru(n) {
            PluralCategory::One => format!("{n} день назад"),
            PluralCategory::Few => format!("{n} дня назад"),
            _ => format!("{n} дней назад"),
        },
        (Locale::En, n) => format_relative_days_en(n),
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        (Locale::Pseudo, n) => format_relative_days_en(n),
    }
}

/// Format a relative past duration in months, one or more.
pub fn format_relative_months(locale: Locale, months: u64) -> String {
    match locale {
        Locale::Fr => format!("il y a {months} mois"),
        Locale::De if months == 1 => "vor 1 Monat".to_string(),
        Locale::De => format!("vor {months} Monaten"),
        Locale::Es if months == 1 => "hace 1 mes".to_string(),
        Locale::Es => format!("hace {months} meses"),
        Locale::Ru => match plural_rule_slavic_ru(months) {
            PluralCategory::One => format!("{months} месяц назад"),
            PluralCategory::Few => format!("{months} месяца назад"),
            _ => format!("{months} месяцев назад"),
        },
        Locale::En => format_relative_months_en(months),
        #[cfg(any(debug_assertions, feature = "pseudo-locale"))]
        Locale::Pseudo => format_relative_months_en(months),
    }
}

fn format_relative_months_en(months: u64) -> String {
    match months {
        1 => "1 month ago".to_string(),
        n => format!("{n} months ago"),
    }
}

fn format_relative_days_en(days: u64) -> String {
    match days {
        0 => "today".to_string(),
        1 => "yesterday".to_string(),
        n => format!("{n} days ago"),
    }
}
