//! S7 設定の画面(表示・容量分析・記録・掃除・保存先)と、記録を全部消す D3・このソフトについて D4。
//! 変えた時点で sh.settings_dirty を立てる(保存は殻)。タスク スケジューラーの照会・登録・解除は別のスレッドで。
//! demo の時は schtasks を呼ばず、フォルダを開かず、history.csv を読まない(demo_csv だけ)。

use crate::app::Shared;
use crate::history_view::Cache;
use crate::{store, theme, widgets};
use eframe::egui;
use slicesight_core::settings::{CLEAN_AGE_MAX, RECORD_MAX, RECORD_MIN, SizeBasis, Theme};
use slicesight_core::units::{self, MIB};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// 使っている部品の「名前 版|ライセンス」(cargo tree -p slicesight-app -e normal --target x86_64-pc-windows-msvc --prefix none -f "{p}|{l}")
const PARTS: &str = include_str!("parts.txt");
const BIG_FILE: u64 = 50 * MIB;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TaskOp {
    Query,
    Register,
    Unregister,
}

#[derive(Default)]
pub struct Page {
    /// 試験と見本の口: demo の時に読む記録
    pub demo_csv: Option<String>,
    /// 試験と見本の口: D4 を開いている
    pub about: bool,
    pub cache: Cache,
    /// タスクの状態(None は照会中か未照会)
    pub task_registered: Option<bool>,
    /// 登録・解除に失敗した時の文
    pub task_message: Option<String>,
    task_job: Option<Receiver<(TaskOp, i32)>>,
    queried: bool,
    confirm_clear: Option<bool>,
}

impl Page {
    /// 毎フレーム(見えていなくても)呼ぶ
    pub fn tick(&mut self, _sh: &mut Shared, ctx: &egui::Context) {
        if let Some(rx) = &self.task_job {
            match rx.try_recv() {
                Ok((op, code)) => {
                    self.task_job = None;
                    match op {
                        TaskOp::Query => self.task_registered = Some(code == 0),
                        TaskOp::Register if code == 0 => self.task_registered = Some(true),
                        TaskOp::Unregister if code == 0 => self.task_registered = Some(false),
                        TaskOp::Register => self.task_message = Some(format!("登録できませんでした(終了コード {code})")),
                        TaskOp::Unregister => self.task_message = Some(format!("解除できませんでした(終了コード {code})")),
                    }
                    if op != TaskOp::Query {
                        store::info("schtasks", &format!("op={op:?} code={code}"));
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.task_job = None,
                Err(_) => ctx.request_repaint_after(Duration::from_millis(200)),
            }
        }
    }

    fn task(&mut self, op: TaskOp) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let code = match op {
                TaskOp::Query => i32::from(!slicesight_win::schtasks::is_registered()),
                TaskOp::Register => slicesight_win::schtasks::register(),
                TaskOp::Unregister => slicesight_win::schtasks::unregister(),
            };
            let _ = tx.send((op, code));
        });
        self.task_job = Some(rx);
        self.task_message = None;
    }

    /// タブが見えている時に呼ぶ
    pub fn ui(&mut self, sh: &mut Shared, ui: &mut egui::Ui) {
        if !self.queried && !sh.demo {
            self.queried = true;
            self.task(TaskOp::Query);
        }
        self.cache.refresh(sh.demo, self.demo_csv.as_deref());
        let s = &mut sh.settings;
        let mut dirty = false;

        widgets::heading(ui, "表示");
        ui.indent("display", |ui| {
            ui.horizontal(|ui| {
                ui.label("テーマ:");
                for (v, t) in [(Theme::System, "システム"), (Theme::Light, "ライト"), (Theme::Dark, "ダーク")] {
                    dirty |= ui.radio_value(&mut s.theme, v, t).changed();
                }
            });
            dirty |= ui.checkbox(&mut s.show_hints, "各タブの上に、そのタブの説明を出す").changed();
            if ui.button("使い方の案内をもう一度見る").clicked() {
                sh.open_guide = true;
            }
        });
        ui.add_space(theme::SECTION);

        widgets::heading(ui, "容量分析");
        ui.indent("analysis", |ui| {
            ui.horizontal(|ui| {
                ui.label("サイズの基準:");
                dirty |= ui.radio_value(&mut s.size_basis, SizeBasis::Allocated, "ディスク上の大きさ").changed();
                dirty |= ui.radio_value(&mut s.size_basis, SizeBasis::Logical, "ファイルの大きさ").changed();
            });
            ui.horizontal(|ui| {
                let lab = ui.label("小さいファイルのしきい値:");
                let mut mib = (s.keep_min_bytes / MIB).max(1);
                if ui.add(egui::DragValue::new(&mut mib).range(1..=1024)).labelled_by(lab.id).changed() {
                    s.keep_min_bytes = mib * MIB;
                    dirty = true;
                }
                ui.label("MiB");
            });
            ui.horizontal(|ui| {
                ui.label("走査の優先度:");
                dirty |= ui.radio_value(&mut s.scan_background, true, "低い(バックグラウンド)").changed();
                dirty |= ui.radio_value(&mut s.scan_background, false, "通常").changed();
            });
        });
        ui.add_space(theme::SECTION);

        widgets::heading(ui, "記録");
        ui.indent("record", |ui| {
            ui.horizontal(|ui| {
                let lab = ui.label("間隔:");
                dirty |= ui.add(egui::DragValue::new(&mut s.record_interval_min).range(RECORD_MIN..=RECORD_MAX)).labelled_by(lab.id).changed();
                ui.label(format!("分 ({RECORD_MIN}〜{})", units::count(RECORD_MAX as u64)));
            });
            ui.horizontal(|ui| {
                ui.label("タスク スケジューラー:");
                let state = match self.task_registered {
                    Some(true) => "登録済み",
                    Some(false) => "未登録",
                    None if sh.demo => "未登録",
                    None => "-",
                };
                ui.label(state);
                let idle = self.task_job.is_none() && !sh.demo;
                if ui.add_enabled(idle, egui::Button::new("登録")).clicked() {
                    self.task(TaskOp::Register);
                }
                if ui.add_enabled(idle, egui::Button::new("解除")).clicked() {
                    self.task(TaskOp::Unregister);
                }
                if self.task_job.is_some() {
                    ui.spinner();
                }
            });
            if let Some(m) = &self.task_message {
                ui.label(egui::RichText::new(m).color(theme::palette(ui).warning));
            }
            let h = &self.cache.hist;
            ui.horizontal(|ui| {
                ui.label(format!(
                    "記録のファイル: {} 行 / {:.1} MB     壊れた行: {} 行",
                    units::count(h.rows.len() as u64),
                    self.cache.bytes as f64 / MIB as f64,
                    units::count(h.broken as u64)
                ));
                if self.cache.bytes > BIG_FILE {
                    ui.label(egui::RichText::new("記録のファイルが 50 MB を超えました").color(theme::palette(ui).caution));
                }
            });
            if ui.add_enabled(!h.rows.is_empty(), egui::Button::new("記録を全部消す...")).clicked() {
                self.confirm_clear = Some(false);
            }
        });
        ui.add_space(theme::SECTION);

        widgets::heading(ui, "掃除");
        ui.indent("cleanup", |ui| {
            ui.horizontal(|ui| {
                let lab = ui.label("経過日数の初期値:");
                dirty |= ui.add(egui::DragValue::new(&mut s.clean_age_days).range(0..=CLEAN_AGE_MAX)).labelled_by(lab.id).changed();
                ui.label(format!("日 (0〜{CLEAN_AGE_MAX})"));
            });
        });
        ui.add_space(theme::SECTION);

        widgets::heading(ui, "保存先");
        ui.indent("folders", |ui| {
            ui.horizontal(|ui| {
                if ui.button("設定のフォルダを開く").clicked() && !sh.demo {
                    open(store::data_dir());
                }
                if ui.button("ログのフォルダを開く").clicked() && !sh.demo {
                    open(store::applog_dir());
                }
            });
        });
        ui.add_space(theme::SECTION);
        if ui.button("このソフトについて").clicked() {
            self.about = true;
        }
        if dirty {
            sh.settings_dirty = true;
        }
        self.clear_dialog(sh, ui.ctx());
        self.about_dialog(ui.ctx());
    }

    fn clear_dialog(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        let Some(focused) = self.confirm_clear.as_mut() else { return };
        let rows = self.cache.hist.rows.len() as u64;
        let (mut close, mut go) = (false, false);
        egui::Modal::new(egui::Id::unique("history_clear")).show(ctx, |ui| {
            ui.label(format!("全ボリュームの記録 {} 行を消します。元に戻せません。", units::count(rows)));
            ui.add_space(theme::GAP);
            ui.horizontal(|ui| {
                let cancel = ui.button("やめる");
                if !*focused {
                    cancel.request_focus();
                    *focused = true;
                }
                go = ui.button("消す").clicked_by(egui::PointerButton::Primary);
                close = cancel.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
        if go {
            self.confirm_clear = None;
            if sh.demo {
                self.demo_csv = Some(String::new());
            } else {
                // ファイルごと消す(次の記録でヘッダーから書き直される)
                match std::fs::remove_file(store::history_path()).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) {
                    Ok(()) => store::info("history", &format!("cleared rows={rows}")),
                    Err(e) => {
                        store::warn("history", &format!("clear error={}", e.raw_os_error().unwrap_or(-1)));
                        sh.toast(ctx, "記録を消せませんでした");
                    }
                }
            }
            self.cache.invalidate();
        } else if close {
            self.confirm_clear = None;
        }
    }

    fn about_dialog(&mut self, ctx: &egui::Context) {
        if !self.about {
            return;
        }
        let mut close = false;
        egui::Modal::new(egui::Id::unique("about")).show(ctx, |ui| {
            ui.set_width(560.0);
            widgets::heading(ui, "このソフトについて");
            ui.label(format!("SliceSight v{}", env!("CARGO_PKG_VERSION")));
            ui.label("ライセンス: MIT");
            ui.add_space(theme::GAP);
            ui.label(format!("使っている部品({} 個)", PARTS.lines().count()));
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                egui::Grid::new("parts").num_columns(3).striped(true).spacing([16.0, 2.0]).show(ui, |ui| {
                    ui.strong("名前");
                    ui.strong("版");
                    ui.strong("ライセンス");
                    ui.end_row();
                    for l in PARTS.lines() {
                        let (p, lic) = l.split_once('|').unwrap_or((l, ""));
                        let (name, ver) = p.split_once(' ').unwrap_or((p, ""));
                        ui.label(name);
                        ui.monospace(ver.trim_start_matches('v'));
                        ui.label(lic);
                        ui.end_row();
                    }
                });
            });
            ui.add_space(theme::GAP);
            close = ui.button("閉じる").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
        });
        if close {
            self.about = false;
        }
    }
}

fn open(dir: std::path::PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    if let Err(c) = slicesight_win::sys::open_folder(&dir.to_string_lossy()) {
        store::warn("open_folder", &format!("error={c}"));
    }
}
