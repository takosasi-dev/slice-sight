//! 画面で共有する部品: 配置図の帯(S1・S6・D1)、使用率の棒、項目の見出し。
//! 配置図は core::layout の区画をそのまま描く。色だけに頼らず、区画には文字(文字・名前・使用率)を書く。
//! 予測の図(D1 の実行後)は枠を破線にする。

use crate::theme::{self, Palette};
use eframe::egui;
use egui::{Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use slicesight_core::layout::{DiskLayout, Segment, widths};
use slicesight_core::model::Snapshot;
use slicesight_core::units;

/// 配置図の1区画
#[derive(Clone, Debug)]
pub struct BarItem {
    /// 1行目(`C:`・`EFI`・`未割り当て`)
    pub title: String,
    /// 2行目(ラベル・容量・使用率)。幅が足りなければ省く
    pub sub: String,
    pub size: u64,
    /// 使用率(0〜1)。あれば区画の下に細い棒を描く
    pub usage: Option<f32>,
    pub free: bool,
    pub selected: bool,
}

/// 配置図の区画を作る(パーティションは文字かラベル、種類のある物は名前、未割り当ては「未割り当て」)
pub fn bar_items(snap: &Snapshot, layout: &DiskLayout) -> Vec<BarItem> {
    layout
        .segments
        .iter()
        .map(|seg| match seg {
            Segment::Free { size, .. } => BarItem { title: "未割り当て".into(), sub: units::size(*size), size: *size, usage: None, free: true, selected: false },
            Segment::Partition { index, size, .. } => {
                let p = &snap.partitions[*index];
                let vol = snap.volume_of(p);
                let title = match (p.kind_name(), p.drive_letter) {
                    (Some(k), _) => k.to_string(),
                    (None, Some(l)) => format!("{l}:"),
                    (None, None) => "(文字なし)".into(),
                };
                let usage = vol.filter(|v| v.size > 0).map(|v| (v.size - v.size_remaining) as f32 / v.size as f32);
                let mut sub = vol.map(|v| v.label.clone()).unwrap_or_default();
                if let Some(u) = usage {
                    if !sub.is_empty() {
                        sub.push(' ');
                    }
                    sub.push_str(&format!("使用 {:.0}%", u * 100.0));
                } else if sub.is_empty() {
                    sub = units::size(*size);
                }
                BarItem { title, sub, size: *size, usage, free: false, selected: false }
            }
        })
        .collect()
}

/// 配置図の帯を描く。押された区画の番号を返す
pub fn layout_bar(ui: &mut Ui, items: &[BarItem], height: f32, dashed: bool) -> Option<usize> {
    let p: &Palette = theme::palette(ui);
    let total = ui.available_width().max(200.0);
    let ws = widths(&items.iter().map(|i| i.size).collect::<Vec<_>>(), total);
    let (rect, _) = ui.allocate_exact_size(vec2(total, height), Sense::hover());
    let mut x = rect.left();
    let mut clicked = None;
    for (i, (item, w)) in items.iter().zip(ws).enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(w, height)).shrink(1.0);
        x += w;
        let resp = ui.interact(r, ui.scope_id().with(("seg", i)), Sense::click());
        let fill = if item.free { p.free } else { p.series[i % p.series.len()] };
        let painter = ui.painter_at(r.expand(2.0));
        painter.rect_filled(r, CornerRadius::same(3), fill);
        if let Some(u) = item.usage {
            let bar = Rect::from_min_size(pos2(r.left() + 3.0, r.bottom() - 7.0), vec2((r.width() - 6.0).max(0.0), 4.0));
            painter.rect_filled(bar, CornerRadius::same(2), p.surface);
            let mut fillw = bar;
            fillw.set_width(bar.width() * u.clamp(0.0, 1.0));
            painter.rect_filled(fillw, CornerRadius::same(2), theme::usage_color(p, u));
        }
        let stroke = if item.selected { Stroke::new(3.0, p.normal) } else { Stroke::new(1.0, p.border) };
        if dashed {
            let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
            for s in pts.windows(2) {
                painter.add(egui::Shape::dashed_line(&[s[0], s[1]], stroke, 5.0, 3.0));
            }
        } else {
            painter.rect_stroke(r, CornerRadius::same(3), stroke, StrokeKind::Inside);
        }
        let text_color = ui.visuals().strong_text_color();
        let galley = |t: &str, size: f32| painter.layout_no_wrap(t.to_string(), egui::FontId::proportional(size), text_color);
        let g1 = galley(&item.title, 13.0);
        if g1.size().x + 6.0 <= r.width() {
            painter.galley(r.left_top() + vec2(4.0, 3.0), g1, text_color);
            let g2 = galley(&item.sub, 12.0);
            if g2.size().x + 6.0 <= r.width() && height >= 40.0 {
                painter.galley(r.left_top() + vec2(4.0, 20.0), g2, text_color);
            }
        } else {
            // 細い区画(EFI・MSR・回復は最小幅 24 になりがち): 小さい字で中央に。入らなければ縦に1字ずつ
            let small = galley(&item.title, 10.0);
            if small.size().x + 2.0 <= r.width() {
                let pos = r.center_top() + vec2(-small.size().x / 2.0, 4.0);
                painter.galley(pos, small, text_color);
            } else {
                let mut y = r.top() + 3.0;
                for ch in item.title.chars() {
                    let g = galley(&ch.to_string(), 10.0);
                    if y + g.size().y > r.bottom() - 8.0 {
                        break;
                    }
                    let h = g.size().y;
                    painter.galley(pos2(r.center().x - g.size().x / 2.0, y), g, text_color);
                    y += h;
                }
            }
        }
        let mut tip = format!("{}  {}  {}", item.title, item.sub, units::size(item.size));
        let e = slicesight_core::glossary::explain(&item.title);
        if !e.is_empty() {
            tip.push('\n');
            tip.push_str(e);
        }
        let resp = resp.on_hover_text(tip);
        if resp.clicked() {
            clicked = Some(i);
        }
    }
    clicked
}

/// 使用率の棒と数字(数字は必ず出す。NFR-19)
pub fn usage_bar(ui: &mut Ui, ratio: f32, width: f32) {
    let p = theme::palette(ui);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 10.0), Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(2), p.free);
        let mut f = rect;
        f.set_width(rect.width() * ratio.clamp(0.0, 1.0));
        painter.rect_filled(f, CornerRadius::same(2), theme::usage_color(p, ratio));
        painter.rect_stroke(rect, CornerRadius::same(2), Stroke::new(1.0, p.border), StrokeKind::Inside);
        ui.monospace(format!("{:>3.0}%", ratio * 100.0));
    });
}

/// 区画の見出し(本文より大きい太字)
pub fn heading(ui: &mut Ui, text: impl Into<String>) {
    ui.label(egui::RichText::new(text).size(theme::HEADING).strong());
}

/// 弱い色の文
pub fn weak(ui: &mut Ui, text: impl Into<String>) {
    let c: Color32 = theme::palette(ui).unknown;
    ui.label(egui::RichText::new(text).color(c));
}

/// タブの上の1行の説明(弱い色の帯)
pub fn hint(ui: &mut Ui, text: &str) {
    let p = theme::palette(ui);
    egui::Frame::new().fill(p.band_info).corner_radius(4).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(text);
    });
}

/// 用語集に説明のある言葉。下線を引き、マウスを乗せると説明を出す(表に無い言葉はふつうの文字)
pub fn term(ui: &mut Ui, text: egui::RichText, word: &str) -> egui::Response {
    let e = slicesight_core::glossary::explain(word);
    if e.is_empty() {
        return ui.label(text);
    }
    ui.label(text.underline()).on_hover_cursor(egui::CursorIcon::Help).on_hover_text(e)
}
