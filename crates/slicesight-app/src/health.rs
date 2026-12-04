//! S4 健康の画面: 物理ディスクごとの判定の札・基本の情報・状態・信頼性の値・判定の理由(画面設計書 §7)。
//! 判定と文は core::health_rules。取れない値は「取得できません(理由)」を値の位置に出す(E-8)。
//! 一般権限で信頼性カウンターが拒否された時だけ、管理者での再起動の案内を1行出す。

use crate::app::Shared;
use crate::theme;
use crate::widgets;
use eframe::egui;
use egui::{RichText, Ui};
use slicesight_core::health_rules::{self, Verdict};
use slicesight_core::model::{PhysicalDisk, Reliability, Unavailable, bus_name};
use slicesight_core::units;

#[derive(Default)]
pub struct Page {}

fn media_name(m: u16) -> &'static str {
    match m {
        3 => "HDD",
        4 => "SSD",
        _ => "不明",
    }
}

/// 信頼性の値の文字(取れなければ理由)
fn val<T>(r: &Result<Reliability, Unavailable>, get: impl Fn(&Reliability) -> Option<T>, fmt: impl Fn(T) -> String) -> String {
    match r {
        Err(u) => u.text().into(),
        Ok(x) => get(x).map(fmt).unwrap_or_else(|| Unavailable::NoValue.text().into()),
    }
}

/// エラー数「0 (訂正不能 0)」
fn errors(r: &Result<Reliability, Unavailable>, total: fn(&Reliability) -> Option<u64>, unc: fn(&Reliability) -> Option<u64>) -> String {
    match r {
        Err(u) => u.text().into(),
        Ok(_) => format!("{} (訂正不能 {})", val(r, total, units::count), val(r, unc, units::count)),
    }
}

impl Page {
    /// 毎フレーム(見えていなくても)呼ぶ
    pub fn tick(&mut self, _sh: &mut Shared, _ctx: &egui::Context) {}

    /// タブが見えている時に呼ぶ
    pub fn ui(&mut self, sh: &mut Shared, ui: &mut Ui) {
        if sh.storage_error.is_some() {
            ui.label("Windows のストレージ情報に接続できません");
            return;
        }
        let Some(snap) = &sh.snapshot else {
            ui.vertical_centered(|ui| ui.label("読み込み中…"));
            return;
        };
        if snap.physical.is_empty() {
            ui.label("物理ディスクの情報を取得できませんでした");
            return;
        }
        if !sh.elevated && snap.physical.iter().any(|p| p.reliability == Err(Unavailable::Permission)) {
            widgets::weak(ui, "管理者として再起動すると取得できる場合があります");
            ui.add_space(theme::GAP);
        }
        let mut list: Vec<&PhysicalDisk> = snap.physical.iter().collect();
        list.sort_by_key(|p| (p.device_id.parse::<u32>().unwrap_or(u32::MAX), p.device_id.clone()));
        for p in list {
            disk(ui, p);
            ui.add_space(theme::SECTION);
        }
    }
}

/// 判定の4つの意味(「判定:」にマウスを乗せると出る)
const VERDICT_HELP: &str = "良好: 問題は見つかっていません。
注意: すぐ壊れるわけではありませんが、バックアップを確かめてください。
警告: 故障が近いおそれがあります。早めに大事なファイルを別の場所へ写してください。
不明: 判定に使える値を取れませんでした(故障という意味ではありません)。";

fn badge(ui: &mut Ui, v: Verdict) {
    let pal = theme::palette(ui);
    let c = match v {
        Verdict::Good => pal.ok,
        Verdict::Caution => pal.caution,
        Verdict::Warning => pal.warning,
        Verdict::Unknown => pal.unknown,
    };
    egui::Frame::new().stroke(egui::Stroke::new(1.5, c)).corner_radius(4).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.label(RichText::new(v.label()).color(c).strong());
    });
}

fn disk(ui: &mut Ui, p: &PhysicalDisk) {
    let j = health_rules::judge(p);
    ui.horizontal(|ui| {
        widgets::term(ui, RichText::new(format!("物理ディスク {}", p.device_id)).size(theme::HEADING).strong(), "ディスク");
        ui.add_space(theme::GAP);
        ui.label(&p.friendly_name);
        ui.add_space(theme::SECTION);
        ui.label("判定:").on_hover_text(VERDICT_HELP);
        badge(ui, j.verdict);
        if j.verdict == Verdict::Unknown {
            widgets::weak(ui, "判定に使える値を取得できませんでした");
        }
    });
    let r = &p.reliability;
    egui::Grid::new(("health", &p.device_id)).num_columns(4).spacing([16.0, 4.0]).min_col_width(150.0).show(ui, |ui| {
        let pair = |ui: &mut Ui, k: &str, v: String| {
            widgets::term(ui, RichText::new(k).color(theme::palette(ui).unknown), k);
            ui.label(v);
        };
        pair(ui, "種類", media_name(p.media_type).into());
        pair(ui, "接続", bus_name(p.bus).into());
        ui.end_row();
        pair(ui, "容量", units::size(p.size));
        pair(ui, "ファームウェア", p.firmware.clone());
        ui.end_row();
        pair(ui, "Windows の判定", health_rules::health_status_text(p.health_status));
        pair(ui, "動作の状態", health_rules::operational_status_text(&p.operational_status).unwrap_or_else(|| Unavailable::NoValue.text().into()));
        ui.end_row();
        pair(ui, "温度", val(r, health_rules::temperature, |t| format!("{t} ℃")));
        pair(ui, "温度の上限", val(r, |x| x.temperature_max, |t| format!("{t} ℃")));
        ui.end_row();
        pair(ui, "消耗", val(r, |x| x.wear, |w| format!("{w} %")));
        pair(ui, "通電時間", val(r, |x| x.power_on_hours, |h| format!("{} 時間", units::count(h.into()))));
        ui.end_row();
        pair(ui, "読み取りエラー", errors(r, |x| x.read_errors_total, |x| x.read_errors_uncorrected));
        pair(ui, "書き込みエラー", errors(r, |x| x.write_errors_total, |x| x.write_errors_uncorrected));
        ui.end_row();
    });
    for reason in &j.reasons {
        ui.label(format!("判定の理由: {reason}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_show_reason_when_missing() {
        let denied: Result<Reliability, Unavailable> = Err(Unavailable::Permission);
        assert_eq!(val(&denied, |x| x.wear, |w| format!("{w} %")), "取得できません(権限)");
        let zero = Ok(Reliability { temperature: Some(0), wear: Some(0), ..Default::default() });
        // 温度 0 は値なし、Wear 0 は実在する(E-8)
        assert_eq!(val(&zero, health_rules::temperature, |t| format!("{t} ℃")), "取得できません(値なし)");
        assert_eq!(val(&zero, |x| x.wear, |w| format!("{w} %")), "0 %");
        let e = Ok(Reliability { read_errors_total: Some(1234), read_errors_uncorrected: Some(0), ..Default::default() });
        assert_eq!(errors(&e, |x| x.read_errors_total, |x| x.read_errors_uncorrected), "1,234 (訂正不能 0)");
        assert_eq!(errors(&denied, |x| x.read_errors_total, |x| x.read_errors_uncorrected), "取得できません(権限)");
    }
}
