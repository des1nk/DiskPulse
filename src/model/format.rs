use std::time::Duration;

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
