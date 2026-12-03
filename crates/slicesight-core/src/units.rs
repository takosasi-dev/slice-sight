//! 容量と日時の書き方(画面設計書 §4・§13)。1024 進で KiB・MiB・GiB・TiB、GiB 以上は小数1桁、MiB 以下は整数。
//! 件数は3桁ごとに「,」。日時は日本時間(UTC+9 固定。日本に夏時間は無い)。
//! 画面・CSV・確認の窓の全部がここを使う。

pub const KIB: u64 = 1024;
pub const MIB: u64 = 1024 * KIB;
pub const GIB: u64 = 1024 * MIB;
pub const TIB: u64 = 1024 * GIB;

/// 容量を1つの文字列に(例: `465.2 GiB`・`800 MiB`・`12 KiB`・`512 B`)
pub fn size(bytes: u64) -> String {
    if bytes >= TIB {
        format!("{:.1} TiB", bytes as f64 / TIB as f64)
    } else if bytes >= GIB {
        format!("{:.1} GiB", bytes as f64 / GIB as f64)
    } else if bytes >= MIB {
        format!("{} MiB", bytes / MIB)
    } else if bytes >= KIB {
        format!("{} KiB", bytes / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// 3桁ごとに「,」(例: 1,204,331)
pub fn count(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// UNIX 秒(UTC)を日本時間の (年, 月, 日, 時, 分, 秒) に
pub fn jst_parts(unix: i64) -> (i64, u32, u32, u32, u32, u32) {
    let t = unix + 9 * 3600;
    let days = t.div_euclid(86_400);
    let sec = t.rem_euclid(86_400) as u32;
    let (y, m, d) = civil_from_days(days);
    (y, m, d, sec / 3600, sec / 60 % 60, sec % 60)
}

/// `2026-12-02 13:45`
pub fn jst_minute(unix: i64) -> String {
    let (y, mo, d, h, mi, _) = jst_parts(unix);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}")
}

/// `2026-12-02 13:45:02`
pub fn jst_second(unix: i64) -> String {
    let (y, mo, d, h, mi, s) = jst_parts(unix);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}")
}

/// 日数(1970-01-01 から)→ 年月日。Howard Hinnant の civil_from_days
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// 年月日 → 日数(1970-01-01 から)
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// `2026-12-02T04:50:12Z`(history.csv の形)
pub fn utc_iso(unix: i64) -> String {
    let (y, m, d) = civil_from_days(unix.div_euclid(86_400));
    let s = unix.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

/// `2026-12-02T04:50:12Z` → UNIX 秒。形が違えば None
pub fn parse_utc_iso(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() != 20 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' || b[19] != b'Z' {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<u32>().ok();
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    Some(days_from_civil(y as i64, mo, d) * 86_400 + (h * 3600 + mi * 60 + se) as i64)
}

/// 経過時間 `時:分:秒`
pub fn hms(secs: u64) -> String {
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(800 * MIB), "800 MiB");
        assert_eq!(size(465 * GIB + GIB / 5), "465.2 GiB");
        assert_eq!(size(2 * TIB), "2.0 TiB");
        assert_eq!(count(1_204_331), "1,204,331");
        assert_eq!(count(12), "12");
    }

    #[test]
    fn dates() {
        let t = parse_utc_iso("2026-12-02T04:50:12Z").unwrap();
        assert_eq!(utc_iso(t), "2026-12-02T04:50:12Z");
        assert_eq!(jst_second(t), "2026-12-02 13:50:12");
        assert_eq!(parse_utc_iso("2026-13-02T04:50:12Z"), None);
        assert_eq!(parse_utc_iso("x"), None);
        assert_eq!(hms(83), "00:01:23");
    }
}
