//! settings.json の中身(仕様書 §9.8)と、範囲外の項目だけを既定に戻す検査(E-32)。
//! 読み書き(壊れたファイルの退避・一時ファイルからの置き換え)は app の store.rs が行う。
//! 値の範囲はここだけで決める(画面の入力欄もこの定数を使う)。

use serde::{Deserialize, Serialize};

pub const KEEP_MIN_DEFAULT: u64 = 1024 * 1024;
pub const RECORD_MIN: u32 = 5;
pub const RECORD_MAX: u32 = 1440;
pub const CLEAN_AGE_MAX: u32 = 365;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SizeBasis {
    #[default]
    Allocated,
    Logical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// 掃除の種類ごとの選択。v1 は一般権限でできる3種類だけ(§13 Q-13 で (b) を選んだ)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CleanSelected {
    pub user_temp: bool,
    pub recycle_bin: bool,
    pub crash_dumps: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub size_basis: SizeBasis,
    pub keep_min_bytes: u64,
    pub scan_background: bool,
    pub record_interval_min: u32,
    pub clean_age_days: u32,
    pub theme: Theme,
    pub clean_selected: CleanSelected,
    /// 各タブの上に、そのタブの説明を1行出す
    pub show_hints: bool,
    /// 使い方の案内を一度出した(初回だけ自動で開く)
    pub guide_seen: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            size_basis: SizeBasis::Allocated,
            keep_min_bytes: KEEP_MIN_DEFAULT,
            scan_background: true,
            record_interval_min: 60,
            clean_age_days: 7,
            theme: Theme::System,
            clean_selected: CleanSelected::default(),
            show_hints: true,
            guide_seen: false,
        }
    }
}

impl Settings {
    /// 範囲外の項目だけを既定に戻す。戻した項目の名前を返す
    pub fn clamp(&mut self) -> Vec<&'static str> {
        let d = Settings::default();
        let mut fixed = Vec::new();
        if self.keep_min_bytes == 0 || self.keep_min_bytes > 1024 * 1024 * 1024 {
            self.keep_min_bytes = d.keep_min_bytes;
            fixed.push("keep_min_bytes");
        }
        if !(RECORD_MIN..=RECORD_MAX).contains(&self.record_interval_min) {
            self.record_interval_min = d.record_interval_min;
            fixed.push("record_interval_min");
        }
        if self.clean_age_days > CLEAN_AGE_MAX {
            self.clean_age_days = d.clean_age_days;
            fixed.push("clean_age_days");
        }
        fixed
    }

    /// JSON を読む。JSON として読めない・型が違う時は Err(store が退避して既定で起動する)
    pub fn from_json(text: &str) -> Result<Settings, String> {
        let mut s: Settings = serde_json::from_str(text).map_err(|e| e.to_string())?;
        s.clamp();
        Ok(s)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("設定は JSON にできる") + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_clamp() {
        let s = Settings::default();
        assert_eq!(Settings::from_json(&s.to_json()).unwrap(), s);
        let t = Settings::from_json(r#"{"record_interval_min": 2, "clean_age_days": 999, "theme": "dark"}"#).unwrap();
        assert_eq!(t.record_interval_min, 60);
        assert_eq!(t.clean_age_days, 7);
        assert_eq!(t.theme, Theme::Dark);
        assert!(Settings::from_json("{ broken").is_err());
        assert!(Settings::from_json(r#"{"theme": 3}"#).is_err());
    }
}
