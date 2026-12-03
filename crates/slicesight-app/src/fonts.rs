//! 日本語のフォントを C:\Windows\Fonts\ から起動時に1回読む(D-20)。同梱はしない。
//! 候補の順: Yu Gothic UI(YuGothM.ttc。書体は name テーブルの名前で選ぶ)→ メイリオ → MS ゴシック → BIZ UDゴシック。
//! 見つからなければ None を返し、画面の上に英語の帯を出す(E-26)。

use crate::ttc::faces;
use eframe::egui;
use egui::{FontData, FontDefinitions, FontFamily};
use std::sync::Arc;

const DEFAULTS: [(&str, &str); 4] =
    [("YuGothM.ttc", "Yu Gothic UI"), ("meiryo.ttc", "Meiryo"), ("msgothic.ttc", "MS Gothic"), ("BIZ-UDGothicR.ttc", "BIZ UDGothic")];

/// 名前が `want` の書体の番号。太字・細字は避ける
fn pick_face(list: &[(u32, String)], want: &str) -> Option<u32> {
    let plain = |n: &str| !["bold", "light", "semilight", "semibold", "italic"].iter().any(|w| n.to_lowercase().contains(w));
    list.iter()
        .find(|(_, n)| n.eq_ignore_ascii_case(want) || n.eq_ignore_ascii_case(&format!("{want} Regular")))
        .or_else(|| list.iter().find(|(_, n)| n.starts_with(want) && plain(n)))
        .map(|(i, _)| *i)
}

fn fonts_dir() -> String {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    format!("{}\\Fonts", root.trim_end_matches('\\'))
}

/// 最初に読めた (中身, 番号)
pub fn find() -> Option<(Vec<u8>, u32)> {
    let dir = fonts_dir();
    for (file, want) in DEFAULTS {
        let Ok(bytes) = std::fs::read(format!("{dir}\\{file}")) else { continue };
        if let Some(index) = pick_face(&faces(&bytes), want) {
            return Some((bytes, index));
        }
    }
    None
}

/// 読んだフォントだけで FontDefinitions を作る(英数字もこれで出す)
pub fn definitions(bytes: Arc<Vec<u8>>, index: u32) -> FontDefinitions {
    let mut defs = FontDefinitions::empty();
    defs.font_data.insert("jp".into(), Arc::new(FontData::from_blob(bytes, index)));
    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
        defs.families.insert(fam, vec!["jp".into()]);
    }
    defs
}

/// 起動時に1回。読めたら true
pub fn install(ctx: &egui::Context) -> bool {
    match find() {
        Some((bytes, index)) => {
            ctx.set_fonts(definitions(Arc::new(bytes), index));
            true
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_by_name() {
        let list = vec![(0, "Yu Gothic Regular".to_string()), (1, "Yu Gothic UI Regular".to_string()), (2, "Yu Gothic UI Semilight".to_string())];
        assert_eq!(pick_face(&list, "Yu Gothic UI"), Some(1));
        assert_eq!(pick_face(&list, "MS Gothic"), None);
    }
}
