//! 画面の PNG のテストで共有する道具(画面ごとのテストのファイルから mod common で読む)。
//! 窓を作らずに(egui_kittest + wgpu)描き、target/ui-png/ に PNG で書く。フォントは本番と同じ読み込みだけを入れる。
//! 偽のストレージの State(State::demo)を使う。外へは何も書かない(SLICESIGHT_DATA_DIR を一時フォルダに向ける)。
#![allow(dead_code)]

use eframe::egui;
use egui_kittest::Harness;
use slicesight_app::app::State;
use slicesight_app::fonts;
use slicesight_core::settings::Theme;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub const BIG: [f32; 2] = [1180.0, 760.0];

pub fn font() -> &'static (Arc<Vec<u8>>, u32) {
    static F: OnceLock<(Arc<Vec<u8>>, u32)> = OnceLock::new();
    F.get_or_init(|| {
        let (bytes, index) = fonts::find().expect("日本語のフォントが無い");
        (Arc::new(bytes), index)
    })
}

pub fn out_dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-png");
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// 試験の保存先(本物の %LOCALAPPDATA%\SliceSight に書かない)
pub fn isolate() {
    let d = std::env::temp_dir().join(format!("slicesight-test-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    // SAFETY 相当の注意: テストの最初に1回だけ、他のスレッドが読む前に入れる
    unsafe { std::env::set_var("SLICESIGHT_DATA_DIR", &d) };
}

const MARGIN: f32 = 8.0;

pub fn harness(mut st: State, dark: bool, size: [f32; 2]) -> Harness<'static, State> {
    st.sh.settings.theme = if dark { Theme::Dark } else { Theme::Light };
    Harness::builder()
        .with_size([size[0] + MARGIN * 2.0, size[1] + MARGIN * 2.0])
        .with_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light })
        .wgpu()
        .with_context_setup(|ctx| {
            let (bytes, index) = font();
            ctx.set_fonts(fonts::definitions(bytes.clone(), *index));
            slicesight_app::theme::apply(ctx, Theme::System);
        })
        .build_ui_state(|ui, st: &mut State| st.ui(ui), st)
}

pub fn save(h: &mut Harness<'_, State>, name: &str) {
    h.run_steps(4);
    let img = h.render().expect("描けない");
    let m = MARGIN as u32;
    let (w, hh) = (img.width() - m * 2, img.height() - m * 2);
    let img = image::imageops::crop_imm(&img, m, m, w, hh).to_image();
    img.save(out_dir().join(format!("{name}.png"))).expect("PNG を書けない");
}

/// ダークとライトの両方で1枚ずつ
pub fn shoot(name: &str, size: [f32; 2], make: impl Fn() -> State) {
    for dark in [true, false] {
        let mut h = harness(make(), dark, size);
        save(&mut h, &format!("{name}-{}", if dark { "dark" } else { "light" }));
    }
}
