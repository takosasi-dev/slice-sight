//! S3 推移の画面(グラフ・期間・ボリューム・目安・ボリュームごとの記録の削除と D3)と、空き容量の記録(起動時・間隔・終了時)。
//! demo の時は記録を書かず、実物の history.csv も読まず、Page の demo_csv だけを描く(試験の口)。
//! history.csv の読み直しは、ファイルの大きさと更新時刻が変わった時だけ(設定の画面も Cache を使う)。

use crate::app::Shared;
use crate::{record, store, theme};
use eframe::egui;
use egui_plot::{GridInput, GridMark, HoverPosition, Line, Plot, PlotPoints, Points};
use slicesight_core::history::{self, History, Period, VolumeInfo};
use slicesight_core::units::{self, GIB, jst_minute};
use std::time::{Duration, SystemTime};

const DAY: i64 = 86_400;

/// history.csv の読み込み結果の置き場所。ファイルが変わった時だけ読み直す
#[derive(Default)]
pub struct Cache {
    key: Option<(u64, Option<SystemTime>)>,
    pub hist: History,
    /// ファイルの大きさ(バイト)
    pub bytes: u64,
}

impl Cache {
    pub fn refresh(&mut self, demo: bool, demo_csv: Option<&str>) {
        let key = if demo {
            (demo_csv.map_or(0, |s| s.len() as u64), None)
        } else {
            std::fs::metadata(store::history_path()).map(|m| (m.len(), m.modified().ok())).unwrap_or((0, None))
        };
        if self.key == Some(key) {
            return;
        }
        let text = if demo { demo_csv.unwrap_or_default().to_string() } else { std::fs::read_to_string(store::history_path()).unwrap_or_default() };
        self.hist = history::parse(&text);
        self.bytes = key.0;
        self.key = Some(key);
    }

    pub fn invalidate(&mut self) {
        self.key = None;
    }
}

/// history.csv を text で置き換える(記録の削除だけ。FR-24)。一時ファイルに書いて置き換える
pub fn rewrite_history(text: &str) -> std::io::Result<()> {
    let p = store::history_path();
    let tmp = p.with_extension("csv.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &p)
}

/// 今の時刻(demo では固定)
pub fn now(sh: &Shared) -> i64 {
    if sh.demo { sh.now_unix } else { store::now_unix() }
}

/// ボリュームの名前(「C: Windows」。今つながっていなければ「(接続なし)」)
pub fn volume_name(sh: &Shared, v: &VolumeInfo) -> String {
    match sh.spaces.iter().find(|s| s.guid_path.eq_ignore_ascii_case(&v.guid)) {
        Some(s) if s.label.is_empty() => format!("{}:", s.letter),
        Some(s) => format!("{}: {}", s.letter, s.label),
        None => format!("{}: (接続なし)", v.letter),
    }
}

struct Confirm {
    guid: String,
    name: String,
    rows: usize,
    focused: bool,
}

#[derive(Default)]
pub struct Page {
    /// 試験と見本の口: demo の時に読む記録(history.csv の中身の形)
    pub demo_csv: Option<String>,
    pub cache: Cache,
    pub selected: Option<String>,
    pub period: Period,
    /// 最後に記録した時刻(None はまだ)
    last_record: Option<i64>,
    exited: bool,
    confirm: Option<Confirm>,
}

impl Page {
    /// 毎フレーム(見えていなくても)呼ぶ。起動時と間隔ごとに記録する(FR-18)。間隔の変更はすぐ効く
    pub fn tick(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        if sh.demo {
            return;
        }
        let now = store::now_unix();
        let every = sh.settings.record_interval_min as i64 * 60;
        if self.last_record.is_none_or(|t| now >= t + every) {
            self.last_record = Some(now);
            if record::record_now().is_err() {
                sh.toast(ctx, "記録に失敗しました"); // 次の間隔でもう一度試す(E-34)
            }
        }
        let next = self.last_record.unwrap_or(now) + every;
        ctx.request_repaint_after(Duration::from_secs((next - now).max(1) as u64));
    }

    /// 閉じる時(終了時の記録。FR-18)。殻が2回呼んでも1回だけ
    pub fn on_exit(&mut self, sh: &mut Shared) {
        if !sh.demo && !self.exited {
            self.exited = true;
            let _ = record::record_now();
        }
    }

    /// タブが見えている時に呼ぶ
    pub fn ui(&mut self, sh: &mut Shared, ui: &mut egui::Ui) {
        self.cache.refresh(sh.demo, self.demo_csv.as_deref());
        let now = now(sh);
        let vols = self.cache.hist.volumes();
        let empty_text = format!("この期間の記録がありません。アプリを開いている間、{} 分ごとに記録されます", sh.settings.record_interval_min);
        if vols.is_empty() {
            ui.add_space(theme::SECTION);
            ui.label(empty_text);
            return;
        }
        if !self.selected.as_ref().is_some_and(|g| vols.iter().any(|v| &v.guid == g)) {
            // 最初は C: か、つながっている最初の物
            let pick = vols.iter().find(|v| v.letter == 'C').or_else(|| vols.first());
            self.selected = pick.map(|v| v.guid.clone());
        }
        let sel = vols.iter().find(|v| Some(&v.guid) == self.selected.as_ref()).cloned().expect("選んだ物はある");

        ui.horizontal(|ui| {
            let lab = ui.label("ボリューム");
            egui::ComboBox::from_id_salt("history_volume").width(220.0).selected_text(volume_name(sh, &sel)).show_ui(ui, |ui| {
                for v in &vols {
                    ui.selectable_value(&mut self.selected, Some(v.guid.clone()), volume_name(sh, v));
                }
            })
            .response
            .labelled_by(lab.id);
            ui.add_space(theme::SECTION);
            ui.label("期間");
            for p in Period::ALL {
                if ui.add(egui::Button::selectable(self.period == p, p.label())).clicked() {
                    self.period = p;
                }
            }
        });
        ui.add_space(theme::GAP);

        let series = self.cache.hist.series(&sel.guid);
        let pts = history::filter(&series, self.period, now);
        if pts.is_empty() {
            ui.label(empty_text);
        } else {
            self.plot(ui, &sel.guid, &pts, now);
        }
        ui.add_space(theme::GAP);
        ui.label(format!("記録 {} 行  最後の記録 {}", units::count(sel.rows as u64), jst_minute(sel.last_t)));
        if let Some(n) = history::days_to_full(&series, now) {
            ui.label(format!("目安: このペースだと約 {} 日で空きが 0 になります", units::count(n as u64)));
        }
        ui.add_space(theme::GAP);
        if ui.button("この記録を消す").clicked() {
            self.confirm = Some(Confirm { guid: sel.guid.clone(), name: volume_name(sh, &sel), rows: sel.rows, focused: false });
        }
        self.dialog(sh, ui.ctx());
    }

    fn plot(&self, ui: &mut egui::Ui, guid: &str, pts: &[(i64, u64)], now: i64) {
        let color = theme::palette(ui).normal;
        let data: Vec<[f64; 2]> = pts.iter().map(|&(t, f)| [t as f64, f as f64 / GIB as f64]).collect();
        let pts_hover = pts.to_vec();
        let mut plot = Plot::new(("history_plot", guid, self.period.label()))
            .height(340.0)
            .allow_zoom(false)
            .allow_drag(false)
            .allow_scroll(false)
            .allow_boxed_zoom(false)
            .allow_double_click_reset(false)
            .include_y(0.0)
            .x_axis_label("日時")
            .y_axis_label("空き (GiB)")
            .x_grid_spacer(day_marks)
            .x_axis_formatter(|m, range| {
                let s = jst_minute(m.value as i64);
                if range.end() - range.start() > 300.0 * DAY as f64 { s[..10].to_string() } else { s[5..10].to_string() }
            })
            // 最も近い点(時刻で)の日時と空き(FR-22)
            .label_formatter(move |pos| {
                let x = match pos {
                    HoverPosition::NearDataPoint { position, .. } | HoverPosition::Elsewhere { position } => position.x,
                };
                let (t, f) = *pts_hover.iter().min_by_key(|(t, _)| (*t as f64 - x).abs() as i64)?;
                Some(format!("{}\n{:.1} GiB", jst_minute(t), f as f64 / GIB as f64))
            });
        if let Some(start) = self.period.start(now) {
            plot = plot.include_x(start as f64).include_x(now as f64);
        }
        plot.show(ui, |p| {
            if data.len() == 1 {
                p.points(Points::new("空き", PlotPoints::new(data)).radius(4.0).color(color));
            } else {
                p.line(Line::new("空き", PlotPoints::new(data)).width(2.0).color(color));
            }
        });
    }

    fn dialog(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        let Some(c) = self.confirm.as_mut() else { return };
        let mut close = false;
        let mut delete = false;
        egui::Modal::new(egui::Id::unique("history_delete")).show(ctx, |ui| {
            ui.label(format!("{} の記録 {} 行を消します。元に戻せません。", c.name, units::count(c.rows as u64)));
            ui.add_space(theme::GAP);
            ui.horizontal(|ui| {
                let cancel = ui.button("やめる");
                if !c.focused {
                    cancel.request_focus();
                    c.focused = true;
                }
                // 「消す」はマウスで押した時だけ(Enter で押さない)
                delete = ui.button("消す").clicked_by(egui::PointerButton::Primary);
                close = cancel.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
            });
        });
        if delete {
            let guid = c.guid.clone();
            self.confirm = None;
            self.delete_volume(sh, ctx, &guid);
        } else if close {
            self.confirm = None;
        }
    }

    fn delete_volume(&mut self, sh: &mut Shared, ctx: &egui::Context, guid: &str) {
        if sh.demo {
            if let Some(t) = self.demo_csv.as_mut() {
                *t = history::remove_volume(t, guid).0;
            }
        } else {
            let text = std::fs::read_to_string(store::history_path()).unwrap_or_default();
            let (kept, n) = history::remove_volume(&text, guid);
            match rewrite_history(&kept) {
                Ok(()) => store::info("history", &format!("removed rows={n}")),
                Err(e) => {
                    store::warn("history", &format!("remove error={}", e.raw_os_error().unwrap_or(-1)));
                    sh.toast(ctx, "記録を消せませんでした");
                }
            }
        }
        self.cache.invalidate();
        self.selected = None;
    }
}

/// 横軸の目盛り: 日本時間の0時に、範囲に応じて 1日・7日・30日・90日ごと
fn day_marks(input: GridInput) -> Vec<GridMark> {
    let (a, b) = input.bounds;
    let span = (b - a) / DAY as f64;
    let k: i64 = if span <= 16.0 {
        1
    } else if span <= 120.0 {
        7
    } else if span <= 500.0 {
        30
    } else {
        90
    };
    let off = 9 * 3600;
    let first = ((a as i64 + off).div_euclid(DAY) + 1).max(0);
    let last = (b as i64 + off).div_euclid(DAY);
    (first..=last)
        .filter(|d| d % k == 0)
        .take(400)
        .map(|d| GridMark { value: (d * DAY - off) as f64, step_size: (k * DAY) as f64 })
        .collect()
}

