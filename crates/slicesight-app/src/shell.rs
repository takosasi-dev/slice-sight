//! 起動の手順と eframe::App(殻)。二重起動の判定・`--record`・フォント・テーマ・設定の保存・閉じる時の確認。
//! 画面の中身は app::State。殻は窓の出し入れと保存だけを行う。
//! `--record` は画面を出さずに1回記録して終わる(FR-19。二重起動の判定はしない)。

use crate::app::{Banner, BannerKind, ScanStatus, Shared, State};
use crate::worker::Worker;
use crate::{fonts, store, theme};
use eframe::egui;
use std::process::ExitCode;

pub const TITLE: &str = "SliceSight";
const MUTEX: &str = "Local\\SliceSight.SingleInstance";

struct Shell {
    st: State,
    applied_theme: Option<slicesight_core::settings::Theme>,
    /// 閉じると決めた後(「それでも閉じる」・管理者で再起動)。次の close_requested で止めない
    closing: bool,
}

impl eframe::App for Shell {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.applied_theme != Some(self.st.sh.settings.theme) {
            theme::apply(&ctx, self.st.sh.settings.theme);
            self.applied_theme = Some(self.st.sh.settings.theme);
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.st.close_now && !self.closing {
            if self.st.sh.op_running {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.st.confirm_close = true;
            } else {
                self.st.on_exit();
            }
        }
        self.st.ui(ui);
        if self.st.sh.settings_dirty {
            self.st.sh.settings_dirty = false;
            if let Err(e) = store::save_settings(&self.st.sh.settings) {
                store::warn("settings", &format!("save error={}", e.raw_os_error().unwrap_or(0)));
            }
        }
        if self.st.close_now {
            self.st.close_now = false;
            self.closing = true;
            self.st.on_exit();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.st.sh.scan_status == ScanStatus::Running {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

pub fn run() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--record") {
        return crate::record::run_once();
    }
    // 管理者として再起動した時は、元のプロセスが窓を閉じるまで少し待つ(二重起動の判定に当たらないように)
    let after_restart = args.iter().position(|a| a == "--after-restart").is_some();
    let mut instance = slicesight_win::sys::single_instance(MUTEX, TITLE);
    if instance.is_none() && after_restart {
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            instance = slicesight_win::sys::single_instance(MUTEX, TITLE);
            if instance.is_some() {
                break;
            }
        }
    }
    let Some(_instance) = instance else {
        return ExitCode::SUCCESS; // 1つ目を前面に出した(E-29)
    };

    let loaded = store::load_settings();
    let elevated = slicesight_win::sys::is_elevated();
    store::info("start", &format!("version={} elevated={elevated}", env!("CARGO_PKG_VERSION")));

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([1180.0, 760.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };
    let r = eframe::run_native(
        TITLE,
        options,
        Box::new(move |cc| {
            let font_ok = fonts::install(&cc.egui_ctx);
            if !font_ok {
                store::warn("font", "result=none");
            }
            let ctx = cc.egui_ctx.clone();
            let worker = Worker::start(|| Box::new(slicesight_win::wmi_storage::WmiStorage::new()), move || ctx.request_repaint());
            let mut sh = Shared {
                settings: loaded.settings,
                settings_dirty: false,
                elevated,
                user_name: slicesight_win::sys::user_name(),
                worker,
                snapshot: None,
                storage_error: None,
                spaces: Vec::new(),
                refreshed_at: None,
                refresh_requested: false,
                scan_status: ScanStatus::None,
                op_running: false,
                banners: Vec::new(),
                toast: None,
                goto: None,
                open_partition: None,
                demo: false,
                now_unix: store::now_unix(),
                open_guide: false,
            };
            if let Some(name) = loaded.broken {
                store::warn("settings", "broken=renamed");
                sh.push_banner(Banner {
                    key: "settings",
                    kind: BannerKind::Info,
                    text: format!("設定のファイルが読めなかったため、既定の設定で起動しました(元のファイルは {name} として残しています)。"),
                    closable: true,
                });
            }
            // 初回だけ使い方の案内を開く。印は開いた時に付けて保存する(途中で管理者として再起動しても、もう一度は開かない)
            if !sh.settings.guide_seen {
                sh.settings.guide_seen = true;
                sh.settings_dirty = true;
                sh.open_guide = true;
            }
            let mut st = State::new(sh);
            st.font_missing = !font_ok;
            st.start_refresh();
            Ok(Box::new(Shell { st, applied_theme: None, closing: false }))
        }),
    );
    store::info("exit", if r.is_ok() { "result=ok" } else { "result=error" });
    if r.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
