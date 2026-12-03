//! 色を役割の名前(通常・注意・警告・不明・選択・無効)で持つ。ライトとダークの2組(画面設計書 §13)。
//! 使用率の色の境(85 % と 95 %)もここ。色だけに頼らず、呼ぶ側は必ず文字でも出す(NFR-19)。
//! テーマの選択(システム・ライト・ダーク)を egui に渡す。

use eframe::egui;
use egui::{Color32, Context, ThemePreference, Ui};
use slicesight_core::settings::Theme;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub normal: Color32,
    pub caution: Color32,
    pub warning: Color32,
    pub unknown: Color32,
    pub selected: Color32,
    pub disabled: Color32,
    pub ok: Color32,
    /// 区画の地(配置図・カード)
    pub surface: Color32,
    pub border: Color32,
    /// 未割り当て領域・小さいファイルの塊の地
    pub free: Color32,
    pub band_info: Color32,
    pub band_warn: Color32,
    /// 配置図・treemap の塗り分け(順に使う)
    pub series: [Color32; 6],
}

pub const DARK: Palette = Palette {
    normal: Color32::from_rgb(0x5C, 0xB8, 0xFF),
    caution: Color32::from_rgb(0xF0, 0xB4, 0x3C),
    warning: Color32::from_rgb(0xFF, 0x6B, 0x6B),
    unknown: Color32::from_rgb(0x8C, 0x96, 0xA0),
    selected: Color32::from_rgb(0x1F, 0x4E, 0x7A),
    disabled: Color32::from_rgb(0x5A, 0x60, 0x66),
    ok: Color32::from_rgb(0x5F, 0xD0, 0x8A),
    surface: Color32::from_rgb(0x24, 0x27, 0x2B),
    border: Color32::from_rgb(0x3A, 0x3F, 0x46),
    free: Color32::from_rgb(0x30, 0x33, 0x38),
    band_info: Color32::from_rgb(0x17, 0x3A, 0x5C),
    band_warn: Color32::from_rgb(0x4D, 0x3B, 0x12),
    series: [
        Color32::from_rgb(0x2E, 0x6F, 0xA8),
        Color32::from_rgb(0x3F, 0x8F, 0x6B),
        Color32::from_rgb(0x8A, 0x5C, 0xA8),
        Color32::from_rgb(0xA8, 0x74, 0x2E),
        Color32::from_rgb(0x2E, 0x8F, 0x96),
        Color32::from_rgb(0x96, 0x4A, 0x5E),
    ],
};

pub const LIGHT: Palette = Palette {
    normal: Color32::from_rgb(0x0B, 0x5C, 0xAD),
    caution: Color32::from_rgb(0x9A, 0x5B, 0x00),
    warning: Color32::from_rgb(0xC0, 0x1C, 0x28),
    unknown: Color32::from_rgb(0x6A, 0x72, 0x7A),
    selected: Color32::from_rgb(0xC6, 0xDF, 0xF7),
    disabled: Color32::from_rgb(0xB0, 0xB6, 0xBC),
    ok: Color32::from_rgb(0x1E, 0x7E, 0x45),
    surface: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    border: Color32::from_rgb(0xD6, 0xDA, 0xDF),
    free: Color32::from_rgb(0xEE, 0xF0, 0xF2),
    band_info: Color32::from_rgb(0xDD, 0xEB, 0xF8),
    band_warn: Color32::from_rgb(0xFD, 0xF0, 0xD0),
    series: [
        Color32::from_rgb(0x9C, 0xC8, 0xEE),
        Color32::from_rgb(0xA8, 0xDC, 0xBE),
        Color32::from_rgb(0xD0, 0xBC, 0xE8),
        Color32::from_rgb(0xF2, 0xD2, 0xA0),
        Color32::from_rgb(0xA4, 0xDE, 0xE2),
        Color32::from_rgb(0xEE, 0xB8, 0xC4),
    ],
};

pub fn palette(ui: &Ui) -> &'static Palette {
    if ui.visuals().dark_mode { &DARK } else { &LIGHT }
}

pub fn palette_ctx(ctx: &Context) -> &'static Palette {
    if ctx.global_style().visuals.dark_mode { &DARK } else { &LIGHT }
}

/// 使用率の色(85 % 未満は通常、95 % 未満は注意、それ以上は警告。§13 Q-10 の提案値)
pub fn usage_color(p: &Palette, ratio: f32) -> Color32 {
    if ratio >= 0.95 {
        p.warning
    } else if ratio >= 0.85 {
        p.caution
    } else {
        p.normal
    }
}

/// 余白(部品の間 8、区画の間 16。画面設計書 §13)
pub const GAP: f32 = 8.0;
pub const SECTION: f32 = 16.0;
/// 文字の大きさ(本文 14、見出し 18)
pub const BODY: f32 = 14.0;
pub const HEADING: f32 = 18.0;

pub fn apply(ctx: &Context, theme: Theme) {
    ctx.set_theme(match theme {
        Theme::System => ThemePreference::System,
        Theme::Light => ThemePreference::Light,
        Theme::Dark => ThemePreference::Dark,
    });
    ctx.all_styles_mut(|s| {
        use egui::{FontFamily, FontId, TextStyle};
        s.text_styles.insert(TextStyle::Body, FontId::new(BODY, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Button, FontId::new(BODY, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Heading, FontId::new(HEADING, FontFamily::Proportional));
        s.text_styles.insert(TextStyle::Monospace, FontId::new(BODY, FontFamily::Monospace));
        s.text_styles.insert(TextStyle::Small, FontId::new(12.0, FontFamily::Proportional));
        s.spacing.item_spacing = egui::vec2(GAP, 6.0);
    });
}
