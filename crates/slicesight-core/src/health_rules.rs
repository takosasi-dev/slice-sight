//! 健康の判定(仕様書 §9.5)と判定の理由の文(画面設計書 §7。条件と1対1)。
//! HealthStatus・OperationalStatus の番号と英語の名前の対応もここに置く。画面の HealthStatus は日本語に英語を添える(Windows の表示と突き合わせられるように)。
//! 温度 0 は「取得できません」扱い(E-8)。TemperatureMax が 0・無しの時は温度の条件を使わない。

use crate::model::{PhysicalDisk, Reliability};

/// MSFT_PhysicalDisk.HealthStatus(この PC の Get-PhysicalDisk とクラス定義の ValueMap で確かめた)
pub mod health {
    pub const HEALTHY: u16 = 0;
    pub const WARNING: u16 = 1;
    pub const UNHEALTHY: u16 = 2;
    pub const UNKNOWN: u16 = 5;
}

/// OperationalStatus の OK
pub const OP_OK: u16 = 2;

pub fn health_status_name(v: u16) -> String {
    match v {
        health::HEALTHY => "Healthy".into(),
        health::WARNING => "Warning".into(),
        health::UNHEALTHY => "Unhealthy".into(),
        health::UNKNOWN => "Unknown".into(),
        n => n.to_string(),
    }
}

/// 画面に出す HealthStatus(日本語と英語の名前。知らない番号は数字のまま)
pub fn health_status_text(v: u16) -> String {
    let jp = match v {
        health::HEALTHY => "正常",
        health::WARNING => "注意",
        health::UNHEALTHY => "異常",
        health::UNKNOWN => "不明",
        _ => return health_status_name(v),
    };
    format!("{jp} ({})", health_status_name(v))
}

/// MSFT_PhysicalDisk.OperationalStatus の1つの名前(この PC のクラス定義の ValueMap/Values を写した)。知らない番号は数字のまま
pub fn operational_status_name(v: u16) -> String {
    let s = match v {
        0 => "Unknown",
        1 => "Other",
        2 => "OK",
        3 => "Degraded",
        4 => "Stressed",
        5 => "Predictive Failure",
        6 => "Error",
        7 => "Non-Recoverable Error",
        8 => "Starting",
        9 => "Stopping",
        10 => "Stopped",
        11 => "In Service",
        12 => "No Contact",
        13 => "Lost Communication",
        14 => "Aborted",
        15 => "Dormant",
        16 => "Supporting Entity in Error",
        17 => "Completed",
        18 => "Power Mode",
        19 => "Relocating",
        0xD004 => "Failed Media",
        0xD005 => "Split",
        0xD006 => "Stale Metadata",
        0xD007 => "IO Error",
        0xD008 => "Unrecognized Metadata",
        0xD015 => "Removing From Pool",
        0xD016 => "In Maintenance Mode",
        0xD017 => "Updating Firmware",
        0xD018 => "Device Hardware Error",
        0xD019 => "Not Usable",
        0xD01A => "Transient Error",
        0xD01C => "Starting Maintenance Mode",
        0xD01D => "Stopping Maintenance Mode",
        0xD025 => "Threshold Exceeded",
        0xD026 => "Abnormal Latency",
        _ => return v.to_string(),
    };
    s.into()
}

/// 複数の OperationalStatus をまとめた文字(空なら None)
pub fn operational_status_text(v: &[u16]) -> Option<String> {
    (!v.is_empty()).then(|| v.iter().map(|&x| operational_status_name(x)).collect::<Vec<_>>().join(", "))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Unknown,
    Good,
    Caution,
    Warning,
}

impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Verdict::Good => "良好",
            Verdict::Caution => "注意",
            Verdict::Warning => "警告",
            Verdict::Unknown => "不明",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judgement {
    pub verdict: Verdict,
    /// 当てはまった条件の文(注意・警告の時だけ入る。警告の物が先)
    pub reasons: Vec<String>,
}

/// 温度(0 ℃ は実在しないとみなして None。E-8)
pub fn temperature(r: &Reliability) -> Option<u8> {
    r.temperature.filter(|&t| t > 0)
}

/// 温度の上限(0 は「無い」扱い)
pub fn temperature_max(r: &Reliability) -> Option<u8> {
    r.temperature_max.filter(|&t| t > 0)
}

/// 物理ディスク1台の判定。最も重い物を出し、当てはまった条件を全部理由に入れる
pub fn judge(pd: &PhysicalDisk) -> Judgement {
    let mut warn = Vec::new();
    let mut caution = Vec::new();
    let mut usable = matches!(pd.health_status, health::HEALTHY | health::WARNING | health::UNHEALTHY);

    match pd.health_status {
        health::UNHEALTHY => warn.push("ディスクの状態が異常です(Unhealthy)".to_string()),
        health::WARNING => caution.push("ディスクの状態に警告が出ています(Warning)".to_string()),
        _ => {}
    }

    if let Ok(r) = &pd.reliability {
        // 同じ値の条件は重い方の1行だけ(Wear 100 は「限界」だけ。温度も同じ)
        if let Some(w) = r.wear {
            usable = true;
            if w >= 100 {
                warn.push(format!("消耗が推定の限界に達しています({w} %)"));
            } else if w >= 80 {
                caution.push(format!("消耗が 80 % を超えています({w} %)"));
            }
        }
        if let (Some(t), Some(m)) = (temperature(r), temperature_max(r)) {
            usable = true;
            if t >= m {
                warn.push(format!("温度が上限に達しています({t} ℃ / 上限 {m} ℃)"));
            } else if u16::from(t) + 5 >= u16::from(m) {
                caution.push(format!("温度が上限に近づいています({t} ℃ / 上限 {m} ℃)"));
            }
        }
        if r.read_errors_uncorrected.is_some() || r.write_errors_uncorrected.is_some() {
            usable = true;
            if r.read_errors_uncorrected.unwrap_or(0) >= 1 || r.write_errors_uncorrected.unwrap_or(0) >= 1 {
                let f = |v: Option<u64>| v.map(|x| x.to_string()).unwrap_or_else(|| "-".into());
                caution.push(format!("訂正できないエラーがあります(読み取り {}、書き込み {})", f(r.read_errors_uncorrected), f(r.write_errors_uncorrected)));
            }
        }
    }

    if pd.operational_status.iter().any(|&s| s != OP_OK) {
        caution.push(format!("動作の状態が OK ではありません({})", operational_status_text(&pd.operational_status).unwrap_or_default()));
    }

    let verdict = if !warn.is_empty() {
        Verdict::Warning
    } else if !caution.is_empty() {
        Verdict::Caution
    } else if usable {
        Verdict::Good
    } else {
        Verdict::Unknown
    };
    warn.extend(caution);
    Judgement { verdict, reasons: warn }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Unavailable;

    fn pd(health_status: u16, rel: Result<Reliability, Unavailable>) -> PhysicalDisk {
        PhysicalDisk {
            device_id: "0".into(),
            friendly_name: "x".into(),
            media_type: 4,
            bus: 17,
            size: 1,
            firmware: String::new(),
            health_status,
            operational_status: vec![OP_OK],
            reliability: rel,
        }
    }

    fn rel() -> Reliability {
        Reliability {
            temperature: Some(40),
            temperature_max: Some(70),
            wear: Some(10),
            power_on_hours: Some(100),
            read_errors_total: Some(0),
            read_errors_uncorrected: Some(0),
            write_errors_total: Some(0),
            write_errors_uncorrected: Some(0),
        }
    }

    fn j(p: &PhysicalDisk) -> (Verdict, Vec<String>) {
        let x = judge(p);
        (x.verdict, x.reasons)
    }

    #[test]
    fn good_when_nothing_hits() {
        assert_eq!(j(&pd(0, Ok(rel()))), (Verdict::Good, vec![]));
        // HealthStatus だけでも判定に使える
        assert_eq!(j(&pd(0, Err(Unavailable::Permission))), (Verdict::Good, vec![]));
    }

    #[test]
    fn warning_unhealthy() {
        assert_eq!(j(&pd(2, Ok(rel()))), (Verdict::Warning, vec!["ディスクの状態が異常です(Unhealthy)".into()]));
    }

    #[test]
    fn warning_wear_100_only_one_line() {
        let mut r = rel();
        r.wear = Some(100);
        assert_eq!(j(&pd(0, Ok(r))), (Verdict::Warning, vec!["消耗が推定の限界に達しています(100 %)".into()]));
    }

    #[test]
    fn warning_temperature_at_max() {
        let mut r = rel();
        r.temperature = Some(70);
        assert_eq!(j(&pd(0, Ok(r))), (Verdict::Warning, vec!["温度が上限に達しています(70 ℃ / 上限 70 ℃)".into()]));
    }

    #[test]
    fn caution_health_warning() {
        assert_eq!(j(&pd(1, Ok(rel()))), (Verdict::Caution, vec!["ディスクの状態に警告が出ています(Warning)".into()]));
    }

    #[test]
    fn caution_wear_80() {
        let mut r = rel();
        r.wear = Some(80);
        assert_eq!(j(&pd(0, Ok(r.clone()))), (Verdict::Caution, vec!["消耗が 80 % を超えています(80 %)".into()]));
        r.wear = Some(79);
        assert_eq!(j(&pd(0, Ok(r))).0, Verdict::Good);
    }

    #[test]
    fn caution_temperature_near_max() {
        let mut r = rel();
        r.temperature = Some(65);
        assert_eq!(j(&pd(0, Ok(r.clone()))), (Verdict::Caution, vec!["温度が上限に近づいています(65 ℃ / 上限 70 ℃)".into()]));
        r.temperature = Some(64);
        assert_eq!(j(&pd(0, Ok(r.clone()))).0, Verdict::Good);
        // 上限が 5 未満でも下に抜けない
        r.temperature = Some(1);
        r.temperature_max = Some(3);
        assert_eq!(j(&pd(0, Ok(r))).0, Verdict::Caution);
    }

    #[test]
    fn caution_uncorrected_errors() {
        let mut r = rel();
        r.read_errors_uncorrected = Some(2);
        assert_eq!(j(&pd(0, Ok(r.clone()))), (Verdict::Caution, vec!["訂正できないエラーがあります(読み取り 2、書き込み 0)".into()]));
        r.read_errors_uncorrected = Some(0);
        r.write_errors_uncorrected = Some(1);
        assert_eq!(j(&pd(0, Ok(r))).1, vec!["訂正できないエラーがあります(読み取り 0、書き込み 1)".to_string()]);
    }

    #[test]
    fn caution_operational_status() {
        let mut p = pd(0, Ok(rel()));
        p.operational_status = vec![3];
        assert_eq!(j(&p), (Verdict::Caution, vec!["動作の状態が OK ではありません(Degraded)".into()]));
    }

    #[test]
    fn unknown_when_no_usable_value() {
        assert_eq!(j(&pd(5, Err(Unavailable::Permission))), (Verdict::Unknown, vec![]));
        assert_eq!(j(&pd(5, Ok(Reliability::default()))), (Verdict::Unknown, vec![]));
        // 温度 0 は値なし(E-8)、上限 0 も無い扱い。どちらも温度の条件を使わない
        let r = Reliability { temperature: Some(0), temperature_max: Some(70), ..Default::default() };
        assert_eq!(j(&pd(5, Ok(r))).0, Verdict::Unknown);
        let r = Reliability { temperature: Some(50), temperature_max: Some(0), ..Default::default() };
        assert_eq!(j(&pd(5, Ok(r))).0, Verdict::Unknown);
    }

    #[test]
    fn heaviest_wins_and_all_reasons_listed() {
        let mut r = rel();
        r.wear = Some(85);
        r.temperature = Some(75);
        let (v, reasons) = j(&pd(1, Ok(r)));
        assert_eq!(v, Verdict::Warning);
        assert_eq!(reasons.len(), 3);
        assert!(reasons[0].starts_with("温度が上限に達して"));
    }

    #[test]
    fn temperature_zero_is_none() {
        assert_eq!(temperature(&Reliability { temperature: Some(0), ..Default::default() }), None);
        assert_eq!(temperature(&Reliability { temperature: Some(36), ..Default::default() }), Some(36));
    }

    #[test]
    fn status_names() {
        assert_eq!(health_status_name(0), "Healthy");
        assert_eq!(health_status_name(5), "Unknown");
        assert_eq!(health_status_text(0), "正常 (Healthy)");
        assert_eq!(health_status_text(9), "9");
        assert_eq!(operational_status_text(&[2]).as_deref(), Some("OK"));
        assert_eq!(operational_status_text(&[]), None);
        assert_eq!(operational_status_name(999), "999");
    }
}
