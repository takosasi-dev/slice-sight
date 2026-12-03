//! 保存の場所(%LOCALAPPDATA%\SliceSight\)と、settings.json の読み書き・applog・1行の追記(仕様書 §9.7)。
//! settings.json は一時ファイルに書いて置き換え、壊れていたら名前を変えて残す(E-32)。
//! ログにはファイル名・フォルダ名・ユーザー名を書かない(INV-13)。呼ぶ側が書く値を選ぶ。

use slicesight_core::settings::Settings;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// 保存先のフォルダ。SLICESIGHT_DATA_DIR があればそれ(試験用)
pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("SLICESIGHT_DATA_DIR") {
        return PathBuf::from(d);
    }
    let base = slicesight_win::sys::local_app_data().unwrap_or_else(|| ".".into());
    PathBuf::from(base).join("SliceSight")
}

pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}
pub fn history_path() -> PathBuf {
    data_dir().join("history.csv")
}
pub fn ops_log_path() -> PathBuf {
    data_dir().join("ops.log")
}
pub fn applog_dir() -> PathBuf {
    data_dir().join("applog")
}

/// 読み込みの結果。broken は壊れたファイルを退避した先の名前(E-32)
pub struct Loaded {
    pub settings: Settings,
    pub broken: Option<String>,
}

/// settings.json を読む。無ければ既定。壊れていれば `settings.json.broken-YYYYMMDD-HHMMSS` に名前を変えて既定
pub fn load_settings_from(path: &Path, now_unix: i64) -> Loaded {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Loaded { settings: Settings::default(), broken: None };
    };
    match Settings::from_json(&text) {
        Ok(settings) => Loaded { settings, broken: None },
        Err(_) => {
            let (y, mo, d, h, mi, s) = slicesight_core::units::jst_parts(now_unix);
            let name = format!("settings.json.broken-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}");
            let _ = std::fs::rename(path, path.with_file_name(&name));
            Loaded { settings: Settings::default(), broken: Some(name) }
        }
    }
}

pub fn load_settings() -> Loaded {
    load_settings_from(&settings_path(), now_unix())
}

/// 一時ファイルに書いて置き換える
pub fn save_settings_to(path: &Path, s: &Settings) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, s.to_json())?;
    std::fs::rename(&tmp, path)
}

pub fn save_settings(s: &Settings) -> std::io::Result<()> {
    save_settings_to(&settings_path(), s)
}

/// 1行を1回の write で追記する(INV-14)。行の末尾の LF は付けて渡す
pub fn append_line(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(line.as_bytes())?;
    f.sync_data()
}

pub fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

static LOG_LOCK: Mutex<()> = Mutex::new(());
const LOG_LIMIT: u64 = 1024 * 1024;

/// applog\app.log に1行。1 MB で app.1.log・app.2.log に回す(世代は3つ)
pub fn log(level: &str, what: &str, detail: &str) {
    let _g = LOG_LOCK.lock();
    let dir = applog_dir();
    let path = dir.join("app.log");
    if std::fs::metadata(&path).map(|m| m.len() >= LOG_LIMIT).unwrap_or(false) {
        let _ = std::fs::remove_file(dir.join("app.2.log"));
        let _ = std::fs::rename(dir.join("app.1.log"), dir.join("app.2.log"));
        let _ = std::fs::rename(&path, dir.join("app.1.log"));
    }
    let line = format!("{} {level} {what} {detail}\n", slicesight_core::units::utc_iso(now_unix()));
    let _ = append_line(&path, &line);
}

pub fn info(what: &str, detail: &str) {
    log("INFO", what, detail);
}
pub fn warn(what: &str, detail: &str) {
    log("WARN", what, detail);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_settings_are_kept_aside() {
        let dir = std::env::temp_dir().join(format!("slicesight-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("settings.json");
        assert!(load_settings_from(&p, 0).broken.is_none());
        std::fs::write(&p, "{ broken").unwrap();
        let l = load_settings_from(&p, 0);
        assert_eq!(l.broken.as_deref(), Some("settings.json.broken-19700101-090000"));
        assert!(dir.join("settings.json.broken-19700101-090000").exists());
        let s = Settings { clean_age_days: 3, ..Default::default() };
        save_settings_to(&p, &s).unwrap();
        assert_eq!(load_settings_from(&p, 0).settings.clean_age_days, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
