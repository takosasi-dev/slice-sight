//! 空き容量の記録(history.csv)の行の形・読み込み・並べ替え・期間・満杯の目安(FR-18〜FR-25・E-21・E-22)。
//! 読み込みは壊れた行を数えて飛ばし、ファイルは書き換えない(INV-14)。例外は記録の削除(FR-24)で、
//! その時に残す行の文字列を作るのもここ(書き換え自体は app が行う)。

use crate::units::{jst_parts, parse_utc_iso, utc_iso};

pub const HEADER: &str = "timestamp_utc,volume_guid,drive_letter,total_bytes,free_bytes";

/// 記録の1行
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub t: i64,
    pub guid: String,
    pub letter: char,
    pub total: u64,
    pub free: u64,
}

/// 1行の文字列(末尾に LF)
pub fn line(t: i64, guid: &str, letter: char, total: u64, free: u64) -> String {
    format!("{},{guid},{letter},{total},{free}\n", utc_iso(t))
}

fn parse_line(l: &str) -> Option<Row> {
    let mut it = l.split(',');
    let t = parse_utc_iso(it.next()?)?;
    let guid = it.next()?.to_string();
    let mut lc = it.next()?.chars();
    let letter = lc.next()?;
    let total = it.next()?.parse().ok()?;
    let free = it.next()?.parse().ok()?;
    if it.next().is_some() || lc.next().is_some() || guid.is_empty() || !letter.is_ascii_alphabetic() {
        return None;
    }
    Some(Row { t, guid, letter: letter.to_ascii_uppercase(), total, free })
}

/// 読み込んだ記録。rows は時刻の順で、同じ時刻・同じボリュームは後の行だけ(E-21)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub rows: Vec<Row>,
    /// 読み飛ばした壊れた行の数(空行とヘッダーは数えない)
    pub broken: usize,
}

pub fn parse(text: &str) -> History {
    let mut rows = Vec::new();
    let mut broken = 0;
    for l in text.lines() {
        let l = l.trim_end_matches('\r');
        if l.is_empty() || l == HEADER {
            continue;
        }
        match parse_line(l) {
            Some(r) => rows.push(r),
            None => broken += 1,
        }
    }
    // 安定な並べ替えなので、同じ時刻の中ではファイルの順が残る。後の行を採るため、逆にしてから最初の1つを残す
    rows.sort_by_key(|r| r.t);
    rows.reverse();
    let mut seen = std::collections::HashSet::new();
    rows.retain(|r| seen.insert((r.t, r.guid.clone())));
    rows.reverse();
    History { rows, broken }
}

/// ボリュームごとのまとめ(guid が同じ物は1つ。FR-25)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeInfo {
    pub guid: String,
    /// 最後の記録の時のドライブ文字
    pub letter: char,
    pub rows: usize,
    pub last_t: i64,
}

impl History {
    /// 記録のあるボリューム(ドライブ文字の順)
    pub fn volumes(&self) -> Vec<VolumeInfo> {
        let mut out: Vec<VolumeInfo> = Vec::new();
        for r in &self.rows {
            match out.iter_mut().find(|v| v.guid == r.guid) {
                Some(v) => {
                    v.rows += 1;
                    v.letter = r.letter;
                    v.last_t = r.t;
                }
                None => out.push(VolumeInfo { guid: r.guid.clone(), letter: r.letter, rows: 1, last_t: r.t }),
            }
        }
        out.sort_by(|a, b| (a.letter, &a.guid).cmp(&(b.letter, &b.guid)));
        out
    }

    /// 1つのボリュームの (時刻, 空き) を時刻の順に
    pub fn series(&self, guid: &str) -> Vec<(i64, u64)> {
        self.rows.iter().filter(|r| r.guid == guid).map(|r| (r.t, r.free)).collect()
    }
}

/// 期間(FR-21)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Period {
    D7,
    #[default]
    D30,
    D90,
    Y1,
    All,
}

impl Period {
    pub const ALL: [Period; 5] = [Period::D7, Period::D30, Period::D90, Period::Y1, Period::All];
    pub fn label(self) -> &'static str {
        match self {
            Period::D7 => "7日",
            Period::D30 => "30日",
            Period::D90 => "90日",
            Period::Y1 => "1年",
            Period::All => "全期間",
        }
    }
    /// 期間の始まり(UNIX 秒)。全期間は None
    pub fn start(self, now: i64) -> Option<i64> {
        let d = match self {
            Period::D7 => 7,
            Period::D30 => 30,
            Period::D90 => 90,
            Period::Y1 => 365,
            Period::All => return None,
        };
        Some(now - d * 86_400)
    }
}

/// 期間の中の点だけ
pub fn filter(points: &[(i64, u64)], period: Period, now: i64) -> Vec<(i64, u64)> {
    let from = period.start(now).unwrap_or(i64::MIN);
    points.iter().copied().filter(|&(t, _)| t >= from && t <= now).collect()
}

/// 満杯の目安(FR-23)。直近30日の点が日本時間の日にちで7日分以上あり、最小二乗の傾きが減る向きの時だけ、
/// 回帰の直線(x = (t − now) / 1日)が 0 になる x(= −切片 / 傾き)を四捨五入した日数を返す(0 未満は 0)
pub fn days_to_full(points: &[(i64, u64)], now: i64) -> Option<i64> {
    let recent: Vec<&(i64, u64)> = points.iter().filter(|&&(t, _)| t >= now - 30 * 86_400 && t <= now).collect();
    let days: std::collections::HashSet<(i64, u32, u32)> = recent
        .iter()
        .map(|&&(t, _)| {
            let (y, m, d, ..) = jst_parts(t);
            (y, m, d)
        })
        .collect();
    if days.len() < 7 {
        return None;
    }
    let xy: Vec<(f64, f64)> = recent.iter().map(|&&(t, f)| ((t - now) as f64 / 86_400.0, f as f64)).collect();
    let n = xy.len() as f64;
    let mx = xy.iter().map(|p| p.0).sum::<f64>() / n;
    let my = xy.iter().map(|p| p.1).sum::<f64>() / n;
    let sxx: f64 = xy.iter().map(|p| (p.0 - mx).powi(2)).sum();
    let sxy: f64 = xy.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum();
    let slope = sxy / sxx; // バイト/日(7日分あるので sxx > 0)
    if slope.is_nan() || slope >= 0.0 {
        return None;
    }
    let intercept = my - slope * mx; // 今の空き(回帰の上の値)
    Some((-intercept / slope).round().max(0.0) as i64)
}

/// 1つのボリュームの記録を消した後に残す文字列と、消した行の数(FR-24)。
/// 2列目が guid と一致する正しい行だけを落とし、ヘッダー・壊れた行も含めて他はそのまま残す
pub fn remove_volume(text: &str, guid: &str) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut removed = 0;
    for l in text.split_inclusive('\n') {
        if parse_line(l.trim_end_matches(['\n', '\r'])).is_some_and(|r| r.guid == guid) {
            removed += 1;
        } else {
            out.push_str(l);
        }
    }
    (out, removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::GIB;

    const G1: &str = "\\\\?\\Volume{aaaa}\\";
    const G2: &str = "\\\\?\\Volume{bbbb}\\";

    #[test]
    fn parse_sorts_dedupes_and_counts_broken() {
        let text = format!(
            "{HEADER}\n{}{}broken,line\n\n{HEADER}\n{}{}2026-12-02T04:50:12Z,{G1},C,1,2,3\n",
            line(200, G1, 'C', 100, 50),
            line(100, G1, 'C', 100, 60),
            line(200, G1, 'D', 100, 40), // 同じ時刻・同じボリューム: 後の行を採る
            line(150, G2, 'e', 10, 5),
        );
        let h = parse(&text);
        assert_eq!(h.broken, 2);
        assert_eq!(h.rows.iter().map(|r| r.t).collect::<Vec<_>>(), vec![100, 150, 200]);
        assert_eq!(h.rows[2].free, 40);
        assert_eq!(h.rows[1].letter, 'E');
        let v = h.volumes();
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].letter, v[0].rows, v[0].last_t), ('D', 2, 200)); // 文字が変わっても同じ線(FR-25)
        assert_eq!(h.series(G1), vec![(100, 60), (200, 40)]);
    }

    #[test]
    fn periods() {
        let now = 1_000 * 86_400;
        let pts: Vec<(i64, u64)> = (0..400).map(|d| (now - d * 86_400, d as u64)).collect();
        assert_eq!(filter(&pts, Period::D7, now).len(), 8);
        assert_eq!(filter(&pts, Period::D30, now).len(), 31);
        assert_eq!(filter(&pts, Period::Y1, now).len(), 366);
        assert_eq!(filter(&pts, Period::All, now).len(), 400);
    }

    /// AC-14: 合成の40日分。毎日 12:00(日本時間)に1回、空きが1日 1 GiB ずつ減る(±0.3 GiB の揺れ)。
    /// 手計算: 直近30日(31点)の回帰の傾きは −1 GiB/日にほぼ等しく、最後の日の空きは 100−39 = 61 GiB → 約 61 日
    #[test]
    fn days_to_full_matches_hand_calculation() {
        let start = crate::units::days_from_civil(2026, 10, 1) * 86_400 + 3 * 3600; // 12:00 JST
        let pts: Vec<(i64, u64)> = (0..40)
            .map(|d| {
                let wobble = if d % 2 == 0 { 0.3 } else { -0.3 };
                (start + d * 86_400, ((100.0 - d as f64 + wobble) * GIB as f64) as u64)
            })
            .collect();
        let now = pts.last().unwrap().0;
        let n = days_to_full(&pts, now).unwrap();
        assert!((n - 61).abs() <= 1, "{n}");
        assert_eq!(days_to_full(&pts[34..], now), None); // 6日分
        assert!(days_to_full(&pts[33..], now).is_some()); // 7日分
        let up: Vec<(i64, u64)> = pts.iter().enumerate().map(|(i, &(t, _))| (t, i as u64 * GIB)).collect();
        assert_eq!(days_to_full(&up, now), None); // 増えている
        let same_day: Vec<(i64, u64)> = (0..20).map(|i| (now - i * 600, (50 - i as u64) * GIB)).collect();
        assert_eq!(days_to_full(&same_day, now), None); // 同じ日に何回あっても日にちは1つ
    }

    #[test]
    fn remove_volume_keeps_other_lines() {
        let text = format!("{HEADER}\n{}x,{G1},broken\n{}{}", line(1, G1, 'C', 1, 1), line(2, G2, 'D', 1, 1), line(3, G1, 'C', 1, 1));
        let (kept, n) = remove_volume(&text, G1);
        assert_eq!(n, 2);
        assert_eq!(kept, format!("{HEADER}\nx,{G1},broken\n{}", line(2, G2, 'D', 1, 1)));
    }
}
