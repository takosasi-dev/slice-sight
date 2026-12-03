//! S5 掃除の画面(経過日数・調べる・3種類の行・合計)と D2 掃除の確認・削除中・結果。
//! 一覧と削除は別のスレッドで行い、画面を止めない。境の時刻はプレビューの時刻で固定する(INV-15)。
//! demo の時は実物を調べず消さない。demo_preview の偽の数字で描く(試験の口は pub のフィールド)。

use crate::app::Shared;
use crate::{store, theme};
use eframe::egui;
use egui::RichText;
use slicesight_core::cleanup_plan::{Kind, Outcome, Summary, cutoff_unix};
use slicesight_core::settings::{CLEAN_AGE_MAX, CleanSelected};
use slicesight_core::units::{self, GIB, MIB, jst_second};
use slicesight_win::cleanup::{self, Listing};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// 1回のプレビュー
#[derive(Clone, Debug)]
pub struct Preview {
    /// プレビューを作った時刻(UNIX 秒)
    pub at: i64,
    pub days: u32,
    pub temp: Listing,
    pub dumps: Listing,
    /// ごみ箱の (件数, バイト)。読めなければ Err(番号)
    pub recycle: Result<(u64, u64), u32>,
}

impl Preview {
    pub fn cutoff(&self) -> i64 {
        cutoff_unix(self.at, self.days)
    }

    pub fn summary(&self, k: Kind) -> Summary {
        match k {
            Kind::UserTemp => self.temp.summary.clone(),
            Kind::CrashDumps => self.dumps.summary.clone(),
            Kind::RecycleBin => {
                let (count, bytes) = self.recycle.unwrap_or((0, 0));
                Summary { count, bytes, ..Default::default() }
            }
        }
    }

    /// チェックを付けられるか
    pub fn selectable(&self, k: Kind) -> bool {
        let s = self.summary(k);
        !s.root_link && !s.refused && !(k == Kind::RecycleBin && self.recycle.is_err())
    }

    /// 実物を調べる(別のスレッドから呼ぶ。何も消さない)
    pub fn scan(at: i64, days: u32) -> Preview {
        let cut = cutoff_unix(at, days);
        let list = |k, root: Option<String>| root.map(|r| cleanup::list(k, &r, cut)).unwrap_or_default();
        Preview {
            at,
            days,
            temp: list(Kind::UserTemp, cleanup::user_temp_root()),
            dumps: list(Kind::CrashDumps, cleanup::crash_dumps_root()),
            recycle: slicesight_win::recycle::query(),
        }
    }

    /// 試験と見本の偽の数字(実物を調べない)
    pub fn demo(at: i64, days: u32) -> Preview {
        let l = |count, bytes, links| Listing { summary: Summary { count, bytes, links, ..Default::default() }, ..Default::default() };
        Preview { at, days, temp: l(12_034, 3 * GIB + GIB / 5, 3), dumps: l(5, 2 * GIB + 400 * MIB, 0), recycle: Ok((402, GIB + GIB / 10)) }
    }
}

fn selected(cs: &mut CleanSelected, k: Kind) -> &mut bool {
    match k {
        Kind::UserTemp => &mut cs.user_temp,
        Kind::RecycleBin => &mut cs.recycle_bin,
        Kind::CrashDumps => &mut cs.crash_dumps,
    }
}

#[derive(Default)]
pub struct Page {
    /// 経過日数(最初の tick で設定の初期値を入れる)
    pub days: Option<u32>,
    pub preview: Option<Preview>,
    /// 日数を変えた後、まだ調べ直していない
    pub stale: bool,
    pub confirm: bool,
    confirm_focused: bool,
    pub result: Option<Outcome>,
    /// 試験と見本の口: Some の間「削除中… {件数} 件」を出す
    pub deleting_count: Option<u64>,
    scanning: Option<Receiver<Preview>>,
    deleting: Option<(Receiver<Outcome>, Arc<AtomicU64>)>,
}

impl Page {
    /// 毎フレーム(見えていなくても)呼ぶ。裏の一覧と削除の終わりを受け取る
    pub fn tick(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        if self.days.is_none() {
            self.days = Some(sh.settings.clean_age_days);
        }
        if let Some(rx) = &self.scanning {
            match rx.try_recv() {
                Ok(p) => {
                    self.preview = Some(p);
                    self.stale = false;
                    self.scanning = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.scanning = None,
                Err(_) => ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
        if let Some((rx, n)) = &self.deleting {
            match rx.try_recv() {
                Ok(o) => {
                    self.result = Some(o);
                    self.deleting = None;
                    self.deleting_count = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.deleting = None;
                    self.deleting_count = None;
                }
                Err(_) => {
                    self.deleting_count = Some(n.load(Ordering::Relaxed));
                    ctx.request_repaint_after(Duration::from_millis(100));
                }
            }
        }
    }

    fn busy(&self) -> bool {
        self.scanning.is_some() || self.deleting_count.is_some()
    }

    /// タブが見えている時に呼ぶ
    pub fn ui(&mut self, sh: &mut Shared, ui: &mut egui::Ui) {
        let mut days = self.days.unwrap_or(sh.settings.clean_age_days);
        ui.horizontal(|ui| {
            let lab = ui.label("経過日数");
            let r = ui.add_enabled(!self.busy(), egui::DragValue::new(&mut days).range(0..=CLEAN_AGE_MAX)).labelled_by(lab.id);
            ui.label(format!("日より古い物 (0〜{CLEAN_AGE_MAX})"));
            if r.changed() && self.preview.is_some() {
                self.stale = true;
            }
            if ui.add_enabled(!self.busy(), egui::Button::new("調べる")).clicked() {
                self.start_scan(sh, days);
            }
            if self.scanning.is_some() {
                ui.spinner();
            }
        });
        self.days = Some(days);
        ui.add_space(theme::GAP);

        if let Some(n) = self.deleting_count {
            ui.label(format!("削除中… {} 件", units::count(n)));
            return;
        }
        if let Some(o) = self.result.clone() {
            self.result_ui(ui, &o);
            return;
        }
        let Some(p) = self.preview.clone() else { return };
        ui.label(format!("プレビューを作った時刻: {}  (境: {})", jst_second(p.at), jst_second(p.cutoff())));
        if self.stale {
            ui.label(RichText::new("経過日数を変えたので、もう一度『調べる』を押してください").color(theme::palette(ui).caution));
        }
        ui.add_space(theme::GAP);
        let weak = theme::palette(ui).unknown;
        let mut changed = false;
        egui::Grid::new("cleanup_rows").num_columns(3).spacing([24.0, 8.0]).show(ui, |ui| {
            for k in Kind::ALL {
                let s = p.summary(k);
                let ok = p.selectable(k);
                let mut on = *selected(&mut sh.settings.clean_selected, k) && ok;
                let name = if k == Kind::RecycleBin { format!("{} (全ドライブ。全部を空にします)", k.label()) } else { k.label().to_string() };
                if ui.add_enabled(ok, egui::Checkbox::new(&mut on, name)).changed() {
                    *selected(&mut sh.settings.clean_selected, k) = on;
                    changed = true;
                }
                let num = |t: String| if self.stale { RichText::new(t).monospace().color(weak) } else { RichText::new(t).monospace() };
                if s.root_link {
                    ui.label("この場所はリンクのため、掃除できません");
                    ui.label("");
                } else if s.refused {
                    ui.label("この場所は対象外のため、掃除できません");
                    ui.label("");
                } else if let (Kind::RecycleBin, Err(c)) = (k, &p.recycle) {
                    ui.label(format!("読み取れませんでした(番号 {c})"));
                    ui.label("");
                } else {
                    ui.label(num(format!("{:>10} 件", units::count(s.count))));
                    ui.label(num(format!("{:>10}", units::size(s.bytes))));
                }
                ui.end_row();
            }
        });
        if changed {
            sh.settings_dirty = true;
        }
        let links = p.temp.summary.links + p.dumps.summary.links;
        if links > 0 {
            ui.label(format!("リンク(触らない): {} 件", units::count(links)));
        }
        ui.add_space(theme::GAP);
        let picked: Vec<Kind> = Kind::ALL.into_iter().filter(|&k| p.selectable(k) && *selected(&mut sh.settings.clean_selected, k)).collect();
        let (count, bytes) = picked.iter().fold((0, 0), |(c, b), &k| {
            let s = p.summary(k);
            (c + s.count, b + s.bytes)
        });
        ui.horizontal(|ui| {
            ui.label(format!("選んだ物の合計: {} 件  {}", units::count(count), units::size(bytes)));
            ui.add_space(theme::SECTION);
            if ui.add_enabled(!picked.is_empty() && !self.stale && !self.busy(), egui::Button::new("消す...")).clicked() {
                self.confirm = true;
                self.confirm_focused = false;
            }
        });
        if self.confirm {
            self.dialog(sh, ui.ctx(), &p, &picked);
        }
    }

    fn start_scan(&mut self, sh: &Shared, days: u32) {
        self.result = None;
        if sh.demo {
            self.preview = Some(Preview::demo(sh.now_unix, days));
            self.stale = false;
            return;
        }
        let (tx, rx) = channel();
        let at = store::now_unix();
        std::thread::spawn(move || {
            let _ = tx.send(Preview::scan(at, days));
        });
        self.scanning = Some(rx);
    }

    fn result_ui(&mut self, ui: &mut egui::Ui, o: &Outcome) {
        crate::widgets::heading(ui, "掃除が終わりました");
        ui.label(format!("消した件数: {} 件   空いた容量: {}", units::count(o.deleted), units::size(o.bytes)));
        ui.label(format!(
            "飛ばした件数: {} 件(使用中 {} / アクセス拒否 {} / その他 {})",
            units::count(o.skipped()),
            units::count(o.in_use),
            units::count(o.denied),
            units::count(o.other)
        ));
        if o.links > 0 {
            ui.label(format!("リンク(触らない): {} 件", units::count(o.links)));
        }
        if ui.button("閉じる").clicked() {
            self.result = None;
            self.preview = None;
        }
    }

    fn dialog(&mut self, sh: &mut Shared, ctx: &egui::Context, p: &Preview, picked: &[Kind]) {
        let mut close = false;
        let mut go = false;
        egui::Modal::new(egui::Id::unique("cleanup_confirm")).show(ctx, |ui| {
            crate::widgets::heading(ui, "掃除の確認");
            ui.label("次の物を消します。元に戻せません。");
            egui::Grid::new("cleanup_confirm_rows").num_columns(3).spacing([24.0, 4.0]).show(ui, |ui| {
                for &k in picked {
                    let s = p.summary(k);
                    ui.label(k.label());
                    ui.monospace(format!("{} 件", units::count(s.count)));
                    let note = if k == Kind::RecycleBin { "(全ドライブの全部を空にします)".to_string() } else { format!("({} 日より古い物)", p.days) };
                    ui.label(format!("{} {note}", units::size(s.bytes)));
                    ui.end_row();
                }
            });
            ui.label("プレビュー以後に増えたファイルは消しません。");
            ui.label("使用中のファイルは飛ばします。");
            ui.add_space(theme::GAP);
            ui.horizontal(|ui| {
                let cancel = ui.button("やめる");
                if !self.confirm_focused {
                    cancel.request_focus();
                    self.confirm_focused = true;
                }
                close = cancel.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
                // Enter では押せない(マウスだけ)
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    go = ui.button("消す").clicked_by(egui::PointerButton::Primary);
                });
            });
        });
        if go {
            self.confirm = false;
            self.start_delete(sh, p, picked);
        } else if close {
            self.confirm = false;
        }
    }

    fn start_delete(&mut self, sh: &Shared, p: &Preview, picked: &[Kind]) {
        if sh.demo {
            // 偽: 何も消さず、選んだ物が全部消えた形の結果だけを出す
            let mut o = Outcome::default();
            for &k in picked {
                let s = p.summary(k);
                o.deleted += s.count;
                o.bytes += s.bytes;
            }
            o.links = p.temp.summary.links + p.dumps.summary.links;
            self.result = Some(o);
            return;
        }
        let (tx, rx) = channel();
        let n = Arc::new(AtomicU64::new(0));
        let (p, picked, done) = (p.clone(), picked.to_vec(), n.clone());
        std::thread::spawn(move || {
            let mut o = Outcome::default();
            for k in picked {
                match k {
                    Kind::UserTemp => o.add(&cleanup::delete(&p.temp, &done)),
                    Kind::CrashDumps => o.add(&cleanup::delete(&p.dumps, &done)),
                    Kind::RecycleBin => {
                        let (count, bytes) = p.recycle.unwrap_or((0, 0));
                        match slicesight_win::recycle::empty() {
                            Ok(()) => {
                                o.deleted += count;
                                o.bytes += bytes;
                                done.fetch_add(count, Ordering::Relaxed);
                            }
                            Err(c) => {
                                o.other += count;
                                store::warn("cleanup", &format!("recycle error={c}"));
                            }
                        }
                    }
                }
            }
            // 件数と容量だけ(ファイル名・フォルダ名は書かない。FR-34・INV-13)
            store::info(
                "cleanup",
                &format!("deleted={} bytes={} in_use={} denied={} other={} links={}", o.deleted, o.bytes, o.in_use, o.denied, o.other, o.links),
            );
            let _ = tx.send(o);
        });
        self.deleting = Some((rx, n));
        self.deleting_count = Some(0);
    }
}
