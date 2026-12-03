//! 空き容量の記録の1回分(FR-18・FR-19)。`slice-sight.exe --record` と推移の画面(起動時・間隔・終了時)の両方がここを呼ぶ。
//! 固定・リムーバブルで文字のあるボリュームを1行ずつ、1行1回の write で追記する(INV-14)。ヘッダーはファイルが無い時だけ。
//! `--record` の終了コードは成功 0、失敗 1。失敗は applog に戻り値だけを書く(ファイル名は書かない。E-34)。

use crate::store;
use slicesight_core::history::{HEADER, line};
use slicesight_core::model::VolumeSpace;
use std::path::Path;
use std::process::ExitCode;

/// spaces を path に追記する。書いた行の数を返す
pub fn append(path: &Path, spaces: &[VolumeSpace], now: i64) -> std::io::Result<usize> {
    if !path.exists() {
        store::append_line(path, &format!("{HEADER}\n"))?;
    }
    let mut n = 0;
    for v in spaces.iter().filter(|v| !v.locked && !v.guid_path.is_empty() && matches!(v.drive_type, 2 | 3) && v.total > 0) {
        store::append_line(path, &line(now, &v.guid_path, v.letter, v.total, v.free))?;
        n += 1;
    }
    Ok(n)
}

/// 今の全ボリュームを history.csv に1回記録する。失敗は applog に書いて Err(戻り値)
pub fn record_now() -> Result<usize, i32> {
    append(&store::history_path(), &slicesight_win::volumes::read_all(), store::now_unix()).map_err(|e| {
        let code = e.raw_os_error().unwrap_or(-1);
        store::warn("record", &format!("error={code}"));
        code
    })
}

pub fn run_once() -> ExitCode {
    match record_now() {
        Ok(n) => {
            store::info("record", &format!("rows={n}"));
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_rows_with_one_header() {
        let dir = std::env::temp_dir().join(format!("slicesight-d-record-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = dir.join("history.csv");
        let v = |letter, guid: &str, drive_type, locked| VolumeSpace {
            letter,
            guid_path: guid.into(),
            label: String::new(),
            file_system: "NTFS".into(),
            drive_type,
            total: 100,
            free: 40,
            locked,
        };
        let spaces = [v('C', "\\\\?\\Volume{a}\\", 3, false), v('E', "\\\\?\\Volume{b}\\", 2, false), v('F', "\\\\?\\Volume{c}\\", 3, true), v('G', "", 3, false)];
        assert_eq!(append(&p, &spaces, 0).unwrap(), 2);
        assert_eq!(append(&p, &[], 60).unwrap(), 0); // ボリュームが読めなくても落ちない
        assert_eq!(append(&p, &spaces[..1], 60).unwrap(), 1);
        let text = std::fs::read_to_string(&p).unwrap();
        assert_eq!(text.matches(HEADER).count(), 1);
        let h = slicesight_core::history::parse(&text);
        assert_eq!((h.rows.len(), h.broken), (3, 0));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
