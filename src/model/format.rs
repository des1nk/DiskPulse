use std::time::{Duration, SystemTime, UNIX_EPOCH};

const FILETIME_EPOCH_1970: i64 = 116_444_736_000_000_000;
const FILETIME_TICKS_PER_DAY: i64 = 864_000_000_000;

/// Convert a Windows 64-bit FILETIME (100ns ticks since 1601-01-01) into compact days since 1970-01-01 (`u16`).
/// Returns `0` if unknown or before 1970. Covers years 1970..=2149 in 2 bytes!
#[inline]
pub fn filetime_to_days(ft: i64) -> u16 {
    if ft <= FILETIME_EPOCH_1970 {
        return 0;
    }
    let days = (ft - FILETIME_EPOCH_1970) / FILETIME_TICKS_PER_DAY;
    days.clamp(0, u16::MAX as i64) as u16
}

/// Current UTC day index since 1970-01-01 (`u16`).
#[inline]
pub fn today_epoch_days() -> u16 {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    ((secs / 86_400).min(u16::MAX as u64)) as u16
}

/// Format a `modified_days` (`u16` days since 1970-01-01) as `DD.MM.YYYY` + relative age in Russian.
pub fn format_date_age(days: u16, today: u16) -> String {
    if days == 0 {
        return "неизвестно".to_owned();
    }
    // Howard Hinnant's civil_from_days
    let z = (days as i64) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;

    let age = today.saturating_sub(days);
    let rel = if age == 0 {
        "сегодня".to_owned()
    } else if age == 1 {
        "вчера".to_owned()
    } else if age < 30 {
        format!("{age} дн. назад")
    } else if age < 365 {
        format!("{} мес. назад", age / 30)
    } else {
        let yrs = age / 365;
        format!("> {yrs} г.")
    };
    format!("{d:02}.{m:02}.{year:04} ({rel})")
}

/// Format a signed byte difference for Diff mode (e.g. `+14.2 ГБ`, `-3.1 ГБ`, `0 Б`).
pub fn format_delta_bytes(delta: i64) -> String {
    if delta == 0 {
        "0 Б".to_owned()
    } else if delta > 0 {
        format!("+{}", format_bytes(delta as u64))
    } else {
        format!("-{}", format_bytes(delta.unsigned_abs()))
    }
}

/// Format byte size with Russian binary units (Б, КБ, МБ, ГБ, ТБ, ПБ — base 1024, matching Windows Explorer / WizTree).
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;
    const PIB: f64 = TIB * 1024.0;

    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if b < MIB {
        let v = b / KIB;
        if v >= 100.0 {
            format!("{v:.0} КБ")
        } else {
            format!("{v:.1} КБ")
        }
    } else if b < GIB {
        let v = b / MIB;
        if v >= 100.0 {
            format!("{v:.1} МБ")
        } else {
            format!("{v:.2} МБ")
        }
    } else if b < TIB {
        let v = b / GIB;
        if v >= 100.0 {
            format!("{v:.1} ГБ")
        } else {
            format!("{v:.2} ГБ")
        }
    } else if b < PIB {
        format!("{:.2} ТБ", b / TIB)
    } else {
        format!("{:.2} ПБ", b / PIB)
    }
}

/// Compact byte formatter for tight treemap tiles.
pub fn format_bytes_short(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    const TIB: f64 = GIB * 1024.0;

    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} Б")
    } else if b < MIB {
        format!("{:.0} КБ", b / KIB)
    } else if b < GIB {
        let v = b / MIB;
        if v >= 10.0 {
            format!("{v:.0} МБ")
        } else {
            format!("{v:.1} МБ")
        }
    } else if b < TIB {
        let v = b / GIB;
        if v >= 100.0 {
            format!("{v:.0} ГБ")
        } else {
            format!("{v:.1} ГБ")
        }
    } else {
        format!("{:.1} ТБ", b / TIB)
    }
}

/// Format integer counts with thin space thousands separators (e.g. `1 245 800`).
pub fn format_count(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return s;
    }
    let mut out = String::with_capacity(len + len / 3);
    for (i, &ch) in bytes.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push('\u{2009}'); // thin space
        }
        out.push(ch as char);
    }
    out
}

/// Format elapsed duration cleanly (e.g. `0.84 с`, `14.2 с`, `1 м 23 с`).
pub fn format_duration(d: Duration) -> String {
    let secs = d.as_secs_f64();
    if secs < 1.0 {
        format!("{:.0} мс", secs * 1000.0)
    } else if secs < 60.0 {
        format!("{secs:.2} с")
    } else {
        let mins = d.as_secs() / 60;
        let rem = d.as_secs() % 60;
        format!("{mins} м {rem:02} с")
    }
}

/// Format scanning speed (items/sec).
pub fn format_speed(items_per_sec: f64) -> String {
    if items_per_sec >= 1_000_000.0 {
        format!("{:.2}M/с", items_per_sec / 1_000_000.0)
    } else if items_per_sec >= 1_000.0 {
        format!("{:.1}K/с", items_per_sec / 1_000.0)
    } else {
        format!("{:.0}/с", items_per_sec)
    }
}
