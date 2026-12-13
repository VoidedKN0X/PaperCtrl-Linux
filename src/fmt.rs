// SPDX-License-Identifier: GPL-3.0-only
//! Number, size and date formatting shared by the screens. Dates follow the phone's language and
//! are shown in the phone's time zone.

use gtk::glib;

pub fn now() -> i64 {
    glib::real_time() / 1_000_000
}

pub fn now_ms() -> i64 {
    glib::real_time() / 1000
}

/// Today as yyyy-mm-dd (local time).
pub fn today() -> String {
    glib::DateTime::now_local().ok().and_then(|d| d.format("%Y-%m-%d").ok()).map(|s| s.to_string()).unwrap_or_default()
}

pub fn bytes(n: i64) -> String {
    if n < 1024 {
        return format!("{} B", n.max(0));
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut d = n as f64 / 1024.0;
    let mut i = 0;
    while d >= 1024.0 && i < units.len() - 1 {
        d /= 1024.0;
        i += 1;
    }
    let s = if d >= 100.0 { format!("{:.0} {}", d, units[i]) } else { format!("{:.1} {}", d, units[i]) };
    decimal(&s)
}

/// Uses the phone's decimal separator (a comma in Dutch, French and German).
pub fn decimal(s: &str) -> String {
    if matches!(crate::i18n::language(), "nl" | "fr" | "de") { s.replace('.', ",") } else { s.to_string() }
}

/// 1234567 → "1,234,567" (or "1.234.567", "1 234 567").
pub fn grouped(n: i64) -> String {
    let sep = match crate::i18n::language() {
        "nl" | "de" => ".",
        "fr" => "\u{202f}",
        _ => ",",
    };
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push_str(sep);
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// An ISO-8601 time from a server → Unix seconds.
pub fn instant(iso: Option<&str>) -> Option<i64> {
    let s = iso?.trim();
    if s.is_empty() {
        return None;
    }
    let dt = glib::DateTime::from_iso8601(s, Some(&glib::TimeZone::local()))
        .ok()
        .or_else(|| glib::DateTime::from_iso8601(&format!("{}T00:00:00", &s[..s.len().min(10)]), Some(&glib::TimeZone::local())).ok())?;
    Some(dt.to_unix())
}

fn fmt_local(ts: i64, pattern: &str) -> String {
    glib::DateTime::from_unix_local(ts).ok().and_then(|d| d.format(pattern).ok()).map(|s| s.trim().to_string()).unwrap_or_default()
}

/// "12 May 2025" from Unix seconds.
pub fn date_ts(ts: i64) -> String {
    fmt_local(ts, "%e %b %Y")
}

/// "12 May 2025, 14:05" from Unix seconds.
pub fn date_time_ts(ts: i64) -> String {
    fmt_local(ts, "%e %b %Y, %H:%M")
}

/// "yyyy-mm-dd…" → "12 May 2025" (formatDate); the text itself when it isn't a date.
pub fn date(iso: &str) -> String {
    let d = iso.chars().take(10).collect::<String>();
    let p: Vec<i32> = d.split('-').filter_map(|x| x.parse().ok()).collect();
    if p.len() == 3 {
        if let Ok(dt) = glib::DateTime::new(&glib::TimeZone::utc(), p[0], p[1], p[2], 12, 0, 0.0) {
            if let Ok(s) = dt.format("%e %b %Y") {
                return s.trim().to_string();
            }
        }
    }
    iso.to_string()
}

/// An ISO time → "12 May 2025, 14:05" in local time; the text itself when it can't be read.
pub fn date_time(iso: &str) -> String {
    instant(Some(iso)).map(date_time_ts).unwrap_or_else(|| iso.to_string())
}

/// "%02d" for the hero numbers.
pub fn two(n: i64) -> String {
    format!("{n:02}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn groups() {
        assert_eq!(super::grouped(1234567), "1,234,567");
        assert_eq!(super::grouped(12), "12");
    }
}
